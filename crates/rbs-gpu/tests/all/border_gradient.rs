//! A border's two-colour gradient (ADR-0214): sRGB lerp across the whole box, the angle's
//! axis, and the start colour alone until the device has the gradient pipelines.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use crate::common;
use crate::common::{assert_close, at, solid};
use rbs_core::time::Timestamp;
use rbs_gpu::{
    CanvasDesc, Compositor, Layer, LayerMotion, LayerShape, LayerStyle, TextureDesc, TexturePool,
    readback,
};

const W: u32 = 64;
const H: u32 = 64;
const TOL: f32 = 0.03;
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

fn render(angle: f32, prepare: bool) -> Option<Vec<[f32; 4]>> {
    render_style(
        LayerStyle::new(LayerShape::Box, 8.0, RED, [64.0, 64.0]).with_gradient(RED, BLUE, angle),
        prepare,
    )
}

fn render_style(style: LayerStyle, prepare: bool) -> Option<Vec<[f32; 4]>> {
    let ctx = common::gpu()?;
    if prepare {
        ctx.prepare_gradients(false);
    }
    let mut pool = TexturePool::new();
    let mut comp = Compositor::new(
        ctx,
        CanvasDesc {
            width: W,
            height: H,
        },
        8,
    )
    .unwrap();
    let target = pool.acquire(ctx, &TextureDesc::canvas(W, H)).unwrap();
    let picture = solid(ctx, &mut pool, 4, 4, [0.0, 1.0, 0.0, 1.0]);
    let mut layer = Layer::new(picture, 0.0, 0.0, 64.0, 64.0);
    layer.style = style;
    comp.render(ctx, &pool, &[layer], target).unwrap();
    Some(readback::read_rgba16f(ctx, &pool, target).unwrap())
}

/// Linear light of an sRGB mix of red and blue at `t`, premultiplied (opaque).
fn mix(t: f32) -> [f32; 4] {
    let lin = |c: f32| {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    [lin(1.0 - t), 0.0, lin(t), 1.0]
}

#[test]
fn ninety_degrees_runs_left_to_right_across_the_whole_box() {
    let Some(px) = render(90.0, true) else { return };
    assert_close(at(&px, W, 1, 32), mix(0.02), TOL);
    assert_close(at(&px, W, 62, 32), mix(0.98), TOL);
    // The same column position on the top border has the same colour: the gradient runs
    // across the box, not along the border.
    assert_close(at(&px, W, 32, 2), mix(0.5), TOL);
    assert_close(at(&px, W, 32, 61), mix(0.5), TOL);
    // The picture inside is not touched.
    assert_close(at(&px, W, 32, 32), [0.0, 1.0, 0.0, 1.0], TOL);
}

#[test]
fn zero_degrees_runs_top_to_bottom() {
    let Some(px) = render(0.0, true) else { return };
    assert_close(at(&px, W, 32, 1), mix(0.02), TOL);
    assert_close(at(&px, W, 32, 62), mix(0.98), TOL);
    assert_close(at(&px, W, 2, 32), mix(0.5), TOL);
}

#[test]
fn the_midpoint_matches_the_colour_source_lerp() {
    // The colour source lerps in sRGB with straight alpha; red to blue at t = 0.5 is
    // (127.5, 0, 127.5) in sRGB, which is `mix(0.5)` in linear light.
    let Some(px) = render(90.0, true) else { return };
    let centre = at(&px, W, 32, 2);
    assert_close(centre, mix(0.5), TOL);
}

#[test]
fn without_the_pipelines_the_border_draws_its_start_colour() {
    // A fresh device context per test binary run may already have them from another
    // test; this checks only that the fallback path is a valid solid border, so it
    // is skipped then.
    let Some(ctx) = common::gpu() else { return };
    if ctx.gradients_ready(false) {
        return;
    }
    let Some(px) = render(90.0, false) else {
        return;
    };
    assert_close(at(&px, W, 62, 32), mix(0.0), TOL);
}

fn secs(s: u64) -> Timestamp {
    Timestamp::from_nanos(s * 1_000_000_000)
}

fn moving(rotate: bool, speed: f32, angle: f32) -> LayerStyle {
    LayerStyle::new(LayerShape::Box, 8.0, RED, [64.0, 64.0])
        .with_gradient(RED, BLUE, angle)
        .with_motion(LayerMotion { rotate, speed })
}

#[test]
fn a_style_that_stands_still_is_not_moving_and_at_leaves_it_alone() {
    let still =
        LayerStyle::new(LayerShape::Box, 8.0, RED, [64.0, 64.0]).with_gradient(RED, BLUE, 90.0);
    assert!(!still.is_moving());
    assert_eq!(still.at(secs(1234)), still);
    assert!(moving(false, 0.5, 90.0).is_moving());
}

#[test]
fn the_phase_is_a_closed_form_of_the_clock_and_repeats_each_cycle() {
    let slide = moving(false, 0.25, 90.0);
    let phase = |t| slide.at(secs(t)).gradient.unwrap().phase;
    assert!(phase(0).abs() < 1e-6);
    assert!((phase(1) - 0.5).abs() < 1e-6);
    assert!((phase(2) - 1.0).abs() < 1e-6);
    // After an hour the phase is as exact as at the start: it is reduced in f64.
    assert!((phase(3600 * 24) - 0.0).abs() < 1e-6);
    let turn = moving(true, 90.0, 10.0);
    assert!((turn.at(secs(1)).gradient.unwrap().angle - 100.0).abs() < 1e-4);
    assert!((turn.at(secs(4)).gradient.unwrap().angle - 10.0).abs() < 1e-4);
}

#[test]
fn a_slide_folds_the_gradient_back_so_the_loop_has_no_seam() {
    // Half a cycle (phase 1): the left edge shows the end colour and the right edge the start.
    let Some(px) = render_style(moving(false, 0.25, 90.0).at(secs(2)), true) else {
        return;
    };
    assert_close(at(&px, W, 1, 32), mix(0.98), TOL);
    assert_close(at(&px, W, 62, 32), mix(0.02), TOL);
    // Phase 0 is the still gradient.
    let Some(px) = render_style(moving(false, 0.25, 90.0).at(secs(0)), true) else {
        return;
    };
    assert_close(at(&px, W, 1, 32), mix(0.02), TOL);
}

#[test]
fn a_rotating_gradient_turns_a_quarter_turn_in_the_time_its_speed_says() {
    // 90 degrees per second from 0 (top to bottom): after one second it runs left to right.
    let Some(px) = render_style(moving(true, 90.0, 0.0).at(secs(1)), true) else {
        return;
    };
    assert_close(at(&px, W, 1, 32), mix(0.02), TOL);
    assert_close(at(&px, W, 62, 32), mix(0.98), TOL);
}
