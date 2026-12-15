//! An item's `show_style` (scene format 37, ADR-0252): how it appears and disappears
//! for timed show and the eye.

use rbs_scene::SceneCollection;
use rbs_scene::model::{ShowMotion, ShowStyle, SwipeDirection};
use serde::{Deserialize, Serialize};

use super::{GlideEasingDoc, later};
use crate::document::BodyError;

/// `show_style = { enter = {...}, exit = {...} }` on an item.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ShowStyleDoc {
    enter: ShowMotionDoc,
    exit: ShowMotionDoc,
}

/// One motion: `kind` is a type id, kept as written even when this build does not
/// know it (it then draws as a cut).
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ShowMotionDoc {
    kind: String,
    #[serde(default)]
    duration_ms: u32,
    #[serde(default, skip_serializing_if = "GlideEasingDoc::is_ease_in_out")]
    easing: GlideEasingDoc,
    #[serde(default = "left", skip_serializing_if = "is_left")]
    direction: String,
}

fn left() -> String {
    SwipeDirection::Left.as_str().to_owned()
}

fn is_left(d: &String) -> bool {
    d == SwipeDirection::Left.as_str()
}

impl ShowStyleDoc {
    pub(super) fn of(style: &ShowStyle) -> Self {
        Self {
            enter: ShowMotionDoc::of(&style.enter),
            exit: ShowMotionDoc::of(&style.exit),
        }
    }

    /// The model style. The collection checks the ranges after loading.
    pub(super) fn style(self) -> Result<ShowStyle, BodyError> {
        Ok(ShowStyle {
            enter: self.enter.motion()?,
            exit: self.exit.motion()?,
        })
    }
}

impl ShowMotionDoc {
    fn of(m: &ShowMotion) -> Self {
        Self {
            kind: m.kind.clone(),
            duration_ms: m.duration_ms,
            easing: m.easing.into(),
            direction: m.direction.as_str().to_owned(),
        }
    }

    fn motion(self) -> Result<ShowMotion, BodyError> {
        let direction = SwipeDirection::parse(&self.direction)
            .ok_or_else(|| BodyError::Value(format!("unknown direction `{}`", self.direction)))?;
        let mut m = ShowMotion::new(&self.kind, self.duration_ms);
        m.easing = self.easing.into();
        m.direction = direction;
        Ok(m)
    }
}

/// True when some item stores a show style: the file must be format 37.
pub(super) fn needs_37(col: &SceneCollection) -> bool {
    col.scenes()
        .any(|s| s.items.iter().any(|i| i.show_style.is_some()))
}

/// An older file that carries `show_style` was not written by a build that knew it.
pub(super) fn refuse_before_37(from: u32, body: &toml::Table) -> Result<(), BodyError> {
    let used = body
        .get("scenes")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(toml::Value::as_table)
        .filter_map(|s| s.get("items").and_then(toml::Value::as_array))
        .flatten()
        .filter_map(toml::Value::as_table)
        .any(|i| i.contains_key("show_style"));
    if from < 37 && used {
        return Err(later(from, "item `show_style`", 37));
    }
    Ok(())
}
