//! Formatting, sizing, stats, library, and media-range helpers for `StudioUi`.

use super::*;

/// What the Measure sync offset window shows, as `SyncMeasureData` codes (see
/// `studio.slint`).
/// The Measure window's rows: one while it is open, none to close it.
pub(super) fn sync_measure_rows(view: Option<SyncMeasureView>) -> Vec<SyncMeasureData> {
    view.iter().map(sync_measure_data).collect()
}

pub(super) fn sync_measure_data(v: &SyncMeasureView) -> SyncMeasureData {
    use rbs_api::types::SyncMeasureFailure as F;
    let mut d = SyncMeasureData {
        source: v.source.get() as i32,
        name: v.name.as_str().into(),
        current: v.current_ms,
        refs: ModelRc::new(VecModel::from(
            v.references
                .iter()
                .map(|(_, n)| SharedString::from(n.as_str()))
                .collect::<Vec<_>>(),
        )),
        ref_ids: ModelRc::new(VecModel::from(
            v.references
                .iter()
                .map(|(id, _)| id.get() as i32)
                .collect::<Vec<_>>(),
        )),
        ref_index: v
            .reference
            .and_then(|r| v.references.iter().position(|(id, _)| *id == r))
            .map_or(-1, |i| i as i32),
        ..SyncMeasureData::default()
    };
    match v.phase {
        SyncMeasurePhase::Ready => d.phase = 0,
        SyncMeasurePhase::Running {
            pairs,
            sound,
            picture,
            progress,
        } => {
            d.phase = 1;
            d.pairs = pairs.min(i32::MAX as u32) as i32;
            d.sound = sound;
            d.picture = picture;
            d.progress = progress;
        }
        SyncMeasurePhase::Done {
            suggested_ms,
            measured_ms,
            clamped,
            pairs,
            spread_ms,
        } => {
            d.phase = 2;
            d.suggested = suggested_ms;
            d.measured = measured_ms;
            d.clamped = clamped;
            d.pairs = pairs.min(i32::MAX as u32) as i32;
            d.spread = spread_ms.round() as i32;
        }
        SyncMeasurePhase::Failed {
            reason,
            onset_filter,
        } => {
            d.phase = 3;
            d.reason = match reason {
                F::TooFewClaps => 0,
                F::NoPictureMotion => 1,
                F::Inconsistent => 2,
                F::NotHeard => 3,
                F::SourceClosed => 4,
                F::OffsetChanged => 5,
                F::ChainChanged => 6,
                F::StudioRestarted => 7,
                F::Cancelled => 8,
                _ => 9,
            };
            d.onset_filter = onset_filter;
        }
        SyncMeasurePhase::Refused(r) => {
            d.phase = 4;
            d.refusal = match r {
                SyncMeasureRefusal::Busy => 0,
                SyncMeasureRefusal::NotHeard => 1,
                SyncMeasureRefusal::SourceClosed => 2,
                SyncMeasureRefusal::NoReference => 3,
                SyncMeasureRefusal::NotPicture => 4,
                SyncMeasureRefusal::Other => 5,
            };
        }
    }
    d
}

/// A library as `profile.list` and `collection.list` show it.
pub(super) fn api_library(
    list: &[(EntryId, String)],
    current: &EntryId,
) -> rbs_api::types::Library {
    rbs_api::types::Library {
        entries: list
            .iter()
            .map(|(id, name)| rbs_api::types::LibraryEntry {
                id: id.as_str().to_owned(),
                name: name.clone(),
            })
            .collect(),
        current: current.as_str().to_owned(),
        pending: false,
    }
}

pub(super) fn file_name(p: &Path) -> String {
    p.file_name().map_or_else(
        || p.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// A field's labels and the index in use, for the window.
pub(super) fn choices<T: Clone + PartialEq>(c: &Choices<T>) -> (ModelRc<SharedString>, i32) {
    (strings(c.labels()), c.index as i32)
}

pub(super) fn kbps(k: u32) -> String {
    rbs_ui::text::show(&rbs_ui::text::Message::app_audio_kbps(k))
}

/// A free display name for a new scene collection, based on `wanted` (`Default`, then
/// `Default 2`, …), matching import's numbering.
pub(super) fn free_collection_name(user: &UserSession, wanted: &str) -> String {
    let names: Vec<String> = user.collections().into_iter().map(|(_, n)| n).collect();
    let free = |n: &str| !names.iter().any(|m| m.eq_ignore_ascii_case(n));
    if free(wanted) {
        return wanted.to_owned();
    }
    (2..u32::MAX)
        .map(|n| format!("{wanted} {n}"))
        .find(|n| free(n))
        .unwrap_or_else(|| format!("{wanted} new"))
}

/// One canvas tile. `title` is a broadcast name or "This display".
pub(super) struct CanvasTile {
    pub(super) title: String,
    pub(super) detail: String,
    pub(super) width: u32,
    pub(super) height: u32,
}

pub(super) struct SizeNestModel {
    pub(super) bands: Vec<SizeBand>,
    pub(super) extras: Vec<SizeBand>,
    pub(super) index: i32,
    pub(super) value: String,
    pub(super) same: bool,
}

impl StudioUi {
    pub(super) fn canvas_nest(&self) -> SizeNestModel {
        let mut tiles: Vec<(String, String, u32, u32, Option<f32>)> = self
            .canvas_tiles()
            .into_iter()
            .map(|tile| {
                (
                    tile.title.to_owned(),
                    tile.detail,
                    tile.width,
                    tile.height,
                    canvas_profile::broadcast_scale(tile.width, tile.height),
                )
            })
            .collect();
        let current = (self.canvas.width, self.canvas.height);
        if !tiles.iter().any(|tile| (tile.2, tile.3) == current) {
            tiles.push((
                rbs_ui::text::show(&rbs_ui::text::Message::app_w_custom()).to_owned(),
                format!("{} × {}", current.0, current.1),
                current.0,
                current.1,
                None,
            ));
        }
        let mut bands = Vec::new();
        let mut extras = Vec::new();
        for (title, detail, width, height, scale) in tiles {
            let band = size_band(&title, &detail, width, height, 0, scale.unwrap_or(0.0));
            if scale.is_some() {
                bands.push(band);
            } else {
                extras.push(band);
            }
        }
        bands.sort_by(|a, b| {
            b.scale
                .partial_cmp(&a.scale)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let mut index = -1;
        let mut value = format!("{} × {}", current.0, current.1);
        for (next, band) in (0..).zip(bands.iter_mut().chain(extras.iter_mut())) {
            band.index = next;
            if (band.picture_w, band.picture_h) == (current.0 as i32, current.1 as i32) {
                index = next;
                value = format!("{} · {}", band.title, band.detail);
            }
        }
        SizeNestModel {
            bands,
            extras,
            index,
            value,
            same: false,
        }
    }
}

pub(super) fn output_nest(
    options: &[rbs_app::record_profile::OutputSizeOption],
    saved: Option<OutputSize>,
    canvas: (u32, u32),
) -> SizeNestModel {
    let mut named = Vec::new();
    let mut extras = Vec::new();
    for (index, option) in options.iter().enumerate() {
        let Some(size) = option.size else {
            continue;
        };
        let (title, detail) = output_choice_copy(size, canvas);
        let scale = canvas_profile::broadcast_scale(size.width, size.height);
        let band = size_band(
            &title,
            &detail,
            size.width,
            size.height,
            index as i32,
            scale.unwrap_or(0.0),
        );
        if scale.is_some() {
            named.push(band);
        } else {
            extras.push(band);
        }
    }
    named.sort_by(|a, b| {
        b.scale
            .partial_cmp(&a.scale)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let same = saved.is_none();
    let index = if same { -1 } else { size_index(options, saved) };
    let value = if same {
        match canvas_profile::broadcast_name(canvas.0, canvas.1) {
            Some(name) => format!("{name} · {} × {}", canvas.0, canvas.1),
            None => format!("{} × {}", canvas.0, canvas.1),
        }
    } else {
        options
            .iter()
            .find_map(|option| {
                let size = option.size?;
                (size == saved?).then(|| {
                    let (title, detail) = output_choice_copy(size, canvas);
                    format!("{title} · {detail}")
                })
            })
            .unwrap_or_else(|| format!("{} × {}", canvas.0, canvas.1))
    };
    SizeNestModel {
        bands: named,
        extras,
        index,
        value,
        same,
    }
}

pub(super) fn size_band(
    title: &str,
    detail: &str,
    width: u32,
    height: u32,
    index: i32,
    scale: f32,
) -> SizeBand {
    SizeBand {
        title: title.into(),
        detail: detail.into(),
        picture_w: width as i32,
        picture_h: height as i32,
        index,
        scale,
    }
}

pub(super) fn output_long_side(size: Option<OutputSize>, canvas: (u32, u32)) -> u32 {
    size.map(|s| s.width.max(s.height))
        .unwrap_or(canvas.0.max(canvas.1))
}

pub(super) fn whole_side(value: f32) -> Option<u32> {
    if !value.is_finite() || value < 0.0 || value > u32::MAX as f32 {
        return None;
    }
    Some(value.round() as u32)
}

pub(super) fn choice_model(items: &[SizeBand]) -> ModelRc<SizeBand> {
    ModelRc::from(Rc::new(VecModel::from(items.to_vec())))
}

pub(super) fn size_index(
    options: &[rbs_app::record_profile::OutputSizeOption],
    saved: Option<OutputSize>,
) -> i32 {
    options.iter().position(|o| o.size == saved).unwrap_or(0) as i32
}

pub(crate) fn strings(items: impl IntoIterator<Item = String>) -> ModelRc<SharedString> {
    ModelRc::from(Rc::new(VecModel::from(
        items
            .into_iter()
            .map(SharedString::from)
            .collect::<Vec<_>>(),
    )))
}

/// One source of the scene being edited, as the command registry asks about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceFacts {
    /// Its source id (the UI's and the control API's).
    pub id: i32,
    /// Its item in the scene (the control API's `item`).
    pub item: u32,
    pub visible: bool,
    /// The device stays open. False when the user deactivated the source.
    pub active: bool,
    pub locked: bool,
    pub muted: bool,
    /// Kept out of the Mixer (ADR-0080).
    pub mixer_hidden: bool,
    /// Heard on the monitor (ADR-0097): off, also or only.
    pub monitor: rbs_scene::model::SourceMonitor,
    /// Soloed on the monitor.
    pub soloed: bool,
    /// It has a picture (it can be locked on the picture panel).
    pub picture: bool,
    /// It has sound in the Mixer, either by kind or with a level meter.
    pub audio: bool,
    /// It captures something that can be opened again (a screen, window, camera or
    /// audio endpoint), so it can be reloaded (ADR-0077).
    pub reloadable: bool,
    /// It has a Source settings window (screen, window or camera; ADR-0077).
    pub has_settings: bool,
    /// Its picture size is known, so it can be fitted or reset (ADR-0084).
    pub sized: bool,
    /// Its picture is mirrored left to right or top to bottom as seen on the canvas.
    pub flip: rbs_scene::FlipState,
    /// Another source with a picture is above it, so it can move up.
    pub can_up: bool,
    /// Another source with a picture is below it, so it can move down.
    pub can_down: bool,
}

/// One heard source as the Mixer's menus ask about it (ADR-0080).
#[derive(Clone, Copy, Debug)]
pub(super) struct HeardFact {
    pub(super) id: u32,
    pub(super) muted: bool,
    /// The program scene has its own level for it (ADR-0091).
    pub(super) scene_level: bool,
    pub(super) hidden: bool,
    pub(super) monitor: rbs_scene::model::SourceMonitor,
}

/// Rows are replaced only where they changed, so unchanged rows keep their views.
/// Marks as the toolkit draws them.
pub(crate) fn set_rows<T: Clone + PartialEq + 'static>(model: &VecModel<T>, rows: Vec<T>) {
    if model.row_count() != rows.len() {
        model.set_vec(rows);
        return;
    }
    for (i, r) in rows.into_iter().enumerate() {
        if model.row_data(i).as_ref() != Some(&r) {
            model.set_row_data(i, r);
        }
    }
}

/// The rectangle (dock-area coordinates, logical pixels) of the content of the stack
/// showing panel `id` as its active tab, if one does.
pub fn active_content(
    stacks: &VecModel<StackData>,
    id: &str,
    bar: f32,
    border: f32,
) -> Option<[f32; 4]> {
    stacks.iter().find_map(|s| {
        let tab = s.tabs.row_data(s.active as usize)?;
        (tab.id == id).then(|| {
            [
                s.x + border,
                s.y + bar + border,
                (s.w - 2.0 * border).max(0.0),
                (s.h - bar - 2.0 * border).max(0.0),
            ]
        })
    })
}

pub(super) fn whole_fps(rate: rbs_core::timing::FrameRate) -> u32 {
    let r = rate.per_second();
    r.num().div_ceil(r.den().max(1))
}

/// One line of the Stats panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatLine {
    /// A section heading: `label` only.
    pub heading: bool,
    /// What is counted.
    pub label: String,
    /// The count, in words where it needs them.
    pub value: String,
    /// The value shows a loss.
    pub bad: bool,
}

/// The Stats panel's lines for `stats`: a section per running output, then the
/// engine's late ticks; none while no output runs.
pub fn stat_lines(stats: &Stats) -> Vec<StatLine> {
    let heading = |label: &str| StatLine {
        heading: true,
        label: label.to_owned(),
        value: String::new(),
        bad: false,
    };
    let line = |label: &str, value: String, bad: bool| StatLine {
        heading: false,
        label: label.to_owned(),
        value,
        bad,
    };
    let dropped = |o: &rbs_app::studio_host::OutputStats| {
        let total = o.frames + o.dropped;
        if o.dropped == 0 || total == 0 {
            o.dropped.to_string()
        } else {
            format!(
                "{} ({:.1} %)",
                o.dropped,
                o.dropped as f64 * 100.0 / total as f64
            )
        }
    };
    let mut lines = Vec::new();
    if let Some(o) = &stats.recording {
        lines.push(heading(&rbs_ui::text::show(
            &rbs_ui::text::Message::app_w_recording(),
        )));
        lines.push(line(
            &rbs_ui::text::show(&rbs_ui::text::Message::app_w_frames_encoded()),
            o.frames.to_string(),
            false,
        ));
        lines.push(line(
            &rbs_ui::text::show(&rbs_ui::text::Message::app_w_frames_dropped()),
            dropped(o),
            o.dropped > 0,
        ));
        lines.push(line(
            &rbs_ui::text::show(&rbs_ui::text::Message::app_w_packets_written()),
            o.packets.to_string(),
            false,
        ));
    }
    if let Some(o) = &stats.stream {
        lines.push(heading(&rbs_ui::text::show(
            &rbs_ui::text::Message::app_w_stream(),
        )));
        lines.push(line(
            &rbs_ui::text::show(&rbs_ui::text::Message::app_w_connection()),
            if o.connected {
                rbs_ui::text::show(&rbs_ui::text::Message::app_w_live()).to_owned()
            } else {
                rbs_ui::text::show(&rbs_ui::text::Message::app_w_not_connected()).to_owned()
            },
            !o.connected,
        ));
        lines.push(line(
            &rbs_ui::text::show(&rbs_ui::text::Message::app_w_frames_encoded()),
            o.frames.to_string(),
            false,
        ));
        lines.push(line(
            &rbs_ui::text::show(&rbs_ui::text::Message::app_w_frames_dropped()),
            dropped(o),
            o.dropped > 0,
        ));
        lines.push(line(
            &rbs_ui::text::show(
                &rbs_ui::text::Message::app_w_dropped_while_the_connection_was_slow_or(),
            ),
            o.transport_drops.to_string(),
            o.transport_drops > 0,
        ));
        lines.push(line(
            &rbs_ui::text::show(&rbs_ui::text::Message::app_w_reconnect_attempts()),
            o.reconnect_attempts.to_string(),
            false,
        ));
    }
    if !lines.is_empty() {
        lines.push(heading(&rbs_ui::text::show(
            &rbs_ui::text::Message::app_w_engine(),
        )));
        lines.push(line(
            &rbs_ui::text::show(&rbs_ui::text::Message::app_w_late_render_ticks()),
            stats.late_render_ticks.to_string(),
            stats.late_render_ticks > 0,
        ));
        lines.push(line(
            &rbs_ui::text::show(&rbs_ui::text::Message::app_w_late_audio_ticks()),
            stats.late_audio_ticks.to_string(),
            stats.late_audio_ticks > 0,
        ));
    }
    lines
}

/// A border's width when it is turned on.
pub(super) const DEFAULT_BORDER_WIDTH: f32 = 4.0;

/// `#rrggbb` for an opaque colour, else `#rrggbbaa`.
pub(super) fn color_text(c: [u8; 4]) -> String {
    if c[3] == 255 {
        format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
    } else {
        rbs_api::types::format_color(c)
    }
}

/// The Library's looks, in the order the panel lists them (ADR-0075).
pub(super) fn library_look_names() -> Vec<slint::SharedString> {
    library_looks().into_iter().map(|l| l.name).collect()
}

pub(super) fn library_looks() -> Vec<LookData> {
    rbs_scene::look::built_in()
        .into_iter()
        .map(|l| LookData {
            id: l.id.into(),
            name: rbs_app::shown_words::look_name(l.id, l.name).into(),
            group: match l.group {
                rbs_scene::look::LookGroup::Color => 0,
                rbs_scene::look::LookGroup::Effect => 1,
                _ => 2,
            },
        })
        .collect()
}

/// How many rows of the Source tab's list get a picture, and the size asked for (twice the
/// token size, so it stays sharp on a high-density screen).
pub(super) const THUMBS_PER_LIST: usize = 24;
pub(super) const THUMB_REQUEST: (u32, u32) = (192, 108);

/// The sample pictures with their thumbnails, `height` physical pixels high: drawn
/// larger and averaged down, so a thin frame line stays visible (`thumbnail`).
pub(super) fn library_samples(height: u32) -> Vec<SampleData> {
    use rbs_app::thumbnail::{OVERSAMPLE, shrink_rgba, wide_size};
    let (w, h) = wide_size(height);
    rbs_sources::still::SAMPLES
        .iter()
        .filter_map(|s| {
            let big = rbs_sources::still::sample_picture(s.id, w * OVERSAMPLE, h * OVERSAMPLE)?;
            let px = shrink_rgba(&big, w * OVERSAMPLE, h * OVERSAMPLE, w, h);
            if px.is_empty() {
                return None;
            }
            let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&px, w, h);
            let is_frame = s.kind == rbs_sources::still::SampleKind::Frame;
            let is_animated = rbs_sources::still::sample_scroll(s.id).is_some();
            Some(SampleData {
                id: s.id.into(),
                name: s.name.into(),
                frame: is_frame,
                animated: is_animated,
                thumb: slint::Image::from_rgba8(buffer),
            })
        })
        .collect()
}

/// The permission kind a source was refused, if it was (ADR-0141): the one its type
/// asks for with its settings (an SRT caller to a public address asks none, ADR-0275
/// decision 10).
pub(super) fn refused(r: &SourceRow) -> Option<PermissionKind> {
    match r.status {
        SourceStatus::Unavailable {
            fault: SourceFault::PermissionDenied,
            ..
        } => permission_of(r),
        _ => None,
    }
}

/// The Add source menu's key of a kind (`source.add?kind=`): its control API short
/// name, else its type id (a type addressed only by its id, such as SRT, ADR-0275).
pub(super) fn menu_key(kind: SourceKind) -> &'static str {
    match kind.api_id() {
        "" => rbs_sources::source_type(&kind.type_id()).map_or("", |t| t.id.as_str()),
        id => id,
    }
}

/// The permission a source of the list needs, through its type's record and its
/// settings (`SourceType::permission_for`); every type but SRT answers as
/// `PermissionKind::of_type`.
pub(super) fn permission_of(r: &SourceRow) -> Option<PermissionKind> {
    let settings = r
        .srt
        .as_ref()
        .map(|s| s.settings.clone())
        .unwrap_or_default();
    rbs_sources::source_type(&r.type_id)?.permission_for(&settings)
}

/// The picture that shows the selection's marks: `edited`, the canvas Properties edits
/// for the selected source, unless studio mode is on (only the main canvas is edited
/// there) or the vertical picture does not show.
pub(super) fn marks_picture(
    studio_mode: bool,
    vertical_shown: bool,
    edited: OutputCanvas,
) -> OutputCanvas {
    if studio_mode || !vertical_shown {
        OutputCanvas::Main
    } else {
        edited
    }
}

/// A profile section, or its default and why the saved one was not used.
pub(super) fn section<S: serde::de::DeserializeOwned>(
    user: &UserSession,
    name: &str,
    default: impl Fn() -> S,
    problem: impl Fn(&S) -> Option<rbs_ui::text::Message>,
) -> (S, Option<String>) {
    match user.section::<S>(name) {
        Ok(None) => (default(), None),
        Ok(Some(s)) => match problem(&s) {
            None => (s, None),
            Some(why) => (default(), Some(host_text(&why))),
        },
        Err(why) => (default(), Some(why.to_string())),
    }
}

/// One row of the Source tab's target list.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct SourceTargetRow {
    /// Index in the listed targets.
    pub(super) index: usize,
    /// The source's current target.
    pub(super) current: bool,
    /// Set on the first row of a group, empty otherwise.
    pub(super) heading: String,
}

/// The Source tab's list: no pickers (an OS picker needs the add flow), filtered by the
/// lower-case `query`, the current target first, then the recent targets, then the other
/// windows of the same application, then the rest (ADR-0077).
pub(super) fn source_target_rows(
    list: &[Target],
    current: &str,
    query: &str,
) -> Vec<SourceTargetRow> {
    let current_app = list
        .iter()
        .find(|t| !current.is_empty() && t.target == current)
        .and_then(|t| t.app.clone());
    let rank = |t: &Target| {
        if !current.is_empty() && t.target == current {
            0
        } else if t.recent.is_some() {
            1
        } else if current_app.is_some() && t.app == current_app {
            2
        } else {
            3
        }
    };
    let mut shown: Vec<(usize, &Target)> = list
        .iter()
        .enumerate()
        .filter(|(_, t)| !t.picker)
        .filter(|(_, t)| query.is_empty() || t.name.to_lowercase().contains(query))
        .collect();
    // Recent targets keep their order of use; the others keep the OS order.
    shown.sort_by_key(|(_, t)| (rank(t), if rank(t) == 1 { t.recent } else { None }));
    let any_grouped = shown.iter().any(|(_, t)| matches!(rank(t), 1 | 2));
    let mut last = 0;
    shown
        .into_iter()
        .map(|(index, t)| {
            let group = rank(t);
            let heading = if group == last {
                String::new()
            } else if group == 1 {
                rbs_ui::text::show(&rbs_ui::text::Message::app_w_recent()).to_owned()
            } else if group == 2 {
                rbs_ui::text::show(&rbs_ui::text::Message::app_w_same_application(
                    current_app.as_deref().unwrap_or_default(),
                ))
            } else if any_grouped {
                rbs_ui::text::show(&rbs_ui::text::Message::app_w_other()).to_owned()
            } else {
                String::new()
            };
            last = group;
            SourceTargetRow {
                index,
                current: group == 0,
                heading,
            }
        })
        .collect()
}

/// The Outputs card's line for the files a recording writes beside its master
/// (ADR-0086): empty when there are none.
/// The Outputs card's Separate files line: each file's source and kind, as the host
/// names them ("Camera (video)").
pub(super) fn separate_line(names: &[String]) -> String {
    names.join(", ")
}

/// Whether Properties' Record separately switch is on: a picture source's picture,
/// a media file's picture or sound, anything else's sound (ADR-0086).
pub(super) fn record_shown(r: &SourceRow) -> bool {
    let mark = r.record_separately;
    match r.kind {
        Some(SourceKind::Media) => !mark.is_none(),
        Some(k) if !k.is_audio() => mark.video,
        _ => mark.audio,
    }
}

/// The Recording dropdown's index for `r` (see `set_source_record_form`).
pub(super) fn record_form(r: &SourceRow) -> i32 {
    let mark = r.record_separately;
    match r.kind {
        Some(SourceKind::Media) => match (mark.video, mark.audio) {
            (true, false) => 1,
            (false, true) => 2,
            _ => 0,
        },
        _ => match mark.video_as {
            VideoAs::Image => 1,
            VideoAs::Video => 2,
            _ => 0,
        },
    }
}

/// The index of `c` in per-canvas arrays (main, vertical).
pub(super) fn slot_of(c: OutputCanvas) -> usize {
    match c {
        OutputCanvas::Main => 0,
        OutputCanvas::Vertical => 1,
    }
}

/// The Stream card's notice for a held stream whose hold scene fell back.
pub(super) fn hold_note_text(hold: Option<StreamHold>) -> String {
    match hold.and_then(|h| h.note.filter(|_| h.held)) {
        Some(HoldNote::Picture) => rbs_ui::text::show(
            &rbs_ui::text::Message::app_w_the_hold_scene_could_not_open_showing(),
        ),
        Some(HoldNote::Sound) => rbs_ui::text::show(
            &rbs_ui::text::Message::app_w_the_hold_scene_s_sound_failed_sending(),
        ),
        None => String::new(),
    }
}

/// The stinger as the transition options show it (ADR-0140 decision 10): its
/// source's name, the found cut and the play range's length in ms (`-1` unknown),
/// whether its file is being looked at, and whether its alpha is kept here.
#[derive(Debug, Clone, Default)]
pub(super) struct StingerView {
    pub(super) name: String,
    pub(super) found_ms: i32,
    pub(super) length_ms: i32,
    pub(super) looking: bool,
    pub(super) alpha_unsupported: bool,
}

/// `#rrggbb` as bytes.
pub(super) fn rgb_hex(s: &str) -> Option<[u8; 3]> {
    let hex = s.strip_prefix('#')?;
    if hex.len() != 6 || !hex.is_ascii() {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    Some([byte(0)?, byte(2)?, byte(4)?])
}

/// The play state (4 standby when the studio runs no instance), cursor and length of
/// Which end of a media file's play range a press sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeMark {
    /// The range starts here.
    Start,
    /// The range ends here.
    End,
    /// The whole file plays again.
    Clear,
}

impl RangeMark {
    /// 0 start, 1 end, anything else clears (the UI's code).
    pub fn from_code(code: i32) -> Self {
        match code {
            0 => Self::Start,
            1 => Self::End,
            _ => Self::Clear,
        }
    }
}

/// The settings patch that puts `mark` at `at` milliseconds into the range
/// `start..end`, or `None` when nothing changes. A start at or after the end drops the
/// end (the range runs to the end of the file); an end at or before the start drops
/// the start, as an editor's in and out points do. A start of 0 is stored as absent.
pub(super) fn range_patch(
    start: i64,
    end: Option<i64>,
    mark: RangeMark,
    at: i64,
) -> Option<std::collections::BTreeMap<String, serde_json::Value>> {
    use rbs_sources::types::keys;
    let at = at.max(0);
    let (new_start, new_end) = match mark {
        RangeMark::Start => (at, end.filter(|&e| e > at)),
        RangeMark::End if at == 0 => return None,
        RangeMark::End => (if start < at { start } else { 0 }, Some(at)),
        RangeMark::Clear => (0, None),
    };
    if (new_start, new_end) == (start, end) {
        return None;
    }
    let start_value = if new_start == 0 {
        serde_json::Value::Null
    } else {
        serde_json::Value::from(new_start)
    };
    let end_value = new_end.map_or(serde_json::Value::Null, serde_json::Value::from);
    Some(
        [
            (keys::START_MS.to_owned(), start_value),
            (keys::END_MS.to_owned(), end_value),
        ]
        .into_iter()
        .collect(),
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod range_mark_tests {
    use super::*;

    fn pair(patch: &std::collections::BTreeMap<String, serde_json::Value>) -> (i64, Option<i64>) {
        (
            patch["start_ms"].as_i64().unwrap_or(0),
            patch["end_ms"].as_i64(),
        )
    }

    #[test]
    fn marks_set_the_range_like_in_and_out_points() {
        // A start inside the range keeps the end.
        let p = range_patch(0, Some(9_000), RangeMark::Start, 2_000).unwrap();
        assert_eq!(pair(&p), (2_000, Some(9_000)));
        // A start after the end drops the end.
        let p = range_patch(0, Some(9_000), RangeMark::Start, 9_500).unwrap();
        assert_eq!(pair(&p), (9_500, None));
        // An end after the start keeps the start.
        let p = range_patch(2_000, None, RangeMark::End, 7_000).unwrap();
        assert_eq!(pair(&p), (2_000, Some(7_000)));
        // An end before the start drops the start.
        let p = range_patch(5_000, None, RangeMark::End, 3_000).unwrap();
        assert_eq!(pair(&p), (0, Some(3_000)));
        // Clear plays the whole file; a start of 0 is stored as absent.
        let p = range_patch(2_000, Some(7_000), RangeMark::Clear, 0).unwrap();
        assert!(p["start_ms"].is_null() && p["end_ms"].is_null());
    }

    #[test]
    fn a_mark_that_changes_nothing_sends_nothing() {
        assert!(range_patch(0, None, RangeMark::Clear, 0).is_none());
        assert!(range_patch(2_000, None, RangeMark::Start, 2_000).is_none());
        assert!(range_patch(0, None, RangeMark::End, 0).is_none());
        assert_eq!(RangeMark::from_code(0), RangeMark::Start);
        assert_eq!(RangeMark::from_code(1), RangeMark::End);
        assert_eq!(RangeMark::from_code(2), RangeMark::Clear);
    }
}

/// The most severe problem of `canvas` (`problems` is most severe first), or `None`.
pub fn top_problem(
    problems: &[rbs_app::studio_host::problems::Problem],
    canvas: OutputCanvas,
) -> Option<&rbs_app::studio_host::problems::Problem> {
    problems.iter().find(|p| p.canvas == canvas)
}

/// A picture panel's problem strip, as `Studio.problem-*` shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProblemView {
    /// The sentence.
    pub text: String,
    /// 0 no strip, 2 warning, 3 critical.
    pub tone: i32,
    /// Other problems of the canvas.
    pub more: i32,
    /// The button (`problem_action`).
    pub action: i32,
}

/// `canvas`'s problem strip: empty (tone 0) while it has none or `shown` is off.
pub fn problem_view(
    problems: &[rbs_app::studio_host::problems::Problem],
    canvas: OutputCanvas,
    shown: bool,
) -> ProblemView {
    use rbs_app::studio_host::problems::ProblemLevel;
    let top = top_problem(problems, canvas).filter(|_| shown);
    let Some(top) = top else {
        return ProblemView::default();
    };
    ProblemView {
        text: rbs_app::host_text::text(&top.text),
        tone: match top.level {
            ProblemLevel::Warning => 2,
            ProblemLevel::Critical => 3,
        },
        more: problems.iter().filter(|p| p.canvas == canvas).count() as i32 - 1,
        action: crate::problem_ui::problem_action_of(&top.kind),
    }
}

/// The running take's problems, most severe first, and Settings' "Show problems on the
/// Program panel" (ADR-0237 decision 9).
#[derive(Debug, Clone)]
pub struct ProblemState {
    /// As the host last sent them.
    pub list: Vec<rbs_app::studio_host::problems::Problem>,
    /// The strip is on.
    pub shown: bool,
}

impl Default for ProblemState {
    fn default() -> Self {
        Self {
            list: Vec::new(),
            shown: true,
        }
    }
}

impl StudioUi {
    /// Whether `canvas`'s next recording is audio only.
    pub(crate) fn records_audio(&self, canvas: OutputCanvas) -> bool {
        self.record_form_for(canvas).format.is_audio_only()
    }

    /// The Record button names audio. Idle follows the profile; a running file
    /// follows the file that started.
    pub(crate) fn record_button_audio(&self) -> bool {
        if self.rec_state == rec_state::OFF {
            self.profile.format.is_audio_only()
        } else {
            self.rec_file_audio
        }
    }

    /// `canvas`'s picture panel shows a problem strip (ADR-0237).
    pub(crate) fn problem_shown(&self, canvas: OutputCanvas) -> bool {
        self.problems.shown && top_problem(&self.problems.list, canvas).is_some()
    }

    /// Whether a canvas's on-air panel shows the audio-only strip and the problem strip.
    pub(crate) fn strips(&self, canvas: OutputCanvas) -> (bool, bool) {
        (self.records_audio(canvas), self.problem_shown(canvas))
    }

    /// The problem strips of both canvases' picture panels.
    pub(super) fn push_problems(&self, g: &Globals<'_>) {
        let p = problem_view(&self.problems.list, OutputCanvas::Main, self.problems.shown);
        g.set_problem_text(p.text.into());
        g.set_problem_tone(p.tone);
        g.set_problem_more(p.more);
        g.set_problem_action_code(p.action);
        let p = problem_view(
            &self.problems.list,
            OutputCanvas::Vertical,
            self.problems.shown,
        );
        g.set_vertical_problem_text(p.text.into());
        g.set_vertical_problem_tone(p.tone);
        g.set_vertical_problem_more(p.more);
        g.set_vertical_problem_action_code(p.action);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod srt_tests {
    use super::*;
    use crate::studio_ui::multi_select::member_tests::row;
    use rbs_scene::model::SettingValue;

    #[test]
    fn add_source_keys_are_the_short_name_or_the_type_id() {
        assert_eq!(menu_key(SourceKind::Camera), "camera");
        assert_eq!(menu_key(SourceKind::Ndi), "ndi");
        // SRT has no control API short name: its menu entry is keyed by its type id.
        assert_eq!(menu_key(SourceKind::Srt), rbs_sources::types::SRT_SOURCE);
    }

    fn srt_row(settings: &[(&str, &str)]) -> SourceRow {
        let mut r = row(1, None, 0.0);
        r.kind = Some(SourceKind::Srt);
        r.type_id = SourceKind::Srt.type_id();
        r.status = SourceStatus::Unavailable {
            fault: SourceFault::PermissionDenied,
            detail: String::new(),
        };
        r.srt = Some(rbs_app::studio_host::SrtRow {
            settings: settings
                .iter()
                .map(|(k, v)| ((*k).to_owned(), SettingValue::Text((*v).to_owned())))
                .collect(),
            control: None,
        });
        r
    }

    #[test]
    fn a_refused_source_asks_the_permission_its_settings_need() {
        // A camera asks as its type always did.
        let mut cam = row(2, None, 0.0);
        cam.kind = Some(SourceKind::Camera);
        cam.type_id = SourceKind::Camera.type_id();
        cam.status = SourceStatus::Unavailable {
            fault: SourceFault::PermissionDenied,
            detail: String::new(),
        };
        assert_eq!(
            refused(&cam),
            PermissionKind::of_type(&SourceKind::Camera.type_id())
        );
        // SRT: the record decides from the settings (ADR-0275 decision 10). A caller
        // to a public address never asks; a listener asks for the local network on
        // macOS only (None elsewhere, like `of_type`).
        let public = srt_row(&[("mode", "caller"), ("address", "203.0.113.7")]);
        assert_eq!(refused(&public), None);
        let listener = srt_row(&[("mode", "listener")]);
        let rec = rbs_sources::source_type(&SourceKind::Srt.type_id()).unwrap();
        assert_eq!(
            refused(&listener),
            rec.permission_for(&listener.srt.as_ref().unwrap().settings)
        );
        // A source that was not refused asks nothing.
        let mut fine = srt_row(&[("mode", "listener")]);
        fine.status = SourceStatus::Running;
        assert_eq!(refused(&fine), None);
    }
}
