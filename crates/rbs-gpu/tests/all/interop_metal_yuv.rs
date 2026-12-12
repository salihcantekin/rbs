//! Import of bi-planar 4:2:0 IOSurfaces ('420v', 'x420') on Metal, sampled as they are by
//! the compositor (spec `gpu-compositor.md`, "Native import", rule 6, and "Compositor";
//! perf audit R-11 step b). The producer is the engine's own `SurfaceExporter`, so the
//! test is a full round trip: canvas, NV12 or P010 IOSurface, import, composite, canvas
//! again.
#![cfg(target_vendor = "apple")]
#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use crate::common;
use crate::common::{assert_close, at, solid};
use rbs_core::capability::CapabilityValue;
use rbs_core::media::{FramePayload, VideoFrame};
use rbs_core::time::Timestamp;
use rbs_gpu::context::CAP_P010;
use rbs_gpu::export::SurfaceExporter;
use rbs_gpu::{
    CanvasDesc, Compositor, GpuContext, Importer, Layer, TextureDesc, TextureId, TexturePool,
    YuvFormat, readback,
};

const W: u32 = 64;
const H: u32 = 32;
const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const GREY: [f32; 4] = [0.2, 0.2, 0.2, 1.0];

/// The imported 4:2:0 frame drawn full size, read back linear.
fn drawn(ctx: &GpuContext, pool: &mut TexturePool, frame: &VideoFrame) -> Vec<[f32; 4]> {
    let FramePayload::Texture(id) = *frame.payload() else {
        panic!("import must return a texture frame");
    };
    let mut comp = Compositor::new(
        ctx,
        CanvasDesc {
            width: W,
            height: H,
        },
        1,
    )
    .unwrap();
    let out = pool.acquire(ctx, &TextureDesc::canvas(W, H)).unwrap();
    let mut layer = Layer::new(id, 0.0, 0.0, W as f32, H as f32);
    layer.ycbcr = frame.format().color;
    let stats = comp.render(ctx, pool, &[layer], out).unwrap();
    assert_eq!(stats.drawn_layers, 1);
    let px = readback::read_linear(ctx, pool, out).unwrap();
    pool.release(out).unwrap();
    px
}

/// Red on the left half, grey on the right.
fn canvas(ctx: &GpuContext, pool: &mut TexturePool) -> TextureId {
    let mut comp = Compositor::new(
        ctx,
        CanvasDesc {
            width: W,
            height: H,
        },
        2,
    )
    .unwrap();
    let canvas = pool.acquire(ctx, &TextureDesc::canvas(W, H)).unwrap();
    let red = solid(ctx, pool, 2, 2, RED);
    let grey = solid(ctx, pool, 2, 2, GREY);
    let half = W as f32 / 2.0;
    let layers = [
        Layer::new(red, 0.0, 0.0, half, H as f32),
        Layer::new(grey, half, 0.0, half, H as f32),
    ];
    comp.render(ctx, pool, &layers, canvas).unwrap();
    canvas
}

fn exported(
    ctx: &GpuContext,
    pool: &TexturePool,
    exporter: &mut SurfaceExporter,
    canvas: TextureId,
    n: u64,
) -> VideoFrame {
    exporter
        .export(ctx, pool, canvas, Timestamp::from_nanos(n), n)
        .unwrap();
    ctx.wait_idle().unwrap();
    exporter.take_ready(ctx).unwrap().expect("frame ready")
}

fn round_trip(format: YuvFormat, tol: f32) {
    let Some(ctx) = common::gpu() else { return };
    let p010 = ctx.capabilities().get(&CAP_P010) == Some(&CapabilityValue::Flag(true));
    if format == YuvFormat::P010 && !p010 {
        eprintln!("SKIPPED: device lacks gpu.p010");
        return;
    }
    let mut pool = TexturePool::new();
    let canvas = canvas(ctx, &mut pool);
    let mut exporter = SurfaceExporter::new(ctx, format, W, H, 2).unwrap();
    let mut importer = Importer::new();

    for n in 1..=3 {
        let native = exported(ctx, &pool, &mut exporter, canvas, n);
        assert_eq!(native.format().pixel_format, format.pixel_format());
        let imported = importer.import(ctx, &mut pool, native).unwrap();
        // The frame stays 4:2:0: no decoded copy exists.
        assert_eq!(imported.format().pixel_format, format.pixel_format());
        assert_eq!(imported.sequence(), n);
        let px = drawn(ctx, &mut pool, &imported);
        assert_close(at(&px, W, 4, 4), RED, tol);
        assert_close(at(&px, W, W - 5, H - 5), GREY, tol);

        drop(imported);
        importer.retire(ctx, &mut pool, Timestamp::ZERO);
        ctx.wait_idle().unwrap();
        importer.retire(ctx, &mut pool, Timestamp::ZERO);
        assert_eq!(
            exporter.held(),
            0,
            "surface handed back once the frame is gone"
        );
    }
    // The metric is shared by tests running in parallel on the same device, so the
    // importer's own count shows the reuse: three frames, two cached surfaces.
    assert_eq!(
        importer.open_surfaces(),
        2,
        "a ring of two surfaces is opened twice, then reused"
    );
}

#[test]
fn nv12_io_surface_is_sampled() {
    round_trip(YuvFormat::Nv12, 0.02);
}

#[test]
fn p010_io_surface_is_sampled() {
    round_trip(YuvFormat::P010, 0.01);
}

#[test]
fn the_surface_is_held_while_its_frame_lives() {
    let Some(ctx) = common::gpu() else { return };
    let mut pool = TexturePool::new();
    let canvas = canvas(ctx, &mut pool);
    let mut exporter = SurfaceExporter::new(ctx, YuvFormat::Nv12, W, H, 2).unwrap();
    let mut importer = Importer::new();
    let native = exported(ctx, &pool, &mut exporter, canvas, 1);
    let imported = importer.import(ctx, &mut pool, native).unwrap();
    // The frame is the surface itself: the producer gets it back only after the frame
    // (and every read of it) is gone.
    let px = drawn(ctx, &mut pool, &imported);
    importer.retire(ctx, &mut pool, Timestamp::ZERO);
    ctx.wait_idle().unwrap();
    importer.retire(ctx, &mut pool, Timestamp::ZERO);
    assert_eq!(exporter.held(), 1);
    assert_close(at(&px, W, 4, 4), RED, 0.02);
    drop(imported);
    importer.retire(ctx, &mut pool, Timestamp::ZERO);
    ctx.wait_idle().unwrap();
    importer.retire(ctx, &mut pool, Timestamp::ZERO);
    assert_eq!(exporter.held(), 0);
}
