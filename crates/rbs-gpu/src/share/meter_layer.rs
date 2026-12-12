//! Audio meters as Core Animation layers above a window's content (ADR-0035; moved from
//! `rbs-app` by ADR-0222 decision 6).
//!
//! The toolkit draws what does not move (the meter's background, scale and labels, and
//! the clip indicator's outline) and keeps the accessible element. This layer draws what
//! moves at the meter rate: the lit zones, the peak-hold line and the lit clip
//! indicator, from plain [`MeterFrame`] values the UI computes. An update is one Core
//! Animation transaction; the toolkit does not redraw. UI thread work at the meter
//! rate, not a hot path (`docs/architecture/hot-paths.md`).

use objc2::rc::Retained;
use objc2_core_foundation::{CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::CGColor;
use objc2_quartz_core::{CAAutoresizingMask, CACornerMask, CALayer, CATransaction};
use raw_window_handle::WindowHandle;

use super::layer::backing_layer;
use super::meter::{
    MeterAxis, MeterBar, MeterFrame, MeterPalette, MeterPlace, MeterRect, MeterRgba,
};
use crate::error::GpuError;

/// The colours as Core Graphics colours, made once per theme.
struct CgColors {
    zones: [CFRetained<CGColor>; 3],
    clip: CFRetained<CGColor>,
    /// The loudness bar's fill and target mark.
    loudness: [CFRetained<CGColor>; 2],
    /// The gate bar's close and open threshold lines.
    gate: [CFRetained<CGColor>; 2],
}

impl CgColors {
    fn new(c: &MeterPalette) -> Self {
        let cg = |c: MeterRgba| {
            let ch = |v: u8| f64::from(v) / 255.0;
            CGColor::new_srgb(ch(c.r), ch(c.g), ch(c.b), ch(c.a))
        };
        CgColors {
            zones: [cg(c.low), cg(c.mid), cg(c.high)],
            clip: cg(c.clip),
            loudness: [cg(c.loudness_fill), cg(c.loudness_target)],
            gate: [cg(c.gate_close), cg(c.gate_open)],
        }
    }
}

/// One meter's layers.
struct MeterLayers {
    zones: [Retained<CALayer>; 3],
    peak: Retained<CALayer>,
    clip: Retained<CALayer>,
    place: MeterPlace,
    /// What it shows now; `None` until the first frame.
    shown: Option<MeterFrame>,
    /// Zone whose colour the peak line has.
    peak_zone: usize,
}

impl MeterLayers {
    /// Draws `f` with the current place, colours and scale. Call inside a transaction.
    fn draw(&mut self, f: MeterFrame, colors: &CgColors, scale: f64) {
        self.shown = Some(f);
        for (l, r) in self.zones.iter().zip(f.zones) {
            place(l, Some(r), scale);
        }
        let level = matches!(self.place.kind, MeterBar::Level);
        let zone = f.peak_zone.min(2);
        if level && f.peak.is_some() && self.peak_zone != zone {
            self.peak_zone = zone;
            self.peak.setBackgroundColor(Some(&colors.zones[zone]));
        }
        place(&self.peak, f.peak, scale);
        place(&self.clip, f.clipped.then_some(self.place.clip), scale);
    }

    /// Rounds the bar's two ends as the toolkit's rounded, clipped bar does: the low
    /// zone at the start (it always starts there) and the high zone at the end (it
    /// reaches it at full scale). The joins between zones stay square.
    fn round(&self, radius: f64) {
        // The sublayers use top-left coordinates (the container is flipped in effect),
        // so the minimum Y corners are the top ones.
        let (start, end) = match self.place.axis {
            MeterAxis::Vertical => (
                CACornerMask::LayerMinXMaxYCorner | CACornerMask::LayerMaxXMaxYCorner,
                CACornerMask::LayerMinXMinYCorner | CACornerMask::LayerMaxXMinYCorner,
            ),
            MeterAxis::Horizontal => (
                CACornerMask::LayerMinXMinYCorner | CACornerMask::LayerMinXMaxYCorner,
                CACornerMask::LayerMaxXMinYCorner | CACornerMask::LayerMaxXMaxYCorner,
            ),
        };
        // A gate bar's second and third zones are threshold lines, not the bar's end:
        // they stay square, and only the fill's start is rounded.
        let end_radius = match self.place.kind {
            MeterBar::Level | MeterBar::Loudness => radius,
            MeterBar::Gate | MeterBar::Fill { .. } => 0.0,
        };
        for (layer, corners, radius) in [
            (&self.zones[0], start, radius),
            (&self.zones[2], end, end_radius),
        ] {
            layer.setCornerRadius(radius);
            layer.setMaskedCorners(corners);
        }
    }

    /// Gives the layers the colours of the bar's kind.
    fn paint(&self, colors: &CgColors) {
        match self.place.kind {
            MeterBar::Level => {
                for (l, c) in self.zones.iter().zip(&colors.zones) {
                    l.setBackgroundColor(Some(c));
                }
                self.peak
                    .setBackgroundColor(Some(&colors.zones[self.peak_zone.min(2)]));
            }
            MeterBar::Loudness => {
                for l in &self.zones {
                    l.setBackgroundColor(Some(&colors.loudness[0]));
                }
                self.peak.setBackgroundColor(Some(&colors.loudness[1]));
            }
            MeterBar::Gate => {
                self.zones[0].setBackgroundColor(Some(&colors.zones[0]));
                self.zones[1].setBackgroundColor(Some(&colors.gate[0]));
                self.zones[2].setBackgroundColor(Some(&colors.gate[1]));
            }
            MeterBar::Fill { zone } => {
                let c = &colors.zones[usize::from(zone).min(2)];
                for l in &self.zones {
                    l.setBackgroundColor(Some(c));
                }
            }
        }
        self.clip.setBackgroundColor(Some(&colors.clip));
    }

    /// Draws the shown frame again (after a scale or colour change), so the change
    /// shows at once even when no update follows (inactive audio).
    fn redraw(&mut self, colors: &CgColors, scale: f64) {
        if let Some(f) = self.shown {
            self.draw(f, colors, scale);
        }
    }
}

/// Audio meters as Core Animation layers over a window's content.
///
/// Not `Send`: create and use it on the thread that owns the window (the UI's main
/// thread). Like the preview layer (ADR-0034) it sits above the toolkit's layer, so the
/// UI hides it ([`MeterLayer::set_hidden`]) while toolkit content overlaps it.
pub struct MeterLayer {
    /// Container over the meters' rectangle; its sublayers use top-left coordinates
    /// once it is placed ([`MeterLayer::set_rect`]).
    root: Retained<CALayer>,
    meters: Vec<MeterLayers>,
    colors: CgColors,
    /// The last placement: the rectangle, the superlayer's height and whether it is
    /// flipped (the bottom-left origin depends on both).
    placed: Option<(MeterRect, f64, bool)>,
    /// Device pixels per point of the window (the superlayer's `contentsScale`): edges
    /// are snapped to device pixels, as the toolkit draws them, so they stay sharp.
    scale: f64,
    /// The bars' corner radius in points ([`MeterLayer::set_corner_radius`]).
    radius: f64,
}

impl MeterLayer {
    /// An empty layer, not yet in a window. Not for real-time threads.
    pub fn new(colors: &MeterPalette) -> Self {
        let root = CALayer::new();
        root.setOpaque(false);
        root.setMasksToBounds(true);
        // Above the toolkit's layer even when the toolkit recreates its own.
        root.setZPosition(1.0);
        MeterLayer {
            root,
            meters: Vec::new(),
            colors: CgColors::new(colors),
            placed: None,
            scale: 1.0,
            radius: 0.0,
        }
    }

    /// Rounds the ends of every bar by `points` (the toolkit's bar radius, a design
    /// token), at once. Not finite or negative counts as square.
    pub fn set_corner_radius(&mut self, points: f32) {
        let radius = if points.is_finite() && points > 0.0 {
            f64::from(points)
        } else {
            0.0
        };
        if radius == self.radius {
            return;
        }
        self.radius = radius;
        transaction(|| {
            for m in &self.meters {
                m.round(radius);
            }
        });
    }

    /// Adds the layer to the window's view, above its content. The window's view must
    /// be layer-backed (the toolkit's Metal renderer makes it so), else
    /// `GpuError::Unsupported`; from any thread but the main thread
    /// `GpuError::WrongThread`, and nothing changes.
    pub fn attach(&mut self, window: WindowHandle<'_>) -> Result<(), GpuError> {
        let parent = backing_layer(window)?;
        self.attach_to_layer(&parent);
        Ok(())
    }

    /// Adds the layer to `parent`, above its content (tests; apps use
    /// [`MeterLayer::attach`]).
    #[doc(hidden)]
    pub fn attach_to_layer(&mut self, parent: &CALayer) {
        transaction(|| {
            self.root.removeFromSuperlayer();
            parent.addSublayer(&self.root);
        });
        self.placed = None;
    }

    /// Takes the layer out of its window.
    pub fn detach(&mut self) {
        transaction(|| self.root.removeFromSuperlayer());
        self.placed = None;
    }

    /// The container layer (tests, diagnostics).
    #[doc(hidden)]
    pub fn layer(&self) -> &CALayer {
        &self.root
    }

    /// The container's sublayers, five per meter: three zones, the peak line, the clip
    /// indicator (tests, diagnostics).
    #[doc(hidden)]
    pub fn sublayers(&self) -> Vec<Retained<CALayer>> {
        // SAFETY: reads the sublayer array of our own container on the thread that uses
        // it (the layer is not `Send`); the array is copied into retained references.
        let subs = unsafe { self.root.sublayers() };
        subs.map(|a| a.to_vec()).unwrap_or_default()
    }

    /// Places the layer over `rect` of its superlayer (the view's points, top-left
    /// origin: the toolkit's logical pixels when its scale factor is the window's). Does
    /// nothing when neither the rectangle nor the superlayer changed, so it can be called
    /// before every toolkit redraw.
    pub fn set_rect(&mut self, rect: MeterRect) {
        let finite = [rect.x, rect.y, rect.w, rect.h]
            .iter()
            .all(|v| v.is_finite());
        if !finite {
            // A layout glitch; Core Animation would throw on a frame that is not finite.
            return;
        }
        // `contentsAreFlipped` is the superlayer's effective orientation: flips of all
        // its ancestors combined, not only its own `geometryFlipped`.
        let (height, flipped, scale) = self.root.superlayer().map_or((0.0, true, 1.0), |sup| {
            (
                sup.bounds().size.height,
                sup.contentsAreFlipped(),
                sup.contentsScale(),
            )
        });
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        if scale != self.scale {
            self.scale = scale;
            self.placed = None;
            // Every meter is placed again on the new pixel grid.
            transaction(|| {
                for m in &mut self.meters {
                    m.redraw(&self.colors, scale);
                }
            });
        }
        if self.placed == Some((rect, height, flipped)) {
            return;
        }
        self.placed = Some((rect, height, flipped));
        // Core Animation's default origin is the bottom left; there the layer keeps its
        // distance to the top while a live resize changes the height before the toolkit
        // redraws.
        let (y, mask) = if flipped {
            (f64::from(rect.y), CAAutoresizingMask::LayerMaxYMargin)
        } else {
            (
                height - f64::from(rect.y) - f64::from(rect.h),
                CAAutoresizingMask::LayerMinYMargin,
            )
        };
        let frame = snap_rect(
            CGRect::new(
                CGPoint::new(f64::from(rect.x), y),
                CGSize::new(f64::from(rect.w.max(0.0)), f64::from(rect.h.max(0.0))),
            ),
            scale,
        );
        transaction(|| {
            self.root.setAutoresizingMask(mask);
            // Sublayers use top-left coordinates. `geometryFlipped` is relative to the
            // superlayer, so the container flips only when its parent is not flipped in
            // effect (an AppKit view's backing layer often is already).
            self.root.setGeometryFlipped(!flipped);
            self.root.setFrame(frame);
        });
    }

    /// Sets the meters' places, in the layer's coordinates, and draws `frames[i]` (what
    /// meter `i` shows at its new place; `None` or missing keeps what it showed, which
    /// for a new meter is nothing until [`MeterLayer::show`]) for the meters whose place
    /// changed, in one transaction.
    /// Adds or removes meters to match; does nothing when no place changed. Allocates
    /// when the count changes, so call it on layout changes, not per update.
    pub fn set_meters(&mut self, places: &[MeterPlace], frames: &[Option<MeterFrame>]) {
        let scale = self.scale;
        let same = self.meters.len() == places.len()
            && self.meters.iter().zip(places).all(|(m, p)| m.place == *p);
        if same {
            return;
        }
        transaction(|| {
            while self.meters.len() > places.len() {
                if let Some(m) = self.meters.pop() {
                    for l in m.zones.iter().chain([&m.peak, &m.clip]) {
                        l.removeFromSuperlayer();
                    }
                }
            }
            while let Some(p) = places.get(self.meters.len()).copied() {
                let layer = |color: &CGColor| {
                    let l = CALayer::new();
                    l.setBackgroundColor(Some(color));
                    l.setHidden(true);
                    self.root.addSublayer(&l);
                    l
                };
                let zones = [0, 1, 2].map(|z| layer(&self.colors.zones[z]));
                let peak = layer(&self.colors.zones[0]);
                let clip = layer(&self.colors.clip);
                let m = MeterLayers {
                    zones,
                    peak,
                    clip,
                    place: p,
                    shown: None,
                    peak_zone: 0,
                };
                m.paint(&self.colors);
                m.round(self.radius);
                self.meters.push(m);
            }
            for (i, (m, p)) in self.meters.iter_mut().zip(places).enumerate() {
                if m.place != *p {
                    let turned = m.place.axis != p.axis;
                    let recoloured = m.place.kind != p.kind;
                    m.place = *p;
                    if turned || recoloured {
                        m.round(self.radius);
                    }
                    if recoloured {
                        m.paint(&self.colors);
                    }
                    match frames.get(i).copied().flatten() {
                        Some(f) => m.draw(f, &self.colors, scale),
                        None => m.redraw(&self.colors, scale),
                    }
                }
            }
        });
    }

    /// Changes the colours (theme change), at once.
    pub fn set_colors(&mut self, colors: &MeterPalette) {
        self.colors = CgColors::new(colors);
        transaction(|| {
            for m in &self.meters {
                m.paint(&self.colors);
            }
        });
    }

    /// Shows one update: `frames[i]` on meter `i` (extra frames are ignored, missing
    /// ones leave their meters as they are). One transaction; meters whose frame did not
    /// change cost nothing. No Rust heap allocation (Core Animation allocates inside its
    /// commit).
    pub fn show(&mut self, frames: &[MeterFrame]) {
        let scale = self.scale;
        let changed = self
            .meters
            .iter()
            .zip(frames)
            .any(|(m, f)| m.shown != Some(*f));
        if !changed {
            return;
        }
        transaction(|| {
            for (m, f) in self.meters.iter_mut().zip(frames) {
                if m.shown != Some(*f) {
                    m.draw(*f, &self.colors, scale);
                }
            }
        });
    }

    /// Hides or shows the layer (for content the toolkit draws over it).
    pub fn set_hidden(&self, hidden: bool) {
        if self.root.isHidden() != hidden {
            transaction(|| self.root.setHidden(hidden));
        }
    }

    /// Meters in the layer.
    pub fn meters(&self) -> usize {
        self.meters.len()
    }
}

impl Drop for MeterLayer {
    fn drop(&mut self) {
        transaction(|| self.root.removeFromSuperlayer());
    }
}

/// Shows `layer` over `rect`, or hides it when there is no rectangle, it is empty or it
/// is not finite (Core Animation throws on a frame that is not finite).
fn place(layer: &CALayer, rect: Option<MeterRect>, scale: f64) {
    let drawable = rect
        .filter(|r| [r.x, r.y, r.w, r.h].iter().all(|v| v.is_finite()) && r.w > 0.0 && r.h > 0.0);
    match drawable {
        Some(r) => {
            layer.setFrame(cg_rect(r, scale));
            set_hidden(layer, false);
        }
        None => set_hidden(layer, true),
    }
}

fn set_hidden(layer: &CALayer, hidden: bool) {
    if layer.isHidden() != hidden {
        layer.setHidden(hidden);
    }
}

/// `r` with its edges on the device pixel grid of `scale` pixels per point.
fn cg_rect(r: MeterRect, scale: f64) -> CGRect {
    snap_rect(
        CGRect::new(
            CGPoint::new(f64::from(r.x), f64::from(r.y)),
            CGSize::new(f64::from(r.w.max(0.0)), f64::from(r.h.max(0.0))),
        ),
        scale,
    )
}

/// Rounds each edge (not the size) to a device pixel, so neighbouring rectangles that
/// share an edge still share it after snapping.
fn snap_rect(r: CGRect, scale: f64) -> CGRect {
    let px = |v: f64| (v * scale).round() / scale;
    let (x0, y0) = (px(r.origin.x), px(r.origin.y));
    let (x1, y1) = (
        px(r.origin.x + r.size.width),
        px(r.origin.y + r.size.height),
    );
    CGRect::new(CGPoint::new(x0, y0), CGSize::new(x1 - x0, y1 - y0))
}

/// Runs `f` in an explicit transaction without implicit animations (frame and colour
/// changes would otherwise animate).
fn transaction(f: impl FnOnce()) {
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    f();
    CATransaction::commit();
}
