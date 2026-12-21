//! The sans-IO half of the ingest adapter: turns the receiver's events and
//! released packets into the port's items (states and chunks), batches chunks
//! (at most one publish per `RELEASE_BATCH`, one ring each), bounds the queue to
//! the owner in bytes, and keeps the counters. Driven by `(now, datagram)` and
//! timer calls like the receiver, so the port's rules are tested on an injected
//! clock (`docs/specs/ingest-port.md`, invariants 3 to 7, 11 and 12).

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use bytes::{Bytes, BytesMut};
use rbs_core::time::Timestamp;
use rbs_ingest::{
    IngestChunk, IngestItem, IngestMode, IngestState, IngestStats, LossReason, RELEASE_BATCH,
    RefusalReason, Wake,
};

use crate::recv::{self, Event, LostReason, Receiver, Refusal};

/// How often the shared counters are refreshed while running.
const STATS_EVERY: Duration = Duration::from_millis(250);

/// What the owner takes, bounded in bytes (invariant 7).
pub(crate) struct Outbox {
    items: VecDeque<IngestItem>,
    bytes: usize,
    bound: usize,
    /// A chunk was dropped and no later chunk is queued yet to carry the gap.
    gap_next: bool,
    /// Chunks dropped because the owner fell behind.
    pub dropped: u64,
}

impl Outbox {
    pub(crate) fn new(bound: usize) -> Self {
        Self {
            items: VecDeque::with_capacity(256),
            bytes: 0,
            bound,
            gap_next: false,
            dropped: 0,
        }
    }

    fn push_state(&mut self, state: IngestState) {
        self.items.push_back(IngestItem::State(state));
    }

    fn push_chunk(&mut self, mut chunk: IngestChunk) {
        if std::mem::take(&mut self.gap_next) {
            chunk.after_gap = true;
        }
        self.bytes += chunk.data.len();
        self.items.push_back(IngestItem::Chunk(chunk));
        while self.bytes > self.bound {
            let Some(i) = self
                .items
                .iter()
                .position(|it| matches!(it, IngestItem::Chunk(_)))
            else {
                break;
            };
            if let Some(IngestItem::Chunk(old)) = self.items.remove(i) {
                self.bytes -= old.data.len();
                self.dropped += 1;
            }
            // The next chunk, if queued, is now after a gap.
            match self.items.iter_mut().skip(i).find_map(|it| match it {
                IngestItem::Chunk(c) => Some(c),
                _ => None,
            }) {
                Some(next) => next.after_gap = true,
                None => self.gap_next = true,
            }
        }
    }

    /// Moves every item to `out`; returns how many.
    pub(crate) fn take(&mut self, out: &mut Vec<IngestItem>) -> usize {
        let n = self.items.len();
        out.extend(self.items.drain(..));
        self.bytes = 0;
        n
    }

    /// Drops everything (on stop).
    pub(crate) fn clear(&mut self) {
        self.items.clear();
        self.bytes = 0;
    }
}

/// What the I/O thread and the session share.
pub(crate) struct Shared {
    pub outbox: Mutex<Outbox>,
    pub stats: Mutex<IngestStats>,
}

/// Locks a mutex, taking the data even if a thread panicked while holding it (the
/// data are plain queues and counters, always consistent between statements).
pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Shared {
    pub(crate) fn new(bound: usize) -> Arc<Self> {
        Arc::new(Self {
            outbox: Mutex::new(Outbox::new(bound)),
            stats: Mutex::new(IngestStats::default()),
        })
    }
}

/// Room the batch buffer gets when it is full: 64 packets of 1316 bytes. Chunks
/// handed to the owner keep the old buffer alive, so a full buffer is replaced (or
/// reclaimed in place once every chunk of it is dropped). The receive path's
/// allocations are therefore bounded by the released bytes: at most two per
/// `BATCH_ROOM` bytes (the buffer and, at its first split, its shared header),
/// about 0.03 per 1316-byte packet (`tests/alloc_per_recv.rs`).
pub(crate) const BATCH_ROOM: usize = 64 * 1316;

/// Released chunks waiting for the next publish: one buffer for many batches,
/// split into the chunks without copying.
struct Batch {
    buf: BytesMut,
    marks: Vec<(usize, Duration, bool)>,
    last_publish: Option<Duration>,
}

impl Batch {
    fn due(&self) -> Option<Duration> {
        if self.marks.is_empty() {
            return None;
        }
        Some(
            self.last_publish
                .map_or(Duration::ZERO, |t| t + RELEASE_BATCH),
        )
    }
}

/// How a caller attempt or connection ended, for the I/O thread's back-off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    Connected,
    Refused(RefusalReason),
    Lost,
}

/// The port side of one session.
pub(crate) struct Driver {
    pub rx: Receiver,
    mode: IngestMode,
    shared: Arc<Shared>,
    wake: Arc<dyn Wake>,
    batch: Batch,
    last_state: Option<IngestState>,
    last_release: Duration,
    released_bytes: u64,
    connections: u32,
    stats_due: Duration,
    rate_since: Duration,
    rate_bytes: u64,
    bitrate: Option<u64>,
    /// Events seen since the I/O thread last asked.
    pub outcomes: VecDeque<Outcome>,
    /// When the current connection was made.
    pub connected_at: Option<Duration>,
}

impl Driver {
    pub(crate) fn new(
        rx: Receiver,
        mode: IngestMode,
        shared: Arc<Shared>,
        wake: Arc<dyn Wake>,
    ) -> Self {
        Self {
            rx,
            mode,
            shared,
            wake,
            batch: Batch {
                buf: BytesMut::with_capacity(BATCH_ROOM),
                marks: Vec::with_capacity(64),
                last_publish: None,
            },
            last_state: None,
            last_release: Duration::ZERO,
            released_bytes: 0,
            connections: 0,
            stats_due: Duration::ZERO,
            rate_since: Duration::ZERO,
            rate_bytes: 0,
            bitrate: None,
            outcomes: VecDeque::with_capacity(4),
            connected_at: None,
        }
    }

    /// Publishes a state change (only a change: a repeated listener refusal is
    /// shown once).
    pub(crate) fn state(&mut self, state: IngestState) {
        if self.last_state == Some(state) {
            return;
        }
        self.last_state = Some(state);
        lock(&self.shared.outbox).push_state(state);
        self.wake.wake();
    }

    pub(crate) fn last_state(&self) -> Option<IngestState> {
        self.last_state
    }

    /// A received datagram.
    pub(crate) fn datagram(&mut self, now: Duration, from: SocketAddr, data: &[u8]) {
        self.rx.handle(now, from, data);
        self.settle(now);
    }

    /// The timers.
    pub(crate) fn timer(&mut self, now: Duration) {
        self.rx.handle_timeout(now);
        self.settle(now);
    }

    /// When the driver next has work, `None` when only a datagram can bring any.
    pub(crate) fn next_wake(&self) -> Option<Duration> {
        let mut t = self.rx.poll_timeout();
        if let Some(due) = self.batch.due() {
            t = Some(t.map_or(due, |t| t.min(due)));
        }
        if self.rx.is_connected() {
            t = Some(t.map_or(self.stats_due, |t| t.min(self.stats_due)));
        }
        t
    }

    /// Handles the receiver's events and releases, publishes a due batch.
    fn settle(&mut self, now: Duration) {
        while let Some(event) = self.rx.poll_event() {
            self.event(now, event);
        }
        self.release(now);
        if self.batch.due().is_some_and(|due| now >= due) {
            self.publish(now);
        }
        if now >= self.stats_due {
            self.update_stats(now);
        }
    }

    fn event(&mut self, now: Duration, event: Event) {
        match event {
            Event::Connected { .. } => {
                self.batch.buf.clear();
                self.batch.marks.clear();
                self.last_release = Duration::ZERO;
                self.connections += 1;
                self.connected_at = Some(now);
                self.rate_since = now;
                self.rate_bytes = self.rx.stats().bytes;
                self.bitrate = None;
                self.state(IngestState::Connected);
                self.outcomes.push_back(Outcome::Connected);
                self.update_stats(now);
            }
            Event::Refused(r) => {
                let reason = refusal(r);
                self.state(IngestState::Refused(reason));
                self.outcomes.push_back(Outcome::Refused(reason));
            }
            Event::CallerRefused(r) => {
                if self.mode == IngestMode::Listener {
                    self.state(IngestState::Refused(refusal(r)));
                }
            }
            Event::Lost(l) => {
                // What this connection released goes out before its end.
                self.release(now);
                self.publish(now);
                self.state(IngestState::Lost(match l {
                    LostReason::PeerClosed => LossReason::PeerClosed,
                    LostReason::Silence => LossReason::TimedOut,
                }));
                self.outcomes.push_back(Outcome::Lost);
                if self.mode == IngestMode::Listener {
                    self.state(IngestState::Listening);
                }
                self.update_stats(now);
            }
        }
    }

    fn release(&mut self, now: Duration) {
        let batch = &mut self.batch;
        let last = &mut self.last_release;
        let released = &mut self.released_bytes;
        self.rx.release(now, |payload, at, gap| {
            if payload.is_empty() {
                return;
            }
            // Never backwards within a connection (drift corrections move the
            // base by microseconds).
            *last = (*last).max(at);
            if batch.buf.capacity() - batch.buf.len() < payload.len() {
                // Full: a new buffer with room for many packets, not one packet's
                // growth (the hot-path bound above).
                batch.buf.reserve(BATCH_ROOM.max(payload.len()));
            }
            batch.buf.extend_from_slice(payload);
            batch.marks.push((batch.buf.len(), *last, gap));
            *released += payload.len() as u64;
        });
    }

    /// Publishes the batch: one buffer, split into chunks, one ring.
    fn publish(&mut self, now: Duration) {
        if self.batch.marks.is_empty() {
            return;
        }
        self.batch.last_publish = Some(now);
        let all: Bytes = self.batch.buf.split().freeze();
        let mut start = 0;
        {
            let mut outbox = lock(&self.shared.outbox);
            for &(end, at, gap) in &self.batch.marks {
                let mut chunk = IngestChunk::new(all.slice(start..end), timestamp(at));
                if gap {
                    chunk = chunk.with_gap();
                }
                outbox.push_chunk(chunk);
                start = end;
            }
        }
        self.batch.marks.clear();
        self.wake.wake();
    }

    /// After a caught panic on the I/O thread: the receiver forgets its connection
    /// or attempt (a listener listens again on its next socket), and released bytes
    /// not yet published are dropped (the state already says the connection was
    /// lost). Counters and the last published state are kept.
    pub(crate) fn reset_after_panic(&mut self) {
        self.rx.reset_after_fault();
        self.batch.buf.clear();
        self.batch.marks.clear();
        self.outcomes.clear();
        self.connected_at = None;
    }

    /// Ends the session's connection with a shutdown (on stop), and publishes the
    /// final counts: stats are otherwise written only every [`STATS_EVERY`], so bytes
    /// released since the last write were missing after a stop (Windows CI,
    /// 2026-12-21: `bytes_released` read 0 after every byte had arrived).
    pub(crate) fn close(&mut self, now: Duration) {
        self.rx.close(now);
        self.update_stats(now);
    }

    fn update_stats(&mut self, now: Duration) {
        self.stats_due = now + STATS_EVERY;
        let r = self.rx.stats();
        if self.rx.is_connected() && now >= self.rate_since + Duration::from_secs(1) {
            let secs = (now - self.rate_since).as_secs_f64();
            self.bitrate = Some(((r.bytes - self.rate_bytes) as f64 * 8.0 / secs) as u64);
            self.rate_since = now;
            self.rate_bytes = r.bytes;
        }
        let connected = self.rx.is_connected();
        let dropped = lock(&self.shared.outbox).dropped;
        let mut s = IngestStats::default();
        s.rtt = (connected && r.rtt_us > 0).then(|| Duration::from_micros(u64::from(r.rtt_us)));
        s.packets_received = r.packets + r.duplicates;
        s.packets_lost = r.lost;
        s.packets_retransmitted = r.retransmitted;
        s.packets_dropped = r.dropped + r.sender_dropped + dropped;
        s.bytes_released = self.released_bytes;
        s.bitrate_bps = if connected { self.bitrate } else { None };
        s.effective_latency = connected.then(|| Duration::from_millis(u64::from(r.latency_ms)));
        s.connections = self.connections;
        *lock(&self.shared.stats) = s;
    }
}

/// The port's reason for a receiver refusal.
pub(crate) fn refusal(r: Refusal) -> RefusalReason {
    match r {
        Refusal::BadSecret | Refusal::Unsecure => RefusalReason::Passphrase,
        Refusal::StreamId => RefusalReason::StreamId,
        Refusal::Busy | Refusal::Overloaded => RefusalReason::Busy,
        Refusal::NoAnswer => RefusalReason::Unreachable,
        Refusal::Version => RefusalReason::Rejected {
            code: recv::reject::VERSION,
        },
        Refusal::Other(code) => RefusalReason::Rejected { code },
    }
}

pub(crate) fn timestamp(d: Duration) -> Timestamp {
    Timestamp::from_nanos(u64::try_from(d.as_nanos()).unwrap_or(u64::MAX))
}

pub(crate) fn since_zero(t: Timestamp) -> Duration {
    Duration::from_nanos(t.as_nanos())
}
