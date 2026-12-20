//! The SRT ingest adapter (ADR-0275): an [`IngestFactory`] for `srt` that runs
//! the sans-IO receiver (`crate::recv`) on one I/O thread with one UDP socket.
//! Contract: `docs/specs/ingest-port.md`.
//!
//! - **Caller.** Resolves the host on a helper thread (never delaying `stop`),
//!   connects, and after a loss or a transient refusal tries again with
//!   `rbs_ingest::Backoff`; a final refusal (passphrase, stream id) leaves the
//!   session idle until it is recreated.
//! - **Listener.** Binds every interface dual-stack (an empty host) or the given IP
//!   literal, serves one caller at a time, refuses others and keeps listening; after
//!   a bind failure it binds again with back-off.
//! - **Chunks.** One chunk per SRT data packet, released at its TSBPD time on the
//!   master clock, published in batches at most every `RELEASE_BATCH`, one ring per
//!   batch. The queue to the owner is bounded by the receive buffer's bytes.
//! - **Stop.** Sets a flag, wakes the thread (a datagram to its own socket and a
//!   condition variable) and waits for it at most `STOP_BOUND`.

pub(crate) mod driver;
mod io;

#[cfg(test)]
mod tests;

use std::sync::{Arc, mpsc};
use std::thread;

use rbs_core::capability::{CapabilitySet, CapabilityValue};
use rbs_core::media::ContainerId;
use rbs_core::registry::{AdapterFactory, AdapterId, ProbeError};
use rbs_ingest::{
    CreateError, IngestConfig, IngestFactory, IngestItem, IngestMode, IngestSession, IngestStats,
    STOP_BOUND, StartError, caps,
};

use crate::crypto::{KeyLength, OsEntropy};
use crate::recv::{self, Mode, Receiver};
use driver::{Driver, Shared, lock, since_zero};

/// Stable adapter id of the receiver.
pub const INGEST_ADAPTER_ID: &str = "org.rbs.ingest.srt";

/// Factory for SRT receive sessions. Probing is free: no network access.
#[derive(Debug, Default, Clone, Copy)]
pub struct SrtIngestFactory;

impl AdapterFactory for SrtIngestFactory {
    fn id(&self) -> AdapterId {
        AdapterId::new(INGEST_ADAPTER_ID)
    }

    fn display_name(&self) -> &str {
        "SRT"
    }

    fn probe(&self) -> Result<CapabilitySet, ProbeError> {
        Ok(CapabilitySet::new()
            .with(
                caps::SCHEMES,
                CapabilityValue::Set(vec![caps::SCHEME_SRT.to_owned()]),
            )
            .with(
                caps::CONTAINER,
                CapabilityValue::Set(vec![ContainerId::MpegTs.transport_input().to_owned()]),
            ))
    }
}

impl IngestFactory for SrtIngestFactory {
    fn create(&self, config: IngestConfig) -> Result<Box<dyn IngestSession>, CreateError> {
        config.validate()?;
        Ok(Box::new(SrtIngestSession::new(config)))
    }
}

/// The receiver's configuration for a port configuration.
fn receiver_config(config: &IngestConfig) -> recv::Config {
    recv::Config {
        mode: match config.mode {
            // The peer address is set for each attempt, after resolving.
            IngestMode::Caller => Mode::Caller(std::net::SocketAddr::from(([0, 0, 0, 0], 0))),
            IngestMode::Listener => Mode::Listener,
        },
        latency_ms: u16::try_from(config.latency.as_millis()).unwrap_or(u16::MAX),
        passphrase: config
            .passphrase()
            .map(|s| s.expose().as_bytes().to_vec().into_boxed_slice()),
        key_length: match config.key_length {
            rbs_ingest::KeyLength::Aes192 => KeyLength::Aes192,
            rbs_ingest::KeyLength::Aes256 => KeyLength::Aes256,
            _ => KeyLength::Aes128,
        },
        stream_id: config
            .stream_id()
            .map(|s| s.expose().as_bytes().to_vec().into_boxed_slice()),
    }
}

/// The queue bound to the owner: the receive buffer's bytes, at most 16 MiB.
fn queue_bound(latency_ms: u16) -> usize {
    (recv::slots_for(latency_ms) * crate::recv::TYPICAL_PAYLOAD).min(16 << 20)
}

/// One SRT receive session.
pub struct SrtIngestSession {
    config: Option<IngestConfig>,
    shared: Arc<Shared>,
    control: Arc<io::Control>,
    done: Option<mpsc::Receiver<()>>,
    thread: Option<thread::JoinHandle<()>>,
    started: bool,
}

impl std::fmt::Debug for SrtIngestSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SrtIngestSession")
            .field("started", &self.started)
            .finish_non_exhaustive()
    }
}

impl SrtIngestSession {
    fn new(config: IngestConfig) -> Self {
        let latency_ms = u16::try_from(config.latency.as_millis()).unwrap_or(u16::MAX);
        Self {
            shared: Shared::new(queue_bound(latency_ms)),
            config: Some(config),
            control: io::Control::new(),
            done: None,
            thread: None,
            started: false,
        }
    }
}

impl IngestSession for SrtIngestSession {
    fn start(&mut self) -> Result<(), StartError> {
        if self.started {
            return Err(StartError::AlreadyStarted);
        }
        let Some(config) = self.config.take() else {
            return Err(StartError::AlreadyStarted);
        };
        self.started = true;
        let now = since_zero(config.clock.now());
        let rx = Receiver::new(receiver_config(&config), Box::new(OsEntropy), now);
        // A caller's receiver starts idle: the I/O thread connects after resolving.
        let mut rx = rx;
        rx.reset_caller();
        let driver = Driver::new(
            rx,
            config.mode,
            Arc::clone(&self.shared),
            Arc::clone(&config.wake),
        );
        let io_config = io::IoConfig {
            mode: config.mode,
            host: config.host.clone(),
            port: config.port,
            clock: Arc::clone(&config.clock),
        };
        let control = Arc::clone(&self.control);
        let (done_tx, done_rx) = mpsc::channel();
        let handle = thread::Builder::new()
            .name("rbs-srt-ingest".into())
            .spawn(move || io::run(io_config, control, driver, done_tx))
            .map_err(|_| StartError::Spawn)?;
        self.thread = Some(handle);
        self.done = Some(done_rx);
        Ok(())
    }

    fn take(&mut self, out: &mut Vec<IngestItem>) -> usize {
        if self.done.is_none() {
            return 0;
        }
        lock(&self.shared.outbox).take(out)
    }

    fn stats(&self) -> IngestStats {
        *lock(&self.shared.stats)
    }

    fn stop(&mut self) {
        let Some(done) = self.done.take() else {
            return;
        };
        self.control.request_stop();
        // The thread ends within a receive timeout at worst; it is woken at once.
        // Past the bound it is detached (it publishes nothing after the flag).
        if done.recv_timeout(STOP_BOUND).is_ok() {
            if let Some(handle) = self.thread.take() {
                let _ = handle.join();
            }
        } else {
            self.thread = None;
        }
        lock(&self.shared.outbox).clear();
    }
}

impl Drop for SrtIngestSession {
    fn drop(&mut self) {
        self.stop();
    }
}
