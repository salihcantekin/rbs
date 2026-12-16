//! Moving and resizing a source's box directly on the preview (UI principles: "Sources
//! are positioned, resized, rotated and cropped directly on the preview with handles,
//! snapping guides and keyboard nudging").
//!
//! Toolkit-neutral and pure: the shell passes in where the picture is, the pointer and
//! the box; this module says which handle the pointer is on, what a drag makes of the
//! box, and which rectangles draw the selection. Coordinates are canvas pixels for
//! boxes and logical pixels of the window for the view. Spec:
//! `docs/specs/ui-design-system.md`, "Program and Preview".

use crate::align::{Hit, Parts, Snap};
use crate::layout::Rect;

/// Side of a handle square on the preview, logical pixels.
pub const HANDLE_SIZE: f32 = 8.0;
/// Width of the selection outline, logical pixels.
pub const OUTLINE_WIDTH: f32 = 1.0;
/// How far from a handle's centre a press still takes it, logical pixels.
pub const HANDLE_REACH: f32 = 8.0;
/// How close an edge or centre must come to a guide to snap to it, logical pixels.
pub const SNAP_DISTANCE: f32 = 8.0;
/// The smallest box a drag makes, canvas pixels.
pub const MIN_SIZE: f32 = 8.0;

/// A box on the canvas: top-left corner and size in canvas pixels. A negative size
/// flips the picture (scene model); the visible area is [`SourceBox::visual`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SourceBox {
    /// Top-left corner of the unrotated box.
    pub position: [f32; 2],
    /// Width and height; negative flips.
    pub size: [f32; 2],
    /// Clockwise turn in degrees about the box's centre; 0 when the source is not turned.
    pub rotation: f32,
}

impl SourceBox {
    /// A box at `position` of `size`.
    pub const fn new(position: [f32; 2], size: [f32; 2]) -> Self {
        Self {
            position,
            size,
            rotation: 0.0,
        }
    }

    /// The same box turned clockwise by `degrees` about its centre.
    pub const fn with_rotation(mut self, degrees: f32) -> Self {
        self.rotation = degrees;
        self
    }

    /// True when the box is turned by a visible amount.
    pub fn is_turned(&self) -> bool {
        self.rotation.is_finite() && self.rotation.abs() > 1e-4
    }

    /// The smallest axis-aligned rectangle that holds the turned box, canvas pixels
    /// (the same as [`SourceBox::visual`] when it is not turned).
    pub fn bounds(&self) -> Rect {
        let v = self.visual();
        if !self.is_turned() {
            return v;
        }
        let c = [v.x + v.w / 2.0, v.y + v.h / 2.0];
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for [px, py] in [
            [v.x, v.y],
            [v.x + v.w, v.y],
            [v.x + v.w, v.y + v.h],
            [v.x, v.y + v.h],
        ] {
            let [rx, ry] = turn([px, py], c, self.rotation);
            x0 = x0.min(rx);
            y0 = y0.min(ry);
            x1 = x1.max(rx);
            y1 = y1.max(ry);
        }
        Rect {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        }
    }

    /// `point` taken into the box's own, unturned frame, about the centre of `r` (the
    /// box's visual rectangle in the same space as `point`).
    fn unturn(&self, point: [f32; 2], r: Rect) -> [f32; 2] {
        if self.is_turned() {
            turn(point, [r.x + r.w / 2.0, r.y + r.h / 2.0], -self.rotation)
        } else {
            point
        }
    }

    /// The area it covers, with a positive size, in canvas pixels.
    pub fn visual(&self) -> Rect {
        let (x0, x1) = span(self.position[0], self.size[0]);
        let (y0, y1) = span(self.position[1], self.size[1]);
        Rect {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        }
    }

    /// `visual` placed back into a box that flips like this one.
    fn with_visual(&self, r: Rect) -> SourceBox {
        let fx = self.size[0] < 0.0;
        let fy = self.size[1] < 0.0;
        SourceBox {
            position: [
                if fx { r.x + r.w } else { r.x },
                if fy { r.y + r.h } else { r.y },
            ],
            size: [if fx { -r.w } else { r.w }, if fy { -r.h } else { r.h }],
            rotation: self.rotation,
        }
    }

    /// Moved by `dx`, `dy` canvas pixels (keyboard nudging).
    pub fn nudged(&self, dx: f32, dy: f32) -> SourceBox {
        SourceBox {
            position: [self.position[0] + dx, self.position[1] + dy],
            size: self.size,
            rotation: self.rotation,
        }
    }
}

/// `p` turned clockwise (y points down) by `degrees` about `c`.
fn turn(p: [f32; 2], c: [f32; 2], degrees: f32) -> [f32; 2] {
    let (s, k) = degrees.to_radians().sin_cos();
    let (dx, dy) = (p[0] - c[0], p[1] - c[1]);
    [c[0] + dx * k - dy * s, c[1] + dx * s + dy * k]
}

fn span(start: f32, len: f32) -> (f32, f32) {
    if len < 0.0 {
        (start + len, start)
    } else {
        (start, start + len)
    }
}

/// Where the canvas is drawn in the window: the panel's content rectangle and the
/// canvas size. The picture is letterboxed into the panel, centred, like the preview
/// layer places it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    /// The panel's content, logical pixels of the window.
    pub area: Rect,
    /// Canvas width and height in pixels.
    pub canvas: [f32; 2],
    /// Zoom and pan of the picture in the panel (ADR-0228); `Zoom::default()` is Fit.
    pub zoom: Zoom,
}

/// How far the preview is zoomed (ADR-0228). The default is Fit: the whole canvas,
/// letterboxed, no pan.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Zoom {
    /// Logical pixels per canvas pixel (0.5, 1.0, 2.0 ...); `None` is Fit.
    pub level: Option<f32>,
    /// The canvas point shown at the panel centre, as an offset from the canvas
    /// centre in canvas pixels. Ignored (centred) on an axis where the picture fits.
    pub pan: [f32; 2],
}

impl Zoom {
    /// True for Fit.
    pub fn is_fit(&self) -> bool {
        self.level.is_none()
    }
}

/// The zoom factor of one wheel notch (ADR-0228 decision 13).
pub const ZOOM_STEP: f32 = 1.1;

/// Logical pixels of wheel travel in one notch (the toolkit's line step).
pub const WHEEL_NOTCH: f32 = 60.0;

/// How close a zoom must be to a preset level for a resting wheel to snap to it, as a
/// share of the level (decision 13: within 3 %).
pub const ZOOM_SNAP: f32 = 0.03;

/// The zoom factor of a wheel movement of `dy` logical pixels: ×1.1 per notch, up
/// zooms in. A trackpad's small steps give small factors; one event never moves more
/// than five notches.
pub fn wheel_factor(dy: f32) -> f32 {
    if !dy.is_finite() {
        return 1.0;
    }
    ZOOM_STEP.powf((dy / WHEEL_NOTCH).clamp(-5.0, 5.0))
}

/// The index of the level in `presets` that `level` snaps to: the nearest one within
/// [`ZOOM_SNAP`] of it, else `None`.
pub fn snap_level(level: f32, presets: &[f32]) -> Option<usize> {
    presets
        .iter()
        .enumerate()
        .filter(|(_, p)| **p > 0.0 && ((level / **p) - 1.0).abs() <= ZOOM_SNAP)
        .min_by(|a, b| {
            let d = |p: f32| (level / p - 1.0).abs();
            d(*a.1).total_cmp(&d(*b.1))
        })
        .map(|(i, _)| i)
}

impl Viewport {
    /// Logical pixels per canvas pixel; 0 for an empty area or canvas.
    pub fn scale(&self) -> f32 {
        let [cw, ch] = self.canvas;
        if !(cw > 0.0 && ch > 0.0 && self.area.w > 0.0 && self.area.h > 0.0) {
            return 0.0;
        }
        match self.zoom.level {
            Some(l) if l.is_finite() && l > 0.0 => l,
            _ => (self.area.w / cw).min(self.area.h / ch),
        }
    }

    /// The picture's rectangle in the window (larger than the panel while zoomed in;
    /// the panel clips it).
    pub fn picture(&self) -> Rect {
        let s = self.scale();
        let w = self.canvas[0] * s;
        let h = self.canvas[1] * s;
        let limit = self.pan_limit();
        let axis = |start: f32, avail: f32, len: f32, pan: f32, limit: f32| {
            let pan = if pan.is_finite() { pan } else { 0.0 };
            start + (avail - len) / 2.0 - pan.clamp(-limit, limit) * s
        };
        Rect {
            x: axis(self.area.x, self.area.w, w, self.zoom.pan[0], limit[0]),
            y: axis(self.area.y, self.area.h, h, self.zoom.pan[1], limit[1]),
            w,
            h,
        }
    }

    /// How far the pan may go from the centre on each axis, canvas pixels (ADR-0228
    /// decision 12): only on an axis where the picture is larger than the panel, and
    /// never so far that less than a quarter of the panel still shows picture. 0 at Fit.
    pub fn pan_limit(&self) -> [f32; 2] {
        let s = self.scale();
        if self.zoom.is_fit() || s <= 0.0 {
            return [0.0; 2];
        }
        let axis = |canvas: f32, avail: f32| {
            if canvas * s <= avail {
                0.0
            } else {
                // The picture's far edge stops a quarter of the panel in from the near one.
                canvas / 2.0 + avail / 4.0 / s
            }
        };
        [
            axis(self.canvas[0], self.area.w),
            axis(self.canvas[1], self.area.h),
        ]
    }

    /// The scale that fits the whole canvas in the panel (Fit's), whatever the zoom.
    pub fn fit_scale(&self) -> f32 {
        Viewport {
            zoom: Zoom::default(),
            ..*self
        }
        .scale()
    }

    /// The zoom at `level` (logical pixels per canvas pixel) that keeps the canvas
    /// point under `at` (window coordinates) where it is, the pan clamped (ADR-0228
    /// decision 13). The current zoom when the viewport is empty or the level is not a
    /// positive number.
    pub fn zoom_at(&self, level: f32, at: [f32; 2]) -> Zoom {
        let Some(c) = self
            .to_canvas(at)
            .filter(|_| level.is_finite() && level > 0.0)
        else {
            return self.zoom;
        };
        let next = Viewport {
            zoom: Zoom {
                level: Some(level),
                pan: [0.0; 2],
            },
            ..*self
        };
        let limit = next.pan_limit();
        let start = [self.area.x, self.area.y];
        let avail = [self.area.w, self.area.h];
        // picture = start + (avail - canvas * level) / 2 - pan * level, and the point
        // `c` of the canvas sits at picture + c * level = at.
        let pan = |i: usize| {
            let p = (start[i] + avail[i] / 2.0 - at[i]) / level + c[i] - self.canvas[i] / 2.0;
            p.clamp(-limit[i], limit[i])
        };
        Zoom {
            level: Some(level),
            pan: [pan(0), pan(1)],
        }
    }

    /// The zoom moved by `delta` window pixels (the picture follows a drag; the wheel
    /// gives its scroll), the pan clamped. Fit stays Fit.
    pub fn panned(&self, delta: [f32; 2]) -> Zoom {
        let s = self.scale();
        if self.zoom.is_fit() || s <= 0.0 {
            return self.zoom;
        }
        let limit = self.pan_limit();
        let pan = |i: usize| (self.zoom.pan[i] - delta[i] / s).clamp(-limit[i], limit[i]);
        Zoom {
            level: self.zoom.level,
            pan: [pan(0), pan(1)],
        }
    }

    /// A window point in canvas pixels (outside the picture too); `None` while the
    /// viewport is empty.
    pub fn to_canvas(&self, point: [f32; 2]) -> Option<[f32; 2]> {
        let s = self.scale();
        if s <= 0.0 {
            return None;
        }
        let p = self.picture();
        Some([(point[0] - p.x) / s, (point[1] - p.y) / s])
    }

    /// A canvas rectangle in window coordinates.
    pub fn to_view(&self, r: Rect) -> Rect {
        let s = self.scale();
        let p = self.picture();
        Rect {
            x: p.x + r.x * s,
            y: p.y + r.y * s,
            w: r.w * s,
            h: r.h * s,
        }
    }
}

/// What a press on the preview takes hold of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Grip {
    /// The whole box (a press inside it).
    Move,
    /// A corner or edge handle.
    Handle(Handle),
}

/// The eight handles: corners and edge midpoints of the visible box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Handle {
    /// Top-left corner.
    TopLeft,
    /// Middle of the top edge.
    Top,
    /// Top-right corner.
    TopRight,
    /// Middle of the right edge.
    Right,
    /// Bottom-right corner.
    BottomRight,
    /// Middle of the bottom edge.
    Bottom,
    /// Bottom-left corner.
    BottomLeft,
    /// Middle of the left edge.
    Left,
}

impl Handle {
    /// Every handle, clockwise from the top-left corner.
    pub const ALL: [Handle; 8] = [
        Handle::TopLeft,
        Handle::Top,
        Handle::TopRight,
        Handle::Right,
        Handle::BottomRight,
        Handle::Bottom,
        Handle::BottomLeft,
        Handle::Left,
    ];

    /// Which edges it moves: x (-1 left, 0 none, 1 right) and y (-1 top, 1 bottom).
    fn sides(self) -> (i8, i8) {
        match self {
            Handle::TopLeft => (-1, -1),
            Handle::Top => (0, -1),
            Handle::TopRight => (1, -1),
            Handle::Right => (1, 0),
            Handle::BottomRight => (1, 1),
            Handle::Bottom => (0, 1),
            Handle::BottomLeft => (-1, 1),
            Handle::Left => (-1, 0),
        }
    }

    /// True for the four corners.
    pub fn is_corner(self) -> bool {
        let (x, y) = self.sides();
        x != 0 && y != 0
    }

    /// Its centre on a rectangle.
    fn centre(self, r: Rect) -> [f32; 2] {
        let (sx, sy) = self.sides();
        let x = match sx {
            -1 => r.x,
            0 => r.x + r.w / 2.0,
            _ => r.x + r.w,
        };
        let y = match sy {
            -1 => r.y,
            0 => r.y + r.h / 2.0,
            _ => r.y + r.h,
        };
        [x, y]
    }
}

/// What the pointer at `point` (window coordinates) would take on `selected`: a handle
/// within reach first (the nearest), then the box itself.
pub fn grip_at(view: &Viewport, selected: &SourceBox, point: [f32; 2]) -> Option<Grip> {
    let r = view.to_view(selected.visual());
    let point = selected.unturn(point, r);
    let mut best: Option<(f32, Handle)> = None;
    for h in Handle::ALL {
        let c = h.centre(r);
        let d = (c[0] - point[0]).abs().max((c[1] - point[1]).abs());
        if d <= HANDLE_REACH && best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, h));
        }
    }
    if let Some((_, h)) = best {
        return Some(Grip::Handle(h));
    }
    contains(r, point).then_some(Grip::Move)
}

/// The topmost box under `point`; `boxes` are bottom first, as the canvas draws them.
pub fn topmost_at(view: &Viewport, boxes: &[SourceBox], point: [f32; 2]) -> Option<usize> {
    boxes.iter().rposition(|b| {
        let r = view.to_view(b.visual());
        contains(r, b.unturn(point, r))
    })
}

fn contains(r: Rect, p: [f32; 2]) -> bool {
    p[0] >= r.x && p[0] <= r.x + r.w && p[1] >= r.y && p[1] <= r.y + r.h
}

/// Options of one pointer move during a drag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DragKeys {
    /// Corners resize freely instead of keeping the aspect ratio (Shift held).
    pub free: bool,
    /// No snapping to the canvas's edges and centre (Ctrl held; Cmd on macOS).
    pub no_snap: bool,
    /// A handle crops instead of resizing (Alt held; Option on macOS; ADR-0058).
    pub crop: bool,
}

/// A drag that started on a grip of a box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Drag {
    grip: Grip,
    start: [f32; 2],
    from: SourceBox,
}

impl Drag {
    /// Starts dragging `grip` of `from`, pressed at `point` in canvas pixels.
    pub fn new(grip: Grip, point: [f32; 2], from: SourceBox) -> Self {
        Self {
            grip,
            start: point,
            from,
        }
    }

    /// What it holds.
    pub fn grip(&self) -> Grip {
        self.grip
    }

    /// The box as it started.
    pub fn from(&self) -> SourceBox {
        self.from
    }

    /// The box with the pointer at `point` (canvas pixels). Moving snaps the box's
    /// edges and centre to the canvas's; resizing snaps the moved edges. Corners keep
    /// the aspect ratio unless `keys.free`; edges change one side only. A drag never
    /// turns the box inside out: it stops at [`MIN_SIZE`]. `snap` is the snap distance
    /// in canvas pixels (from [`SNAP_DISTANCE`] and the viewport's scale).
    pub fn update(
        &self,
        point: [f32; 2],
        canvas: [f32; 2],
        snap: f32,
        keys: DragKeys,
    ) -> SourceBox {
        let none = Snap {
            canvas,
            dist: snap,
            targets: &[],
        };
        self.update_aligned(point, &none, keys).0
    }

    /// [`Drag::update`] aligning to `snap`'s canvas and target boxes too (ADR-0232), and
    /// the lines and sizes the result shares with them, for drawing. `keys.no_snap`
    /// turns the alignment off. A turned box moves with its bounds aligned and is not
    /// aligned while it is resized.
    pub fn update_aligned(
        &self,
        point: [f32; 2],
        snap: &Snap<'_>,
        keys: DragKeys,
    ) -> (SourceBox, Hit) {
        let dx = point[0] - self.start[0];
        let dy = point[1] - self.start[1];
        let snap = if keys.no_snap || snap.dist <= 0.0 {
            Snap::off(snap.canvas)
        } else {
            *snap
        };
        let r = self.from.visual();
        if self.from.is_turned() {
            return self.update_turned(dx, dy, &snap, keys);
        }
        let (out, parts) = match self.grip {
            Grip::Move => {
                let x = snap.span(0, r.x + dx, r.w);
                let y = snap.span(1, r.y + dy, r.h);
                (Rect { x, y, ..r }, Parts::ALL)
            }
            Grip::Handle(h) => {
                let out = resize(r, h, dx, dy, &snap, keys.free);
                (out, handle_parts(h))
            }
        };
        let hit = snap.hit(out, parts);
        (self.from.with_visual(out), hit)
    }
}

/// The parts of a box a handle moves: its sides, and the sizes they change.
fn handle_parts(h: Handle) -> Parts {
    let (sx, sy) = h.sides();
    let side = |s: i8| match s {
        -1 => [true, false, false],
        1 => [false, false, true],
        _ => [false; 3],
    };
    Parts {
        x: side(sx),
        y: side(sy),
        width: sx != 0,
        height: sy != 0,
    }
}

impl Drag {
    /// [`Drag::update`] for a turned box. Moving snaps the turned box's bounds to the
    /// canvas. A handle works in the box's own axes: the pointer's move is turned back
    /// by the box's rotation, the side moves there, and the box is placed so the
    /// opposite side stays where it was on the canvas. No snapping while resizing.
    fn update_turned(&self, dx: f32, dy: f32, snap: &Snap<'_>, keys: DragKeys) -> (SourceBox, Hit) {
        let from = self.from;
        match self.grip {
            Grip::Move => {
                let b = from.bounds();
                let x = snap.span(0, b.x + dx, b.w);
                let y = snap.span(1, b.y + dy, b.h);
                let moved = Rect { x, y, ..b };
                (from.nudged(x - b.x, y - b.y), snap.hit(moved, Parts::ALL))
            }
            Grip::Handle(h) => {
                let r = from.visual();
                let [lx, ly] = turn([dx, dy], [0.0, 0.0], -from.rotation);
                let out = resize(r, h, lx, ly, &Snap::off(snap.canvas), keys.free);
                // The centre moved within the box's own frame; follow it on the canvas.
                let shift = turn(
                    [
                        out.x + out.w / 2.0 - (r.x + r.w / 2.0),
                        out.y + out.h / 2.0 - (r.y + r.h / 2.0),
                    ],
                    [0.0, 0.0],
                    from.rotation,
                );
                let cx = r.x + r.w / 2.0 + shift[0];
                let cy = r.y + r.h / 2.0 + shift[1];
                let b = from.with_visual(Rect {
                    x: cx - out.w / 2.0,
                    y: cy - out.h / 2.0,
                    w: out.w,
                    h: out.h,
                });
                (b, Hit::default())
            }
        }
    }
}

fn resize(r: Rect, h: Handle, dx: f32, dy: f32, snap: &Snap<'_>, free: bool) -> Rect {
    let (sx, sy) = h.sides();
    let (mut x0, mut x1) = (r.x, r.x + r.w);
    let (mut y0, mut y1) = (r.y, r.y + r.h);
    // Moved edges follow the pointer, snap, and stop short of the opposite edge. An
    // edge that snapped to a line is not also moved to match a size.
    let (mut lined_x, mut lined_y) = (false, false);
    match sx {
        -1 => {
            let v = x0 + dx;
            x0 = snap.edge(0, v).min(x1 - MIN_SIZE);
            lined_x = x0 != v;
        }
        1 => {
            let v = x1 + dx;
            x1 = snap.edge(0, v).max(x0 + MIN_SIZE);
            lined_x = x1 != v;
        }
        _ => {}
    }
    match sy {
        -1 => {
            let v = y0 + dy;
            y0 = snap.edge(1, v).min(y1 - MIN_SIZE);
            lined_y = y0 != v;
        }
        1 => {
            let v = y1 + dy;
            y1 = snap.edge(1, v).max(y0 + MIN_SIZE);
            lined_y = y1 != v;
        }
        _ => {}
    }
    let locked = h.is_corner() && !free && r.w > 0.0 && r.h > 0.0;
    if !locked {
        // Same size as another source (ADR-0232): the moved edge follows.
        if sx != 0 && !lined_x {
            let w = snap.size(0, x1 - x0).max(MIN_SIZE);
            if sx < 0 {
                x0 = x1 - w;
            } else {
                x1 = x0 + w;
            }
        }
        if sy != 0 && !lined_y {
            let hgt = snap.size(1, y1 - y0).max(MIN_SIZE);
            if sy < 0 {
                y0 = y1 - hgt;
            } else {
                y1 = y0 + hgt;
            }
        }
    }
    if locked {
        // Keep the aspect ratio: the side that changed relatively more wins, and the
        // other follows; the corner opposite the handle stays.
        let aspect = r.w / r.h;
        let (w, hgt) = (x1 - x0, y1 - y0);
        let (w, hgt) = if (w / r.w - 1.0).abs() >= (hgt / r.h - 1.0).abs() {
            (w, w / aspect)
        } else {
            (hgt * aspect, hgt)
        };
        let (w, hgt) = if w < MIN_SIZE || hgt < MIN_SIZE {
            let k = (MIN_SIZE / w).max(MIN_SIZE / hgt);
            (w * k, hgt * k)
        } else {
            (w, hgt)
        };
        // A corner that keeps the aspect matches the width only, and only when no
        // edge snapped to a line.
        let (w, hgt) = if lined_x || lined_y {
            (w, hgt)
        } else {
            let w2 = snap.size(0, w);
            if w2 != w && w > 0.0 && w2 >= MIN_SIZE {
                (w2, hgt * w2 / w)
            } else {
                (w, hgt)
            }
        };
        if sx < 0 {
            x0 = x1 - w;
        } else {
            x1 = x0 + w;
        }
        if sy < 0 {
            y0 = y1 - hgt;
        } else {
            y1 = y0 + hgt;
        }
    }
    Rect {
        x: x0,
        y: y0,
        w: x1 - x0,
        h: y1 - y0,
    }
}

/// A crop drag (Alt or Option held on a handle, ADR-0058): the crop that makes `from`,
/// a box showing a `picture` (width, height in source pixels) cut by `crop` (left, top,
/// right, bottom), into `to`, a box with the same scale and some edges moved (from
/// [`Drag::update`] with a handle and free corners). Returns the crop and the box it
/// gives. Each moved edge cuts or uncuts source pixels at the box's scale, rounded to
/// whole pixels; a crop never goes below 0 (the picture ends there) and always leaves
/// at least one pixel. A flipped box crops the source edge shown on that side. `None`
/// when `from` has no area or the crop already leaves no picture.
pub fn crop_for(
    from: SourceBox,
    crop: [u32; 4],
    picture: (u32, u32),
    to: SourceBox,
) -> Option<([u32; 4], SourceBox)> {
    crop_for_floor(from, crop, [0; 4], picture, to)
}

/// [`crop_for`] when a source region already cuts the picture (ADR-0204): `crop` is
/// what the box shows now (the region merged with the item crop), and no edge goes
/// below `floor`, the region's own insets, because the region is not an item crop and
/// the picture never shows more than it. The returned crop is merged the same way.
pub fn crop_for_floor(
    from: SourceBox,
    crop: [u32; 4],
    floor: [u32; 4],
    picture: (u32, u32),
    to: SourceBox,
) -> Option<([u32; 4], SourceBox)> {
    let [fl, ft, fr, fb] = floor.map(i64::from);
    let [l, t, r, b] = crop.map(i64::from);
    let (w, h) = (i64::from(picture.0), i64::from(picture.1));
    let (shown_w, shown_h) = (w - l - r, h - t - b);
    let a = from.visual();
    if shown_w < 1 || shown_h < 1 || !(a.w > 0.0 && a.h > 0.0) {
        return None;
    }
    let (kx, ky) = (a.w / shown_w as f32, a.h / shown_h as f32);
    let z = to.visual();
    // Source pixels cut (positive) at each visible edge.
    let px = |canvas: f32, k: f32| (canvas / k).round() as i64;
    let (vl, vr) = (px(z.x - a.x, kx), px((a.x + a.w) - (z.x + z.w), kx));
    let (vt, vb) = (px(z.y - a.y, ky), px((a.y + a.h) - (z.y + z.h), ky));
    // A flipped box shows the source's right (bottom) edge on its left (top).
    let (dl, dr) = if from.size[0] < 0.0 {
        (vr, vl)
    } else {
        (vl, vr)
    };
    let (dt, db) = if from.size[1] < 0.0 {
        (vb, vt)
    } else {
        (vt, vb)
    };
    let side = |c: i64, d: i64, lo: i64, other: i64, total: i64| {
        let hi = (total - 1 - other).max(0);
        (c + d).clamp(lo.min(hi), hi)
    };
    let nl = side(l, dl, fl, r, w);
    let nr = side(r, dr, fr, nl, w);
    let nt = side(t, dt, ft, b, h);
    let nb = side(b, db, fb, nt, h);
    // The box of that crop at the same scale, measured from the edges that stay.
    let (cl, cr) = if from.size[0] < 0.0 {
        (nr - r, nl - l)
    } else {
        (nl - l, nr - r)
    };
    let (ct, cb) = if from.size[1] < 0.0 {
        (nb - b, nt - t)
    } else {
        (nt - t, nb - b)
    };
    let x0 = a.x + cl as f32 * kx;
    let x1 = a.x + a.w - cr as f32 * kx;
    let y0 = a.y + ct as f32 * ky;
    let y1 = a.y + a.h - cb as f32 * ky;
    let shown = Rect {
        x: x0,
        y: y0,
        w: x1 - x0,
        h: y1 - y0,
    };
    let to_u32 = |v: i64| u32::try_from(v).unwrap_or(0);
    Some((
        [to_u32(nl), to_u32(nt), to_u32(nr), to_u32(nb)],
        from.with_visual(shown),
    ))
}

/// One filled rectangle of the selection drawing, window coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mark {
    /// Where.
    pub rect: Rect,
    /// What it is.
    pub kind: MarkKind,
    /// Clockwise turn in degrees about the rectangle's own centre; 0 for an upright
    /// mark. Only a turned source's selection has marks with one.
    pub angle: f32,
}

impl Mark {
    /// An upright mark.
    pub const fn upright(rect: Rect, kind: MarkKind) -> Self {
        Self {
            rect,
            kind,
            angle: 0.0,
        }
    }
}

/// The parts of the selection drawing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkKind {
    /// A side of the outline (`color.accent`).
    Outline,
    /// A handle's border (`color.accent`).
    HandleBorder,
    /// A handle's inside (`surface.raised`).
    HandleFill,
    /// A side of a placeholder outline (`border.strong`): where a source that draws
    /// nothing yet sits, such as a web page with no address. Editing pictures only.
    Placeholder,
    /// A line of a view guide (safe areas, grid, centre lines; `color.text.secondary`).
    /// Over the preview picture only, never in the output (ADR-0226).
    Guide,
    /// A line shared with another source or the canvas while dragging (`color.guide.align`).
    /// Preview only, drawn while the drag runs (ADR-0232).
    Align,
}

/// Which view guides the preview draws. All off by default; nothing is drawn, kept or
/// counted while they are.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Guides {
    /// The action-safe (95 %) and title-safe (90 %) frames.
    pub safe: bool,
    /// A 3 x 3 grid.
    pub grid: bool,
    /// A horizontal and a vertical line through the centre.
    pub centre: bool,
    /// Alignment to other sources while dragging is off (ADR-0232). On by default, so
    /// the default value of this struct keeps it on.
    pub align_off: bool,
}

impl Guides {
    /// Most marks the guides draw: two frames of four sides, four grid lines, two centre
    /// lines.
    pub const MAX_MARKS: usize = 14;

    /// Is any guide on.
    pub fn any(&self) -> bool {
        self.safe || self.grid || self.centre
    }
}

/// Adds the lines of `guides` over the canvas picture to `out` (not cleared), each
/// [`OUTLINE_WIDTH`] wide.
pub fn guide_marks(view: &Viewport, guides: Guides, out: &mut Vec<Mark>) {
    let p = view.picture();
    if !guides.any() || !(p.w > 0.0 && p.h > 0.0 && p.w.is_finite() && p.h.is_finite()) {
        return;
    }
    let t = OUTLINE_WIDTH;
    let mut push = |rect: Rect| {
        out.push(Mark::upright(rect, MarkKind::Guide));
    };
    if guides.safe {
        // Inset by 2.5 % and 5 % of each side: frames of 95 % and 90 % of the picture.
        for inset in [0.025_f32, 0.05] {
            let r = Rect {
                x: p.x + p.w * inset,
                y: p.y + p.h * inset,
                w: p.w * (1.0 - 2.0 * inset),
                h: p.h * (1.0 - 2.0 * inset),
            };
            for side in outline_sides_of(r, t) {
                push(side);
            }
        }
    }
    if guides.grid {
        for third in [1.0_f32 / 3.0, 2.0 / 3.0] {
            push(Rect {
                x: p.x + p.w * third - t / 2.0,
                y: p.y,
                w: t,
                h: p.h,
            });
            push(Rect {
                x: p.x,
                y: p.y + p.h * third - t / 2.0,
                w: p.w,
                h: t,
            });
        }
    }
    if guides.centre {
        push(Rect {
            x: p.x + p.w / 2.0 - t / 2.0,
            y: p.y,
            w: t,
            h: p.h,
        });
        push(Rect {
            x: p.x,
            y: p.y + p.h / 2.0 - t / 2.0,
            w: p.w,
            h: t,
        });
    }
}

/// Most marks one selection draws: four outline sides and two per handle.
pub const MAX_MARKS: usize = 4 + 2 * Handle::ALL.len();

/// Most placeholder outlines drawn with a selection, so every mark fits the 32 a
/// picture layer takes.
pub const MAX_PLACEHOLDERS: usize = 3;
const _: () = assert!(
    4 * MAX_PLACEHOLDERS + MAX_MARKS + Guides::MAX_MARKS + crate::align::MAX_SEGMENTS <= 56,
    "fits a picture layer"
);

/// Adds the outline of `at` as [`MarkKind::Placeholder`] sides to `out` (not cleared).
pub fn placeholder_marks(view: &Viewport, at: &SourceBox, out: &mut Vec<Mark>) {
    let r = view.to_view(at.visual());
    if !(r.w.is_finite() && r.h.is_finite() && r.x.is_finite() && r.y.is_finite()) {
        return;
    }
    out.extend(
        outline_sides(r)
            .into_iter()
            .map(|rect| Mark::upright(rect, MarkKind::Placeholder)),
    );
}

/// The four sides of `r`'s outline, [`OUTLINE_WIDTH`] wide, inside `r`.
fn outline_sides(r: Rect) -> [Rect; 4] {
    outline_sides_of(r, OUTLINE_WIDTH)
}

/// The four sides of `r`'s outline, `t` wide, inside `r`.
fn outline_sides_of(r: Rect, t: f32) -> [Rect; 4] {
    [
        Rect {
            x: r.x,
            y: r.y,
            w: r.w,
            h: t,
        },
        Rect {
            x: r.x,
            y: r.y + r.h - t,
            w: r.w,
            h: t,
        },
        Rect {
            x: r.x,
            y: r.y,
            w: t,
            h: r.h,
        },
        Rect {
            x: r.x + r.w - t,
            y: r.y,
            w: t,
            h: r.h,
        },
    ]
}

/// The selection of `selected` as filled rectangles, written into `out` (cleared
/// first; no allocation once it has [`MAX_MARKS`] capacity). Handles are drawn only
/// when `handles` (a box too small on screen gets the outline only).
pub fn marks(view: &Viewport, selected: &SourceBox, handles: bool, out: &mut Vec<Mark>) {
    out.clear();
    let r = view.to_view(selected.visual());
    if !(r.w.is_finite() && r.h.is_finite() && r.x.is_finite() && r.y.is_finite()) {
        return;
    }
    // A turned box is drawn as the same marks turned about its centre.
    let angle = if selected.is_turned() {
        selected.rotation
    } else {
        0.0
    };
    let c = [r.x + r.w / 2.0, r.y + r.h / 2.0];
    let place = |rect: Rect, kind: MarkKind| {
        if angle == 0.0 {
            return Mark::upright(rect, kind);
        }
        let [x, y] = turn([rect.x + rect.w / 2.0, rect.y + rect.h / 2.0], c, angle);
        Mark {
            rect: Rect {
                x: x - rect.w / 2.0,
                y: y - rect.h / 2.0,
                ..rect
            },
            kind,
            angle,
        }
    };
    let t = OUTLINE_WIDTH;
    let outline = outline_sides(r);
    out.extend(
        outline
            .into_iter()
            .map(|rect| place(rect, MarkKind::Outline)),
    );
    if !handles || r.w < 3.0 * HANDLE_SIZE || r.h < 3.0 * HANDLE_SIZE {
        return;
    }
    for h in Handle::ALL {
        let [cx, cy] = h.centre(r);
        let s = HANDLE_SIZE;
        let outer = Rect {
            x: cx - s / 2.0,
            y: cy - s / 2.0,
            w: s,
            h: s,
        };
        out.push(place(outer, MarkKind::HandleBorder));
        out.push(place(
            Rect {
                x: outer.x + t,
                y: outer.y + t,
                w: s - 2.0 * t,
                h: s - 2.0 * t,
            },
            MarkKind::HandleFill,
        ));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn zoom_scales_in_canvas_pixels_and_pans_within_the_picture() {
        let mut v = view();
        let fit = v.scale();
        v.zoom = Zoom {
            level: Some(1.0),
            pan: [0.0, 0.0],
        };
        assert_eq!(v.scale(), 1.0);
        let p = v.picture();
        assert_eq!((p.w, p.h), (1920.0, 1080.0));
        // Pan right: the picture moves left; a far pan stops with a quarter of the panel
        // still showing picture (decision 12), on both sides and both axes.
        v.zoom.pan = [100.0, 0.0];
        assert_eq!(v.picture().x, p.x - 100.0);
        v.zoom.pan = [1.0e9, 1.0e9];
        assert_eq!(v.picture().x + v.picture().w, v.area.x + v.area.w / 4.0);
        assert_eq!(v.picture().y + v.picture().h, v.area.y + v.area.h / 4.0);
        v.zoom.pan = [-1.0e9, -1.0e9];
        assert_eq!(v.picture().x, v.area.x + v.area.w * 0.75);
        // Zoomed out below Fit stays centred, pan ignored.
        v.zoom = Zoom {
            level: Some(fit / 2.0),
            pan: [500.0, 500.0],
        };
        let q = v.picture();
        assert_eq!(q.x + q.w / 2.0, v.area.x + v.area.w / 2.0);
        // Round trip window <-> canvas under zoom.
        v.zoom = Zoom {
            level: Some(2.0),
            pan: [-300.0, 40.0],
        };
        let r = Rect {
            x: 100.0,
            y: 50.0,
            w: 10.0,
            h: 10.0,
        };
        let w = v.to_view(r);
        let c = v.to_canvas([w.x, w.y]).unwrap();
        assert!((c[0] - 100.0).abs() < 1e-3 && (c[1] - 50.0).abs() < 1e-3);
        // Bad level falls back to Fit.
        v.zoom = Zoom {
            level: Some(f32::NAN),
            pan: [0.0; 2],
        };
        assert_eq!(v.scale(), fit);
    }

    #[test]
    fn a_zoom_at_the_pointer_keeps_the_canvas_point_under_it() {
        let v = view();
        let at = [700.0, 300.0];
        let before = v.to_canvas(at).unwrap();
        // From Fit to 1.0, then on from each zoom (both axes larger than the panel).
        let mut z = v;
        for level in [1.0, 2.0, 1.5] {
            z.zoom = z.zoom_at(level, at);
            let after = z.to_canvas(at).unwrap();
            assert!(
                (after[0] - before[0]).abs() < 1e-2 && (after[1] - before[1]).abs() < 1e-2,
                "{level}: {before:?} -> {after:?}"
            );
        }
        // Where the picture fits an axis it stays centred there: 0.4 fits 1000 x 1000.
        z.zoom = z.zoom_at(0.4, at);
        assert_eq!(z.zoom.pan, [0.0, 0.0]);
        let p = z.picture();
        assert!((p.x + p.w / 2.0 - 500.0).abs() < 1e-3);
        // Near the picture's corner the pan stops at the quarter-panel limit.
        let mut e = view();
        e.zoom = e.zoom_at(8.0, [0.0, 0.0]);
        let lim = e.pan_limit();
        assert!(e.zoom.pan[0].abs() <= lim[0] && e.zoom.pan[1].abs() <= lim[1]);
        // A bad level or an empty view changes nothing.
        assert_eq!(v.zoom_at(f32::NAN, at), v.zoom);
        let empty = Viewport {
            canvas: [0.0, 0.0],
            ..v
        };
        assert_eq!(empty.zoom_at(1.0, at), empty.zoom);
    }

    #[test]
    fn a_drag_pans_only_while_zoomed_beyond_the_panel() {
        let mut v = view();
        assert_eq!(v.panned([50.0, 50.0]), Zoom::default());
        v.zoom = Zoom {
            level: Some(2.0),
            pan: [0.0; 2],
        };
        let before = v.picture();
        v.zoom = v.panned([50.0, -20.0]);
        let after = v.picture();
        // The picture follows the pointer.
        assert!((after.x - before.x - 50.0).abs() < 1e-3);
        assert!((after.y - before.y + 20.0).abs() < 1e-3);
        // Below the panel's size on both axes: nothing to pan.
        v.zoom = Zoom {
            level: Some(0.3),
            pan: [0.0; 2],
        };
        assert_eq!(v.panned([50.0, 50.0]).pan, [0.0, 0.0]);
    }

    #[test]
    fn the_wheel_steps_by_a_tenth_per_notch_and_snaps_within_three_percent() {
        assert!((wheel_factor(WHEEL_NOTCH) - 1.1).abs() < 1e-6);
        assert!((wheel_factor(-WHEEL_NOTCH) - 1.0 / 1.1).abs() < 1e-6);
        assert!((wheel_factor(2.0 * WHEEL_NOTCH) - 1.21).abs() < 1e-5);
        assert_eq!(wheel_factor(0.0), 1.0);
        assert_eq!(wheel_factor(f32::NAN), 1.0);
        assert!(wheel_factor(1.0e6) <= 1.1f32.powi(5) + 1e-4);
        let presets = [0.52, 0.5, 1.0, 2.0];
        assert_eq!(snap_level(1.02, &presets), Some(2));
        assert_eq!(snap_level(0.97, &presets), Some(2));
        assert_eq!(snap_level(1.05, &presets), None);
        // Two in reach: the nearer wins.
        assert_eq!(snap_level(0.515, &presets), Some(0));
        assert_eq!(snap_level(0.503, &presets), Some(1));
        assert_eq!(snap_level(1.0, &[0.0]), None);
    }

    #[test]
    fn guides_draw_nothing_when_off_and_stay_inside_the_picture() {
        let view = Viewport {
            area: Rect {
                x: 10.0,
                y: 20.0,
                w: 960.0,
                h: 800.0,
            },
            canvas: [1920.0, 1080.0],
            zoom: Zoom::default(),
        };
        let mut out = Vec::new();
        guide_marks(&view, Guides::default(), &mut out);
        assert!(out.is_empty());
        let all = Guides {
            safe: true,
            grid: true,
            centre: true,
            align_off: false,
        };
        guide_marks(&view, all, &mut out);
        assert_eq!(out.len(), Guides::MAX_MARKS);
        let p = view.picture();
        for m in &out {
            assert_eq!(m.kind, MarkKind::Guide);
            assert!(m.rect.x >= p.x - 0.01 && m.rect.y >= p.y - 0.01);
            assert!(m.rect.x + m.rect.w <= p.x + p.w + 0.01);
            assert!(m.rect.y + m.rect.h <= p.y + p.h + 0.01);
        }
        out.clear();
        guide_marks(
            &view,
            Guides {
                centre: true,
                ..Guides::default()
            },
            &mut out,
        );
        assert_eq!(out.len(), 2);
    }

    use super::*;

    fn view() -> Viewport {
        // A 1920 x 1080 canvas in a 1000 x 1000 panel: scale 1000 / 1920, bars above and
        // below.
        Viewport {
            area: Rect::sized(1000.0, 1000.0),
            canvas: [1920.0, 1080.0],
            zoom: Zoom::default(),
        }
    }

    #[test]
    fn a_placeholder_is_an_outline_of_its_own_kind() {
        let mut out = Vec::new();
        placeholder_marks(
            &view(),
            &SourceBox::new([0.0, 0.0], [1920.0, 1080.0]),
            &mut out,
        );
        assert_eq!(out.len(), 4);
        assert!(out.iter().all(|m| m.kind == MarkKind::Placeholder));
    }

    #[test]
    fn the_picture_is_letterboxed_and_points_map_both_ways() {
        let v = view();
        let p = v.picture();
        assert!((p.w - 1000.0).abs() < 1e-3);
        assert!((p.h - 562.5).abs() < 1e-3);
        assert!((p.y - 218.75).abs() < 1e-3);
        let c = v.to_canvas([500.0, 500.0]).unwrap();
        assert!((c[0] - 960.0).abs() < 1e-3 && (c[1] - 540.0).abs() < 1e-3);
        let r = v.to_view(Rect::sized(1920.0, 1080.0));
        assert!((r.w - p.w).abs() < 1e-3 && (r.y - p.y).abs() < 1e-3);
        let empty = Viewport {
            area: Rect::sized(0.0, 0.0),
            canvas: [1920.0, 1080.0],
            zoom: Zoom::default(),
        };
        assert_eq!(empty.to_canvas([1.0, 1.0]), None);
    }

    #[test]
    fn handles_win_over_the_inside_and_outside_is_nothing() {
        let v = Viewport {
            area: Rect::sized(1920.0, 1080.0),
            canvas: [1920.0, 1080.0],
            zoom: Zoom::default(),
        };
        let b = SourceBox::new([100.0, 100.0], [400.0, 200.0]);
        assert_eq!(grip_at(&v, &b, [300.0, 200.0]), Some(Grip::Move));
        assert_eq!(
            grip_at(&v, &b, [103.0, 98.0]),
            Some(Grip::Handle(Handle::TopLeft))
        );
        assert_eq!(
            grip_at(&v, &b, [500.0, 200.0]),
            Some(Grip::Handle(Handle::Right))
        );
        assert_eq!(grip_at(&v, &b, [700.0, 700.0]), None);
        // Flipped boxes have handles where they show.
        let flipped = SourceBox::new([500.0, 100.0], [-400.0, 200.0]);
        assert_eq!(
            grip_at(&v, &flipped, [100.0, 100.0]),
            Some(Grip::Handle(Handle::TopLeft))
        );
    }

    #[test]
    fn the_topmost_box_is_picked() {
        let v = Viewport {
            area: Rect::sized(1920.0, 1080.0),
            canvas: [1920.0, 1080.0],
            zoom: Zoom::default(),
        };
        let screen = SourceBox::new([0.0, 0.0], [1920.0, 1080.0]);
        let camera = SourceBox::new([1400.0, 700.0], [480.0, 270.0]);
        assert_eq!(topmost_at(&v, &[screen, camera], [1500.0, 800.0]), Some(1));
        assert_eq!(topmost_at(&v, &[screen, camera], [100.0, 100.0]), Some(0));
        assert_eq!(topmost_at(&v, &[camera, screen], [1500.0, 800.0]), Some(1));
        assert_eq!(topmost_at(&v, &[camera], [10.0, 10.0]), None);
    }

    const CANVAS: [f32; 2] = [1920.0, 1080.0];

    #[test]
    fn moving_follows_the_pointer_and_snaps_to_edges_and_centre() {
        let b = SourceBox::new([100.0, 100.0], [400.0, 200.0]);
        let d = Drag::new(Grip::Move, [200.0, 200.0], b);
        let keys = DragKeys::default();
        // Far from every guide: exact.
        let out = d.update([450.0, 350.0], CANVAS, 10.0, keys);
        assert_eq!(out, SourceBox::new([350.0, 250.0], [400.0, 200.0]));
        // Left edge 6 px from the canvas edge: snaps to 0.
        let out = d.update([106.0, 350.0], CANVAS, 10.0, keys);
        assert_eq!(out.position[0], 0.0);
        // Centre near the canvas centre: snaps to it.
        let out = d.update([862.0, 642.0], CANVAS, 10.0, keys);
        assert_eq!(out.position, [760.0, 540.0]);
        // Ctrl: no snapping.
        let free = DragKeys {
            no_snap: true,
            ..keys
        };
        let out = d.update([106.0, 350.0], CANVAS, 10.0, free);
        assert_eq!(out.position[0], 6.0);
    }

    #[test]
    fn corners_keep_the_aspect_ratio_unless_free() {
        let b = SourceBox::new([100.0, 100.0], [400.0, 200.0]);
        let d = Drag::new(Grip::Handle(Handle::BottomRight), [500.0, 300.0], b);
        let out = d.update([700.0, 320.0], CANVAS, 0.0, DragKeys::default());
        // Width grew most: 600 wide, so 300 high; the top-left corner stays.
        assert_eq!(out, SourceBox::new([100.0, 100.0], [600.0, 300.0]));
        let free = DragKeys {
            free: true,
            ..DragKeys::default()
        };
        let out = d.update([700.0, 320.0], CANVAS, 0.0, free);
        assert_eq!(out, SourceBox::new([100.0, 100.0], [600.0, 220.0]));
        // The top-left corner keeps the bottom-right corner fixed.
        let d = Drag::new(Grip::Handle(Handle::TopLeft), [100.0, 100.0], b);
        let out = d.update([300.0, 100.0], CANVAS, 0.0, DragKeys::default());
        assert_eq!(out, SourceBox::new([300.0, 200.0], [200.0, 100.0]));
    }

    #[test]
    fn edges_change_one_side_and_never_turn_the_box_inside_out() {
        let b = SourceBox::new([100.0, 100.0], [400.0, 200.0]);
        let d = Drag::new(Grip::Handle(Handle::Right), [500.0, 200.0], b);
        let out = d.update([600.0, 900.0], CANVAS, 0.0, DragKeys::default());
        assert_eq!(out, SourceBox::new([100.0, 100.0], [500.0, 200.0]));
        let out = d.update([-900.0, 200.0], CANVAS, 0.0, DragKeys::default());
        assert_eq!(out, SourceBox::new([100.0, 100.0], [MIN_SIZE, 200.0]));
        let d = Drag::new(Grip::Handle(Handle::TopLeft), [100.0, 100.0], b);
        let out = d.update([5000.0, 5000.0], CANVAS, 0.0, DragKeys::default());
        assert!(
            out.size[0] >= MIN_SIZE && out.size[1] >= MIN_SIZE,
            "{out:?}"
        );
        assert!((out.size[0] / out.size[1] - 2.0).abs() < 1e-3);
        // The bottom-right corner stays where it was.
        assert!((out.position[0] + out.size[0] - 500.0).abs() < 1e-3);
        assert!((out.position[1] + out.size[1] - 300.0).abs() < 1e-3);
    }

    #[test]
    fn a_flipped_box_stays_flipped() {
        let b = SourceBox::new([500.0, 100.0], [-400.0, 200.0]);
        let d = Drag::new(Grip::Handle(Handle::Right), [500.0, 200.0], b);
        let out = d.update([600.0, 200.0], CANVAS, 0.0, DragKeys::default());
        assert_eq!(out, SourceBox::new([600.0, 100.0], [-500.0, 200.0]));
        let m = Drag::new(Grip::Move, [0.0, 0.0], b).update(
            [10.0, 0.0],
            CANVAS,
            0.0,
            DragKeys::default(),
        );
        assert_eq!(m, SourceBox::new([510.0, 100.0], [-400.0, 200.0]));
    }

    #[test]
    fn resized_edges_snap_to_the_canvas() {
        let b = SourceBox::new([100.0, 100.0], [400.0, 200.0]);
        let d = Drag::new(Grip::Handle(Handle::Right), [500.0, 200.0], b);
        let out = d.update([1915.0, 200.0], CANVAS, 10.0, DragKeys::default());
        assert_eq!(out.size[0], 1820.0);
    }

    #[test]
    fn marks_draw_outline_and_handles_without_allocating() {
        let v = Viewport {
            area: Rect::sized(1920.0, 1080.0),
            canvas: [1920.0, 1080.0],
            zoom: Zoom::default(),
        };
        let mut out = Vec::with_capacity(MAX_MARKS);
        let cap = out.capacity();
        marks(
            &v,
            &SourceBox::new([100.0, 100.0], [400.0, 200.0]),
            true,
            &mut out,
        );
        assert_eq!(out.len(), MAX_MARKS);
        assert_eq!(out.capacity(), cap);
        assert_eq!(
            out.iter().filter(|m| m.kind == MarkKind::Outline).count(),
            4
        );
        // Too small on screen: outline only.
        marks(
            &v,
            &SourceBox::new([100.0, 100.0], [10.0, 10.0]),
            true,
            &mut out,
        );
        assert_eq!(out.len(), 4);
        marks(
            &v,
            &SourceBox::new([f32::NAN, 0.0], [1.0, 1.0]),
            true,
            &mut out,
        );
        assert!(out.is_empty());
    }

    #[test]
    fn a_crop_drag_cuts_source_pixels_at_the_box_scale() {
        // A 3440 x 1440 picture shown at half size.
        let from = SourceBox::new([100.0, 50.0], [1720.0, 720.0]);
        let picture = (3440, 1440);
        // The left edge 380 canvas px in: 760 source px cut, the right edge stays.
        let to = SourceBox::new([480.0, 50.0], [1340.0, 720.0]);
        let (crop, shown) = crop_for(from, [0; 4], picture, to).unwrap();
        assert_eq!(crop, [760, 0, 0, 0]);
        assert_eq!(shown, to);
        // Dragging past the picture's edge uncuts only what was cut.
        let back = SourceBox::new([0.0, 50.0], [1820.0, 720.0]);
        let (crop, shown) = crop_for(to, [760, 0, 0, 0], picture, back).unwrap();
        assert_eq!(crop, [0; 4]);
        assert_eq!(shown, from);
    }

    #[test]
    fn a_crop_drag_leaves_one_pixel_and_follows_flips() {
        let picture = (100, 100);
        let from = SourceBox::new([0.0, 0.0], [100.0, 100.0]);
        // The bottom edge dragged above the top: one row stays.
        let to = SourceBox::new([0.0, 0.0], [100.0, -50.0]);
        let (crop, shown) = crop_for(from, [0; 4], picture, to).unwrap();
        assert_eq!(crop, [0, 0, 0, 99]);
        assert_eq!(shown.visual().h, 1.0);
        // Flipped left to right: the visible left edge is the source's right edge.
        let flipped = SourceBox::new([100.0, 0.0], [-100.0, 100.0]);
        let to = flipped.with_visual(Rect {
            x: 10.0,
            y: 0.0,
            w: 90.0,
            h: 100.0,
        });
        let (crop, _) = crop_for(flipped, [0; 4], picture, to).unwrap();
        assert_eq!(crop, [0, 0, 10, 0]);
        // Nothing to show already: no crop.
        assert!(crop_for(from, [50, 0, 50, 0], picture, from).is_none());
    }

    fn turned_box() -> SourceBox {
        // 400 x 200 at (800, 400): centre (1000, 500), turned a quarter circle.
        SourceBox::new([800.0, 400.0], [400.0, 200.0]).with_rotation(90.0)
    }

    #[test]
    fn turned_box_bounds_and_unturned_bounds() {
        let b = turned_box().bounds();
        assert!((b.x - 900.0).abs() < 1e-2 && (b.y - 300.0).abs() < 1e-2);
        assert!((b.w - 200.0).abs() < 1e-2 && (b.h - 400.0).abs() < 1e-2);
        let flat = SourceBox::new([10.0, 20.0], [30.0, 40.0]);
        assert_eq!(flat.bounds(), flat.visual());
    }

    #[test]
    fn turned_marks_follow_the_rotation_and_flat_marks_stay_upright() {
        let v = view();
        let mut out = Vec::new();
        marks(
            &v,
            &SourceBox::new([100.0, 100.0], [400.0, 200.0]),
            true,
            &mut out,
        );
        assert!(out.iter().all(|m| m.angle == 0.0));
        let flat = out.clone();
        marks(&v, &turned_box(), true, &mut out);
        assert_eq!(out.len(), flat.len());
        assert!(out.iter().all(|m| m.angle == 90.0));
        // The top-left handle of a quarter-turned box sits at the box's top-right on
        // screen: handle centres are the corners turned about the centre.
        let r = v.to_view(turned_box().visual());
        let c = [r.x + r.w / 2.0, r.y + r.h / 2.0];
        let tl = out
            .iter()
            .find(|m| m.kind == MarkKind::HandleBorder)
            .unwrap();
        let got = [tl.rect.x + tl.rect.w / 2.0, tl.rect.y + tl.rect.h / 2.0];
        let want = turn([r.x, r.y], c, 90.0);
        assert!((got[0] - want[0]).abs() < 1e-3 && (got[1] - want[1]).abs() < 1e-3);
    }

    #[test]
    fn grips_and_hits_use_the_turned_box() {
        let v = view();
        let b = turned_box();
        let r = v.to_view(b.visual());
        let c = [r.x + r.w / 2.0, r.y + r.h / 2.0];
        // Where the "Right" handle shows after a quarter turn: below the centre.
        let right = turn([r.x + r.w, c[1]], c, 90.0);
        assert_eq!(grip_at(&v, &b, right), Some(Grip::Handle(Handle::Right)));
        // A point inside the unturned rectangle but outside the turned one misses it.
        let outside = [r.x + 4.0, c[1]];
        assert_ne!(grip_at(&v, &b, outside), Some(Grip::Move));
        assert!(topmost_at(&v, &[b], outside).is_none());
        assert_eq!(topmost_at(&v, &[b], c), Some(0));
        // Unturned boxes behave as before.
        let flat = SourceBox::new([800.0, 400.0], [400.0, 200.0]);
        assert_eq!(topmost_at(&v, &[flat], outside), Some(0));
    }

    #[test]
    fn dragging_a_handle_of_a_turned_box_resizes_along_its_own_axis() {
        // Turned a quarter circle: the box's right side faces down on the canvas.
        let b = turned_box();
        let d = Drag::new(Grip::Handle(Handle::Right), [0.0, 0.0], b);
        let out = d.update([0.0, 50.0], [1920.0, 1080.0], 8.0, DragKeys::default());
        assert!((out.size[0] - 450.0).abs() < 1e-2 && out.size[1] == 200.0);
        assert_eq!(out.rotation, 90.0);
        // The opposite (left) side stays where it was on the canvas: before, the
        // box's left side was at canvas (1000, 300).
        let c = [
            out.position[0] + out.size[0] / 2.0,
            out.position[1] + out.size[1] / 2.0,
        ];
        let left = turn([c[0] - out.size[0] / 2.0, c[1]], c, 90.0);
        assert!((left[0] - 1000.0).abs() < 1e-2 && (left[1] - 300.0).abs() < 1e-2);
        // A sideways move of the pointer does not change a box turned like that.
        let same = d.update([50.0, 0.0], [1920.0, 1080.0], 8.0, DragKeys::default());
        assert_eq!(same.size, b.size);
    }

    #[test]
    fn moving_a_turned_box_keeps_its_rotation_and_flat_moves_are_unchanged() {
        let b = turned_box();
        let d = Drag::new(Grip::Move, [0.0, 0.0], b);
        let out = d.update([30.0, 20.0], [1920.0, 1080.0], 0.0, DragKeys::default());
        assert_eq!(out.position, [830.0, 420.0]);
        assert_eq!(out.rotation, 90.0);
    }

    #[test]
    fn moving_aligns_to_another_source_and_reports_the_line() {
        let other = [Rect {
            x: 1000.0,
            y: 600.0,
            w: 200.0,
            h: 100.0,
        }];
        let snap = Snap {
            canvas: CANVAS,
            dist: 8.0,
            targets: &other,
        };
        let b = SourceBox::new([100.0, 100.0], [300.0, 150.0]);
        let d = Drag::new(Grip::Move, [0.0, 0.0], b);
        // Left edge 1004 is 4 px from the other's left edge at 1000.
        let (out, hit) = d.update_aligned([904.0, 0.0], &snap, DragKeys::default());
        assert_eq!(out.position, [1000.0, 100.0]);
        assert!(!hit.is_empty());
        // Ctrl turns it off: no pull, no hit.
        let keys = DragKeys {
            no_snap: true,
            ..DragKeys::default()
        };
        let (out, hit) = d.update_aligned([904.0, 0.0], &snap, keys);
        assert_eq!(out.position, [1004.0, 100.0]);
        assert!(hit.is_empty());
    }

    #[test]
    fn resizing_aligns_an_edge_and_matches_a_size() {
        let other = [Rect {
            x: 1000.0,
            y: 600.0,
            w: 200.0,
            h: 100.0,
        }];
        let snap = Snap {
            canvas: CANVAS,
            dist: 8.0,
            targets: &other,
        };
        let b = SourceBox::new([100.0, 100.0], [300.0, 150.0]);
        let d = Drag::new(Grip::Handle(Handle::Right), [0.0, 0.0], b);
        // A width of 205 is within reach of the other source's width 200.
        let (out, _) = d.update_aligned([-95.0, 0.0], &snap, DragKeys::default());
        assert_eq!(out.size[0], 200.0);
        // Right edge reaching the other's left edge snaps to the line instead.
        let (out, hit) = d.update_aligned([597.0, 0.0], &snap, DragKeys::default());
        assert_eq!(out.position[0] + out.size[0], 1000.0);
        assert!(!hit.is_empty());
        // The old entry point is unchanged: the canvas only.
        let out = d.update([1523.0, 0.0], CANVAS, 8.0, DragKeys::default());
        assert_eq!(out.position[0] + out.size[0], 1920.0);
    }

    #[test]
    fn a_turned_box_moves_by_its_bounds_and_does_not_align_when_resized() {
        let b = turned_box();
        let bounds = b.bounds();
        let other = [Rect {
            x: 1500.0,
            y: 0.0,
            w: 100.0,
            h: 50.0,
        }];
        let snap = Snap {
            canvas: CANVAS,
            dist: 8.0,
            targets: &other,
        };
        let want = 1500.0 - bounds.w - bounds.x;
        let d = Drag::new(Grip::Move, [0.0, 0.0], b);
        let (out, hit) = d.update_aligned([want - 3.0, 0.0], &snap, DragKeys::default());
        assert!((out.bounds().x + out.bounds().w - 1500.0).abs() < 1e-2);
        assert_eq!(out.rotation, 90.0);
        assert!(!hit.is_empty());
        let r = Drag::new(Grip::Handle(Handle::Right), [0.0, 0.0], b);
        let (_, hit) = r.update_aligned([0.0, 50.0], &snap, DragKeys::default());
        assert!(hit.is_empty());
    }
}
