//! Which GPU the DirectML sessions run on (ADR-0179 decision 8).
//!
//! DirectML names an adapter by its DXGI enumeration index. Left alone it takes the
//! first adapter DXGI lists, which on a machine with an integrated and a discrete GPU
//! can be the integrated one (it often drives the display). The composition root tells
//! the backend the studio's adapter once its GPU context exists, so the matte is made on
//! the GPU that composes the picture; without that the backend asks DirectML for the
//! high-performance adapter, the kind the compositor prefers (`rbs_gpu::GpuRequest`).

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

/// No adapter named yet.
const UNSET: u32 = u32::MAX;

/// The adapter sessions opened from now on use. Cloned handles share one value; the
/// composition root sets it, `open` reads it. Cold: read once per session start.
#[derive(Debug, Clone)]
pub struct GpuChoice(Arc<AtomicU32>);

impl Default for GpuChoice {
    fn default() -> Self {
        Self(Arc::new(AtomicU32::new(UNSET)))
    }
}

impl GpuChoice {
    /// Names the studio's adapter by its DXGI enumeration index, or forgets it (`None`:
    /// the high-performance adapter). Sessions already running keep their adapter.
    pub fn set(&self, dxgi_index: Option<u32>) {
        // Relaxed: a lone value, read when a later session opens; no other memory hangs
        // on it.
        self.0.store(dxgi_index.unwrap_or(UNSET), Ordering::Relaxed);
    }

    /// The adapter named, if any.
    pub fn get(&self) -> Option<u32> {
        let index = self.0.load(Ordering::Relaxed);
        (index != UNSET).then_some(index)
    }
}

/// How a session asks DirectML for its adapter.
#[cfg_attr(not(windows), allow(dead_code, reason = "only DirectML reads it"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DmlDevice {
    /// The adapter at this DXGI index: the studio's.
    Index(i32),
    /// The adapter DXGI ranks first for high performance (a discrete GPU when there is
    /// one), never simply the first one listed.
    HighPerformance,
}

/// The DirectML device for the studio's adapter index, if known.
pub(crate) fn dml_device(studio: Option<u32>) -> DmlDevice {
    match studio.and_then(|i| i32::try_from(i).ok()) {
        Some(index) => DmlDevice::Index(index),
        None => DmlDevice::HighPerformance,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_studio_adapter_is_used_when_known() {
        // The studio composes on the discrete GPU DXGI lists second, after the iGPU.
        assert_eq!(dml_device(Some(1)), DmlDevice::Index(1));
        assert_eq!(dml_device(Some(0)), DmlDevice::Index(0));
    }

    #[test]
    fn without_the_studio_adapter_the_fast_gpu_is_asked_for_not_adapter_zero() {
        assert_eq!(dml_device(None), DmlDevice::HighPerformance);
        assert_eq!(dml_device(Some(u32::MAX - 1)), DmlDevice::HighPerformance);
    }

    #[test]
    fn a_choice_is_shared_by_its_clones_and_can_be_forgotten() {
        let choice = GpuChoice::default();
        let root = choice.clone();
        assert_eq!(choice.get(), None);
        root.set(Some(1));
        assert_eq!(choice.get(), Some(1));
        root.set(None);
        assert_eq!(choice.get(), None);
    }
}
