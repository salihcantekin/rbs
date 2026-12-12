//! The upgrade of the oldest formats (1 to 18): refuse keys of a later format and fill
//! the first transition (ADR-0097).

use super::later;
use crate::document::BodyError;

pub(super) fn upgrade_to_19(from: u32, body: &mut toml::Table) -> Result<(), BodyError> {
    if body.contains_key("transition") {
        return Err(later(from, "`transition`", 19));
    }
    let still = body
        .get("glide")
        .and_then(toml::Value::as_table)
        .and_then(|g| g.get("duration_ms"))
        .and_then(toml::Value::as_integer)
        == Some(0);
    if still {
        let mut t = toml::Table::new();
        t.insert("kind".into(), toml::Value::String("cut".into()));
        body.insert("transition".into(), toml::Value::Table(t));
    }
    if from == 18 {
        return Ok(());
    }
    // Keys of a later format in an older file mean it was not written by
    // a build that knew them: refuse instead of reading them silently.
    let late = body
        .get("canvases")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(toml::Value::as_table)
        .any(|c| c.contains_key("follow") || c.contains_key("fallback"));
    if from < 9 && late {
        return Err(later(from, "canvas `follow` or `fallback`", 9));
    }
    let monitored = body
        .get("sources")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(toml::Value::as_table)
        .any(|s| s.contains_key("monitor"));
    if from < 10 && monitored {
        return Err(later(from, "source `monitor`", 10));
    }
    let ordered = body
        .get("canvases")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(toml::Value::as_table)
        .any(|c| c.contains_key("order"));
    if from < 11 && ordered {
        return Err(later(from, "canvas `order`", 11));
    }
    let glided = body.contains_key("glide")
        || body
            .get("sources")
            .and_then(toml::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(toml::Value::as_table)
            .any(|s| s.contains_key("glide"));
    if from < 12 && glided {
        return Err(later(from, "`glide`", 12));
    }
    let timed = body
        .get("scenes")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(toml::Value::as_table)
        .filter_map(|s| s.get("items"))
        .filter_map(toml::Value::as_array)
        .flatten()
        .filter_map(toml::Value::as_table)
        .any(|i| i.contains_key("show_for_ms"));
    if from < 13 && timed {
        return Err(later(from, "item `show_for_ms`", 13));
    }
    let regioned = body
        .get("sources")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(toml::Value::as_table)
        .any(|s| s.contains_key("region") || s.contains_key("chrome"));
    if from < 14 && regioned {
        return Err(later(from, "source `region` or `chrome`", 14));
    }
    let layout_space = body
        .get("canvases")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(toml::Value::as_table)
        .any(|c| c.contains_key("layout_width") || c.contains_key("layout_height"));
    if from < 15 && layout_space {
        return Err(later(from, "canvas `layout_width` or `layout_height`", 15));
    }
    let separate = body
        .get("sources")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(toml::Value::as_table)
        .any(|s| s.contains_key("record_separately"));
    if from < 16 && separate {
        return Err(later(from, "source `record_separately`", 16));
    }
    let levels = body
        .get("scenes")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(toml::Value::as_table)
        .any(|s| s.contains_key("audio"));
    if from < 17 && levels {
        return Err(later(from, "scene `audio`", 17));
    }
    let video_as = body
        .get("sources")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(toml::Value::as_table)
        .filter_map(|s| s.get("record_separately"))
        .filter_map(toml::Value::as_table)
        .any(|r| r.contains_key("video_as"));
    if video_as {
        return Err(later(from, "`record_separately.video_as`", 18));
    }
    Ok(())
}
