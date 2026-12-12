//! The studio's state, grouped by what it runs: outputs, encoder chains and canvases
//! (quality plan WP-16). Plain data; the steps that change it are `Studio` methods.

use super::*;

/// The running outputs, in start order, and the id the next one gets (ADR-0047).
#[derive(Default)]
pub(super) struct Outputs {
    pub(super) running: Vec<Attached>,
    pub(super) next_id: u64,
}

/// The encoder chains the outputs use and what the render device exports to them.
pub(super) struct Encoders {
    pub(super) chains: Chains,
    /// The native memory kind and device the render device exports to encoders
    /// (ADR-0147 decision 1); `None` when it has no exporter.
    pub(super) native_pref: Option<(MemoryKind, GpuDeviceId)>,
    /// A native chain failed for good: new chains read back until the studio restarts
    /// (ADR-0147 decision 9).
    pub(super) native_off: bool,
    /// Lease owners of removed native chains with the nodes they wait for, dropped on
    /// this (control) thread once those nodes are taken back and the queue endpoints
    /// had a swap to retire (ADR-0147 decision 8).
    pub(super) retiring_owners: Vec<RetiringOwners>,
}

impl Encoders {
    /// No chain yet; `native_pref` is what the render device exports.
    pub(super) fn new(native_pref: Option<(MemoryKind, GpuDeviceId)>) -> Self {
        Self {
            chains: Chains::default(),
            native_pref,
            native_off: false,
            retiring_owners: Vec::new(),
        }
    }
}

/// What runs for canvases beside the main one, and the pictures added to any canvas.
pub(super) struct Canvases {
    /// The further canvases that run (ADR-0093), in `settings.extra_canvases` order.
    pub(super) extras: Vec<ExtraRun>,
    /// The scene each following canvas showed last (the `KeepLast` fallback).
    pub(super) last_follow: BTreeMap<CanvasId, SceneId>,
    /// Pictures added while the studio runs (ADR-0125), in the order they were added.
    /// Empty while no projector is open, so nothing of them exists (P13).
    pub(super) pictures: Vec<AddedPicture>,
    pub(super) next_picture: u64,
}

impl Canvases {
    /// The further canvases started with the studio; no picture added yet.
    pub(super) fn new(extras: Vec<ExtraRun>, last_follow: BTreeMap<CanvasId, SceneId>) -> Self {
        Self {
            extras,
            last_follow,
            pictures: Vec::new(),
            next_picture: 0,
        }
    }
}
