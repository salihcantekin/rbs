//! The choices of the Source settings window and the settings patch they make
//! (ADR-0077 decision 5; colour choice ADR-0175).

use crate::ui::{ModeData, SourceSettingsData};
use rbs_app::studio_host::{SourceKind, SourceSettingsView};
use slint::{ModelRc, SharedString, VecModel};

/// The frame rates a screen, a window or a camera mode is offered, lowest first.
use rbs_sources::schema::STANDARD_RATES;

/// One mode's frame rate choices; `None` is "Same as canvas": no stored rate, so the
/// capture follows the canvas.
type Rates = Vec<Option<u32>>;

/// What the choices of the Source settings window stand for.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct SettingsChoices {
    /// Camera modes: the size of each, in the order listed.
    pub(super) modes: Vec<(u32, u32)>,
    /// The rates of each camera mode.
    pub(super) rates: Vec<Rates>,
    /// The rates offered while no mode is chosen: a screen's or window's list, or a
    /// camera's whose size is not listed.
    pub(super) unlisted: Rates,
    /// The kind has a cursor choice.
    pub(super) has_cursor: bool,
    /// The camera's adapter honours a colour choice (ADR-0175).
    pub(super) has_color: bool,
    /// An application's adapter can show the menu bar (ADR-0212).
    pub(super) has_menu_bar: bool,
    /// An application's adapter can leave out window shadows (ADR-0212).
    pub(super) has_window_shadows: bool,
}

impl SettingsChoices {
    /// The settings patch for the chosen mode and rate (`-1`: nothing chosen, the stored
    /// value stays), the cursor, a camera's colour and an application's menu bar and
    /// window shadows (`app`).
    pub(super) fn patch(
        &self,
        mode: i32,
        rate: i32,
        cursor: bool,
        color: (i32, i32),
        app: (bool, bool),
    ) -> std::collections::BTreeMap<String, serde_json::Value> {
        let mut patch = std::collections::BTreeMap::new();
        let mode = usize::try_from(mode).ok();
        if let Some((w, h)) = mode.and_then(|m| self.modes.get(m)) {
            patch.insert("width".to_owned(), serde_json::json!(w));
            patch.insert("height".to_owned(), serde_json::json!(h));
        }
        let list = mode
            .and_then(|m| self.rates.get(m))
            .unwrap_or(&self.unlisted);
        if let Some(fps) = usize::try_from(rate).ok().and_then(|r| list.get(r)) {
            // Same as canvas removes the key (`null`).
            patch.insert("fps".to_owned(), serde_json::json!(fps));
        }
        if self.has_cursor {
            patch.insert("cursor".to_owned(), serde_json::json!(cursor));
        }
        if self.has_menu_bar {
            patch.insert("menu_bar".to_owned(), serde_json::json!(app.0));
        }
        if self.has_window_shadows {
            patch.insert("window_shadows".to_owned(), serde_json::json!(app.1));
        }
        if self.has_color {
            // Automatic removes the key (ADR-0175).
            let pick = |choices, index| {
                rbs_sources::schema::choice_at(choices, index)
                    .map_or(serde_json::Value::Null, |v| serde_json::json!(v))
            };
            let matrix = pick(rbs_sources::schema::COLOR_MATRICES, color.0);
            let range = pick(rbs_sources::schema::COLOR_RANGES, color.1);
            patch.insert("color_matrix".to_owned(), matrix);
            patch.insert("color_range".to_owned(), range);
        }
        patch
    }
}

/// The rates of a mode that runs from `min` to `max` frames per second, plus the stored
/// one so that it can be shown.
pub(super) fn rates_between(min: u32, max: u32, stored: Option<u32>) -> Vec<u32> {
    let mut rates: Vec<u32> = STANDARD_RATES
        .into_iter()
        .filter(|r| (min..=max).contains(r))
        .collect();
    if rates.is_empty() {
        rates.push(max.max(1));
    }
    if let Some(s) = stored.filter(|s| !rates.contains(s)) {
        rates.push(s);
        rates.sort_unstable();
    }
    rates
}

/// A camera's modes as the Source settings window lists them: each picture size once,
/// largest first (ties: the wider one), with every rate any of its modes runs at. A
/// camera reports one mode per size, pixel format and rate range, and the port picks
/// the pixel format itself, so listing those separately only repeats the same size.
pub(super) fn camera_sizes(modes: &[rbs_sources::SourceMode]) -> Vec<((u32, u32), Vec<u32>)> {
    let mut sizes: Vec<((u32, u32), Vec<u32>)> = Vec::new();
    for m in modes {
        let rates = rates_between(m.min_fps, m.max_fps, None);
        match sizes.iter_mut().find(|(s, _)| *s == (m.width, m.height)) {
            Some((_, have)) => {
                have.extend(rates);
                have.sort_unstable();
                have.dedup();
            }
            None => sizes.push(((m.width, m.height), rates)),
        }
    }
    sizes.sort_by(|((aw, ah), _), ((bw, bh), _)| {
        (u64::from(*bw) * u64::from(*bh), *bw).cmp(&(u64::from(*aw) * u64::from(*ah), *aw))
    });
    sizes
}

/// A camera's choices for one mode: "Same as canvas" first, then the mode's rates.
fn camera_rates(rates: Vec<u32>) -> Rates {
    std::iter::once(None)
        .chain(rates.into_iter().map(Some))
        .collect()
}

/// The rate a camera runs at for `size` when `asked` is wanted, by the capture port's
/// rule (`rbs_capture::camera::choose_mode`): the mode whose range holds the rate or is
/// closest to it, and the rate clamped into that range.
fn camera_runs_at(modes: &[rbs_sources::SourceMode], size: (u32, u32), asked: u32) -> Option<u32> {
    modes
        .iter()
        .filter(|m| (m.width, m.height) == size)
        .map(|m| asked.min(m.max_fps).max(m.min_fps))
        .min_by_key(|runs| runs.abs_diff(asked))
}

/// The text under a camera's frame rate when it does not run at the chosen one: the
/// camera has no such rate at this size, or the choice is above the canvas's rate.
fn rate_note(
    modes: &[rbs_sources::SourceMode],
    size: (u32, u32),
    choice: Option<u32>,
    canvas_fps: u32,
) -> SharedString {
    use rbs_ui::text::{Message, show};
    let asked = choice.unwrap_or(canvas_fps).min(canvas_fps);
    match camera_runs_at(modes, size, asked) {
        Some(runs) if runs == choice.unwrap_or(canvas_fps) => SharedString::default(),
        Some(runs) if runs == asked => {
            show(&Message::app_w_rate_runs_capped(i64::from(runs))).into()
        }
        Some(runs) => show(&Message::app_w_rate_runs_missing(
            i64::from(runs),
            i64::from(asked),
        ))
        .into(),
        None => SharedString::default(),
    }
}

/// Answers of the host to the Source settings window, so a later picture or note for
/// the same answer does not reset the user's edits.
static LOADS: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// What the Source settings window shows for a source, and what its choices stand for
/// (moved from `studio_ui.rs`).
pub(super) fn source_settings_data(
    view: &SourceSettingsView,
    canvas_fps: u32,
) -> (SourceSettingsData, SettingsChoices) {
    let camera = view.kind == SourceKind::Camera;
    let (modes, mut rates): (Vec<(u32, u32)>, Vec<Rates>) = if camera {
        camera_sizes(&view.modes)
            .into_iter()
            .map(|(size, rates)| (size, camera_rates(rates)))
            .unzip()
    } else {
        (Vec::new(), Vec::new())
    };
    let mode = view.size.and_then(|s| modes.iter().position(|m| *m == s));
    let mode_index = mode.map_or(-1, |i| i as i32);
    let mut unlisted = if camera {
        camera_rates(Vec::new())
    } else {
        let between = rates_between(15, 60, view.fps);
        between.into_iter().map(Some).collect()
    };
    // A stored rate the mode does not list is shown as itself, never as the canvas's.
    let shown_rates = mode.and_then(|m| rates.get_mut(m)).unwrap_or(&mut unlisted);
    if view.fps.is_some() && !shown_rates.contains(&view.fps) {
        shown_rates.push(view.fps);
        shown_rates.sort_unstable();
    }
    let shown_rates = shown_rates.clone();
    let rate_index = shown_rates
        .iter()
        .position(|r| *r == view.fps)
        .map_or(-1, |i| i as i32);
    let strings = |v: &[Option<u32>]| -> ModelRc<SharedString> {
        ModelRc::new(VecModel::from(
            v.iter()
                .map(|r| match r {
                    Some(r) => SharedString::from(format!("{r} fps")),
                    None => rbs_ui::text::show(&rbs_ui::text::Message::app_w_rate_same_as_canvas(
                        i64::from(canvas_fps),
                    ))
                    .into(),
                })
                .collect::<Vec<_>>(),
        ))
    };
    let has_cursor = super::source_look::pictured(view.kind);
    let data = SourceSettingsData {
        id: view.id.get() as i32,
        name: view.name.as_str().into(),
        kind_code: SourceKind::ALL
            .iter()
            .position(|k| *k == view.kind)
            .map_or(-1, |i| i as i32),
        modes: ModelRc::new(VecModel::from(
            modes
                .iter()
                .zip(&rates)
                .map(|((w, h), r)| ModeData {
                    label: format!("{w} \u{d7} {h}").into(),
                    rates: strings(r),
                    runs: ModelRc::new(VecModel::from(
                        r.iter()
                            .map(|r| rate_note(&view.modes, (*w, *h), *r, canvas_fps))
                            .collect::<Vec<_>>(),
                    )),
                })
                .collect::<Vec<_>>(),
        )),
        mode_labels: ModelRc::new(VecModel::from(
            modes
                .iter()
                .map(|(w, h)| SharedString::from(format!("{w} \u{d7} {h}")))
                .collect::<Vec<_>>(),
        )),
        mode_index,
        rates: strings(&shown_rates),
        rate_index,
        has_cursor,
        cursor: view.cursor,
        cap_has: view.cap_has,
        cap_l: view.cap_l as i32,
        cap_t: view.cap_t as i32,
        cap_r: view.cap_r as i32,
        cap_b: view.cap_b as i32,
        chrome_on: view.chrome_on,
        chrome_t: view.chrome_t as i32,
        chrome_r: view.chrome_r as i32,
        chrome_b: view.chrome_b as i32,
        chrome_l: view.chrome_l as i32,
        chrome_fill: view.chrome_fill as i32,
        has_work_rect: view.has_work_rect,
        pic_w: view.pic_w as i32,
        pic_h: view.pic_h as i32,
        has_region_preview: false,
        region_preview: slint::Image::default(),
        has_color: camera && view.has_color,
        color_matrix: i32::from(view.color_matrix),
        color_range: i32::from(view.color_range),
        has_menu_bar: view.has_menu_bar,
        menu_bar: view.menu_bar,
        has_window_shadows: view.has_window_shadows,
        window_shadows: view.window_shadows,
        hidden: false,
        can_show: view.can_show,
        // Each answer of the host is a new draft (the window resets its edits).
        load: LOADS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1,
        has_windows: view.window_areas,
        windows: ModelRc::default(),
        window_labels: ModelRc::default(),
        windows_note: SharedString::default(),
        has_item: false,
        crop_l: 0,
        crop_t: 0,
        crop_r: 0,
        crop_b: 0,
    };
    (
        data,
        SettingsChoices {
            modes,
            rates,
            unlisted,
            has_cursor,
            has_color: camera && view.has_color,
            has_menu_bar: view.has_menu_bar,
            has_window_shadows: view.has_window_shadows,
        },
    )
}

impl super::StudioUi {
    /// "Show it and take a picture" in Visible area: the window or application the OS
    /// does not draw now is brought forward for one preview picture (ADR-0212).
    /// What the listing of a source's target said (ADR-0212): not drawn now, and the
    /// capture size while no frame gave it, so the edges are drawn and applied in
    /// capture pixels, not in the scaled grab's.
    pub(super) fn target_listed(
        &mut self,
        id: rbs_scene::model::SourceId,
        hidden: bool,
        size: Option<(u32, u32)>,
    ) {
        use slint::Model as _;
        let Some(mut row) = self.source_settings.row_data(0) else {
            return;
        };
        if row.id != id.get() as i32 {
            return;
        }
        row.hidden |= hidden;
        if let Some((w, h)) = size.filter(|_| row.pic_w <= 0 || row.pic_h <= 0) {
            row.pic_w = w as i32;
            row.pic_h = h as i32;
        }
        self.source_settings.set_row_data(0, row);
    }

    pub fn show_for_preview(&mut self, id: i32) {
        self.send(rbs_app::studio_host::Command::OpenSourceSettings(
            rbs_scene::model::SourceId::from_raw(id as u32),
            true,
        ));
    }
}

#[cfg(test)]
mod tests {
    use rbs_app::studio_host::{SourceKind, SourceSettingsView, Update};
    use rbs_scene::model::SourceId;
    use slint::Model as _;

    /// The capture size from the listing wins over the scaled grab's: the first save
    /// of a new source's Visible area cropped at the grab's scale (owner, 2026-12-03).
    #[test]
    fn the_listed_capture_size_wins_over_the_scaled_grab() {
        let (mut ui, d) = super::super::tests::ui("listed-size");
        let id = SourceId::from_raw(4);
        let view = SourceSettingsView {
            id,
            name: "Notes".to_owned(),
            kind: SourceKind::Application,
            ..super::super::tests::camera_view(None, None)
        };
        ui.apply(Update::SourceSettings(view));
        ui.apply(Update::TargetListed {
            id,
            hidden: true,
            size: Some((2560, 1440)),
        });
        let grab = rbs_capture::RegionGrab::new(960, 540, vec![0; 960 * 540 * 4]).unwrap();
        ui.apply(Update::RegionPreview {
            id,
            generation: 1,
            picture: Some(grab),
        });
        let row = ui.source_settings.row_data(0).unwrap();
        assert_eq!((row.pic_w, row.pic_h), (2560, 1440));
        assert!(row.hidden && row.has_region_preview);
        let _ = std::fs::remove_dir_all(&d);
    }
}
