//! Scripted fake of the ingest port (ADR-0275) for engine tests.
//!
//! [`FakeIngest`] is an `IngestFactory` with no network and no thread. The test keeps
//! a [`FakeIngestControl`] and scripts what the session hands out: state changes and
//! container chunks with release times on the session's injected clock. A scripted
//! item is published when the clock reaches its release time and every item scripted
//! before it is published, so the order of the script is the order of `take`. The
//! control publishes due items and rings the session's `Wake` when the test calls
//! [`FakeIngestControl::pump`]; `take` also publishes what is due, so a worker that
//! polls sees the same stream.
//!
//! It keeps the port's invariants (`docs/specs/ingest-port.md`): nothing before
//! `start` or after `stop`, never a chunk before its release time, and `stop` drops
//! everything queued. Tests check the configurations the code under test passed
//! ([`FakeIngestControl::configs`]) and can make `create` or `start` fail.

#![forbid(unsafe_code)]

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use bytes::Bytes;
use rbs_core::capability::{CapabilitySet, CapabilityValue};
use rbs_core::media::ContainerId;
use rbs_core::registry::{AdapterFactory, AdapterId, ProbeError};
use rbs_core::time::{Clock, Timestamp};
use rbs_ingest::{
    CreateError, IngestChunk, IngestConfig, IngestFactory, IngestItem, IngestSession, IngestState,
    IngestStats, StartError, Wake, caps,
};

/// Payload of one SRT data packet carrying MPEG-TS: seven 188-byte packets.
pub const SRT_TS_PAYLOAD: usize = 7 * 188;

/// The fake's adapter id.
pub const FAKE_INGEST_ID: &str = "org.rbs.ingest.fake";

/// One scripted entry.
#[derive(Debug)]
enum Scripted {
    Chunk(IngestChunk),
    State(IngestState),
}

impl Scripted {
    fn due(&self, now: Timestamp) -> bool {
        match self {
            Scripted::Chunk(chunk) => chunk.release <= now,
            Scripted::State(_) => true,
        }
    }
}

/// The running session the control drives.
struct Running {
    generation: u64,
    clock: Arc<dyn Clock>,
    wake: Arc<dyn Wake>,
}

#[derive(Default)]
struct Shared {
    script: VecDeque<Scripted>,
    published: Vec<IngestItem>,
    running: Option<Running>,
    generation: u64,
    configs: Vec<IngestConfig>,
    fail_create: Option<CreateError>,
    fail_start: Option<StartError>,
    stats: IngestStats,
    starts: u32,
    stops: u32,
    wakes: u64,
}

impl Shared {
    /// Moves the due head of the script to `published`. Returns how many moved.
    fn publish_due(&mut self) -> usize {
        let Some(running) = self.running.as_ref() else {
            return 0;
        };
        let now = running.clock.now();
        let mut moved = 0;
        while self.script.front().is_some_and(|s| s.due(now)) {
            let Some(entry) = self.script.pop_front() else {
                break;
            };
            match entry {
                Scripted::Chunk(chunk) => {
                    self.stats.bytes_released += chunk.data.len() as u64;
                    self.published.push(IngestItem::Chunk(chunk));
                }
                Scripted::State(state) => {
                    if state == IngestState::Connected {
                        self.stats.connections += 1;
                    }
                    self.published.push(IngestItem::State(state));
                }
            }
            moved += 1;
        }
        moved
    }
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    // A test thread that panicked while holding the lock leaves plain data behind;
    // the next test step still reads it.
    shared
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The test's handle on the fake: scripts items and inspects what the code under
/// test did. Cheap to clone.
#[derive(Clone, Default)]
pub struct FakeIngestControl {
    shared: Arc<Mutex<Shared>>,
}

impl std::fmt::Debug for FakeIngestControl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeIngestControl").finish_non_exhaustive()
    }
}

impl FakeIngestControl {
    /// Scripts a state change. It is published after every item scripted before it.
    pub fn state(&self, state: IngestState) -> &Self {
        lock(&self.shared).script.push_back(Scripted::State(state));
        self
    }

    /// Scripts a chunk released at `release`.
    pub fn chunk(&self, data: impl Into<Bytes>, release: Timestamp) -> &Self {
        self.push_chunk(IngestChunk::new(data.into(), release))
    }

    /// Scripts a chunk released at `release` after lost data.
    pub fn chunk_after_gap(&self, data: impl Into<Bytes>, release: Timestamp) -> &Self {
        self.push_chunk(IngestChunk::new(data.into(), release).with_gap())
    }

    /// Scripts `stream` cut into chunks of [`SRT_TS_PAYLOAD`] bytes (the last may be
    /// shorter), the first released at `first`, each next one `step` later. Returns
    /// the release time of the last chunk, or `first` for an empty stream.
    pub fn stream(&self, stream: &[u8], first: Timestamp, step: Duration) -> Timestamp {
        let mut release = first;
        let mut last = first;
        let mut shared = lock(&self.shared);
        for piece in stream.chunks(SRT_TS_PAYLOAD) {
            shared.script.push_back(Scripted::Chunk(IngestChunk::new(
                Bytes::copy_from_slice(piece),
                release,
            )));
            last = release;
            release = release + step;
        }
        last
    }

    fn push_chunk(&self, chunk: IngestChunk) -> &Self {
        if !chunk.data.is_empty() {
            lock(&self.shared).script.push_back(Scripted::Chunk(chunk));
        }
        self
    }

    /// Publishes every due item of the running session and rings its `Wake` once if
    /// anything was published, as the I/O thread does once per batch. Returns how
    /// many items were published; 0 when no session runs.
    pub fn pump(&self) -> usize {
        let (moved, wake) = {
            let mut shared = lock(&self.shared);
            let moved = shared.publish_due();
            let wake = (moved > 0)
                .then(|| shared.running.as_ref().map(|r| Arc::clone(&r.wake)))
                .flatten();
            if wake.is_some() {
                shared.wakes += 1;
            }
            (moved, wake)
        };
        // Rung outside the lock: the owner may take at once.
        if let Some(wake) = wake {
            wake.wake();
        }
        moved
    }

    /// Scripted items not yet published.
    pub fn pending(&self) -> usize {
        lock(&self.shared).script.len()
    }

    /// Published items the session has not handed out yet.
    pub fn untaken(&self) -> usize {
        lock(&self.shared).published.len()
    }

    /// The release time of the next scripted chunk, if the script's head is one.
    pub fn next_release(&self) -> Option<Timestamp> {
        match lock(&self.shared).script.front() {
            Some(Scripted::Chunk(chunk)) => Some(chunk.release),
            _ => None,
        }
    }

    /// Sets the counters `stats` reports (`bytes_released` and `connections` keep
    /// counting from the given values).
    pub fn set_stats(&self, stats: IngestStats) {
        lock(&self.shared).stats = stats;
    }

    /// Makes the next `create` fail with `error`.
    pub fn fail_next_create(&self, error: CreateError) {
        lock(&self.shared).fail_create = Some(error);
    }

    /// Makes the next `start` fail with `error`.
    pub fn fail_next_start(&self, error: StartError) {
        lock(&self.shared).fail_start = Some(error);
    }

    /// Every configuration passed to a successful `create`, oldest first.
    pub fn configs(&self) -> Vec<IngestConfig> {
        lock(&self.shared).configs.clone()
    }

    /// Sessions started.
    pub fn starts(&self) -> u32 {
        lock(&self.shared).starts
    }

    /// Sessions stopped (by `stop` or `Drop`), each counted once.
    pub fn stops(&self) -> u32 {
        lock(&self.shared).stops
    }

    /// True while a session is started and not stopped.
    pub fn running(&self) -> bool {
        lock(&self.shared).running.is_some()
    }

    /// Times [`FakeIngestControl::pump`] rang a session's `Wake`.
    pub fn wakes(&self) -> u64 {
        lock(&self.shared).wakes
    }
}

/// The fake factory. Declares `ingest.schemes = [srt]` and
/// `ingest.container = [container.mpegts]`.
#[derive(Debug, Clone, Default)]
pub struct FakeIngest {
    control: FakeIngestControl,
}

impl FakeIngest {
    /// A fake with an empty script.
    pub fn new() -> Self {
        Self::default()
    }

    /// The test's handle.
    pub fn control(&self) -> FakeIngestControl {
        self.control.clone()
    }
}

impl AdapterFactory for FakeIngest {
    fn id(&self) -> AdapterId {
        AdapterId::new(FAKE_INGEST_ID)
    }

    fn display_name(&self) -> &str {
        "Fake ingest"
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

impl IngestFactory for FakeIngest {
    fn create(&self, config: IngestConfig) -> Result<Box<dyn IngestSession>, CreateError> {
        let mut shared = lock(&self.control.shared);
        if let Some(error) = shared.fail_create.take() {
            return Err(error);
        }
        config.validate()?;
        shared.configs.push(config.clone());
        Ok(Box::new(FakeSession {
            shared: Arc::clone(&self.control.shared),
            config,
            phase: Phase::Created,
        }))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Created,
    Started(u64),
    Stopped,
}

/// A fake session. Shares its script with the [`FakeIngestControl`].
struct FakeSession {
    shared: Arc<Mutex<Shared>>,
    config: IngestConfig,
    phase: Phase,
}

impl FakeSession {
    fn is_current(&self, shared: &Shared) -> bool {
        matches!(self.phase, Phase::Started(g)
            if shared.running.as_ref().is_some_and(|r| r.generation == g))
    }
}

impl IngestSession for FakeSession {
    fn start(&mut self) -> Result<(), StartError> {
        if self.phase != Phase::Created {
            return Err(StartError::AlreadyStarted);
        }
        let mut shared = lock(&self.shared);
        if let Some(error) = shared.fail_start.take() {
            return Err(error);
        }
        shared.generation += 1;
        let generation = shared.generation;
        // A newer session replaces an older one still running (the test forgot to
        // stop it, or the code under test leaked it: `stops` shows which).
        shared.published.clear();
        shared.running = Some(Running {
            generation,
            clock: Arc::clone(&self.config.clock),
            wake: Arc::clone(&self.config.wake),
        });
        shared.starts += 1;
        self.phase = Phase::Started(generation);
        Ok(())
    }

    fn take(&mut self, out: &mut Vec<IngestItem>) -> usize {
        let mut shared = lock(&self.shared);
        if !self.is_current(&shared) {
            return 0;
        }
        shared.publish_due();
        let moved = shared.published.len();
        out.append(&mut shared.published);
        moved
    }

    fn stats(&self) -> IngestStats {
        lock(&self.shared).stats
    }

    fn stop(&mut self) {
        if let Phase::Started(_) = self.phase {
            let mut shared = lock(&self.shared);
            if self.is_current(&shared) {
                shared.running = None;
                shared.published.clear();
                shared.script.clear();
            }
            shared.stops += 1;
        }
        self.phase = Phase::Stopped;
    }
}

impl Drop for FakeSession {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests;
