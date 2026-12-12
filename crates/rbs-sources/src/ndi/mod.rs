//! Pure engine side of the NDI source (ADR-0229; spec `ndi-source.md`).
//!
//! Runs with no OS bindings and no `libndi` dependency: the composition root (`rbs-app`
//! `ndi_tree.rs`) implements [`NdiTree`] and [`NdiFeed`] over `rbs-ndi-shm` and
//! `rbs-ndi-ipc`.

pub mod feed;
pub mod node;
pub mod settings;
pub mod timing;
pub mod worker;
#[cfg(test)]
mod worker_tests;

pub use feed::{
    NdiDiscoveredSource, NdiFeed, NdiLinkStatus, NdiPictureFrame, NdiSoundBlock, NdiTree,
};
pub use node::{
    NDI_SOUND_NODE_TYPE, NDI_SOURCE_TYPE, NdiControl, NdiSource, NdiSourceNode, ndi_descriptor,
    ndi_source,
};
pub use settings::{
    LATENCY_BALANCED_MS, LATENCY_LOW_MS, LATENCY_MAX_MS, LATENCY_MIN_MS, LATENCY_SMOOTH_MS,
    NDI_LATENCY_PRESETS, NDI_LIVE_KEYS, NDI_QUALITIES, NdiSettings, is_allowed_url_address,
    ndi_rules, parse_latency_ms, read_settings,
};
pub use worker::{
    NdiCounts, NdiSink, NdiWorker, NdiWorkerFlags, NdiWorkerStatus, PICTURE_REST_AFTER,
};

/// Unique sequential worker number (`rbs-ndi-<n>`).
pub fn next_worker_number() -> u32 {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}
