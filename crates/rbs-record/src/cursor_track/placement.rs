//! The placement snapshot (ADR-0247 decision 3): where a desktop point lands in the
//! master, built from the same `flatten` output the compositor draws (never a second
//! copy of the layout math), and read by the cursor track's thread under an `RwLock`.
//!
//! A point maps through the topmost layer whose source publishes a picture mapping and
//! whose picture contains the point: desktop → source picture pixels (the source's
//! [`PictureMapping`]) → the layer's cropped unit square → canvas pixels (the layer's
//! transform) → output pixels. It is drawn (`v`) only when it is inside that layer's
//! shape, no layer above covers it (tested in that layer's own rotated space and
//! shape), the mapping is fresh, the window is not covered, no pixel-moving filter is
//! on the source and the canvas is not animating.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use rbs_capture::{Cover, MappingCell, PictureMapping};
use rbs_core::time::Timestamp;
use rbs_input::DesktopPoint;
use rbs_scene::flatten::{Affine2, FlatLayer};
use rbs_scene::model::{Crop, Shape};

use super::writer::{Place, Placed};

/// What the snapshot knows about a layer's source.
#[derive(Clone, Debug)]
pub(crate) struct LayerSource {
    /// The source's picture mapping, for sources that publish one.
    pub cell: MappingCell,
    /// An enabled filter of the source moves pixels (pointer zoom): never drawn.
    pub moves_pixels: bool,
}

/// A layer's geometry as `flatten` gives it to the compositor.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Geometry {
    pub transform: Affine2,
    pub crop: Crop,
    pub shape: Shape,
    pub box_size: [f32; 2],
}

impl Geometry {
    pub(crate) fn of(layer: &FlatLayer) -> Self {
        Self {
            transform: layer.transform,
            crop: layer.crop,
            shape: layer.style.shape,
            box_size: layer.box_size,
        }
    }
}

/// When the layer's mapping cell last took a publish, as the cursor thread saw it: a
/// source whose content stands still sends no frames, but its node republishes the
/// mapping every tick while it is scheduled, so a changing generation means the
/// capture runs even while `frame_time` stays old (ADR-0247 decision 6).
#[derive(Debug, Default)]
struct Alive {
    generation: AtomicU64,
    /// The sample time at which the generation was last seen to change.
    changed_ns: AtomicU64,
}

impl Alive {
    fn of(cell: &MappingCell) -> Self {
        Self {
            generation: AtomicU64::new(cell.generation()),
            changed_ns: AtomicU64::new(0),
        }
    }

    /// The newest of the mapping's frame time and the last publish seen by `time`.
    fn last(&self, cell: &MappingCell, frame_ns: u64, time: u64) -> u64 {
        let now = cell.generation();
        if self.generation.swap(now, Ordering::Relaxed) != now {
            self.changed_ns.store(time, Ordering::Relaxed);
        }
        frame_ns.max(self.changed_ns.load(Ordering::Relaxed))
    }
}

#[derive(Clone, Debug)]
struct Layer {
    source: Option<LayerSource>,
    alive: Arc<Alive>,
    transform: [f64; 6],
    inverse: Option<[f64; 6]>,
    crop: Crop,
    shape: Shape,
    box_size: [f64; 2],
}

/// The main canvas's layers as the compositor draws them, bottom first.
#[derive(Clone, Debug, Default)]
pub(crate) struct Snapshot {
    layers: Vec<Layer>,
    /// Canvas pixels to output (master) pixels: one scale for both axes and the
    /// letterbox offset, as the scaled download fits a canvas of another aspect.
    output_scale: f64,
    output_offset: [f64; 2],
    /// A transition, glide or layout animation of the canvas is running.
    animating: bool,
}

fn coefficients(t: &Affine2) -> [f64; 6] {
    [t.a, t.b, t.c, t.d, t.tx, t.ty].map(f64::from)
}

fn apply(t: &[f64; 6], x: f64, y: f64) -> [f64; 2] {
    [t[0] * x + t[2] * y + t[4], t[1] * x + t[3] * y + t[5]]
}

fn invert(t: &[f64; 6]) -> Option<[f64; 6]> {
    let det = t[0] * t[3] - t[2] * t[1];
    if !det.is_finite() || det.abs() < 1e-12 {
        return None;
    }
    let (a, b, c, d) = (t[3] / det, -t[1] / det, -t[2] / det, t[0] / det);
    Some([a, b, c, d, -(a * t[4] + c * t[5]), -(b * t[4] + d * t[5])])
}

impl Snapshot {
    /// The snapshot of `layers` (bottom first, `flatten`'s order, each with its
    /// source when the source publishes a mapping). `canvas` and `output` are the
    /// canvas and master sizes in pixels.
    pub(crate) fn new(
        layers: impl IntoIterator<Item = (Geometry, Option<LayerSource>)>,
        canvas: [u32; 2],
        output: [u32; 2],
        animating: bool,
    ) -> Self {
        let [cw, ch] = canvas.map(|v| f64::from(v.max(1)));
        let [ow, oh] = output.map(f64::from);
        let scale = (ow / cw).min(oh / ch);
        Self {
            layers: layers
                .into_iter()
                .map(|(g, source)| {
                    let transform = coefficients(&g.transform);
                    Layer {
                        alive: Arc::new(
                            source
                                .as_ref()
                                .map(|s| Alive::of(&s.cell))
                                .unwrap_or_default(),
                        ),
                        source,
                        transform,
                        inverse: invert(&transform),
                        crop: g.crop,
                        shape: g.shape,
                        box_size: g.box_size.map(|v| f64::from(v.abs())),
                    }
                })
                .collect(),
            output_scale: scale,
            output_offset: [(ow - cw * scale) / 2.0, (oh - ch * scale) / 2.0],
            animating,
        }
    }

    /// Where `at` lands at `time`, with mappings older than `stale` before it not drawn.
    pub(crate) fn place(&self, at: DesktopPoint, time: Timestamp, stale: Duration) -> Placed {
        let desktop = [at.x, at.y];
        for (i, layer) in self.layers.iter().enumerate().rev() {
            let Some(src) = &layer.source else { continue };
            let Some(mapping) = src.cell.get() else {
                continue;
            };
            let Some(unit) = unit_of(&mapping, layer.crop, desktop) else {
                continue;
            };
            let canvas = apply(&layer.transform, unit[0], unit[1]);
            let out = [
                canvas[0] * self.output_scale + self.output_offset[0],
                canvas[1] * self.output_scale + self.output_offset[1],
            ];
            let last = layer
                .alive
                .last(&src.cell, mapping.frame_time.as_nanos(), time.as_nanos());
            let stale = u64::try_from(stale.as_nanos()).unwrap_or(u64::MAX);
            let fresh = time.as_nanos() <= last.saturating_add(stale);
            let v = !self.animating
                && !src.moves_pixels
                && fresh
                && mapping.cover != Cover::Covered
                && in_shape(layer.shape, layer.box_size, unit)
                && !self.layers[i + 1..]
                    .iter()
                    .any(|above| covers(above, canvas));
            return Placed { at: Some(out), v };
        }
        Placed::NOWHERE
    }
}

/// The point's place in the layer's cropped unit square, or `None` outside it.
fn unit_of(mapping: &PictureMapping, crop: Crop, desktop: [f64; 2]) -> Option<[f64; 2]> {
    if !mapping.contains(desktop) {
        return None;
    }
    let [px, py] = mapping.to_picture(desktop);
    let w = f64::from(mapping.picture.width) - f64::from(crop.left) - f64::from(crop.right);
    let h = f64::from(mapping.picture.height) - f64::from(crop.top) - f64::from(crop.bottom);
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let u = [
        (px - f64::from(crop.left)) / w,
        (py - f64::from(crop.top)) / h,
    ];
    ((0.0..1.0).contains(&u[0]) && (0.0..1.0).contains(&u[1])).then_some(u)
}

/// Whether `layer` draws over the canvas point.
fn covers(layer: &Layer, canvas: [f64; 2]) -> bool {
    let Some(inv) = layer.inverse else {
        return false;
    };
    let u = apply(&inv, canvas[0], canvas[1]);
    (0.0..=1.0).contains(&u[0])
        && (0.0..=1.0).contains(&u[1])
        && in_shape(layer.shape, layer.box_size, u)
}

/// Whether the unit-square point is inside the item's shape (the compositor's
/// `shape_distance` sign, ADR-0053).
pub(crate) fn in_shape(shape: Shape, box_size: [f64; 2], unit: [f64; 2]) -> bool {
    let half = [box_size[0] / 2.0, box_size[1] / 2.0];
    if half[0] <= 0.0 || half[1] <= 0.0 {
        return true;
    }
    let p = [(unit[0] - 0.5) * box_size[0], (unit[1] - 0.5) * box_size[1]];
    let short = half[0].min(half[1]);
    match shape {
        Shape::Rectangle { radius } => {
            let r = f64::from(radius).clamp(0.0, short);
            let q = [p[0].abs() - half[0] + r, p[1].abs() - half[1] + r];
            let outside = q[0].max(0.0).hypot(q[1].max(0.0));
            outside + q[0].max(q[1]).min(0.0) - r <= 0.0
        }
        Shape::Circle => p[0].hypot(p[1]) <= short,
        Shape::Ellipse => (p[0] / half[0]).powi(2) + (p[1] / half[1]).powi(2) <= 1.0,
        Shape::Triangle => in_polygon(
            p,
            &[[0.0, -half[1]], [half[0], half[1]], [-half[0], half[1]]],
        ),
        Shape::Arrow => {
            let (neck, shaft) = (half[0] * 0.15, half[1] * 0.38);
            in_polygon(
                p,
                &[
                    [half[0], 0.0],
                    [neck, half[1]],
                    [neck, shaft],
                    [-half[0], shaft],
                    [-half[0], -shaft],
                    [neck, -shaft],
                    [neck, -half[1]],
                ],
            )
        }
        #[allow(unreachable_patterns)] // `Shape` may gain kinds; draw them as the box.
        _ => true,
    }
}

/// Even-odd point-in-polygon test.
fn in_polygon(p: [f64; 2], points: &[[f64; 2]]) -> bool {
    let mut inside = false;
    let mut j = points.len() - 1;
    for (i, a) in points.iter().enumerate() {
        let b = points[j];
        if (a[1] > p[1]) != (b[1] > p[1])
            && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// The snapshot as the cursor track's thread reads it; the studio replaces it on its
/// control thread whenever the layout, scene, a source's area or the output changes.
#[derive(Clone, Debug)]
pub(crate) struct SharedPlacement {
    snapshot: Arc<RwLock<Snapshot>>,
    stale: Duration,
}

impl SharedPlacement {
    /// An empty snapshot; mappings older than two frames of `frame` are stale.
    pub(crate) fn new(frame: Duration) -> Self {
        Self {
            snapshot: Arc::default(),
            stale: frame * 2,
        }
    }

    /// Replaces the snapshot.
    pub(crate) fn set(&self, snapshot: Snapshot) {
        if let Ok(mut s) = self.snapshot.write() {
            *s = snapshot;
        }
    }

    /// Marks the canvas animating (transition, glide) or not.
    pub(crate) fn set_animating(&self, animating: bool) {
        if let Ok(mut s) = self.snapshot.write() {
            s.animating = animating;
        }
    }
}

impl Place for SharedPlacement {
    fn place(&self, at: DesktopPoint, time: Timestamp) -> Placed {
        self.snapshot
            .read()
            .map_or(Placed::NOWHERE, |s| s.place(at, time, self.stale))
    }
}
