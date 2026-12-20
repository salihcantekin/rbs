//! Ingest factory and session traits, and what a session hands out.

use std::time::Duration;

use bytes::Bytes;
use rbs_core::registry::AdapterFactory;
use rbs_core::time::Timestamp;

use crate::config::IngestConfig;
use crate::error::{CreateError, StartError};

/// The longest a released chunk waits after its release time before the I/O thread
/// publishes it (spec invariant 4). Chunks are released in batches no more often than
/// this, so the owner is woken at most about 200 times a second for data.
pub const RELEASE_BATCH: Duration = Duration::from_millis(5);

/// The longest [`IngestSession::stop`] may take (spec invariant 8): an idle
/// listener's 1 s receive timeout plus a margin. Adapters should do much better by
/// waking their own receive; a name resolution in progress is never waited for.
pub const STOP_BOUND: Duration = Duration::from_millis(1500);

/// A piece of the received container stream (for SRT, the payload of one data
/// packet: up to seven 188-byte MPEG-TS packets).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IngestChunk {
    /// The bytes, in stream order. Never empty.
    pub data: Bytes,
    /// When the protocol released the chunk (for SRT, the TSBPD time: the sender's
    /// timestamp plus the latency, with drift tracking), on the master clock. Not
    /// decreasing within one connection.
    pub release: Timestamp,
    /// True when data before this chunk was lost for good (never arrived by its
    /// release time, or dropped on overflow), so the stream is not continuous here.
    pub after_gap: bool,
}

impl IngestChunk {
    /// A chunk with no gap before it.
    pub fn new(data: Bytes, release: Timestamp) -> Self {
        Self {
            data,
            release,
            after_gap: false,
        }
    }

    /// Marks that data before this chunk was lost.
    pub fn with_gap(mut self) -> Self {
        self.after_gap = true;
        self
    }
}

/// Why a connection ended.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LossReason {
    /// The peer closed the connection (an SRT shutdown).
    PeerClosed,
    /// Nothing arrived from the peer for the protocol's timeout (5 s for SRT).
    TimedOut,
    /// A socket error ended the connection.
    NetworkError,
}

/// Why connecting, binding or a handshake failed.
///
/// A caller stops trying after a final reason ([`RefusalReason::is_final`]) until it
/// is recreated with new settings, and tries again with [`Backoff`](crate::Backoff)
/// after a transient one. A listener never stops: after a refused caller it keeps
/// listening, and after a bind failure it binds again with back-off.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RefusalReason {
    /// A caller cannot reach the address: the name does not resolve, the network is
    /// unreachable, or the peer does not answer the handshake. Transient.
    Unreachable,
    /// The passphrase is wrong or missing on one side (SRT `REJ_BADSECRET`,
    /// `REJ_UNSECURE`, or key material that fails its integrity check). Final.
    Passphrase,
    /// The stream id was refused (SRT 1401 or 1403, or a listener's own stream id
    /// check). Final.
    StreamId,
    /// The peer cannot take this connection now: a listener already serving a caller
    /// (SRT 1407, conflict), overloaded (1402) or with a full backlog. Transient.
    Busy,
    /// A listener's port is taken by another socket. Transient: the listener binds
    /// again with back-off.
    PortInUse,
    /// A listener cannot bind its address (not an address of this computer, or not
    /// allowed). Transient.
    BindFailed,
    /// The peer rejected the handshake for another protocol reason (version,
    /// congestion control, unsupported option). `code` is the protocol's reject code,
    /// for diagnostics. Transient.
    Rejected {
        /// The protocol's reject code.
        code: u32,
    },
}

impl RefusalReason {
    /// True when a caller stops trying until its settings change (ADR-0275
    /// decision 9: authentication refusals are final). A listener ignores it.
    pub const fn is_final(self) -> bool {
        matches!(self, RefusalReason::Passphrase | RefusalReason::StreamId)
    }
}

/// A connection state change.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IngestState {
    /// A listener is bound and waits for a caller.
    Listening,
    /// A caller is resolving, connecting or waiting for its next attempt. A listener
    /// never reports it.
    Connecting,
    /// A sender is connected; chunks follow. Every `Connected` starts a new stream:
    /// the owner resets its demuxer and decoders.
    Connected,
    /// The connection ended. A caller goes on to `Connecting`, a listener to
    /// `Listening`.
    Lost(LossReason),
    /// Connecting, binding or a handshake failed. A listener refusing a caller is
    /// still listening: the next state is `Connected` or another `Refused`.
    Refused(RefusalReason),
}

/// One item taken from a session, in the order the I/O thread produced it.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IngestItem {
    /// Released container bytes.
    Chunk(IngestChunk),
    /// A state change.
    State(IngestState),
}

/// Counters of a session since `start`. Adapters start from
/// `IngestStats::default()` and set fields.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct IngestStats {
    /// Smoothed round-trip time while connected.
    pub rtt: Option<Duration>,
    /// Data packets received, retransmissions included.
    pub packets_received: u64,
    /// Data packets found missing (each gap counted once, whether or not a
    /// retransmission filled it later).
    pub packets_lost: u64,
    /// Retransmitted data packets received.
    pub packets_retransmitted: u64,
    /// Data packets never delivered: too late for their release time, or dropped
    /// because the owner did not take chunks fast enough.
    pub packets_dropped: u64,
    /// Payload bytes released to the owner.
    pub bytes_released: u64,
    /// Received payload bit rate over the last second, while connected.
    pub bitrate_bps: Option<u64>,
    /// The latency in effect: the larger of the two peers' values, while connected.
    pub effective_latency: Option<Duration>,
    /// Connections made since `start`.
    pub connections: u32,
}

/// Creates ingest sessions. One per adapter, registered in a
/// `Registry<dyn IngestFactory>` and chosen by the `ingest.schemes` capability.
pub trait IngestFactory: AdapterFactory {
    /// Creates a session. Calls [`IngestConfig::validate`]; opens no socket, resolves
    /// no name and starts no thread.
    fn create(&self, config: IngestConfig) -> Result<Box<dyn IngestSession>, CreateError>;
}

/// One receive session, driven by one owner (the source worker).
///
/// Call order: `start` once, any number of `take` and `stats`, then `stop` (also run
/// by `Drop`).
pub trait IngestSession: Send {
    /// Starts the I/O thread and returns at once. Binding, name resolution and
    /// connecting happen on that thread and are reported as [`IngestState`] changes.
    fn start(&mut self) -> Result<(), StartError>;

    /// **Hot.** Moves every published item to the end of `out`, in production order,
    /// and returns how many it moved. Never blocks: at most one short, uncontended
    /// lock or a lock-free queue. Moves nothing before `start` or after `stop`.
    fn take(&mut self, out: &mut Vec<IngestItem>) -> usize;

    /// Current counters. Cheap (atomics or a short lock); the owner reads them about
    /// once a second for its status line, never per chunk.
    fn stats(&self) -> IngestStats;

    /// Stops the I/O thread, closes the socket (a listener's port is free again when
    /// this returns) and drops every queued item. Returns within [`STOP_BOUND`], and
    /// never waits for a name resolution in progress: that thread is left to finish
    /// on its own and then exits without producing anything. Idempotent.
    fn stop(&mut self);
}
