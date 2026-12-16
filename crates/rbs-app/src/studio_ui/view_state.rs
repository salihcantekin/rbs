//! What the preview shows besides the picture and the selection: the view guides
//! (ADR-0226) and the disk estimate of a running recording.

use super::*;
use rbs_ui::Rect;
use rbs_ui::transform::SourceBox;
use rbs_ui::transform::{Viewport, Zoom};

/// The view guides and the disk estimate.
#[derive(Default)]
pub(super) struct ViewState {
    /// The view guides over the main preview; all off until chosen.
    pub(super) guides: Guides,
    /// Minutes of disk left for the running recordings ([`Update::DiskLeft`]).
    pub(super) disk_left: Option<u64>,
    /// The main preview's zoom and pan (ADR-0228); Fit until chosen, not saved.
    pub(super) zoom: Zoom,
    /// The canvas size the zoom was set for; another canvas starts at Fit again.
    zoom_canvas: [f32; 2],
    /// Device pixels per logical pixel of the main window: 100 % shows one canvas pixel
    /// on one device pixel (0 until known, read as 1).
    dpi: f32,
    /// The wheel or pinch zoom running now; `None` between gestures (ADR-0228).
    gesture: Option<Gesture>,
}

/// A wheel or pinch zoom in progress.
#[derive(Debug, Clone, Copy)]
pub(super) struct Gesture {
    /// The pinch's level when it began (0 for the wheel, which steps from the zoom now).
    base: f32,
    /// The gesture's last point in the panel, logical pixels: a snap keeps it in place.
    at: [f32; 2],
}

impl StudioUi {
    /// How long the wheel rests before a wheel zoom snaps to a preset level (ADR-0228
    /// decision 13).
    pub const ZOOM_SETTLE: std::time::Duration = std::time::Duration::from_millis(200);

    /// Which view guides the main preview draws.
    pub fn guides(&self) -> Guides {
        self.view.guides
    }

    /// A choice of the Guides or Zoom submenu made in `window` (100 % is one canvas
    /// pixel on one device pixel, so its scale factor counts, ADR-0228).
    pub fn view_choice(&mut self, window: &slint::Window, choice: &str) {
        self.set_view_choice(choice, window.scale_factor());
    }

    /// A choice of the Guides or Zoom submenu.
    pub fn set_view_choice(&mut self, choice: &str, dpi: f32) {
        match choice {
            "safe" | "grid" | "centre" | "align" => self.toggle_guide(choice),
            _ => {
                self.set_display_scale(dpi);
                self.set_zoom_choice(choice);
            }
        }
    }

    /// Turns one view guide on or off and redraws the marks.
    pub fn toggle_guide(&mut self, guide: &str) {
        let g = &mut self.view.guides;
        match guide {
            "safe" => g.safe = !g.safe,
            "grid" => g.grid = !g.grid,
            "centre" => g.centre = !g.centre,
            "align" => {
                g.align_off = !g.align_off;
                self.edit.set_no_align(g.align_off);
            }
            _ => return,
        }
        self.refresh_marks();
    }

    /// The boxes of the visible pictures a drag may align to, locked ones included
    /// (ADR-0232); a turned one counts as its bounds. Built once per press.
    pub(super) fn align_targets(&self) -> Vec<(i32, rbs_ui::layout::Rect)> {
        if self.view.guides.align_off {
            return Vec::new();
        }
        self.sources
            .iter()
            .filter(|d| d.picture && d.visible)
            .map(|d| {
                let b = SourceBox::new([d.x, d.y], [d.w, d.h]).with_rotation(d.rotation);
                (d.id, b.bounds())
            })
            .collect()
    }

    /// Adds the guides to the main preview's marks; nothing is built while all are off.
    pub(super) fn guide_marks(&self, buf: &mut Vec<Mark>) {
        if self.view.guides.any() {
            self.edit.guides(self.canvas_px(), self.view.guides, buf);
        }
        // The lines the dragged source shares with others, only while it does.
        self.edit.align_marks(self.canvas_px(), buf);
    }

    /// The zoom choice now: `fit`, `50`, `100`, `200`, or `custom` after a wheel zoom.
    pub fn zoom_choice(&self) -> &'static str {
        match self.view.zoom.level {
            None => "fit",
            Some(l) => match (l * self.dpi()).clamp(0.0, 99.0) {
                p if (p - 0.5).abs() < 1e-3 => "50",
                p if (p - 1.0).abs() < 1e-3 => "100",
                p if (p - 2.0).abs() < 1e-3 => "200",
                _ => "custom",
            },
        }
    }

    /// Device pixels per logical pixel of the main window (1 until known).
    fn dpi(&self) -> f32 {
        if self.view.dpi >= 1.0 {
            self.view.dpi
        } else {
            1.0
        }
    }

    /// The main window's scale factor now. On a change (the window moved to a display
    /// with another one) a zoom keeps its size in device pixels, so 100 % stays one
    /// canvas pixel per device pixel (ADR-0228 decision 13).
    pub fn set_display_scale(&mut self, dpi: f32) {
        if !(dpi.is_finite() && dpi > 0.0) || dpi == self.view.dpi {
            return;
        }
        let old = self.dpi();
        self.view.dpi = dpi;
        if let Some(level) = self.view.zoom.level {
            let zoom = Zoom {
                level: Some(level * old / self.dpi()),
                pan: self.view.zoom.pan,
            };
            self.set_zoom(zoom);
        }
    }

    /// Back to Fit, with any wheel or pinch gesture forgotten (ADR-0228 decision 14:
    /// a collection switch, a studio restart, the picture's panel closed).
    pub fn reset_zoom(&mut self) {
        self.view.gesture = None;
        self.set_zoom(Zoom::default());
    }

    /// Zooms the main preview to a choice of `ui.preview.zoom`; the picture stays
    /// centred (ADR-0228).
    pub fn set_zoom_choice(&mut self, choice: &str) {
        let level = match choice {
            "fit" => None,
            "50" => Some(0.5 / self.dpi()),
            "100" => Some(1.0 / self.dpi()),
            "200" => Some(2.0 / self.dpi()),
            _ => return,
        };
        self.view.gesture = None;
        self.set_zoom(Zoom {
            level,
            pan: [0.0; 2],
        });
    }

    /// The main picture's viewport in its panel as last laid out.
    fn zoom_viewport(&self) -> Viewport {
        let panel = self.edit.panel();
        Viewport {
            area: Rect::sized(panel[0], panel[1]),
            canvas: self.canvas_px(),
            zoom: self.view.zoom,
        }
    }

    /// The levels a resting wheel or an ended pinch snaps to: Fit, 50, 100 and 200 %
    /// (logical pixels per canvas pixel, Fit first).
    fn zoom_presets(&self, fit: f32) -> [f32; 4] {
        let d = self.dpi();
        [fit, 0.5 / d, 1.0 / d, 2.0 / d]
    }

    /// Moves the zoomed picture by `delta` logical pixels of the panel (the wheel or a
    /// middle-button drag); nothing at Fit or where the picture fits the panel.
    pub fn pan_zoom(&mut self, delta: [f32; 2]) {
        let zoom = self.zoom_viewport().panned(delta);
        self.set_zoom(zoom);
    }

    /// A middle-button drag on the main picture moved by `delta` logical pixels in a
    /// panel of `size` (ADR-0228 decision 3).
    pub fn preview_pan(&mut self, delta: [f32; 2], size: [f32; 2]) {
        self.edit.set_panel(size[0], size[1]);
        self.pan_zoom(delta);
    }

    /// Zooms to `level` around `at` (panel logical pixels), kept between the smaller of
    /// Fit and 50 % and the larger of Fit and 200 %.
    fn zoom_around(&mut self, level: f32, at: [f32; 2]) {
        let view = self.zoom_viewport();
        let fit = view.fit_scale();
        if fit <= 0.0 {
            return;
        }
        let p = self.zoom_presets(fit);
        let level = level.clamp(fit.min(p[1]), fit.max(p[3]));
        let zoom = view.zoom_at(level, at);
        self.set_zoom(zoom);
    }

    fn zoom_level_now(&self) -> f32 {
        self.zoom_viewport().scale()
    }

    fn set_zoom(&mut self, zoom: Zoom) {
        if self.view.zoom == zoom {
            return;
        }
        self.view.zoom = zoom;
        self.view.zoom_canvas = self.canvas_px();
        self.edit.set_zoom(zoom);
        let percent = zoom
            .level
            .map_or(0, |l| (l * self.dpi() * 100.0).round().max(1.0) as i32);
        super::updates::ZOOM_PERCENT.with(|m| m.set_row_data(0, percent));
        self.refresh_marks();
    }

    /// The wheel over the main picture at `at` in a panel of `size` (logical pixels):
    /// with `zoom` (Ctrl or Cmd) it zooms around the pointer by ×1.1 per notch, from
    /// Fit too, else the zoomed picture moves. Returns true while a zoom gesture runs:
    /// the caller then calls [`Self::settle_zoom`] once the wheel has rested
    /// ([`Self::ZOOM_SETTLE`]).
    pub fn preview_wheel(
        &mut self,
        delta: [f32; 2],
        zoom: bool,
        at: [f32; 2],
        size: [f32; 2],
    ) -> bool {
        self.edit.set_panel(size[0], size[1]);
        if !zoom {
            self.pan_zoom(delta);
            return false;
        }
        if delta[1] == 0.0 || !delta[1].is_finite() {
            return self.view.gesture.is_some();
        }
        let level = self.zoom_level_now() * rbs_ui::transform::wheel_factor(delta[1]);
        self.view.gesture = Some(Gesture { base: 0.0, at });
        self.zoom_around(level, at);
        true
    }

    /// A pinch on the main picture began (ADR-0228 decision 13).
    pub fn preview_pinch_start(&mut self, size: [f32; 2]) {
        self.edit.set_panel(size[0], size[1]);
        self.view.gesture = Some(Gesture {
            base: self.zoom_level_now(),
            at: [size[0] / 2.0, size[1] / 2.0],
        });
    }

    /// The pinch's scale since it began is `scale`, its centre at `at`.
    pub fn preview_pinch(&mut self, scale: f32, at: [f32; 2]) {
        let Some(g) = self.view.gesture.as_mut().filter(|g| g.base > 0.0) else {
            return;
        };
        if !(scale.is_finite() && scale > 0.0) {
            return;
        }
        g.at = at;
        let level = g.base * scale;
        self.zoom_around(level, at);
    }

    /// A wheel gesture rested or a pinch ended: a zoom within 3 % of Fit, 50, 100 or
    /// 200 % lands on it, around the gesture's last point (Fit centres). Ends the gesture.
    pub fn settle_zoom(&mut self) {
        let Some(g) = self.view.gesture.take() else {
            return;
        };
        let Some(level) = self.view.zoom.level else {
            return;
        };
        let fit = self.zoom_viewport().fit_scale();
        let presets = self.zoom_presets(fit);
        match rbs_ui::transform::snap_level(level, &presets) {
            Some(0) => self.set_zoom(Zoom::default()),
            Some(i) => self.zoom_around(presets[i], g.at),
            None => {}
        }
    }

    /// The zoomed picture's rectangle in a panel of `size` (x, y, width, height, panel
    /// logical pixels), or `None` at Fit. A changed canvas size goes back to Fit.
    #[cfg_attr(
        not(any(target_os = "macos", windows)),
        allow(
            dead_code,
            reason = "no preview layer here; the toolkit draws the marks"
        )
    )]
    pub fn zoom_view(&mut self, size: [f32; 2]) -> Option<[f32; 4]> {
        let view = self.zoom_view_rect(size);
        // Only a change reaches the toolkit, or every redraw would ask for another.
        let r = view.unwrap_or([0.0; 4]);
        super::updates::ZOOM_VIEW.with(|m| {
            if (0..4).any(|i| m.row_data(i) != Some(r[i])) {
                for (i, v) in r.iter().enumerate() {
                    m.set_row_data(i, *v);
                }
            }
        });
        view
    }

    fn zoom_view_rect(&mut self, size: [f32; 2]) -> Option<[f32; 4]> {
        self.view.zoom.level?;
        if self.view.zoom_canvas != self.canvas_px() {
            self.set_zoom(Zoom::default());
            return None;
        }
        let view = Viewport {
            area: Rect::sized(size[0], size[1]),
            canvas: self.canvas_px(),
            zoom: self.view.zoom,
        };
        let p = view.picture();
        (view.scale() > 0.0).then_some([p.x, p.y, p.w, p.h])
    }

    /// Minutes of disk left for the running recordings, or -1 when unknown.
    pub(super) fn disk_left_minutes(&self) -> i32 {
        self.view
            .disk_left
            .map_or(-1, |m| i32::try_from(m).unwrap_or(i32::MAX))
    }
}

pub(super) fn mark_data(marks: &[Mark]) -> Vec<MarkData> {
    marks
        .iter()
        .map(|m| MarkData {
            x: m.rect.x,
            y: m.rect.y,
            w: m.rect.w,
            h: m.rect.h,
            kind: match m.kind {
                MarkKind::Outline => 0,
                MarkKind::HandleBorder => 1,
                MarkKind::HandleFill => 2,
                MarkKind::Placeholder => 3,
                MarkKind::Guide => 4,
                MarkKind::Align => 5,
            },
        })
        .collect()
}

#[cfg(test)]
mod zoom_tests {
    use super::*;

    /// A studio window of a 1920 x 1080 canvas in a 1000 x 600 panel at `dpi`.
    fn zoomed_ui(name: &str, dpi: f32) -> (StudioUi, std::path::PathBuf, [f32; 2]) {
        let (mut ui, d) = super::super::tests::ui(name);
        ui.canvas.width = 1920;
        ui.canvas.height = 1080;
        ui.set_display_scale(dpi);
        ui.edit.set_panel(1000.0, 600.0);
        (ui, d, [1000.0, 600.0])
    }

    fn notch() -> f32 {
        rbs_ui::transform::WHEEL_NOTCH
    }

    #[test]
    fn the_wheel_zooms_around_the_pointer_and_snaps_when_it_rests() {
        let (mut ui, d, size) = zoomed_ui("zoom-wheel", 1.0);
        let at = [800.0, 450.0];
        let fit = ui.zoom_viewport().fit_scale();
        // From Fit, one notch up is ×1.1 of Fit, the point under the pointer kept.
        assert!(ui.preview_wheel([0.0, notch()], true, at, size));
        let level = ui.view.zoom.level.unwrap();
        assert!((level / fit - 1.1).abs() < 1e-4, "{level} vs {fit}");
        // Up to near 100 %: seven notches from 0.52 give about 1.01, which snaps at rest.
        for _ in 0..6 {
            ui.preview_wheel([0.0, notch()], true, at, size);
        }
        let v = ui.zoom_viewport();
        let under = v.to_canvas(at).unwrap();
        assert_eq!(ui.zoom_choice(), "custom");
        ui.settle_zoom();
        assert_eq!(ui.zoom_choice(), "100");
        // The snap keeps the gesture's point in place.
        let after = ui.zoom_viewport().to_canvas(at).unwrap();
        assert!((after[0] - under[0]).abs() < 30.0 && (after[1] - under[1]).abs() < 30.0);
        // Settling twice does nothing more; the gesture ended.
        let z = ui.view.zoom;
        ui.settle_zoom();
        assert_eq!(ui.view.zoom, z);
        // Back down near Fit snaps to Fit itself.
        for _ in 0..7 {
            ui.preview_wheel([0.0, -notch()], true, at, size);
        }
        ui.settle_zoom();
        assert_eq!(ui.zoom_choice(), "fit");
        // A wheel without Ctrl or Cmd at Fit does nothing and starts no gesture.
        assert!(!ui.preview_wheel([0.0, notch()], false, at, size));
        assert_eq!(ui.zoom_choice(), "fit");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn the_wheel_zoom_stays_between_fifty_and_two_hundred_percent() {
        let (mut ui, d, size) = zoomed_ui("zoom-range", 2.0);
        for _ in 0..40 {
            ui.preview_wheel([0.0, 5.0 * notch()], true, [10.0, 10.0], size);
        }
        // 200 % on a scale factor 2 display: one logical pixel per canvas pixel.
        assert_eq!(ui.zoom_choice(), "200");
        for _ in 0..40 {
            ui.preview_wheel([0.0, -5.0 * notch()], true, [10.0, 10.0], size);
        }
        // Fit of 1920 x 1080 in 1000 x 600 is 0.52 logical, above 50 % (0.25 here).
        assert_eq!(ui.zoom_choice(), "50");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_pinch_zooms_from_its_start_and_snaps_when_it_ends() {
        let (mut ui, d, size) = zoomed_ui("zoom-pinch", 1.0);
        let fit = ui.zoom_viewport().fit_scale();
        ui.preview_pinch_start(size);
        ui.preview_pinch(1.5, [500.0, 300.0]);
        let level = ui.view.zoom.level.unwrap();
        assert!((level / fit - 1.5).abs() < 1e-4);
        // The scale is since the start, not since the last update.
        ui.preview_pinch(1.0 / fit * 0.98, [500.0, 300.0]);
        ui.settle_zoom();
        assert_eq!(ui.zoom_choice(), "100");
        // An update without a start does nothing.
        ui.preview_pinch(3.0, [0.0, 0.0]);
        assert_eq!(ui.zoom_choice(), "100");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_middle_drag_pans_and_stops_a_quarter_panel_in() {
        let (mut ui, d, size) = zoomed_ui("zoom-pan", 1.0);
        ui.preview_pan([100.0, 0.0], size);
        assert_eq!(ui.view.zoom, Zoom::default(), "nothing to pan at Fit");
        ui.set_zoom_choice("200");
        let before = ui.zoom_viewport().picture();
        ui.preview_pan([40.0, -25.0], size);
        let after = ui.zoom_viewport().picture();
        assert!((after.x - before.x - 40.0).abs() < 1e-3);
        assert!((after.y - before.y + 25.0).abs() < 1e-3);
        ui.preview_pan([1.0e6, 1.0e6], size);
        let p = ui.zoom_viewport().picture();
        assert!((p.x - size[0] * 0.75).abs() < 1e-2 && (p.y - size[1] * 0.75).abs() < 1e-2);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_display_with_another_scale_keeps_one_hundred_percent() {
        let (mut ui, d, _) = zoomed_ui("zoom-dpi", 1.0);
        ui.set_zoom_choice("100");
        assert_eq!(ui.view.zoom.level, Some(1.0));
        ui.set_display_scale(2.0);
        assert_eq!(ui.view.zoom.level, Some(0.5));
        assert_eq!(ui.zoom_choice(), "100");
        // Bad values are ignored.
        ui.set_display_scale(f32::NAN);
        ui.set_display_scale(0.0);
        assert_eq!(ui.zoom_choice(), "100");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn the_zoom_returns_to_fit_on_a_reset_and_a_canvas_change() {
        let (mut ui, d, size) = zoomed_ui("zoom-reset", 1.0);
        ui.preview_wheel([0.0, notch()], true, [10.0, 10.0], size);
        ui.reset_zoom();
        assert_eq!(ui.zoom_choice(), "fit");
        // The gesture went with it: a late settle changes nothing.
        ui.settle_zoom();
        assert_eq!(ui.zoom_choice(), "fit");
        ui.set_zoom_choice("50");
        ui.canvas.width = 1280;
        ui.canvas.height = 720;
        assert_eq!(ui.zoom_view(size), None);
        assert_eq!(ui.zoom_choice(), "fit");
        let _ = std::fs::remove_dir_all(d);
    }
}
