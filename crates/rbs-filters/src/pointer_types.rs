//! The built-in pointer filter types (ADR-0165 decision 3; spec `video-filters.md`,
//! "Pointer types"): click rings and the pointer halo. Both declare
//! [`Needs::POINTER`] and draw from the effect buffer.

use std::borrow::Cow;
use std::time::Duration;

use rbs_graph::node::NodeTypeId;
use rbs_input::Button;

use crate::pointer::{Click, Effect, EffectState, Effects, Needs, PointerView, STILL};
use crate::types::{Field, FilterType, Pass, PassSource, Scale, Uniforms, Values};

/// Type id of click rings.
pub const CLICK_RINGS: &str = "org.rbs.filter.click-rings";
/// Type id of the pointer halo.
pub const POINTER_HALO: &str = "org.rbs.filter.pointer-halo";
/// Type id of pointer zoom (ADR-0202).
pub const POINTER_ZOOM: &str = "org.rbs.filter.pointer-zoom";

/// Linear value of an sRGB-encoded 8-bit channel.
fn linear(c: u8) -> f32 {
    let e = f32::from(c) / 255.0;
    if e <= 0.040_45 {
        e / 12.92
    } else {
        ((e + 0.055) / 1.055).powf(2.4)
    }
}

/// Linear rgb and straight alpha of an sRGB colour.
fn linear_rgba(c: [u8; 4]) -> [f32; 4] {
    [
        linear(c[0]),
        linear(c[1]),
        linear(c[2]),
        f32::from(c[3]) / 255.0,
    ]
}

/// Whether a click has started on this tick: its time is at or before the frame's, so
/// the ring does not run ahead of the captured cursor, or the screen is still (no new
/// frame for `STILL`), so it does not wait for the screen to change (ADR-0165, "Time").
fn started(click: &Click, view: &PointerView<'_>) -> bool {
    click.time <= view.now
        && (click.time <= view.frame_time || view.now.saturating_since(view.frame_time) > STILL)
}

/// Click rings: a ring grows and fades out from each click.
#[derive(Debug, Clone, Copy, Default)]
pub struct ClickRings;

const BUTTONS: [(&str, &str); 3] = [
    ("all", "All buttons"),
    ("left_right", "Left and right"),
    ("left", "Left only"),
];
static RING_FIELDS: [Field; 7] = [
    Field::color("left_color", "Left button", [255, 196, 0, 255]),
    Field::color("right_color", "Right button", [0, 160, 255, 255]),
    Field::color("middle_color", "Other buttons", [190, 90, 255, 255]),
    Field::number("width", "Ring size", 1.0, 16.0, 4.0, 1.0, "px")
        .with_help("How thick the ring's line is."),
    Field::number("radius", "Ring radius", 4.0, 200.0, 36.0, 1.0, "px")
        .with_help("How far the ring grows from the click."),
    Field::number("duration", "Duration", 0.1, 3.0, 0.6, 0.05, "s")
        .with_help("How long a ring stays before it has faded out."),
    Field::choice("buttons", "Show for", &BUTTONS, "all"),
];
static RING_PASSES: [Pass; 1] = [Pass {
    shader: Cow::Borrowed(include_str!("shaders/click_rings.wgsl")),
    target: Scale::Full,
    source: PassSource::Input,
}];

impl ClickRings {
    /// The colour field of `button`, or `None` when `buttons` (the choice) hides it.
    fn color_field(button: Button, buttons: u8) -> Option<usize> {
        match (button, buttons) {
            (Button::Left, _) => Some(0),
            (Button::Right, 0 | 1) => Some(1),
            (_, 0) => Some(2),
            _ => None,
        }
    }
}

impl FilterType for ClickRings {
    fn type_id(&self) -> NodeTypeId {
        NodeTypeId::new_static(CLICK_RINGS)
    }
    fn name(&self) -> &str {
        "Click rings"
    }
    fn fields(&self) -> &[Field] {
        &RING_FIELDS
    }
    fn passes(&self) -> &[Pass] {
        &RING_PASSES
    }
    fn uniforms(&self, values: &Values, _input: [u32; 2], out: &mut [Uniforms]) {
        let Some(u) = out.first_mut() else { return };
        u.0[0] = [values.number(3), 0.0, 0.0, 0.0];
    }
    fn needs(&self) -> Needs {
        Needs::POINTER
    }
    fn effects(&self, values: &Values, view: &PointerView<'_>, out: &mut Effects) {
        let width = values.number(3);
        let radius = values.number(4);
        let life = Duration::from_secs_f32(values.number(5).max(0.01));
        let buttons = values.choice(6);
        // Newest last, so with more live clicks than slots the oldest are left out.
        let skip = view
            .clicks
            .len()
            .saturating_sub(crate::pointer::MAX_EFFECTS);
        for click in &view.clicks[skip..] {
            if !started(click, view) {
                continue;
            }
            let age = view.now.saturating_since(click.time);
            if age >= life {
                continue;
            }
            let Some(field) = Self::color_field(click.button, buttons) else {
                continue;
            };
            let t = age.as_secs_f32() / life.as_secs_f32();
            let grow = 1.0 - (1.0 - t) * (1.0 - t);
            let [r, g, b, a] = linear_rgba(values.color(field));
            out.push(Effect([
                [
                    click.at[0],
                    click.at[1],
                    (radius * grow).max(width * 0.5),
                    a * (1.0 - t),
                ],
                [r, g, b, 0.0],
            ]));
        }
    }
}

/// Pointer halo: a circle that follows the pointer, or a red laser dot (`style`), with
/// optional dimming outside a spotlight.
#[derive(Debug, Clone, Copy, Default)]
pub struct PointerHalo;

const STYLES: [(&str, &str); 2] = [("halo", "Halo"), ("laser", "Laser")];
static HALO_FIELDS: [Field; 6] = [
    Field::number("size", "Size", 8.0, 200.0, 40.0, 1.0, "px").with_help("The circle's radius."),
    Field::color("color", "Colour", [255, 220, 0, 96]),
    Field::toggle("spotlight", "Spotlight", false)
        .with_help("Darkens the picture outside a circle around the pointer."),
    Field::number("dim", "Dimming", 0.0, 1.0, 0.5, 0.01, ""),
    Field::number(
        "spot_radius",
        "Spotlight radius",
        20.0,
        600.0,
        160.0,
        1.0,
        "px",
    ),
    // Last, so saved values keep their places; the editor shows it after them.
    Field::choice("style", "Look", &STYLES, "halo")
        .with_help("Laser: a red dot. Turn off Show the cursor below so only the dot shows."),
];
static HALO_PASSES: [Pass; 1] = [Pass {
    shader: Cow::Borrowed(include_str!("shaders/pointer_halo.wgsl")),
    target: Scale::Full,
    source: PassSource::Input,
}];

impl FilterType for PointerHalo {
    fn type_id(&self) -> NodeTypeId {
        NodeTypeId::new_static(POINTER_HALO)
    }
    fn name(&self) -> &str {
        "Pointer halo"
    }
    fn fields(&self) -> &[Field] {
        &HALO_FIELDS
    }
    fn passes(&self) -> &[Pass] {
        &HALO_PASSES
    }
    fn uniforms(&self, values: &Values, _input: [u32; 2], out: &mut [Uniforms]) {
        let Some(u) = out.first_mut() else { return };
        let dim = if values.toggle(2) {
            values.number(3)
        } else {
            0.0
        };
        let laser = if values.choice(5) == 1 { 1.0 } else { 0.0 };
        u.0[0] = [values.number(0), dim, values.number(4), laser];
        u.0[1] = linear_rgba(values.color(1));
    }
    fn needs(&self) -> Needs {
        Needs::POINTER
    }
    fn effects(&self, _values: &Values, view: &PointerView<'_>, out: &mut Effects) {
        if let Some([x, y]) = view.pointer {
            out.push(Effect([[x, y, 0.0, 0.0], [0.0; 4]]));
        }
    }
}

/// Pointer zoom (ADR-0202): zooms in on the picture and the view glides after the
/// pointer. The motion is pure maths in [`ZoomMotion`]; the pass draws the view.
#[derive(Debug, Clone, Copy, Default)]
pub struct PointerZoom;

static ZOOM_FIELDS: [Field; 5] = [
    Field::toggle("zoomed", "Zoomed in", false)
        .live()
        .with_help("Zooms in on the picture. Bind a shortcut to flip it while you work."),
    Field::number("zoom", "Zoom", 1.25, 4.0, 2.0, 0.05, "×"),
    Field::number("follow_time", "Follow delay", 0.05, 2.0, 0.35, 0.05, "s")
        .with_help("How long the view takes to catch up with the pointer. Longer is calmer."),
    Field::number("dead_zone", "Free area", 0.0, 80.0, 30.0, 1.0, "%")
        .with_help("The part of the view where the pointer can move without moving the view."),
    Field::number("zoom_time", "Zoom in/out time", 0.0, 2.0, 0.4, 0.05, "s"),
];
static ZOOM_PASSES: [Pass; 1] = [Pass {
    shader: Cow::Borrowed(include_str!("shaders/pointer_zoom.wgsl")),
    target: Scale::Full,
    source: PassSource::Input,
}];

/// Indices into the 16-float [`EffectState`] of pointer zoom.
mod slot {
    /// Zoom progress `p` in 0..1.
    pub const P: usize = 0;
    /// View centre `c` (x, y) in picture pixels.
    pub const C: usize = 1;
    /// Target `t` (x, y).
    pub const T: usize = 3;
    /// Velocity of `c` (x, y).
    pub const V: usize = 5;
    /// 1 while `p` has left 0 and `c`, `t` are set.
    pub const ACTIVE: usize = 7;
}

/// `c` and `t` closer than this (pixels) and slower than this (pixels per second) are
/// snapped together, so a still pointer ends in bytes that no longer change.
const SETTLE: f32 = 1.0 / 64.0;

fn smoothstep(p: f32) -> f32 {
    p * p * (3.0 - 2.0 * p)
}

/// Settings of one tick of [`ZoomMotion::step`].
#[derive(Debug, Clone, Copy)]
pub struct ZoomSettings {
    /// Zoomed in (the live toggle).
    pub zoomed: bool,
    /// Zoom factor at rest, 1.25..4.
    pub zoom: f32,
    /// Seconds the spring takes to catch up.
    pub follow_time: f32,
    /// Free area in 0..1 of the view.
    pub dead_zone: f32,
    /// Seconds to zoom in or out.
    pub zoom_time: f32,
}

/// The motion of pointer zoom: pure, no allocation (ADR-0202 decision 2).
pub struct ZoomMotion;

impl ZoomMotion {
    /// Advances `state` by `dt` seconds for a picture of `size` and the pointer `pointer`
    /// (picture pixels; `None` when unknown). Returns the view `[x, y, width, height]`
    /// and the scale, or `None` while the scale is 1 (no effect, the input passes).
    pub fn step(
        state: &mut EffectState,
        s: &ZoomSettings,
        size: [u32; 2],
        pointer: Option<[f32; 2]>,
        dt: f32,
    ) -> Option<([f32; 4], f32)> {
        #[allow(clippy::cast_precision_loss)] // Picture sizes fit f32.
        let area = [0.0, 0.0, size[0] as f32, size[1] as f32];
        Self::step_in(state, s, area, pointer, dt)
    }

    /// [`step`](Self::step) for the part `area` (`[x, y, width, height]`, picture
    /// pixels) of the picture: the pointer is read relative to it, the view stays inside
    /// it and is returned in picture pixels. The source's region is that part (the
    /// compositor shows only it), so the zoom works on what is on screen (owner test,
    /// 2026-11-28).
    pub fn step_in(
        state: &mut EffectState,
        s: &ZoomSettings,
        area: [f32; 4],
        pointer: Option<[f32; 2]>,
        dt: f32,
    ) -> Option<([f32; 4], f32)> {
        let (w, h) = (area[2], area[3]);
        if w < 1.0 || h < 1.0 {
            return None;
        }
        let pointer = pointer.map(|[x, y]| [x - area[0], y - area[1]]);
        // Zoom level: progress towards 1 while zoomed, towards 0 while not.
        let goal = if s.zoomed { 1.0 } else { 0.0 };
        let p = &mut state[slot::P];
        if s.zoom_time <= 0.0 {
            *p = goal;
        } else {
            let step = dt / s.zoom_time;
            if goal > *p {
                *p = (*p + step).min(1.0);
            } else if goal < *p {
                *p = (*p - step).max(0.0);
            }
        }
        let p = *p;
        if p <= 0.0 {
            state[slot::ACTIVE] = 0.0;
            return None;
        }
        if state[slot::ACTIVE] < 0.5 {
            let at = pointer.unwrap_or([w * 0.5, h * 0.5]);
            state[slot::C..slot::C + 2].copy_from_slice(&at);
            state[slot::T..slot::T + 2].copy_from_slice(&at);
            state[slot::V..slot::V + 2].fill(0.0);
            state[slot::ACTIVE] = 1.0;
        }
        let scale = if p >= 1.0 {
            s.zoom
        } else {
            1.0 + (s.zoom - 1.0) * smoothstep(p)
        };
        let view = [w / scale, h / scale];
        let lo = [view[0] * 0.5, view[1] * 0.5];
        let hi = [w - lo[0], h - lo[1]];
        for axis in 0..2 {
            let (t, c, v) = (slot::T + axis, slot::C + axis, slot::V + axis);
            // Target: moves only as far as needed to keep the pointer in the free area.
            if let Some(at) = pointer {
                let half = s.dead_zone * view[axis] * 0.5;
                if at[axis] > state[t] + half {
                    state[t] = at[axis] - half;
                } else if at[axis] < state[t] - half {
                    state[t] = at[axis] + half;
                }
            }
            state[t] = state[t].clamp(lo[axis], hi[axis]);
            // Critically damped spring, exact closed form (stable for any `dt`).
            let omega = 1.0 / s.follow_time.max(0.001);
            let e0 = state[c] - state[t];
            let j = state[v] + omega * e0;
            let decay = (-omega * dt).exp();
            let e = (e0 + j * dt) * decay;
            state[v] = (state[v] - omega * j * dt) * decay;
            state[c] = state[t] + e;
            if state[c] < lo[axis] || state[c] > hi[axis] {
                state[c] = state[c].clamp(lo[axis], hi[axis]);
                state[v] = 0.0;
            }
        }
        let dx = state[slot::C] - state[slot::T];
        let dy = state[slot::C + 1] - state[slot::T + 1];
        let speed = state[slot::V].hypot(state[slot::V + 1]);
        if dx.hypot(dy) < SETTLE && speed < SETTLE {
            state[slot::C] = state[slot::T];
            state[slot::C + 1] = state[slot::T + 1];
            state[slot::V] = 0.0;
            state[slot::V + 1] = 0.0;
        }
        (scale > 1.0).then(|| {
            (
                [
                    area[0] + state[slot::C] - lo[0],
                    area[1] + state[slot::C + 1] - lo[1],
                    view[0],
                    view[1],
                ],
                scale,
            )
        })
    }
}

impl FilterType for PointerZoom {
    fn type_id(&self) -> NodeTypeId {
        NodeTypeId::new_static(POINTER_ZOOM)
    }
    fn name(&self) -> &str {
        "Pointer zoom"
    }
    fn fields(&self) -> &[Field] {
        &ZOOM_FIELDS
    }
    fn passes(&self) -> &[Pass] {
        &ZOOM_PASSES
    }
    fn uniforms(&self, _values: &Values, _input: [u32; 2], _out: &mut [Uniforms]) {}
    fn needs(&self) -> Needs {
        Needs::POINTER
    }
    fn moves_pixels(&self) -> bool {
        true
    }
    fn effects(&self, values: &Values, view: &PointerView<'_>, out: &mut Effects) {
        // Without node state there is no motion: a fresh state each call.
        self.effects_with_state(values, view, &mut [0.0; 16], out);
    }
    fn effects_with_state(
        &self,
        values: &Values,
        view: &PointerView<'_>,
        state: &mut EffectState,
        out: &mut Effects,
    ) {
        let settings = ZoomSettings {
            zoomed: values.toggle(0),
            zoom: values.number(1),
            follow_time: values.number(2),
            dead_zone: values.number(3) / 100.0,
            zoom_time: values.number(4),
        };
        if let Some((rect, scale)) =
            ZoomMotion::step_in(state, &settings, view.visible, view.nearest, view.dt)
        {
            // The shader needs the area's origin; its size is the view's times `scale`.
            out.push(Effect([
                rect,
                [scale, view.visible[0], view.visible[1], 0.0],
            ]));
        }
    }
}

#[cfg(test)]
mod tests {
    use rbs_core::time::Timestamp;

    use super::*;

    const MS: u64 = 1_000_000;

    fn click(ms: u64, button: Button) -> Click {
        Click {
            time: Timestamp::from_nanos(ms * MS),
            at: [10.0, 20.0],
            button,
        }
    }

    fn view(now_ms: u64, frame_ms: u64, clicks: &[Click]) -> PointerView<'_> {
        PointerView::new(
            Timestamp::from_nanos(now_ms * MS),
            Timestamp::from_nanos(frame_ms * MS),
            [64, 64],
            Some([5.0, 6.0]),
            clicks,
        )
    }

    fn rings(values: &Values, view: &PointerView<'_>) -> Effects {
        let mut out = Effects::default();
        ClickRings.effects(values, view, &mut out);
        out
    }

    #[test]
    fn a_ring_grows_fades_and_dies_after_its_duration() {
        let v = Values::defaults(&ClickRings as &dyn FilterType);
        let clicks = [click(100, Button::Left)];
        let early = rings(&v, &view(110, 110, &clicks));
        let late = rings(&v, &view(600, 600, &clicks));
        let [e, l] = [early.as_slice()[0].0[0], late.as_slice()[0].0[0]];
        assert!(l[2] > e[2], "grows: {} then {}", e[2], l[2]);
        assert!(l[3] < e[3], "fades: {} then {}", e[3], l[3]);
        assert!(rings(&v, &view(710, 710, &clicks)).is_empty(), "past 0.6 s");
    }

    #[test]
    fn a_ring_waits_for_the_frame_unless_the_screen_is_still() {
        let v = Values::defaults(&ClickRings as &dyn FilterType);
        let clicks = [click(100, Button::Left)];
        assert!(
            rings(&v, &view(110, 90, &clicks)).is_empty(),
            "ahead of the frame"
        );
        assert_eq!(rings(&v, &view(160, 90, &clicks)).len(), 1, "still screen");
        assert!(
            rings(&v, &view(90, 90, &clicks)).is_empty(),
            "in the future"
        );
    }

    #[test]
    fn buttons_pick_their_colour_and_the_choice_hides_some() {
        let all = Values::defaults(&ClickRings as &dyn FilterType);
        let clicks = [
            click(100, Button::Left),
            click(100, Button::Right),
            click(100, Button::Middle),
        ];
        let fx = rings(&all, &view(110, 110, &clicks));
        assert_eq!(fx.len(), 3);
        let right = linear_rgba([0, 160, 255, 255]);
        assert_eq!(fx.as_slice()[1].0[1][..3], right[..3]);
        let left = all
            .with(
                &ClickRings as &dyn FilterType,
                [("buttons", rbs_params::Value::Choice(2))],
            )
            .unwrap_or(all);
        assert_eq!(rings(&left, &view(110, 110, &clicks)).len(), 1);
    }

    #[test]
    fn the_halo_follows_the_pointer_and_is_gone_without_one() {
        let v = Values::defaults(&PointerHalo as &dyn FilterType);
        let mut out = Effects::default();
        PointerHalo.effects(&v, &view(10, 10, &[]), &mut out);
        assert_eq!(out.as_slice()[0].0[0][..2], [5.0, 6.0]);
        let mut gone = Effects::default();
        let mut none = view(10, 10, &[]);
        none.pointer = None;
        PointerHalo.effects(&v, &none, &mut gone);
        assert!(gone.is_empty());
    }

    #[test]
    fn the_laser_is_a_style_of_the_halo() {
        let ty = &PointerHalo as &dyn FilterType;
        let halo = Values::defaults(ty);
        let mut u = [Uniforms::default()];
        PointerHalo.uniforms(&halo, [64, 64], &mut u);
        assert_eq!(u[0].0[0][3], 0.0, "a halo by default");
        let laser = halo
            .with(ty, [("style", rbs_params::Value::Choice(1))])
            .unwrap_or(halo);
        PointerHalo.uniforms(&laser, [64, 64], &mut u);
        assert_eq!(u[0].0[0][3], 1.0);
    }

    fn zoom_settings() -> ZoomSettings {
        ZoomSettings {
            zoomed: true,
            zoom: 2.0,
            follow_time: 0.35,
            dead_zone: 0.3,
            zoom_time: 0.4,
        }
    }

    const PIC: [u32; 2] = [1920, 1080];

    fn run(
        state: &mut EffectState,
        s: &ZoomSettings,
        at: Option<[f32; 2]>,
        ticks: usize,
    ) -> Option<([f32; 4], f32)> {
        let mut last = None;
        for _ in 0..ticks {
            last = ZoomMotion::step(state, s, PIC, at, 1.0 / 60.0);
        }
        last
    }

    #[test]
    fn zoom_is_exact_at_both_ends_and_passes_the_input_when_out() {
        let mut st = [0.0; 16];
        let s = zoom_settings();
        assert!(run(&mut st, &s, Some([960.0, 540.0]), 5).is_some_and(|(_, k)| k > 1.0));
        let (rect, k) = run(&mut st, &s, Some([960.0, 540.0]), 60).expect("zoomed in");
        assert_eq!(k, 2.0, "exactly the zoom once p reached 1");
        assert_eq!([rect[2], rect[3]], [960.0, 540.0]);
        let out = ZoomSettings { zoomed: false, ..s };
        assert!(run(&mut st, &out, Some([960.0, 540.0]), 60).is_none());
        assert_eq!(st[0], 0.0, "p is exactly 0 again");
    }

    #[test]
    fn a_still_pointer_ends_in_bytes_that_no_longer_change() {
        let mut st = [0.0; 16];
        let s = zoom_settings();
        run(&mut st, &s, Some([300.0, 200.0]), 10);
        // The pointer jumps away, then rests: the view must settle exactly.
        let mut settled_at = None;
        let mut prev = None;
        for i in 0..2000 {
            let now = ZoomMotion::step(&mut st, &s, PIC, Some([1500.0, 800.0]), 1.0 / 60.0);
            if now == prev && now.is_some() {
                settled_at = Some(i);
                break;
            }
            prev = now;
        }
        let at = settled_at.expect("settles within 2000 ticks");
        assert!(at < 600, "settled after {at} ticks");
        let again = ZoomMotion::step(&mut st, &s, PIC, Some([1500.0, 800.0]), 1.0 / 60.0);
        assert_eq!(again, prev, "stays settled");
    }

    #[test]
    fn the_view_never_leaves_the_picture_and_the_pointer_in_the_free_area_does_not_move_it() {
        let mut st = [0.0; 16];
        let s = zoom_settings();
        for at in [
            [0.0, 0.0],
            [1919.0, 1079.0],
            [960.0, 540.0],
            [5000.0, -40.0],
        ] {
            let (r, _) = run(&mut st, &s, Some(at), 300).expect("zoomed");
            assert!(r[0] >= -1e-3 && r[1] >= -1e-3, "{r:?}");
            assert!(
                r[0] + r[2] <= 1920.0 + 1e-3 && r[1] + r[3] <= 1080.0 + 1e-3,
                "{r:?}"
            );
        }
        // Pointer inside the free area of the settled view: the target stays.
        let mut st = [0.0; 16];
        run(&mut st, &s, Some([960.0, 540.0]), 120);
        let before = (st[3], st[4]);
        run(&mut st, &s, Some([960.0 + 100.0, 540.0 - 60.0]), 120);
        assert_eq!((st[3], st[4]), before);
        // Outside it: the target moves just far enough to bring the pointer to the edge.
        run(&mut st, &s, Some([960.0 + 400.0, 540.0]), 5);
        assert!(
            (st[3] - (1360.0 - 0.3 * 960.0 * 0.5)).abs() < 1e-3,
            "{}",
            st[3]
        );
    }

    #[test]
    fn the_spring_does_not_overshoot_and_a_flip_mid_ease_reverses_from_the_current_level() {
        let mut st = [0.0; 16];
        let s = ZoomSettings {
            zoom_time: 1.0,
            ..zoom_settings()
        };
        run(&mut st, &s, Some([400.0, 300.0]), 120);
        let mut worst = 0.0f32;
        for _ in 0..300 {
            ZoomMotion::step(&mut st, &s, PIC, Some([1400.0, 700.0]), 1.0 / 60.0);
            worst = worst.max(st[1] - st[3]);
        }
        assert!(worst <= 1e-3, "c ran past t by {worst}");
        let mut st = [0.0; 16];
        run(&mut st, &s, None, 30);
        let half = st[0];
        assert!(half > 0.0 && half < 1.0);
        let out = ZoomSettings { zoomed: false, ..s };
        ZoomMotion::step(&mut st, &out, PIC, None, 1.0 / 60.0);
        assert!(st[0] < half, "reverses from where it was");
    }

    #[test]
    fn no_pointer_zooms_on_the_centre_and_a_huge_step_is_stable() {
        let mut st = [0.0; 16];
        let s = zoom_settings();
        let (r, _) = run(&mut st, &s, None, 120).expect("zoomed");
        assert_eq!([r[0] + r[2] / 2.0, r[1] + r[3] / 2.0], [960.0, 540.0]);
        let (r, _) = ZoomMotion::step(&mut st, &s, PIC, Some([100.0, 100.0]), 0.1).expect("zoomed");
        assert!(r.iter().all(|v| v.is_finite()));
        let instant = ZoomSettings {
            zoom_time: 0.0,
            ..s
        };
        let mut st = [0.0; 16];
        assert_eq!(
            ZoomMotion::step(&mut st, &instant, PIC, None, 0.0).map(|r| r.1),
            Some(2.0)
        );
    }

    #[test]
    fn the_zoom_type_is_a_pointer_type_that_moves_pixels_and_forwards_through_the_catalogue() {
        let ty = &PointerZoom as &dyn FilterType;
        assert!(ty.needs().contains(Needs::POINTER) && ty.moves_pixels());
        assert!(!(&ClickRings as &dyn FilterType).moves_pixels());
        assert!(ty.fields()[0].live, "the zoomed toggle is live");
        let owned: std::sync::Arc<dyn FilterType> =
            std::sync::Arc::new(crate::registry().find(POINTER_ZOOM).expect("registered"));
        assert!(owned.moves_pixels(), "forwarded, not the default");
        // `effects_with_state` is forwarded too: a zoomed value draws one effect.
        let v = Values::defaults(ty)
            .with(
                ty,
                [
                    ("zoomed", rbs_params::Value::Toggle(true)),
                    ("zoom_time", rbs_params::Value::Number(0.0)),
                ],
            )
            .expect("values");
        let mut out = Effects::default();
        let mut state = [0.0; 16];
        owned.effects_with_state(&v, &view(10, 10, &[]), &mut state, &mut out);
        assert_eq!(out.len(), 1, "forwarded effects_with_state");
        assert_eq!(out.as_slice()[0].0[1][0], 2.0);
    }

    #[test]
    fn the_types_pass_the_type_checks() {
        for ty in [&ClickRings as &dyn FilterType, &PointerHalo, &PointerZoom] {
            let problems = crate::conformance::check_type(ty);
            assert!(problems.is_empty(), "{}: {problems:?}", ty.name());
        }
    }
}
