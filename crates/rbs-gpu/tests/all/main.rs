//! Integration tests of rbs-gpu in one binary, so the crate links once instead of once
//! per file (docs/specs/testing-strategy.md, "Test binaries"). One module per test file.
//! Run one file's tests with `cargo test -p rbs-gpu --test all <module>::`.
//!
//! Binaries of their own: `alloc_decode`, `alloc_per_frame`, `export_alloc_metal` and
//! `share_alloc_metal` count allocations with their own global allocator,
//! `share_cross_process` starts itself as the child process, `device_loss` destroys
//! its own device, and `share_layer_metal` needs the `preview-layer` feature.

#[path = "../common/mod.rs"]
mod common;

mod border_gradient;
mod export_metal;
mod golden;
mod interop_d3d12;
mod interop_dmabuf;
mod interop_metal;
mod interop_metal_yuv;
mod item_background;
mod motion;
mod node;
mod pool;
mod readback;
mod rgba_download;
mod scroll;
mod sibling;
mod slide;
mod style;
mod upload_download;
mod yuv;
mod yuv_composite;
mod yuv_decode;
