//! Appear and Disappear motions of timed show and the eye (ADR-0252 decisions 2 and 3).
//!
//! The studio keeps one [`ShowMotionRun`] per item while it moves; every layer build
//! re-applies them to the stateless layer list with [`show_motion_layers`]. A run is a
//! move of the item's "shown amount" `p` (0 hidden, 1 shown) from `p_from` to `p_to`,
//! so an exit interrupted by an enter goes back from where it is and never jumps.
//! `apply_recipe` is the one place that reads a motion's kind for drawing (decision 11);
//! `moving_slide_edge` only asks whether a replaced run is a slide.

use std::collections::BTreeMap;
use std::time::Duration;

use rbs_core::time::Timestamp;
use rbs_gpu::math::Affine2;
use rbs_gpu::node::{Fade, NodeLayer, Slide};
use rbs_scene::binder::BoundLayer;
use rbs_scene::model::{GroupId, ItemId, SceneId};
use rbs_scene::{
    SHOW_MOTION_FADE, SHOW_MOTION_SLIDE, SHOW_MOTION_ZOOM, SHOW_ZOOM_FROM, ShowMotion,
    SwipeDirection,
};

use crate::layers::gpu_easing;

/// One running Appear or Disappear of an item.
#[derive(Debug, Clone, PartialEq)]
pub struct ShowMotionRun {
    /// Master-clock time the motion starts.
    pub start: Timestamp,
    /// Shown amount at `start`, `0.0..=1.0`.
    pub p_from: f32,
    /// Shown amount at the end: 1 for an enter, 0 for an exit.
    pub p_to: f32,
    /// The motion being played.
    pub motion: ShowMotion,
    /// The canvas edge the hidden box sits beyond, for `"slide"`.
    pub hidden_edge: SwipeDirection,
    /// The group whose box the motion moves by (ADR-0272 decision 4), `None` for the
    /// item's own box.
    pub group: Option<(SceneId, GroupId)>,
}

/// Each group's motion box per run group, `[min_x, min_y, max_x, max_y]` in canvas
/// pixels (ADR-0272 decision 3). Empty while no run moves by a group.
pub type GroupBoxes = BTreeMap<(SceneId, GroupId), [f32; 4]>;

impl ShowMotionRun {
    /// An enter from `p_from`. `previous` is the run it replaces; when that is a slide
    /// still moving at `start`, the enter keeps its hidden edge so it goes back the way
    /// it came.
    pub fn enter(motion: &ShowMotion, start: Timestamp, previous: Option<&ShowMotionRun>) -> Self {
        Self {
            start,
            p_from: previous.map_or(0.0, |run| run.shown_at(start)),
            p_to: 1.0,
            hidden_edge: moving_slide_edge(previous, start).unwrap_or(opposite(motion.direction)),
            motion: motion.clone(),
            group: None,
        }
    }

    /// An exit from what `previous` shows at `start`, or from fully shown. It leaves past
    /// its own `direction` edge unless it interrupts a slide still moving at `start`.
    pub fn exit(motion: &ShowMotion, start: Timestamp, previous: Option<&ShowMotionRun>) -> Self {
        Self {
            start,
            p_from: previous.map_or(1.0, |run| run.shown_at(start)),
            p_to: 0.0,
            hidden_edge: moving_slide_edge(previous, start).unwrap_or(motion.direction),
            motion: motion.clone(),
            group: None,
        }
    }

    /// The same run moving by `group`'s box.
    pub fn in_group(self, group: Option<(SceneId, GroupId)>) -> Self {
        Self { group, ..self }
    }

    /// True for an Appear.
    pub fn entering(&self) -> bool {
        self.p_to > self.p_from
    }

    /// The motion's length: its duration scaled by the distance left to go.
    pub fn duration(&self) -> Duration {
        let full = Duration::from_millis(u64::from(self.motion.duration_ms));
        full.mul_f32((self.p_to - self.p_from).abs().clamp(0.0, 1.0))
    }

    /// When the motion ends.
    pub fn end(&self) -> Timestamp {
        self.start + self.duration()
    }

    /// The shown amount at `now`, eased.
    pub fn shown_at(&self, now: Timestamp) -> f32 {
        let duration = self.duration();
        if duration.is_zero() || now >= self.start + duration {
            return self.p_to;
        }
        let u = now.saturating_since(self.start).as_secs_f64() / duration.as_secs_f64();
        let w = gpu_easing(self.motion.easing).map(u);
        self.p_from + (self.p_to - self.p_from) * w
    }
}

/// The hidden edge of `previous` when it is a slide still moving at `start`. A finished
/// run, or a fade or zoom, says nothing about where the box should go: inheriting its
/// edge made every Disappear slide leave to the right after a finished Appear.
fn moving_slide_edge(previous: Option<&ShowMotionRun>, start: Timestamp) -> Option<SwipeDirection> {
    previous
        .filter(|run| run.motion.kind == SHOW_MOTION_SLIDE && start < run.end())
        .map(|run| run.hidden_edge)
}

/// The edge opposite `d`: an enter moving towards `d` comes from there.
fn opposite(d: SwipeDirection) -> SwipeDirection {
    match d {
        SwipeDirection::Left => SwipeDirection::Right,
        SwipeDirection::Right => SwipeDirection::Left,
        SwipeDirection::Up => SwipeDirection::Down,
        SwipeDirection::Down => SwipeDirection::Up,
        _ => SwipeDirection::Left,
    }
}

/// Canvas bounding box `[min_x, min_y, max_x, max_y]` of a layer's unit square.
fn layer_box(t: &rbs_scene::Affine2) -> [f32; 4] {
    let corners = [
        (t.tx, t.ty),
        (t.a + t.tx, t.b + t.ty),
        (t.c + t.tx, t.d + t.ty),
        (t.a + t.c + t.tx, t.b + t.d + t.ty),
    ];
    corners.iter().fold(
        [f32::MAX, f32::MAX, f32::MIN, f32::MIN],
        |[x0, y0, x1, y1], &(x, y)| [x0.min(x), y0.min(y), x1.max(x), y1.max(y)],
    )
}

fn union(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

/// The item a layer moves with: the first item on its path that has a run.
fn run_of<'a>(
    path: &[ItemId],
    runs: &'a BTreeMap<ItemId, ShowMotionRun>,
) -> Option<(ItemId, &'a ShowMotionRun)> {
    path.iter()
        .find_map(|id| runs.get(id).map(|run| (*id, run)))
}

/// What a shown amount does to one layer: the transform and opacity it is drawn with.
struct Hidden {
    /// The box moved past the edge or scaled down, `None` when the kind keeps the box.
    transform: Option<Affine2>,
    /// The kind fades.
    fades: bool,
}

/// The one host function that reads a motion's kind (ADR-0252 decisions 2 and 11):
/// how the hidden end of `run` draws a layer whose item spans `item_box` on a canvas
/// of `canvas` pixels.
fn apply_recipe(
    run: &ShowMotionRun,
    shown: Affine2,
    item_box: [f32; 4],
    canvas: [f32; 2],
) -> Hidden {
    if run.motion.is_cut() {
        return Hidden {
            transform: None,
            fades: false,
        };
    }
    match run.motion.kind.as_str() {
        SHOW_MOTION_FADE => Hidden {
            transform: None,
            fades: true,
        },
        SHOW_MOTION_SLIDE => {
            let [x0, y0, x1, y1] = item_box;
            let (dx, dy) = match run.hidden_edge {
                SwipeDirection::Left => (-x1, 0.0),
                SwipeDirection::Right => (canvas[0] - x0, 0.0),
                SwipeDirection::Up => (0.0, -y1),
                _ => (0.0, canvas[1] - y0),
            };
            Hidden {
                transform: Some(Affine2 {
                    tx: shown.tx + dx,
                    ty: shown.ty + dy,
                    ..shown
                }),
                fades: false,
            }
        }
        SHOW_MOTION_ZOOM => {
            let s = SHOW_ZOOM_FROM;
            let cx = (item_box[0] + item_box[2]) * 0.5;
            let cy = (item_box[1] + item_box[3]) * 0.5;
            Hidden {
                transform: Some(Affine2 {
                    a: shown.a * s,
                    b: shown.b * s,
                    c: shown.c * s,
                    d: shown.d * s,
                    tx: (shown.tx - cx) * s + cx,
                    ty: (shown.ty - cy) * s + cy,
                }),
                fades: true,
            }
        }
        _ => Hidden {
            transform: None,
            fades: false,
        },
    }
}

fn lerp_affine(hidden: Affine2, shown: Affine2, p: f32) -> Affine2 {
    let l = |h: f32, s: f32| h + (s - h) * p;
    Affine2 {
        a: l(hidden.a, shown.a),
        b: l(hidden.b, shown.b),
        c: l(hidden.c, shown.c),
        d: l(hidden.d, shown.d),
        tx: l(hidden.tx, shown.tx),
        ty: l(hidden.ty, shown.ty),
    }
}

fn gpu_affine(t: rbs_scene::Affine2) -> Affine2 {
    Affine2 {
        a: t.a,
        b: t.b,
        c: t.c,
        d: t.d,
        tx: t.tx,
        ty: t.ty,
    }
}

fn scene_affine(t: Affine2) -> rbs_scene::Affine2 {
    rbs_scene::Affine2::new(t.a, t.b, t.c, t.d, t.tx, t.ty)
}

/// Each run item's canvas box: the union over every layer (path, transform) on its
/// path, or its group's box when the run moves by a group that has one.
fn item_boxes<'a>(
    layers: impl Iterator<Item = (&'a [ItemId], &'a rbs_scene::Affine2)>,
    runs: &BTreeMap<ItemId, ShowMotionRun>,
    groups: &GroupBoxes,
) -> BTreeMap<ItemId, [f32; 4]> {
    let mut boxes = BTreeMap::new();
    for (path, transform) in layers {
        if let Some((item, _)) = run_of(path, runs) {
            let b = layer_box(transform);
            boxes
                .entry(item)
                .and_modify(|old| *old = union(*old, b))
                .or_insert(b);
        }
    }
    if !groups.is_empty() {
        for (item, run) in runs {
            if let Some(b) = run.group.and_then(|g| groups.get(&g)) {
                boxes.insert(*item, *b);
            }
        }
    }
    boxes
}

/// Applies the run on `path` (if any) to one compositor layer.
fn apply_one(
    out: &mut NodeLayer,
    path: &[ItemId],
    boxes: &BTreeMap<ItemId, [f32; 4]>,
    runs: &BTreeMap<ItemId, ShowMotionRun>,
    canvas: [f32; 2],
    now: Timestamp,
) {
    let Some((item, run)) = run_of(path, runs) else {
        return;
    };
    let Some(item_box) = boxes.get(&item).copied() else {
        return;
    };
    let shown = out.transform;
    let hidden = apply_recipe(run, shown, item_box, canvas);
    let opacity = out.opacity;
    let finished = now >= run.end();
    if let Some(h) = hidden.transform {
        out.transform = lerp_affine(h, shown, run.p_to);
        out.slide = (!finished).then(|| Slide {
            from: lerp_affine(h, shown, run.p_from),
            start: run.start,
            duration: run.duration(),
            easing: gpu_easing(run.motion.easing),
            from_crop: None,
        });
    }
    if hidden.fades {
        out.opacity = opacity * run.p_to;
        out.fade = (!finished).then(|| Fade {
            from: opacity * run.p_from,
            start: run.start,
            duration: run.duration(),
            easing: gpu_easing(run.motion.easing),
        });
    }
}

/// The box and opacity a layer on `path` is drawn with at `now`.
fn freeze_one(
    transform: &mut rbs_scene::Affine2,
    opacity: &mut f32,
    path: &[ItemId],
    boxes: &BTreeMap<ItemId, [f32; 4]>,
    runs: &BTreeMap<ItemId, ShowMotionRun>,
    canvas: [f32; 2],
    now: Timestamp,
) {
    let Some((item, run)) = run_of(path, runs) else {
        return;
    };
    let Some(item_box) = boxes.get(&item).copied() else {
        return;
    };
    let shown = gpu_affine(*transform);
    let hidden = apply_recipe(run, shown, item_box, canvas);
    let p = run.shown_at(now);
    if let Some(h) = hidden.transform {
        *transform = scene_affine(lerp_affine(h, shown, p));
    }
    if hidden.fades {
        *opacity *= p;
    }
}

/// Applies the running show motions to `layers` (the compositor list built from
/// `current`). A finished enter draws as is; a finished exit draws hidden until its cue
/// ends. An empty `runs` returns `layers` untouched (P13). A layer the glide or a
/// transition already moves is given the show motion instead (decision 6 ends a show
/// motion when those start, so both rarely meet).
pub fn show_motion_layers(
    mut layers: Vec<NodeLayer>,
    current: &[BoundLayer],
    runs: &BTreeMap<ItemId, ShowMotionRun>,
    groups: &GroupBoxes,
    canvas: [f32; 2],
    now: Timestamp,
) -> Vec<NodeLayer> {
    if runs.is_empty() {
        return layers;
    }
    let boxes = item_boxes(
        current.iter().map(|l| (l.path.as_slice(), &l.transform)),
        runs,
        groups,
    );
    for out in &mut layers {
        if let Some(layer) = current.iter().find(|l| l.producer == out.producer) {
            apply_one(out, &layer.path, &boxes, runs, canvas, now);
        }
    }
    layers
}

/// Freezes running show motions into `layers` at `now`: each layer under a run takes
/// the box and opacity it is drawn with at that instant (ADR-0252 decision 6). A scene
/// change glides from these values and the runs end.
pub fn freeze_show_motions(
    layers: &mut [BoundLayer],
    runs: &BTreeMap<ItemId, ShowMotionRun>,
    groups: &GroupBoxes,
    canvas: [f32; 2],
    now: Timestamp,
) {
    if runs.is_empty() {
        return;
    }
    let boxes = item_boxes(
        layers.iter().map(|l| (l.path.as_slice(), &l.transform)),
        runs,
        groups,
    );
    for layer in layers.iter_mut() {
        freeze_one(
            &mut layer.transform,
            &mut layer.opacity,
            &layer.path,
            &boxes,
            runs,
            canvas,
            now,
        );
    }
}

#[cfg(test)]
#[path = "show_motion_tests.rs"]
mod tests;
