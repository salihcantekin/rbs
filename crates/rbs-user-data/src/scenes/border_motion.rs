//! The border keys of the scene document that a build older than the border gradient does
//! not know (ADR-0214): the motion of a gradient and the check for those keys.

use rbs_scene::model::{GradientMotion, MotionKind};

use super::{BodyError, BorderDoc};

/// The name a motion is stored under.
pub(super) fn motion_name(kind: MotionKind) -> &'static str {
    match kind {
        MotionKind::Slide => "slide",
        MotionKind::Rotate => "rotate",
    }
}

/// The motion a border table asks for (ADR-0214 phase 2); `anim_speed` without `anim`
/// is an error and `anim` alone starts at the kind's default speed.
pub(super) fn motion_of(b: &BorderDoc) -> Result<Option<GradientMotion>, BodyError> {
    motion_from("border", b.anim.as_deref(), b.anim_speed)
}

/// The motion of a gradient table named `table` (`border` or `background`) from its
/// `anim` and `anim_speed` keys.
pub(super) fn motion_from(
    table: &str,
    anim: Option<&str>,
    anim_speed: Option<f64>,
) -> Result<Option<GradientMotion>, BodyError> {
    let kind = match anim {
        None if anim_speed.is_none() => return Ok(None),
        None => {
            return Err(BodyError::Value(format!(
                "{table} `anim_speed` needs `anim` (ADR-0214)"
            )));
        }
        Some("slide") => MotionKind::Slide,
        Some("rotate") => MotionKind::Rotate,
        Some(other) => {
            return Err(BodyError::Value(format!(
                "{table} `anim` is `slide` or `rotate`, not `{other}`"
            )));
        }
    };
    let speed = anim_speed.map_or(GradientMotion::default_speed(kind), |v| v as f32);
    Ok(Some(GradientMotion::new(kind, speed)))
}

/// True if any `border` table in `body` has one of `keys` (ADR-0214).
pub(super) fn has_border_key(body: &toml::Table, keys: &[&str]) -> bool {
    fn walk(value: &toml::Value, keys: &[&str]) -> bool {
        match value {
            toml::Value::Table(t) => t.iter().any(|(k, v)| {
                (k == "border"
                    && v.as_table()
                        .is_some_and(|b| keys.iter().any(|key| b.contains_key(*key))))
                    || walk(v, keys)
            }),
            toml::Value::Array(a) => a.iter().any(|v| walk(v, keys)),
            _ => false,
        }
    }
    body.values().any(|v| walk(v, keys))
}
