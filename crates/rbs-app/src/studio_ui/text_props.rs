//! The Text tab of a text source in Properties (ADR-0129 decision 13): what it shows,
//! read from the source's stored settings, and the setting patches its edits send.
//! Pure functions; the studio sends each patch as one undo step.

use std::collections::BTreeMap;

use rbs_scene::model::{SettingValue, Settings};
use rbs_sources::permissions::PermissionKind;
// The Kind and Alignment lists come from the text schema (ADR-0213).
use rbs_sources::text::{ALIGNS, KINDS, TextKind, read_text_lenient};
use rbs_sources::types::keys;
use rbs_text::{Align, Rgba};
use serde_json::Value;

use crate::ui::TextData;

/// The kind at position `index` of the Kind list.
fn kind_at(index: i32) -> Option<TextKind> {
    let (name, _) = KINDS.get(usize::try_from(index).ok()?)?;
    TextKind::parse(name)
}

/// The position of a stored name in a list of the schema; `fallback` when absent.
fn index_in(list: &[(&str, &str)], name: &str, fallback: i32) -> i32 {
    list.iter()
        .position(|(n, _)| *n == name)
        .map_or(fallback, |i| i as i32)
}

/// What turning an effect on starts from, when the source has none stored.
const OUTLINE_WIDTH: f64 = 4.0;
const SHADOW: &str = "#000000b3";
const SHADOW_OFFSET: f64 = 4.0;
const SHADOW_BLUR: f64 = 4.0;
const BACKGROUND: &str = "#000000b3";
const BACKGROUND_PADDING: f64 = 16.0;
/// A new countdown counts five minutes.
const COUNTDOWN_MS: i64 = 5 * 60 * 1000;

/// A patch of setting keys: a `null` removes a key.
pub type Patch = BTreeMap<String, Value>;

fn hex(c: Rgba) -> String {
    let [r, g, b, a] = c;
    if a == 255 {
        format!("#{r:02x}{g:02x}{b:02x}")
    } else {
        format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
    }
}

fn swatch(text: &str) -> slint::Color {
    let [r, g, b, a] = rbs_api::types::parse_color(text).unwrap_or([0, 0, 0, 255]);
    slint::Color::from_argb_u8(a, r, g, b)
}

fn text_of(settings: &Settings, key: &str) -> Option<String> {
    match settings.get(key) {
        Some(SettingValue::Text(t)) => Some(t.clone()),
        _ => None,
    }
}

fn number_of(settings: &Settings, key: &str) -> Option<f64> {
    match settings.get(key) {
        Some(SettingValue::Int(i)) => Some(*i as f64),
        Some(SettingValue::Float(f)) => Some(*f),
        _ => None,
    }
}

/// The file's name without its folder, for the Read from file row.
fn file_name(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .map_or_else(|| path.to_owned(), |n| n.to_string_lossy().into_owned())
}

/// The OS permissions as the Settings page read them, and the one whose question
/// shows now.
pub type Permissions = (
    Vec<(PermissionKind, rbs_sources::permissions::PermissionInfo)>,
    Option<PermissionKind>,
);

/// Why a `keys` text shows nothing, and its fix as in `permission_text::source_action`
/// (ADR-0266 decision 7): no keys on this system, or Input monitoring not allowed.
fn keys_note(seen: bool, permissions: &Permissions) -> (String, i32) {
    if !seen {
        return (
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_this_system_does_not_let_apps_see())
                .to_owned(),
            0,
        );
    }
    let (statuses, waiting) = permissions;
    let kind = PermissionKind::InputMonitoring;
    let info = statuses.iter().find(|(k, _)| *k == kind).map(|(_, i)| *i);
    rbs_app::permission_text::keys_note(info, *waiting == Some(kind)).unwrap_or_default()
}

/// The Text tab's data for the text source `id` with `settings`. Values that are
/// absent or out of range read as the source draws them; an effect that is off keeps
/// showing its stored or starting values. `permissions` give a `keys` text its note.
pub fn text_data(id: i32, settings: &Settings, permissions: &Permissions) -> TextData {
    let (parsed, _) = read_text_lenient(settings);
    let b = &parsed.block;
    let color = hex(b.fill.color);
    let outline_color = b.outline.map_or_else(
        || text_of(settings, keys::OUTLINE_COLOR).unwrap_or_else(|| "#000000".into()),
        |o| hex(o.color),
    );
    let shadow_color = b.shadow.map_or_else(|| SHADOW.to_owned(), |s| hex(s.color));
    let background_color = b.background.map_or_else(|| BACKGROUND.to_owned(), hex);
    let duration = parsed.duration_ms.unwrap_or(0) / 1000;
    let file = parsed.file.clone().unwrap_or_default();
    let (keys_note, keys_action) = if parsed.kind == TextKind::Keys {
        keys_note(rbs_platform::SEES_KEYS, permissions)
    } else {
        (String::new(), 0)
    };
    TextData {
        on: true,
        id,
        kind: index_in(KINDS, parsed.kind.as_str(), 0),
        text: b.text.as_str().into(),
        file_name: file_name(&file).into(),
        file: file.into(),
        file_lines: parsed.file_lines as i32,
        fields: parsed.fields,
        font: b.font.clone().unwrap_or_default().into(),
        size: b.size,
        bold: b.weight >= 600,
        italic: b.italic,
        single_line: parsed.single_line,
        swatch: swatch(&color),
        color: color.into(),
        align: index_in(
            ALIGNS,
            match b.align {
                Align::Left => "left",
                Align::Right => "right",
                _ => "center",
            },
            1,
        ),
        format: parsed.format.clone().unwrap_or_default().into(),
        format_default: match parsed.kind {
            TextKind::Clock => "HH:mm:ss",
            _ if duration >= 3600 => "H:mm:ss",
            _ => "mm:ss",
        }
        .into(),
        until: parsed.target.is_some(),
        target: parsed.target.clone().unwrap_or_default().into(),
        minutes: (duration / 60).min(i32::MAX as u64) as i32,
        seconds: (duration % 60) as i32,
        end_text: parsed.end_text.clone().unwrap_or_default().into(),
        keys_hold: parsed.keys_hold_ms as f32,
        keys_note: keys_note.into(),
        keys_action,
        outline: b.outline.is_some(),
        outline_width: b.outline.map_or(OUTLINE_WIDTH as f32, |o| o.width),
        outline_swatch: swatch(&outline_color),
        outline_color: outline_color.into(),
        shadow: b.shadow.is_some(),
        shadow_swatch: swatch(&shadow_color),
        shadow_color: shadow_color.into(),
        shadow_x: b.shadow.map_or(SHADOW_OFFSET as f32, |s| s.offset[0]),
        shadow_y: b.shadow.map_or(SHADOW_OFFSET as f32, |s| s.offset[1]),
        shadow_blur: b.shadow.map_or(SHADOW_BLUR as f32, |s| s.blur),
        background: b.background.is_some(),
        background_swatch: swatch(&background_color),
        background_color: background_color.into(),
        padding: if b.background.is_some() || b.padding > 0.0 {
            b.padding
        } else {
            BACKGROUND_PADDING as f32
        },
    }
}

fn number(v: f64) -> Value {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        Value::from(v as i64)
    } else {
        serde_json::Number::from_f64(v).map_or(Value::Null, Value::Number)
    }
}

/// One key: text, or removed when `value` is empty (an empty `text` stays text).
pub fn value_patch(key: &str, value: &str) -> Patch {
    let v = if value.is_empty() && key != keys::TEXT {
        Value::Null
    } else {
        Value::String(value.to_owned())
    };
    BTreeMap::from([(key.to_owned(), v)])
}

/// One number key.
pub fn number_patch(key: &str, value: f64) -> Patch {
    BTreeMap::from([(key.to_owned(), number(value))])
}

/// One flag key.
pub fn flag_patch(key: &str, value: bool) -> Patch {
    BTreeMap::from([(key.to_owned(), Value::Bool(value))])
}

/// Kind `index` of the Kind list ([`KINDS`]). A countdown without a length or a time counts five
/// minutes; another kind's pattern is dropped, since it rarely fits.
pub fn kind_patch(settings: &Settings, index: i32) -> Option<Patch> {
    let kind = kind_at(index)?;
    let mut p = BTreeMap::from([(keys::KIND.to_owned(), Value::from(kind.as_str()))]);
    if settings.contains_key(keys::FORMAT) {
        p.insert(keys::FORMAT.into(), Value::Null);
    }
    if kind == TextKind::Countdown
        && !settings.contains_key(keys::TARGET)
        && number_of(settings, keys::DURATION_MS).unwrap_or(0.0) <= 0.0
    {
        p.insert(keys::DURATION_MS.into(), Value::from(COUNTDOWN_MS));
    }
    Some(p)
}

/// Turns an effect on or off: 0 outline, 1 shadow, 2 background. On starts from the
/// stored values, or a dark, readable look when there are none.
pub fn effect_patch(settings: &Settings, effect: i32, on: bool) -> Patch {
    let mut p = Patch::new();
    let mut start = |key: &str, v: Value| {
        if !settings.contains_key(key) {
            p.insert(key.to_owned(), v);
        }
    };
    match (effect, on) {
        (0, true) => {
            if number_of(settings, keys::OUTLINE_WIDTH).unwrap_or(0.0) <= 0.0 {
                p.insert(keys::OUTLINE_WIDTH.into(), number(OUTLINE_WIDTH));
            }
        }
        (0, false) => {
            p.insert(keys::OUTLINE_WIDTH.into(), Value::from(0));
        }
        (1, true) => {
            start(keys::SHADOW_COLOR, Value::from(SHADOW));
            start(keys::SHADOW_X, number(SHADOW_OFFSET));
            start(keys::SHADOW_Y, number(SHADOW_OFFSET));
            start(keys::SHADOW_BLUR, number(SHADOW_BLUR));
        }
        (1, false) => {
            p.insert(keys::SHADOW_COLOR.into(), Value::Null);
        }
        (2, true) => {
            start(keys::BACKGROUND, Value::from(BACKGROUND));
            if number_of(settings, keys::PADDING).unwrap_or(0.0) <= 0.0 {
                p.insert(keys::PADDING.into(), number(BACKGROUND_PADDING));
            }
        }
        (2, false) => {
            p.insert(keys::BACKGROUND.into(), Value::Null);
        }
        _ => {}
    }
    p
}

/// A countdown until `target` (a time of day) or for `seconds`.
pub fn countdown_patch(until: bool, target: &str, seconds: i32) -> Patch {
    let target = target.trim();
    if until {
        BTreeMap::from([(
            keys::TARGET.to_owned(),
            Value::from(if target.is_empty() { "00:00" } else { target }),
        )])
    } else {
        BTreeMap::from([
            (keys::TARGET.to_owned(), Value::Null),
            (
                keys::DURATION_MS.to_owned(),
                Value::from(i64::from(seconds.max(0)) * 1000),
            ),
        ])
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // Tests fail by panicking.
mod tests {
    use super::*;

    fn settings(pairs: &[(&str, SettingValue)]) -> Settings {
        let mut s = Settings::new();
        s.insert(keys::WIDTH.into(), SettingValue::Int(640));
        s.insert(keys::HEIGHT.into(), SettingValue::Int(160));
        for (k, v) in pairs {
            s.insert((*k).into(), v.clone());
        }
        s
    }

    fn applied(mut s: Settings, p: &Patch) -> Settings {
        for (k, v) in p {
            match v {
                Value::Null => {
                    s.remove(k);
                }
                Value::Bool(b) => {
                    s.insert(k.clone(), SettingValue::Bool(*b));
                }
                Value::Number(n) => {
                    let v = n
                        .as_i64()
                        .map_or(SettingValue::Float(n.as_f64().unwrap()), SettingValue::Int);
                    s.insert(k.clone(), v);
                }
                Value::String(t) => {
                    s.insert(k.clone(), SettingValue::Text(t.clone()));
                }
                _ => unreachable!(),
            }
        }
        s
    }

    #[test]
    fn a_new_text_reads_as_the_source_draws_it() {
        let d = text_data(
            3,
            &settings(&[("text", SettingValue::Text("Hi".into()))]),
            &Default::default(),
        );
        assert_eq!(
            (d.id, d.kind, d.text.as_str(), d.font.as_str(), d.size),
            (3, 0, "Hi", "", 72.0)
        );
        assert_eq!((d.color.as_str(), d.align, d.bold), ("#ffffff", 1, false));
        assert!(!d.outline && !d.shadow && !d.background);
        // An effect that is off shows what turning it on starts from.
        assert_eq!(d.shadow_color.as_str(), SHADOW);
        assert_eq!(d.padding, 16.0);
        assert_eq!(d.format_default.as_str(), "mm:ss");
    }

    #[test]
    fn each_kind_patch_validates_and_a_countdown_counts_five_minutes() {
        let base = settings(&[("text", SettingValue::Text("Hi".into()))]);
        for i in 0..KINDS.len() as i32 {
            let s = applied(base.clone(), &kind_patch(&base, i).unwrap());
            rbs_sources::text::validate_text(&s).unwrap();
            assert_eq!(text_data(1, &s, &Default::default()).kind, i);
        }
        let s = applied(base.clone(), &kind_patch(&base, 2).unwrap());
        let d = text_data(1, &s, &Default::default());
        assert_eq!((d.minutes, d.seconds, d.until), (5, 0, false));
        assert!(kind_patch(&base, KINDS.len() as i32).is_none());
    }

    #[test]
    fn effects_turn_on_with_a_readable_start_and_off_again() {
        let base = settings(&[("text", SettingValue::Text("Hi".into()))]);
        let mut s = base.clone();
        for effect in 0..3 {
            s = applied(s.clone(), &effect_patch(&s, effect, true));
        }
        rbs_sources::text::validate_text(&s).unwrap();
        let d = text_data(1, &s, &Default::default());
        assert!(d.outline && d.shadow && d.background);
        assert_eq!(
            (d.outline_width, d.shadow_blur, d.padding),
            (4.0, 4.0, 16.0)
        );
        for effect in 0..3 {
            s = applied(s.clone(), &effect_patch(&s, effect, false));
        }
        rbs_sources::text::validate_text(&s).unwrap();
        let d = text_data(1, &s, &Default::default());
        assert!(!d.outline && !d.shadow && !d.background);
    }

    #[test]
    fn a_countdown_switches_between_a_length_and_a_time() {
        let base = settings(&[("kind", SettingValue::Text("countdown".into()))]);
        let s = applied(base.clone(), &countdown_patch(true, " 18:30 ", 0));
        rbs_sources::text::validate_text(&s).unwrap();
        let d = text_data(1, &s, &Default::default());
        assert_eq!((d.until, d.target.as_str()), (true, "18:30"));
        let s = applied(s, &countdown_patch(false, "18:30", 90));
        let d = text_data(1, &s, &Default::default());
        assert_eq!((d.until, d.minutes, d.seconds), (false, 1, 30));
    }

    #[test]
    fn an_empty_value_removes_its_key_but_text_stays() {
        assert_eq!(value_patch("file", "")["file"], Value::Null);
        assert_eq!(value_patch("text", "")["text"], Value::from(""));
        assert_eq!(number_patch("size", 48.0)["size"], Value::from(48));
        assert_eq!(number_patch("size", 48.5)["size"], Value::from(48.5));
    }

    /// ADR-0266: Keys pressed has its hold and, where keys cannot be seen, a note.
    #[test]
    fn a_keys_text_shows_its_hold_and_why_it_shows_nothing() {
        let index = KINDS.iter().position(|(k, _)| *k == "keys").unwrap() as i32;
        let s = applied(settings(&[]), &kind_patch(&settings(&[]), index).unwrap());
        let d = text_data(1, &s, &Default::default());
        assert_eq!(d.kind, index);
        assert_eq!(d.keys_hold, 1500.0);
        assert_eq!(keys_note(true, &Default::default()), (String::new(), 0));
        let (note, action) = keys_note(false, &Default::default());
        assert_eq!(
            note,
            "This system does not let apps see the keys you press."
        );
        assert_eq!(action, 0);
        let s = applied(s, &number_patch(keys::KEYS_HOLD_MS, 3000.0));
        assert_eq!(text_data(1, &s, &Default::default()).keys_hold, 3000.0);
        // Another kind has no note.
        let clock = applied(s, &kind_patch(&settings(&[]), 1).unwrap());
        assert_eq!(text_data(1, &clock, &Default::default()).keys_note, "");
    }
}
