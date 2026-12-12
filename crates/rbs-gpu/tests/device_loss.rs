//! Fault injection: the GPU device is lost (a driver reset, an unplugged eGPU, a TDR
//! on Windows; ADR-0055 row F). The gpu-compositor spec's contract: the loss is
//! reported through the device-lost callback and surfaced as a metric; recovery is a
//! later graph-level concern. Until then, whatever the render, upload and download
//! paths do with a lost device must return (an error or nothing), never panic and
//! never wait forever, so the studio can report the loss and the app stays up.
//!
//! The loss is made with `wgpu::Device::destroy`, which the backends report through
//! the same callback. This binary owns its own device (the other test binaries share
//! one per binary and must not lose it). Needs a GPU adapter (software is fine),
//! skipped without one unless `RBS_REQUIRE_GPU` is set.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::time::{Duration, Instant};

use rbs_core::media::{ColorSpace, PixelFormat, Size, VideoFormat};
use rbs_core::time::Timestamp;
use rbs_gpu::{GpuContext, GpuError, GpuRequest, RgbaDownload, TextureDesc, TexturePool, readback};

/// Hang guard only (ADR-0032 rule 5): the loss is normally seen at the first poll.
const LIMIT: Duration = Duration::from_secs(10);

fn own_gpu() -> Option<GpuContext> {
    match GpuContext::new(&GpuRequest {
        allow_software: true,
        ..GpuRequest::default()
    }) {
        Ok(ctx) => Some(ctx),
        Err(GpuError::NoAdapter) => {
            assert!(
                std::env::var_os("RBS_REQUIRE_GPU").is_none_or(|v| v.is_empty()),
                "RBS_REQUIRE_GPU is set but no adapter was found"
            );
            None
        }
        Err(e) => panic!("GPU context failed: {e}"),
    }
}

#[test]
fn a_lost_device_is_reported_and_every_path_returns_without_panicking() {
    let Some(ctx) = own_gpu() else { return };
    let (w, h) = (16, 8);
    let mut pool = TexturePool::new();
    let source = pool
        .acquire(
            &ctx,
            &TextureDesc::source(w, h, wgpu::TextureFormat::Rgba16Float),
        )
        .unwrap();
    let mut down = RgbaDownload::new(&ctx, w, h).unwrap();
    assert!(!ctx.metrics().device_lost());

    // The device goes.
    ctx.device().destroy();
    let start = Instant::now();
    while !ctx.metrics().device_lost() {
        assert!(start.elapsed() < LIMIT, "the loss was never reported");
        ctx.poll();
        std::thread::yield_now();
    }

    // Waiting for submitted work returns: done or an error, never a hang.
    let start = Instant::now();
    let _ = ctx.wait_until(Duration::from_millis(250));
    let _ = ctx.wait_idle();
    assert!(start.elapsed() < LIMIT, "waiting on a lost device hung");

    // A new texture, an upload into an old one, a download: each returns.
    let fresh = pool.acquire(&ctx, &TextureDesc::canvas(w, h));
    let data = vec![0_u8; (w * h * 8) as usize];
    let _ = readback::upload(&ctx, &pool, source, &data);
    let format = VideoFormat::new(
        Size::new(w, h),
        PixelFormat::Rgba16Float,
        ColorSpace::LINEAR_BT709,
    );
    if let Ok(frame) = pool.frame(source, format, Timestamp::ZERO) {
        let _ = down.submit_at(&ctx, &pool, &frame, Timestamp::ZERO, 1);
    }
    ctx.poll();
    let taken = down.take(&ctx);
    assert!(
        !matches!(taken, Ok(Some(_))),
        "a lost device delivered a picture: {taken:?}"
    );

    // Releasing everything on a lost device is clean too.
    if let Ok(id) = fresh {
        let _ = pool.release(id);
    }
    let _ = pool.release(source);
    drop(down);
    drop(pool);
    assert!(ctx.metrics().device_lost(), "the loss stays reported");
}
