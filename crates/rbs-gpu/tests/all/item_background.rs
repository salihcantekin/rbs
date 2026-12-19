//! An item's background (ADR-0274): the box filled under the picture inside the shape,
//! a gradient across the box, the shape and border, and a still band in the gap of a scrolling layer.
//! Spec: docs/specs/gpu-compositor.md, "Styled layers".

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use crate::common;
use crate::common::{assert_close, at, solid};
use rbs_core::time::Timestamp;
use rbs_gpu::{
    CanvasDesc, Compositor, Layer, LayerScroll, LayerShape, LayerStyle, ScrollBinding,
    ScrollDirection, ScrollRepeat, ScrollRun, ScrollStart, TextureDesc, TexturePool, UvRect,
    readback,
};

const W: u32 = 64;
const H: u32 = 64;
const TOL: f32 = 0.03;
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const NONE: [f32; 4] = [0.0; 4];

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

/// One 64 x 64 layer of a 4 x 4 picture of `picture` (linear, premultiplied) with
/// `style`; `prepare` builds the background pipelines first.
fn render(style: LayerStyle, picture: [f32; 4], prepare: bool) -> Option<Vec<[f32; 4]>> {
    let ctx = common::gpu()?;
    if prepare {
        ctx.prepare_backgrounds(false);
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
    let texture = solid(ctx, &mut pool, 4, 4, picture);
    let mut layer = Layer::new(texture, 0.0, 0.0, 64.0, 64.0);
    layer.style = style;
    comp.render(ctx, &pool, &[layer], target).unwrap();
    Some(readback::read_rgba16f(ctx, &pool, target).unwrap())
}

fn solid_red() -> LayerStyle {
    LayerStyle::new(LayerShape::Box, 0.0, [0; 4], [64.0, 64.0]).with_background(RED, RED, 0.0)
}

#[test]
fn a_plain_box_with_a_background_fills_under_a_transparent_picture() {
    let Some(px) = render(solid_red(), NONE, true) else {
        return;
    };
    for (x, y) in [(1, 1), (32, 32), (62, 62)] {
        assert_close(at(&px, W, x, y), mix(0.0), TOL);
    }
}

#[test]
fn an_opaque_picture_covers_its_background() {
    let Some(px) = render(solid_red(), [0.0, 1.0, 0.0, 1.0], true) else {
        return;
    };
    assert_close(at(&px, W, 32, 32), [0.0, 1.0, 0.0, 1.0], TOL);
}

#[test]
fn a_half_transparent_picture_is_blended_over_its_background() {
    // Premultiplied green at half alpha over opaque red: 0.5 red + 0.5 green.
    let Some(px) = render(solid_red(), [0.0, 0.5, 0.0, 0.5], true) else {
        return;
    };
    assert_close(at(&px, W, 32, 32), [0.5, 0.5, 0.0, 1.0], TOL);
}

#[test]
fn a_gradient_background_runs_across_the_box() {
    let style = LayerStyle::new(LayerShape::Box, 0.0, [0; 4], [64.0, 64.0])
        .with_background(RED, BLUE, 90.0);
    let Some(px) = render(style, NONE, true) else {
        return;
    };
    assert_close(at(&px, W, 1, 32), mix(0.02), TOL);
    assert_close(at(&px, W, 32, 32), mix(0.5), TOL);
    assert_close(at(&px, W, 62, 32), mix(0.98), TOL);
}

#[test]
fn the_background_follows_the_shape() {
    let style = LayerStyle::new(LayerShape::Circle, 0.0, [0; 4], [64.0, 64.0])
        .with_background(RED, RED, 0.0);
    let Some(px) = render(style, NONE, true) else {
        return;
    };
    assert_close(at(&px, W, 32, 32), mix(0.0), TOL);
    // A corner is outside the circle.
    assert_close(at(&px, W, 2, 2), NONE, TOL);
}

#[test]
fn the_border_is_drawn_over_the_background() {
    let style =
        LayerStyle::new(LayerShape::Box, 8.0, BLUE, [64.0, 64.0]).with_background(RED, RED, 0.0);
    let Some(px) = render(style, NONE, true) else {
        return;
    };
    assert_close(at(&px, W, 2, 32), mix(1.0), TOL);
    assert_close(at(&px, W, 32, 32), mix(0.0), TOL);
}

#[test]
fn a_scrolling_layer_keeps_its_background_in_the_gap() {
    let Some(ctx) = common::gpu() else { return };
    ctx.prepare_backgrounds(true);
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
    let mut binding = ScrollBinding::new(ctx);
    let target = pool.acquire(ctx, &TextureDesc::canvas(W, H)).unwrap();
    // A green 4 x 2 picture is 32 x 16 in a 64 x 16 window; a 16 gap follows each copy.
    let texture = solid(ctx, &mut pool, 4, 2, [0.0, 1.0, 0.0, 1.0]);
    let mut layer = Layer::new(texture, 0.0, 0.0, 64.0, 16.0);
    layer.style =
        LayerStyle::new(LayerShape::Box, 0.0, [0; 4], [64.0, 16.0]).with_background(RED, RED, 0.0);
    let spec = LayerScroll {
        direction: ScrollDirection::Left,
        repeat: ScrollRepeat::Loop,
        start: ScrollStart::Inside,
        gap: 16.0,
        fade: 0.0,
        run: ScrollRun::start(Timestamp::from_nanos(0), 100.0),
    };
    let frame = spec
        .frame(
            &layer.transform,
            &UvRect::FULL,
            4,
            2,
            Timestamp::from_nanos(0),
        )
        .unwrap();
    layer.scroll = Some(frame.gpu(spec.direction, spec.repeat, spec.fade));
    comp.render_scrolled(ctx, &pool, &[layer], target, Some(&mut binding), 0)
        .unwrap();
    let px = readback::read_rgba16f(ctx, &pool, target).unwrap();
    // The copy, then the gap shows the background, not transparency.
    assert_close(at(&px, W, 16, 8), [0.0, 1.0, 0.0, 1.0], TOL);
    assert_close(at(&px, W, 40, 8), mix(0.0), TOL);
    assert_close(at(&px, W, 56, 8), [0.0, 1.0, 0.0, 1.0], TOL);
    // Below the window: nothing.
    assert_close(at(&px, W, 32, 30), NONE, TOL);
}
