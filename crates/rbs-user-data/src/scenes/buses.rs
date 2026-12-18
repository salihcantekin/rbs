//! Buses and sends of a canvas in the document (format 29, ADR-0097 decision 9,
//! ADR-0170).
//!
//! ```toml
//! [[canvases.buses]]
//! id = 1
//! name = "VOD safe"
//! master = { volume = 0.5 }          # optional, like the canvas master
//! [[canvases.buses.filters]]          # optional, like source filters
//! [[canvases.sends]]                  # only levels that differ from the default
//! source = 3
//! bus = 1                             # 0 is `main`
//! level = 0.8
//! [[canvases.left_out]]               # format 36, ADR-0246: device sends a source
//! source = 5                          # is left out of (mix-minus)
//! sends = [1]
//! [[canvases.master_filters]]         # format 38, ADR-0092 decision 6a: `main`'s
//! id = 9                              # chain, like a bus's filters
//! type = "org.rbs.audio-filter.limiter"
//! ```

use rbs_graph::node::NodeTypeId;
use rbs_scene::SceneCollection;
use rbs_scene::model::{Bus, BusId, Canvas, Filter, FilterId, LeftOut, MasterAudio, SourceId};
use serde::{Deserialize, Serialize};

use super::{FilterDoc, MasterDoc, later, settings, settings_doc, wide};
use crate::document::BodyError;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct BusDoc {
    id: u32,
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    master: Option<MasterDoc>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    filters: Vec<FilterDoc>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SendDoc {
    source: u32,
    bus: u32,
    level: f64,
}

/// The device sends one source is left out of (format 36, ADR-0246 decision 7).
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LeftOutDoc {
    source: u32,
    sends: Vec<u8>,
}

/// The canvas's left-out entries for the document, by source.
pub(super) fn left_out_docs(c: &Canvas) -> Vec<LeftOutDoc> {
    c.sends
        .iter()
        .filter(|(_, s)| !s.left_out().is_empty())
        .map(|(source, s)| LeftOutDoc {
            source: source.get(),
            sends: s.left_out().numbers().collect(),
        })
        .collect()
}

/// Reads a canvas's left-out entries; a source listed twice or a send number outside
/// 1 and 2 is refused.
pub(super) fn read_left_out(canvas: &mut Canvas, docs: Vec<LeftOutDoc>) -> Result<(), BodyError> {
    let mut seen = std::collections::BTreeSet::new();
    for d in docs {
        if !seen.insert(d.source) {
            return Err(BodyError::Value(format!(
                "canvas {:?}: source {} is listed twice in left_out",
                canvas.name, d.source
            )));
        }
        let mask = LeftOut::of(d.sends.iter().copied()).ok_or_else(|| {
            BodyError::Value(format!(
                "canvas {:?}: left_out of source {} names a device send other than 1 or 2",
                canvas.name, d.source
            ))
        })?;
        if !mask.is_empty() {
            canvas
                .sends
                .entry(SourceId::from_raw(d.source))
                .or_default()
                .set_left_out(mask);
        }
    }
    Ok(())
}

/// A collection that leaves a source out of a device send is written as format 36.
pub(super) fn needs_36(col: &SceneCollection) -> bool {
    col.canvases()
        .any(|c| c.sends.values().any(|s| !s.left_out().is_empty()))
}

/// An older file that carries `left_out` was not written by a build that knew it.
pub(super) fn refuse_before_36(from: u32, body: &toml::Table) -> Result<(), BodyError> {
    let used = body
        .get("canvases")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(toml::Value::as_table)
        .any(|c| c.contains_key("left_out"));
    if from < 36 && used {
        return Err(later(from, "canvas `left_out`", 36));
    }
    Ok(())
}

/// The canvas's buses for the document.
pub(super) fn bus_docs(c: &Canvas) -> Result<Vec<BusDoc>, BodyError> {
    c.buses
        .iter()
        .map(|b| {
            Ok(BusDoc {
                id: b.id.get(),
                name: b.name.clone(),
                master: (!b.level.is_default()).then(|| MasterDoc {
                    volume: wide(b.level.volume),
                    muted: b.level.muted,
                }),
                filters: filter_docs(&b.filters)?,
            })
        })
        .collect()
}

/// A bus's or the master's filters for the document, with their live values
/// (format 33, ADR-0202).
pub(super) fn filter_docs(filters: &[Filter]) -> Result<Vec<FilterDoc>, BodyError> {
    filters
        .iter()
        .map(|f| {
            Ok(FilterDoc {
                id: f.id.get(),
                type_id: f.type_id.as_str().to_owned(),
                enabled: f.enabled,
                settings: settings_doc(&f.settings)?,
                live: settings_doc(&f.live)?,
            })
        })
        .collect()
}

/// Reads a bus's or the master's filters.
pub(super) fn read_filters(docs: Vec<FilterDoc>) -> Vec<Filter> {
    docs.into_iter()
        .map(|f| {
            let mut filter = Filter::new(
                FilterId::from_raw(f.id),
                NodeTypeId::new(f.type_id),
                settings(f.settings),
            );
            filter.enabled = f.enabled;
            filter.live = settings(f.live);
            filter
        })
        .collect()
}

/// A bus or master filter with a live value needs format 33 (ADR-0202).
pub(super) fn needs_33(col: &SceneCollection) -> bool {
    col.canvases().any(|c| {
        c.master_filters
            .iter()
            .chain(c.buses.iter().flat_map(|b| b.filters.iter()))
            .any(|f| !f.live.is_empty())
    })
}

/// A collection whose canvas has a master filter is written as format 38.
pub(super) fn needs_38(col: &SceneCollection) -> bool {
    col.canvases().any(|c| !c.master_filters.is_empty())
}

/// An older file that carries `master_filters` was not written by a build that knew it.
pub(super) fn refuse_before_38(from: u32, body: &toml::Table) -> Result<(), BodyError> {
    let used = body
        .get("canvases")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(toml::Value::as_table)
        .any(|c| c.contains_key("master_filters"));
    if from < 38 && used {
        return Err(later(from, "canvas `master_filters`", 38));
    }
    Ok(())
}

/// The canvas's stored send levels for the document, by source then bus.
pub(super) fn send_docs(c: &Canvas) -> Vec<SendDoc> {
    c.sends
        .iter()
        .flat_map(|(source, sends)| {
            sends.stored().map(move |(bus, level)| SendDoc {
                source: source.get(),
                bus: bus.get(),
                level: wide(level),
            })
        })
        .collect()
}

/// Reads a canvas's buses and sends; the collection validates them. A send listed
/// twice for the same source and bus is refused.
pub(super) fn read(
    canvas: &mut Canvas,
    buses: Vec<BusDoc>,
    sends: Vec<SendDoc>,
) -> Result<(), BodyError> {
    canvas.buses = buses
        .into_iter()
        .map(|b| {
            let mut bus = Bus::new(BusId::from_raw(b.id), &b.name);
            if let Some(m) = b.master {
                bus.level = MasterAudio::new(m.volume as f32, m.muted);
            }
            bus.filters = read_filters(b.filters);
            bus
        })
        .collect();
    let mut seen = std::collections::BTreeSet::new();
    for s in sends {
        if !seen.insert((s.source, s.bus)) {
            return Err(BodyError::Value(format!(
                "canvas {:?}: the send from source {} to bus {} is listed twice",
                canvas.name, s.source, s.bus
            )));
        }
        canvas
            .sends
            .entry(SourceId::from_raw(s.source))
            .or_default()
            .set(BusId::from_raw(s.bus), s.level as f32);
    }
    // A send at its default level stores nothing, so a file that lists one reads as
    // if it did not (the model keeps no empty entry, which the writer would drop).
    canvas.sends.retain(|_, s| !s.is_default());
    Ok(())
}

/// A collection that has, or ever had, a bus is written as format 29.
pub(super) fn needs_29(col: &SceneCollection) -> bool {
    col.id_counters().bus > 0
        || col
            .canvases()
            .any(|c| !c.buses.is_empty() || !c.sends.is_empty())
}

/// An older file that carries format 29 keys was not written by a build that knew them.
pub(super) fn refuse_before_29(from: u32, body: &toml::Table) -> Result<(), BodyError> {
    let canvas_keys = body
        .get("canvases")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(toml::Value::as_table)
        .any(|c| c.contains_key("buses") || c.contains_key("sends"));
    let counter = body
        .get("next")
        .and_then(toml::Value::as_table)
        .is_some_and(|n| n.contains_key("bus"));
    if from < 29 && (canvas_keys || counter) {
        return Err(later(from, "canvas `buses`, `sends` or `next.bus`", 29));
    }
    Ok(())
}
