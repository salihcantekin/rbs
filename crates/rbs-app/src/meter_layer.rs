//! Audio meters as native layers above the window's content (ADR-0035), on the meter
//! model of `rbs-ui`. The layer itself is `rbs_gpu::share::MeterLayer` (macOS), which
//! draws plain values (ADR-0222 decision 6); this module maps the UI's meter views to
//! them, into buffers it keeps, so an update allocates nothing.
//!
//! The mapping is pure and tested on every system; [`MeterBridgeLayer`] exists where
//! the layer does.

use rbs_gpu::share::{
    MeterAxis, MeterBar, MeterFrame, MeterPalette, MeterPlace, MeterRect, MeterRgba,
};
use rbs_ui::layout::Rect;
use rbs_ui::meter::{BarKind, MeterView, Orientation};
use rbs_ui::tokens::{Color, Tokens};

/// Where one meter's moving parts go, relative to the bridge's rectangle (top-left
/// origin, logical pixels).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeterGeometry {
    /// The bar the zones fill.
    pub bar: Rect,
    /// The clip indicator, filled while clipped.
    pub clip: Rect,
    /// Which way the bar grows.
    pub orientation: Orientation,
    /// What the bar shows.
    pub kind: BarKind,
}

/// The meter colour tokens of one theme (`color.meter.low`, `.mid`, `.high`, `.clip`,
/// `color.loudness.fill`, `.target`), and the noise gate bar's threshold lines
/// (`color.text.secondary`, `color.accent`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MeterColors {
    /// `color.meter.low`.
    pub low: Color,
    /// `color.meter.mid`.
    pub mid: Color,
    /// `color.meter.high`.
    pub high: Color,
    /// `color.meter.clip`.
    pub clip: Color,
    /// `color.loudness.fill`.
    pub loudness_fill: Color,
    /// `color.loudness.target`.
    pub loudness_target: Color,
    /// The gate's close threshold line: `color.text.secondary`.
    pub gate_close: Color,
    /// The gate's open threshold line: `color.accent`.
    pub gate_open: Color,
}

impl MeterColors {
    /// The meter colours of `theme` (one of `rbs_ui::tokens::THEMES`), or `None` if the
    /// tokens lack that theme or a meter colour.
    pub fn from_tokens(tokens: &Tokens, theme: &str) -> Option<Self> {
        let colors = &tokens.themes.iter().find(|(name, _)| name == theme)?.1;
        let get = |name: &str| colors.get(name).copied();
        Some(MeterColors {
            low: get("color.meter.low")?,
            mid: get("color.meter.mid")?,
            high: get("color.meter.high")?,
            clip: get("color.meter.clip")?,
            loudness_fill: get("color.loudness.fill")?,
            loudness_target: get("color.loudness.target")?,
            gate_close: get("color.text.secondary")?,
            gate_open: get("color.accent")?,
        })
    }

    /// The same colours as the layer's plain values.
    pub fn palette(&self) -> MeterPalette {
        let c = |c: Color| MeterRgba {
            r: c.r,
            g: c.g,
            b: c.b,
            a: c.a,
        };
        MeterPalette {
            low: c(self.low),
            mid: c(self.mid),
            high: c(self.high),
            clip: c(self.clip),
            loudness_fill: c(self.loudness_fill),
            loudness_target: c(self.loudness_target),
            gate_close: c(self.gate_close),
            gate_open: c(self.gate_open),
        }
    }
}

/// `r` as the layer's rectangle.
pub fn rect(r: Rect) -> MeterRect {
    MeterRect {
        x: r.x,
        y: r.y,
        w: r.w,
        h: r.h,
    }
}

/// Where `g` places a meter, as the layer's values.
pub fn place(g: &MeterGeometry) -> MeterPlace {
    MeterPlace {
        bar: rect(g.bar),
        clip: rect(g.clip),
        axis: match g.orientation {
            Orientation::Vertical => MeterAxis::Vertical,
            Orientation::Horizontal => MeterAxis::Horizontal,
        },
        kind: match g.kind {
            BarKind::Level => MeterBar::Level,
            BarKind::Loudness { .. } => MeterBar::Loudness,
            BarKind::Gate { .. } => MeterBar::Gate,
            BarKind::Fill { zone } => MeterBar::Fill { zone },
        },
    }
}

/// What a meter at `g` shows for `v`: the frames of `rbs_ui::meter` for its kind.
pub fn frame(g: &MeterGeometry, v: &MeterView) -> MeterFrame {
    let f = g.kind.frames(v, g.bar, g.orientation);
    MeterFrame {
        zones: f.zones.map(rect),
        peak: f.peak.map(rect),
        peak_zone: f.peak_zone,
        clipped: v.clipped,
    }
}

#[cfg(target_os = "macos")]
pub use mac::MeterBridgeLayer;

#[cfg(target_os = "macos")]
mod mac {
    use objc2::rc::Retained;
    use objc2_quartz_core::CALayer;
    use raw_window_handle::WindowHandle;
    use rbs_gpu::error::GpuError;
    use rbs_gpu::share::{MeterFrame, MeterLayer, MeterPlace};
    use rbs_ui::layout::Rect;
    use rbs_ui::meter::MeterView;

    use super::{MeterColors, MeterGeometry, frame, place, rect};

    /// A bridge of audio meters as Core Animation layers over a window's content.
    ///
    /// Not `Send`: create and use it on the thread that owns the window (the UI's main
    /// thread). Like the preview layer (ADR-0034) it sits above the toolkit's layer, so
    /// the UI hides it ([`MeterBridgeLayer::set_hidden`]) while toolkit content overlaps
    /// it.
    pub struct MeterBridgeLayer {
        layer: MeterLayer,
        geometry: Vec<MeterGeometry>,
        /// What each meter shows now; `None` until its first view.
        shown: Vec<Option<MeterView>>,
        /// Reused for each update, so `show` allocates nothing once it has grown.
        frames: Vec<MeterFrame>,
    }

    impl MeterBridgeLayer {
        /// An empty bridge, not yet in a window. Not for real-time threads.
        pub fn new(colors: &MeterColors) -> Self {
            MeterBridgeLayer {
                layer: MeterLayer::new(&colors.palette()),
                geometry: Vec::new(),
                shown: Vec::new(),
                frames: Vec::new(),
            }
        }

        /// Rounds the ends of every bar by `points` (the toolkit's bar radius, a design
        /// token), at once. Not finite or negative counts as square.
        pub fn set_corner_radius(&mut self, points: f32) {
            self.layer.set_corner_radius(points);
        }

        /// Adds the bridge to the window's view, above its content (main thread; the
        /// layer checks it).
        pub fn attach(&mut self, window: WindowHandle<'_>) -> Result<(), GpuError> {
            self.layer.attach(window)
        }

        /// Adds the bridge to `parent`, above its content (tests; apps use
        /// [`MeterBridgeLayer::attach`]).
        #[doc(hidden)]
        pub fn attach_to_layer(&mut self, parent: &CALayer) {
            self.layer.attach_to_layer(parent);
        }

        /// Takes the bridge out of its window.
        pub fn detach(&mut self) {
            self.layer.detach();
        }

        /// The container layer (tests, diagnostics).
        #[doc(hidden)]
        pub fn layer(&self) -> &CALayer {
            self.layer.layer()
        }

        /// The container's sublayers, five per meter (tests, diagnostics).
        #[doc(hidden)]
        pub fn sublayers(&self) -> Vec<Retained<CALayer>> {
            self.layer.sublayers()
        }

        /// Places the bridge over `rect` of its superlayer (the view's points, top-left
        /// origin). Does nothing when nothing changed, so it can be called before every
        /// toolkit redraw.
        pub fn set_rect(&mut self, r: Rect) {
            self.layer.set_rect(rect(r));
        }

        /// Sets the meters' geometry, in the bridge's coordinates, and redraws the meters
        /// whose geometry changed at once. Adds or removes meters to match; does nothing
        /// when nothing changed. Allocates when the count changes, so call it on layout
        /// changes, not per update.
        pub fn set_meters(&mut self, geometry: &[MeterGeometry]) {
            if self.geometry == geometry {
                return;
            }
            self.geometry.clear();
            self.geometry.extend_from_slice(geometry);
            self.shown.resize(geometry.len(), None);
            let places: Vec<MeterPlace> = geometry.iter().map(place).collect();
            let frames: Vec<Option<MeterFrame>> = geometry
                .iter()
                .zip(&self.shown)
                .map(|(g, v)| v.as_ref().map(|v| frame(g, v)))
                .collect();
            self.layer.set_meters(&places, &frames);
            self.frames.reserve(geometry.len());
        }

        /// Changes the colours (theme change), at once.
        pub fn set_colors(&mut self, colors: &MeterColors) {
            self.layer.set_colors(&colors.palette());
        }

        /// Shows one update: `views[i]` on meter `i` (extra views are ignored, missing
        /// ones leave their meters as they are). Meters whose view did not change cost
        /// nothing. No Rust heap allocation once the meters are set.
        pub fn show(&mut self, views: &[MeterView]) {
            let changed = self.shown.iter().zip(views).any(|(s, v)| *s != Some(*v));
            if !changed {
                return;
            }
            self.frames.clear();
            for ((g, s), v) in self.geometry.iter().zip(&mut self.shown).zip(views) {
                *s = Some(*v);
                self.frames.push(frame(g, v));
            }
            self.layer.show(&self.frames);
        }

        /// Hides or shows the bridge (for content the toolkit draws over it).
        pub fn set_hidden(&self, hidden: bool) {
            self.layer.set_hidden(hidden);
        }

        /// Meters in the bridge.
        pub fn meters(&self) -> usize {
            self.layer.meters()
        }
    }
}

#[cfg(test)]
mod tests {
    use rbs_ui::meter::position;

    use super::*;

    fn geometry(kind: BarKind, orientation: Orientation) -> MeterGeometry {
        MeterGeometry {
            bar: Rect {
                x: 10.0,
                y: 10.0,
                w: 8.0,
                h: 100.0,
            },
            clip: Rect {
                x: 10.0,
                y: 0.0,
                w: 8.0,
                h: 6.0,
            },
            orientation,
            kind,
        }
    }

    #[test]
    fn the_frame_is_the_meter_models_frames() {
        let v = MeterView {
            level: position(-12.0),
            peak: position(-3.0),
            clipped: true,
        };
        for kind in [BarKind::Level, BarKind::Loudness { mark: 2.0 }] {
            for o in [Orientation::Vertical, Orientation::Horizontal] {
                let g = geometry(kind, o);
                let want = kind.frames(&v, g.bar, o);
                let got = frame(&g, &v);
                assert_eq!(got.zones, want.zones.map(rect));
                assert_eq!(got.peak, want.peak.map(rect));
                assert_eq!(got.peak_zone, want.peak_zone);
                assert!(got.clipped);
            }
        }
    }

    #[test]
    fn the_place_keeps_axis_kind_and_rectangles() {
        let g = geometry(BarKind::Loudness { mark: 2.0 }, Orientation::Horizontal);
        let p = place(&g);
        assert_eq!(p.axis, MeterAxis::Horizontal);
        assert_eq!(p.kind, MeterBar::Loudness);
        assert_eq!(p.bar, rect(g.bar));
        assert_eq!(p.clip, rect(g.clip));
        assert_eq!(
            place(&geometry(BarKind::Level, Orientation::Vertical)).kind,
            MeterBar::Level
        );
    }

    #[test]
    fn colours_come_from_the_theme_tokens() {
        let tokens = Tokens::built_in().expect("built-in tokens");
        let c = MeterColors::from_tokens(&tokens, "dark").expect("dark meter colours");
        let p = c.palette();
        assert_eq!(
            (p.low.r, p.low.g, p.low.b, p.low.a),
            (c.low.r, c.low.g, c.low.b, c.low.a)
        );
        assert_eq!(p.loudness_target.a, c.loudness_target.a);
        assert!(MeterColors::from_tokens(&tokens, "no such theme").is_none());
    }
}
