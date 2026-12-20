//! Well-known capability keys of ingest adapters. See `docs/specs/ingest-port.md`.

use rbs_core::capability::CapabilityKey;

/// Set: URL schemes received (`srt`). The host picks the adapter by scheme.
pub const SCHEMES: CapabilityKey = CapabilityKey::new_static("ingest.schemes");
/// Set: containers the chunks carry, as `ContainerId::transport_input` values
/// (`container.mpegts`).
pub const CONTAINER: CapabilityKey = CapabilityKey::new_static("ingest.container");

/// Value of [`SCHEMES`] for SRT.
pub const SCHEME_SRT: &str = "srt";
