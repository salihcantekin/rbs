//! The item background of the scene document (format 40, ADR-0274): its table, the
//! check for it in an older body, and the move of a text source's `background` setting
//! into the backgrounds of the items that show the source.

use rbs_scene::model::{Background, BorderGradient, Layout};

use super::{BodyError, SceneCollection, border_motion, color, color_doc, wide};

/// The type id of a text source, whose `background` setting moves (ADR-0274 decision 8).
const TEXT_SOURCE: &str = "org.rbs.source.text";

/// `[items.layout.style.background]`: a colour and, like a border, an optional
/// gradient with motion (ADR-0214 keys).
#[derive(serde::Serialize, serde::Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct BackgroundDoc {
    color: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    color2: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    angle: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    anim: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    anim_speed: Option<f64>,
}

impl BackgroundDoc {
    pub(super) fn of(b: &Background) -> Self {
        Self {
            color: color_doc(b.color),
            color2: b.gradient.map(|g| color_doc(g.color2)),
            angle: b.gradient.map(|g| wide(g.angle)),
            anim: b
                .gradient
                .and_then(|g| g.motion)
                .map(|m| border_motion::motion_name(m.kind).to_string()),
            anim_speed: b.gradient.and_then(|g| g.motion).map(|m| wide(m.speed)),
        }
    }

    /// The model's background; the numbers are checked with the collection.
    pub(super) fn background(&self) -> Result<Background, BodyError> {
        let motion =
            border_motion::motion_from("background", self.anim.as_deref(), self.anim_speed)?;
        let gradient = match (&self.color2, self.angle) {
            (Some(c2), angle) => Some(
                BorderGradient::new(color(c2)?, angle.unwrap_or(0.0) as f32).with_motion(motion),
            ),
            (None, None) if motion.is_none() => None,
            (None, _) => {
                return Err(BodyError::Value(
                    "background `angle`, `anim` and `anim_speed` need `color2` (ADR-0274)".into(),
                ));
            }
        };
        Ok(Background::new(color(&self.color)?).with_gradient(gradient))
    }
}

/// True if any layout or per-canvas override has a background, which a build older
/// than format 40 refuses as an unknown key.
pub(super) fn needs_40(c: &SceneCollection) -> bool {
    let has = |l: &Layout| l.style.background.is_some();
    c.scenes().any(|s| {
        s.items
            .iter()
            .any(|i| has(&i.layout) || i.overrides.values().any(has))
    })
}

/// The `style` table of a layout value, created when missing.
fn style_of(layout: &mut toml::Value) -> Option<&mut toml::Table> {
    layout
        .as_table_mut()?
        .entry("style")
        .or_insert_with(|| toml::Value::Table(toml::Table::new()))
        .as_table_mut()
}

/// The `style` tables of an item's layout and of each per-canvas override's layout.
fn style_tables(item: &mut toml::Table) -> Vec<&mut toml::Table> {
    let mut out = Vec::new();
    for (k, v) in item.iter_mut() {
        match k.as_str() {
            "layout" => out.extend(style_of(v)),
            "overrides" => {
                for o in v.as_array_mut().into_iter().flatten() {
                    if let Some(l) = o.as_table_mut().and_then(|t| t.get_mut("layout")) {
                        out.extend(style_of(l));
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn items_of(body: &mut toml::Table) -> impl Iterator<Item = &mut toml::Table> {
    body.get_mut("scenes")
        .and_then(toml::Value::as_array_mut)
        .into_iter()
        .flatten()
        .filter_map(toml::Value::as_table_mut)
        .filter_map(|s| s.get_mut("items").and_then(toml::Value::as_array_mut))
        .flatten()
        .filter_map(toml::Value::as_table_mut)
}

/// True if any layout `style` table in `body` has a `background` (checked on the body as
/// read, before [`migrate_text_background`] adds any).
pub(super) fn has_background(body: &toml::Table) -> bool {
    let style_has = |l: Option<&toml::Value>| {
        l.and_then(|l| l.get("style"))
            .and_then(|s| s.get("background"))
            .is_some()
    };
    body.get("scenes")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|s| s.get("items").and_then(toml::Value::as_array))
        .flatten()
        .any(|i| {
            style_has(i.get("layout"))
                || i.get("overrides")
                    .and_then(toml::Value::as_array)
                    .is_some_and(|o| o.iter().any(|o| style_has(o.get("layout"))))
        })
}

/// Moves each shown text source's `background` setting into a `background` table on
/// the style of every layout and override of the items that show it, and removes the
/// setting (ADR-0274 decision 8). A source no item shows, or a value that is not a
/// colour, keeps the key; the text reader then reports and drops it.
pub(super) fn migrate_text_background(body: &mut toml::Table) {
    let mut moved: Vec<(i64, String)> = Vec::new();
    for s in body
        .get("sources")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(toml::Value::as_table)
    {
        if s.get("type").and_then(toml::Value::as_str) != Some(TEXT_SOURCE) {
            continue;
        }
        let Some(id) = s.get("id").and_then(toml::Value::as_integer) else {
            continue;
        };
        let Some(bg) = s
            .get("settings")
            .and_then(|t| t.get("background"))
            .and_then(toml::Value::as_str)
        else {
            continue;
        };
        if color(bg).is_ok() {
            moved.push((id, bg.to_string()));
        }
    }
    if moved.is_empty() {
        return;
    }
    let mut shown: Vec<i64> = Vec::new();
    for item in items_of(body) {
        let Some(source) = item.get("source").and_then(toml::Value::as_integer) else {
            continue;
        };
        let Some((_, bg)) = moved.iter().find(|(id, _)| *id == source) else {
            continue;
        };
        let bg = bg.clone();
        for style in style_tables(item) {
            let mut table = toml::Table::new();
            table.insert("color".into(), toml::Value::String(bg.clone()));
            style.insert("background".into(), toml::Value::Table(table));
        }
        shown.push(source);
    }
    for s in body
        .get_mut("sources")
        .and_then(toml::Value::as_array_mut)
        .into_iter()
        .flatten()
        .filter_map(toml::Value::as_table_mut)
    {
        let id = s.get("id").and_then(toml::Value::as_integer);
        if id.is_some_and(|id| shown.contains(&id))
            && let Some(settings) = s.get_mut("settings").and_then(toml::Value::as_table_mut)
        {
            settings.remove("background");
        }
    }
}
