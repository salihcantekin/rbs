//! Shared helpers for the filter tests.
#![allow(dead_code, clippy::expect_used)]

pub mod pointer;

use std::sync::Arc;

use rbs_filters::FilterType;

/// The test process's one GPU context (`rbs-test-support`); `None` skips the test.
pub use rbs_test_support::gpu_or_skip as gpu;

/// A catalogue entry as an owned `Arc<dyn FilterType>`.
pub fn shared(ty: &'static dyn FilterType) -> Arc<dyn FilterType> {
    Arc::new(ty)
}
