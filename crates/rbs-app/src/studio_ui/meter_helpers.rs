//! Mixer meter row helpers and bar snapping.

use super::*;

/// A Mixer row: a shown audio source. Metered picture sources are included; device
/// sources appear before they run. Show/Hide in Sources affects `visible`, not
/// `mixer_hidden` (ADR-0080), which keeps the source in Hidden.
pub(super) fn mixer_source(r: &SourceRow) -> bool {
    r.visible && mixer_audio::has_mixer_audio(r.kind, r.meter.is_some())
}

/// Writes the Mixer's strips; when one came, went or started running, the native
/// bars are asked where they are after the next redraw (device test 12-09).
pub(super) fn set_strips(model: &VecModel<MeterRow>, meters: Vec<MeterRow>) {
    let changed = model.row_count() != meters.len()
        || meters.iter().enumerate().any(|(i, m)| {
            model
                .row_data(i)
                .is_none_or(|old| old.id != m.id || old.live != m.live)
        });
    set_rows(model, meters);
    if changed {
        crate::meter_bridge::strips_changed();
    }
}

/// Paints `view` into `row` and says whether anything changed, so the caller writes
/// the row back only then. While the native meter layer draws the bar (`native`,
/// ADR-0035) only the clip box is painted: the zones and the peak stay as they are, so
/// a moving level writes nothing.
/// Only the tests call it now; the meter tick paints through its own path.
#[cfg(test)]
pub(super) fn repaint(row: &mut MeterRow, view: &rbs_ui::meter::MeterView, native: bool) -> bool {
    let next = snap_view(view);
    let changed = !snap_matches(meter_snap_row(row), next, native);
    if changed {
        apply_snap(row, &next, native);
    }
    changed
}

/// The level a slot shows at `now`, after taking the peaks since the last call.
pub(super) fn meter_view(
    level: &LevelMeter,
    ballistics: &mut Meter,
    now: Duration,
) -> rbs_ui::meter::MeterView {
    let levels = level.take();
    let db = (0..levels.channels())
        .map(|ch| levels.peak_db(ch))
        .fold(f32::NEG_INFINITY, f32::max);
    ballistics.update(db, now);
    ballistics.view(now)
}

/// The accessible value when a readout is due and it differs from `last`.
/// Unchanged readings are not formatted.
pub(super) fn due_readout(
    report: bool,
    ballistics: &mut Meter,
    last: &mut Option<meter::AccessibleLevel>,
) -> Option<String> {
    if !report {
        return None;
    }
    let level = ballistics.take_report();
    if *last == Some(level) {
        None
    } else {
        *last = Some(level);
        Some(level.shown())
    }
}

/// Source id to Mixer row. The map is rebuilt only when the ids or their order
/// changed; each slot then remembers the snapped bar of its row.
pub(super) fn reindex_meters(
    index: &mut std::collections::HashMap<i32, usize>,
    slots: &mut [MeterSlot],
    rows: &[MeterRow],
) -> bool {
    let same = index.len() == rows.len()
        && rows
            .iter()
            .enumerate()
            .all(|(i, row)| index.get(&row.id) == Some(&i));
    if !same {
        index.clear();
        index.reserve(rows.len());
        for (i, row) in rows.iter().enumerate() {
            index.insert(row.id, i);
        }
    }
    for slot in slots {
        let id = slot.source.get() as i32;
        slot.shown = index
            .get(&id)
            .and_then(|&i| rows.get(i).map(meter_snap_row));
    }
    !same
}

/// Writes `view` into the row at `index` when a snapped bar value changed. `shown`
/// is that bar last written, so a steady tick does not read the row.
pub(super) fn write_meter_row(
    rows: &dyn Model<Data = MeterRow>,
    index: usize,
    shown: &mut Option<MeterSnap>,
    view: &rbs_ui::meter::MeterView,
    native: bool,
) {
    let next = snap_view(view);
    if shown.is_some_and(|prev| snap_matches(prev, next, native)) {
        return;
    }
    let Some(mut row) = rows.row_data(index) else {
        return;
    };
    let previous = shown.unwrap_or_else(|| meter_snap_row(&row));
    if !snap_matches(previous, next, native) {
        apply_snap(&mut row, &next, native);
        *shown = Some(meter_snap_row(&row));
        rows.set_row_data(index, row);
        crate::measure_ui::count_meter_write();
    } else {
        *shown = Some(meter_snap_row(&row));
    }
}

/// Snapped bar stored on a Mixer row. Compared by value so a tick does not clone the row.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct MeterSnap {
    lo_from: f32,
    lo_to: f32,
    mi_from: f32,
    mi_to: f32,
    hi_from: f32,
    hi_to: f32,
    peak: f32,
    peak_zone: i32,
    clipped: bool,
}

pub(super) fn snap_view(view: &rbs_ui::meter::MeterView) -> MeterSnap {
    let [lo, mi, hi] = view.zones();
    MeterSnap {
        lo_from: snap(lo.0),
        lo_to: snap(lo.1),
        mi_from: snap(mi.0),
        mi_to: snap(mi.1),
        hi_from: snap(hi.0),
        hi_to: snap(hi.1),
        peak: snap(view.peak),
        peak_zone: peak_zone(view.peak),
        clipped: view.clipped,
    }
}

pub(super) fn meter_snap_row(row: &MeterRow) -> MeterSnap {
    MeterSnap {
        lo_from: row.lo_from,
        lo_to: row.lo_to,
        mi_from: row.mi_from,
        mi_to: row.mi_to,
        hi_from: row.hi_from,
        hi_to: row.hi_to,
        peak: row.peak,
        peak_zone: row.peak_zone,
        clipped: row.clipped,
    }
}

/// `native`: only the clip flag is on the row (ADR-0035). Otherwise every snapped part.
pub(super) fn snap_matches(shown: MeterSnap, next: MeterSnap, native: bool) -> bool {
    if native {
        shown.clipped == next.clipped
    } else {
        shown == next
    }
}

pub(super) fn apply_snap(row: &mut MeterRow, next: &MeterSnap, native: bool) {
    if native {
        row.clipped = next.clipped;
        return;
    }
    row.lo_from = next.lo_from;
    row.lo_to = next.lo_to;
    row.mi_from = next.mi_from;
    row.mi_to = next.mi_to;
    row.hi_from = next.hi_from;
    row.hi_to = next.hi_to;
    row.peak = next.peak;
    row.peak_zone = next.peak_zone;
    row.clipped = next.clipped;
}

pub(super) fn peak_zone(peak: f32) -> i32 {
    if peak >= meter::position(meter::HIGH_FROM_DB) {
        2
    } else if peak >= meter::position(meter::MID_FROM_DB) {
        1
    } else {
        0
    }
}

/// Steps a bar position is rounded to: finer than a device pixel on any meter bar the
/// Mixer draws (under 1024 device pixels long), so a level that moves less than that
/// leaves the row unchanged and costs no frame (audit U-02).
pub(super) const METER_STEPS: f32 = 1024.0;

/// Rounds a bar position (0 to 1) to [`METER_STEPS`]; not a number stays as it is.
pub(super) fn snap(position: f32) -> f32 {
    (position * METER_STEPS).round() / METER_STEPS
}

impl StudioUi {
    /// Clears one source's clip latch. `id` is the source id: the Mixer list also holds
    /// audio sources that are not running, and those have no meter slot.
    pub fn reset_clip(&mut self, id: i32) {
        if let Some(s) = self.slots.iter_mut().find(|s| s.source.get() as i32 == id) {
            s.ballistics.reset_clip();
        }
    }
}
