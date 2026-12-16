//! One GPU context per test process (feature `gpu`).
//!
//! Shared because an engine has one device, because software Vulkan drivers crash
//! with several, and because releasing a D3D12 device on NVIDIA takes a driver lock
//! that can deadlock against pipeline creation on other threads (the studio test hang
//! of 2026-11-22). A test binary that merges many test files therefore still opens one
//! device.

use std::sync::{Arc, OnceLock};

use rbs_gpu::{GpuContext, GpuError, GpuRequest};

/// The environment variable that turns a skip into a failure, set where an adapter
/// is known to exist so that a skip cannot hide a broken test.
pub const REQUIRE_GPU: &str = "RBS_REQUIRE_GPU";

/// The process's shared context on any adapter, software included; created on the
/// first call. `None` when the machine has no adapter: the caller skips, unless
/// [`REQUIRE_GPU`] is set, which fails the test instead.
///
/// # Panics
///
/// When creating the context fails for another reason than a missing adapter, or no
/// adapter exists while [`REQUIRE_GPU`] is set.
pub fn shared() -> Option<&'static Arc<GpuContext>> {
    static CTX: OnceLock<Option<Arc<GpuContext>>> = OnceLock::new();
    let ctx = CTX.get_or_init(|| {
        // GPU tests drive engines without the app's thread policy; without this a short
        // timed wait on Windows rounds up to the 15.6 ms system tick, and pipeline tests
        // ran 20 to 30 times slower there than on Linux (2026-12-16).
        rbs_thread_os::fine_timer_for_process();
        match GpuContext::new(&GpuRequest {
            allow_software: true,
            ..GpuRequest::default()
        }) {
            Ok(ctx) => Some(Arc::new(ctx)),
            Err(GpuError::NoAdapter) => None,
            Err(e) => panic!("GPU context failed: {e}"),
        }
    });
    if ctx.is_none() {
        assert!(
            std::env::var_os(REQUIRE_GPU).is_none_or(|v| v.is_empty()),
            "{REQUIRE_GPU} is set but no GPU adapter was found"
        );
        eprintln!("SKIPPED: no GPU adapter (install lavapipe or WARP to run GPU tests)");
    }
    ctx.as_ref()
}

/// [`shared`] as an owned handle: `let Some(gpu) = gpu_or_skip() else { return };`.
pub fn gpu_or_skip() -> Option<Arc<GpuContext>> {
    shared().cloned()
}
