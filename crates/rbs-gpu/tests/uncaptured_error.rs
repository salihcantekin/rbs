//! An error wgpu reports outside any error scope reaches the context's handler: a release
//! build counts it and goes on (wgpu's default handler panics), a debug build counts it
//! and then panics so a validation bug still fails its test. This binary owns its
//! device (software drivers crash with several in one process), so it holds one test.
//! Needs a GPU adapter (software is fine), skipped without one unless `RBS_REQUIRE_GPU`
//! is set.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use rbs_gpu::{GpuContext, GpuError, GpuRequest};

#[test]
#[cfg_attr(debug_assertions, should_panic(expected = "uncaptured GPU error"))]
fn an_uncaptured_validation_error_reaches_the_handler() {
    let ctx = match GpuContext::new(&GpuRequest {
        allow_software: true,
        ..GpuRequest::default()
    }) {
        Ok(ctx) => ctx,
        Err(GpuError::NoAdapter) => {
            assert!(
                std::env::var_os("RBS_REQUIRE_GPU").is_none_or(|v| v.is_empty()),
                "RBS_REQUIRE_GPU is set but no adapter was found"
            );
            // Skipped: a debug build expects the handler's panic.
            if cfg!(debug_assertions) {
                panic!("uncaptured GPU error: skipped");
            }
            return;
        }
        Err(e) => panic!("GPU context failed: {e}"),
    };
    assert_eq!(ctx.metrics().uncaptured_errors(), 0);
    // A zero-sized texture is a validation error, reported to the handler.
    let _ = ctx.device().create_texture(&wgpu::TextureDescriptor {
        label: Some("invalid"),
        size: wgpu::Extent3d {
            width: 0,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    assert_eq!(ctx.metrics().uncaptured_errors(), 1);
}
