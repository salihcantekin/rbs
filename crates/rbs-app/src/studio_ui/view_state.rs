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
    /// Device pixels per logical pixel of the window the zoom was chosen in: 100 % shows
    /// one canvas pixel on one device pixel (0 until chosen, read as 1).
    dpi: f32,
}

impl StudioUi {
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
                self.view.dpi = dpi;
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

    /// Device pixels per logical pixel (1 until a zoom was chosen).
    fn dpi(&self) -> f32 {
        if self.view.dpi >= 1.0 {
            self.view.dpi
        } else {
            1.0
        }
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
        self.set_zoom(Zoom {
            level,
            pan: [0.0; 2],
        });
    }

    /// Moves the zoomed picture by `delta` logical pixels of the panel (the wheel or a
    /// drag); nothing at Fit.
    pub fn pan_zoom(&mut self, delta: [f32; 2]) {
        let Some(level) = self.view.zoom.level.filter(|l| *l > 0.0) else {
            return;
        };
        let pan = self.view.zoom.pan;
        // Never past the picture's edge, so a move back starts at once.
        let (canvas, panel) = (self.canvas_px(), self.edit.panel());
        let limit = |c: f32, p: f32| ((c * level - p) / 2.0 / level).max(0.0);
        let next = |i: usize| {
            let l = limit(canvas[i], panel[i]);
            (pan[i] - delta[i] / level).clamp(-l, l)
        };
        self.set_zoom(Zoom {
            level: Some(level),
            pan: [next(0), next(1)],
        });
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
            .map_or(0, |l| (l * self.dpi() * 100.0).round() as i32);
        super::updates::ZOOM_PERCENT.with(|m| m.set_row_data(0, percent));
        self.refresh_marks();
    }

    /// The wheel over the main picture: `zoom` (Ctrl or Cmd) steps the zoom between
    /// Fit, 50, 100 and 200 %, else the zoomed picture moves; `delta` in logical pixels.
    /// Returns nothing to do at Fit without Ctrl or Cmd.
    pub fn preview_wheel(&mut self, delta: [f32; 2], zoom: bool) {
        if !zoom {
            self.pan_zoom(delta);
            return;
        }
        let steps = ["fit", "50", "100", "200"];
        let at = steps
            .iter()
            .position(|s| *s == self.zoom_choice())
            .unwrap_or(0);
        let up = delta[1] > 0.0;
        let next = if up { at + 1 } else { at.saturating_sub(1) };
        if let Some(s) = steps.get(next).filter(|_| delta[1] != 0.0) {
            self.set_zoom_choice(s);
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
