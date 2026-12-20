//! The SRT source (ADR-0275, spec `srt-source.md`): picture and sound from any SRT
//! sender, received through the ingest port, demuxed by `rbs-mpegts`, decoded through
//! the live decoder ports and played out on the master clock.
//!
//! - [`settings`]: the schema, the URL paste, the listener overlap rule and the
//!   per-source Local Network question.
//! - [`worker`]: one thread per Active source; [`SrtWorker::turn`] is one pass at a
//!   given time, so tests drive it on a `TestClock` with the scripted ingest fake.
//! - [`node`]: the picture node, the sound node and the host's [`SrtControl`].

pub mod decoding;
pub mod node;
pub mod reorder;
pub mod settings;
pub mod timing;
pub mod worker;
#[cfg(test)]
mod worker_tests;

pub use decoding::SrtDecoding;
pub use node::{
    SRT_SOUND_NODE_TYPE, SRT_SOURCE_TYPE, SrtControl, SrtSecrets, SrtSource, SrtSourceNode,
    SrtStartError, StartTicket, srt_descriptor, srt_source,
};
pub use settings::{
    SRT_LIVE_KEYS, SRT_NETWORK_KEYS, SRT_SECRET_KEYS, SrtSettings, SrtUrl, SrtUrlError,
    is_local_address, listen_endpoint, listeners_overlap, needs_local_network, parse_srt_url,
    read_settings,
};
pub use worker::{SrtCounts, SrtSink, SrtState, SrtStatus, SrtWorker, WorkerConfig};

/// The stable wire reason ids of an SRT source (`srt-source.md`, "Reasons").
pub mod reasons {
    /// Listening, no caller yet (or the caller left).
    pub const WAITING: &str = "srt_waiting";
    /// A caller cannot reach the address, or the peer rejected it for another reason.
    pub const UNREACHABLE: &str = "srt_unreachable";
    /// Wrong or missing passphrase.
    pub const REJECTED_PASSPHRASE: &str = "srt_rejected_passphrase";
    /// Stream id refused.
    pub const REJECTED_STREAM_ID: &str = "srt_rejected_stream_id";
    /// The listener already has a caller, or the peer is overloaded.
    pub const BUSY: &str = "srt_busy";
    /// The listener's port is taken.
    pub const PORT_IN_USE: &str = "srt_port_in_use";
    /// A secret is marked saved but there is none on this computer.
    pub const PASSPHRASE_NEEDED: &str = "srt_passphrase_needed";
    /// Connected, waiting for the first IDR.
    pub const WAITING_KEYFRAME: &str = "srt_waiting_keyframe";
    /// The content is outside phase 1; [`SrtStatus::detail`](super::SrtStatus) names it.
    pub const UNSUPPORTED_CONTENT: &str = "srt_unsupported_content";
}

/// The number of the next SRT worker thread (`rbs-srt-<n>`), unique in the process.
pub fn next_worker_number() -> u32 {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}
