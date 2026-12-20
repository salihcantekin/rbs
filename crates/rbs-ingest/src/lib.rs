//! Network stream receive port (ADR-0275): the contract every ingest adapter
//! implements (SRT today; a later protocol is a new adapter, not a new source type).
//!
//! An [`IngestFactory`] opens an [`IngestSession`] from an [`IngestConfig`]. The session
//! runs its own I/O thread. It releases the received container bytes as
//! [`IngestChunk`]s, each stamped with its release time on the master clock, in
//! batches of a few milliseconds, and rings the caller's [`Wake`] once per batch. The
//! caller (the source worker) takes chunks and state changes without blocking with
//! [`IngestSession::take`], and reads [`IngestStats`] from a cold thread.
//!
//! Contract: `docs/specs/ingest-port.md`. Depends only on Core crates and `bytes`
//! (principle P1).

#![forbid(unsafe_code)]

mod backoff;
pub mod caps;
mod config;
#[cfg(feature = "conformance")]
pub mod conformance;
mod error;
mod session;

pub use backoff::Backoff;
pub use config::{
    ConfigError, DEFAULT_LATENCY, DEFAULT_PORT, IngestConfig, IngestMode, KeyLength, MAX_LATENCY,
    MAX_PASSPHRASE_BYTES, MAX_STREAM_ID_BYTES, MIN_LATENCY, MIN_PASSPHRASE_BYTES, Wake,
};
pub use error::{CreateError, StartError};
pub use rbs_transport::Secret;
pub use session::{
    IngestChunk, IngestFactory, IngestItem, IngestSession, IngestState, IngestStats, LossReason,
    RELEASE_BATCH, RefusalReason, STOP_BOUND,
};
