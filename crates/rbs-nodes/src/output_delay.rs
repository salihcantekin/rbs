//! The output node's stream delay stage (ADR-0250 decisions 3, 4, 6 and 8).
//!
//! [`crate::OutputNode`] takes a [`DelayPolicy`] type parameter beside its span policy
//! and its gate. [`NoDelay`], the default, compiles to nothing: an output built without
//! a delay runs exactly the code it ran before (P13). [`PacketDelay`] is built only for
//! a stream whose delay setting is on; it keeps a [`DelayQueue`] and a control handle.
//!
//! Real-time contract: the queue and every vector are reserved in `prepare`; requests
//! arrive as atomics set by the control thread and are read once per tick; packets
//! dropped by a safe cut or End now are handed to a reaper thread through bounded
//! channels (`try_send` / `try_recv` never wait or allocate). No lock in `process`.
//!
//! An output with a delay must not be given encoder feedback
//! ([`crate::OutputNode::with_encoder_feedback`]): a keyframe or bitrate change made now
//! would reach viewers one delay late (decision 7). The host leaves it out.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::thread::JoinHandle;
use std::time::Duration;

use rbs_core::media::{EncodedPacket, StreamDescriptor, StreamIndex, StreamParams};
use rbs_core::time::Timestamp;
use rbs_graph::runtime::NodeError;

use crate::delay::{DelayLimits, DelayMode, DelayQueue};
use crate::replay::RingEntry;

/// Batches of dropped packets circulating between the stage and its reaper.
const BATCHES: usize = 2;
/// `cut_at` value meaning "no request".
const NONE: u64 = u64::MAX;

/// What the output node asks of its delay stage. Chosen when the node is built.
pub trait DelayPolicy: Send + 'static {
    /// `false` compiles every delay call in the output node away.
    const DELAYS: bool;
    /// Reserves the stage's storage and starts its reaper (control thread).
    fn prepare(&mut self, streams: &[StreamDescriptor]) -> Result<(), NodeError>;
    /// **Hot.** One arriving packet; packets released early go to `out`.
    fn push(&mut self, stream: usize, packet: &EncodedPacket, out: &mut Vec<RingEntry>);
    /// **Hot.** Once per tick, after the tick's packets: applies requests and moves
    /// the packets due at `now` to `out`.
    fn tick(&mut self, now: Timestamp, out: &mut Vec<RingEntry>);
    /// Whether nothing at or before the end is left to send (decision 6).
    fn drained(&self) -> bool;
    /// Frees everything and stops the reaper (control thread).
    fn release(&mut self);
    /// Room `out` needs, reserved by the node in `prepare`.
    fn out_capacity(&self) -> usize;
}

/// No delay. No code runs.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoDelay;

impl DelayPolicy for NoDelay {
    const DELAYS: bool = false;
    #[inline(always)]
    fn prepare(&mut self, _: &[StreamDescriptor]) -> Result<(), NodeError> {
        Ok(())
    }
    #[inline(always)]
    fn push(&mut self, _: usize, _: &EncodedPacket, _: &mut Vec<RingEntry>) {}
    #[inline(always)]
    fn tick(&mut self, _: Timestamp, _: &mut Vec<RingEntry>) {}
    #[inline(always)]
    fn drained(&self) -> bool {
        true
    }
    #[inline(always)]
    fn release(&mut self) {}
    #[inline(always)]
    fn out_capacity(&self) -> usize {
        0
    }
}

/// The state `stream.state` reports (ADR-0250 decision 13), as last published.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DelaySnapshot {
    /// The queue's mode.
    pub mode: DelayMode,
    /// Delayed and the delay is whole ([`crate::delay::DelayStatus::full`]).
    pub full: bool,
    /// Time queued now.
    pub held: Duration,
    /// Payload bytes queued.
    pub bytes: u64,
    /// Packets released early because the queue was full.
    pub shrunk: u64,
    /// Packets dropped by safe cuts and End now.
    pub dropped: u64,
    /// Packets freed in `process` because the reaper had no room (should stay 0).
    pub inline_frees: u64,
    /// Video packets in the stored safe run (decision 9).
    pub safe_run: u32,
}

/// The control thread's side of a delay stage.
#[derive(Debug)]
pub struct DelayHandle {
    cut_at: AtomicU64,
    back_at: AtomicU64,
    end_at: AtomicU64,
    audio_lead_ns: AtomicU64,
    /// The earliest audio time of the next cut's join (0: the join time itself).
    audio_from_ns: AtomicU64,
    end_now: AtomicBool,
    mode: AtomicU8,
    full: AtomicBool,
    held_ns: AtomicU64,
    bytes: AtomicU64,
    shrunk: AtomicU64,
    dropped: AtomicU64,
    inline_frees: AtomicU64,
    safe_run: AtomicU32,
    drained: AtomicBool,
}

impl DelayHandle {
    fn new() -> Self {
        Self {
            cut_at: AtomicU64::new(NONE),
            back_at: AtomicU64::new(NONE),
            end_at: AtomicU64::new(NONE),
            audio_lead_ns: AtomicU64::new(0),
            audio_from_ns: AtomicU64::new(0),
            end_now: AtomicBool::new(false),
            mode: AtomicU8::new(mode_code(DelayMode::Delayed)),
            full: AtomicBool::new(false),
            held_ns: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
            shrunk: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
            inline_frees: AtomicU64::new(0),
            safe_run: AtomicU32::new(0),
            drained: AtomicBool::new(false),
        }
    }

    /// Asks for a safe cut joining at `at` (`J`, a render tick time at least two render
    /// periods ahead); `audio_lead` is the audio codec's delay. A request not yet
    /// served is replaced.
    pub fn request_safe_cut(&self, at: Timestamp, audio_lead: Duration) {
        self.request_safe_cut_av(at, at, audio_lead);
    }

    /// [`DelayHandle::request_safe_cut`] whose audio joins from `audio_from` when that
    /// is later than `at`: the time the mixer first mixed the safe scene's sound, so no
    /// sound of the scene cut away from reaches viewers (ADR-0250 decision 8).
    pub fn request_safe_cut_av(&self, at: Timestamp, audio_from: Timestamp, audio_lead: Duration) {
        let lead = u64::try_from(audio_lead.as_nanos()).unwrap_or(u64::MAX);
        self.audio_lead_ns.store(lead, Ordering::Relaxed);
        self.audio_from_ns
            .store(audio_from.as_nanos(), Ordering::Relaxed);
        // A Back to program still waiting for its safe run is given up: the new cut
        // starts another one.
        self.back_at.store(NONE, Ordering::Relaxed);
        // Released after the lead: the stage reads `cut_at` with Acquire.
        self.cut_at
            .store(at.as_nanos().min(NONE - 1), Ordering::Release);
    }

    /// The scene target's first step (ADR-0250 decision 8): drop what is queued and
    /// send nothing until a later [`DelayHandle::request_safe_cut`] names the join
    /// time, which is known only once the program compositor drew the safe scene.
    pub fn request_await_join(&self, audio_lead: Duration) {
        self.request_safe_cut(Timestamp::from_nanos(NONE - 1), audio_lead);
    }

    /// Asks for Back to program joining at `at` (`R`, decision 9). The stage applies it
    /// once the safe run holds two pictures; until then the request waits. Also used
    /// by Restore delay after a still safe cut. `audio_lead` as for a cut.
    pub fn request_back_to_program(&self, at: Timestamp, audio_lead: Duration) {
        let lead = u64::try_from(audio_lead.as_nanos()).unwrap_or(u64::MAX);
        self.audio_lead_ns.store(lead, Ordering::Relaxed);
        self.back_at
            .store(at.as_nanos().min(NONE - 1), Ordering::Release);
    }

    /// Ends the stream at `at` (decision 6): later packets are not taken; the output's
    /// tail is done when [`DelayHandle::drained`] says so.
    pub fn request_end(&self, at: Timestamp) {
        self.end_at
            .store(at.as_nanos().min(NONE - 1), Ordering::Release);
    }

    /// Whether an ended stream has sent everything up to its end (published by the
    /// stage each tick; `false` until an end was requested and applied).
    pub fn drained(&self) -> bool {
        self.drained.load(Ordering::Acquire)
    }

    /// Asks the stage to drop what is queued (End now).
    pub fn request_end_now(&self) {
        self.end_now.store(true, Ordering::Release);
    }

    /// The state last published by the stage.
    pub fn snapshot(&self) -> DelaySnapshot {
        DelaySnapshot {
            mode: mode_from(self.mode.load(Ordering::Relaxed)),
            full: self.full.load(Ordering::Relaxed),
            held: Duration::from_nanos(self.held_ns.load(Ordering::Relaxed)),
            bytes: self.bytes.load(Ordering::Relaxed),
            shrunk: self.shrunk.load(Ordering::Relaxed),
            dropped: self.dropped.load(Ordering::Relaxed),
            inline_frees: self.inline_frees.load(Ordering::Relaxed),
            safe_run: self.safe_run.load(Ordering::Relaxed),
        }
    }
}

fn mode_code(mode: DelayMode) -> u8 {
    match mode {
        DelayMode::Delayed => 0,
        DelayMode::Cutting => 1,
        DelayMode::Safe => 2,
        DelayMode::Rebuilding => 3,
    }
}

fn mode_from(code: u8) -> DelayMode {
    match code {
        1 => DelayMode::Cutting,
        2 => DelayMode::Safe,
        3 => DelayMode::Rebuilding,
        _ => DelayMode::Delayed,
    }
}

type Batch = Vec<RingEntry>;

/// The delay stage of a delayed stream's output node.
pub struct PacketDelay {
    limits: DelayLimits,
    handle: Arc<DelayHandle>,
    queue: Option<DelayQueue>,
    dropped: Batch,
    to_reaper: Option<SyncSender<Batch>>,
    from_reaper: Option<Receiver<Batch>>,
    reaper: Option<JoinHandle<()>>,
    /// An end time was applied to the queue.
    ending: bool,
}

impl PacketDelay {
    /// A stage with these bounds. Nothing is reserved until `prepare`.
    pub fn new(limits: DelayLimits) -> Self {
        Self {
            limits,
            handle: Arc::new(DelayHandle::new()),
            queue: None,
            dropped: Vec::new(),
            to_reaper: None,
            from_reaper: None,
            reaper: None,
            ending: false,
        }
    }

    /// The handle the control thread keeps.
    pub fn handle(&self) -> Arc<DelayHandle> {
        Arc::clone(&self.handle)
    }

    /// Hands the dropped packets to the reaper. Never waits: with no emptied batch to
    /// swap in, the packets stay for the next tick.
    fn hand_off(&mut self) {
        if self.dropped.is_empty() {
            return;
        }
        let (Some(tx), Some(rx)) = (&self.to_reaper, &self.from_reaper) else {
            return;
        };
        let Ok(fresh) = rx.try_recv() else {
            return;
        };
        let full = std::mem::replace(&mut self.dropped, fresh);
        if let Err(e) = tx.try_send(full) {
            let (TrySendError::Full(b) | TrySendError::Disconnected(b)) = e;
            self.dropped = b;
        }
    }

    fn publish(&self) {
        let Some(q) = &self.queue else { return };
        let s = q.status();
        let h = &self.handle;
        h.mode.store(mode_code(s.mode), Ordering::Relaxed);
        h.full.store(s.full, Ordering::Relaxed);
        h.held_ns.store(
            u64::try_from(s.held.as_nanos()).unwrap_or(u64::MAX),
            Ordering::Relaxed,
        );
        h.bytes.store(s.bytes as u64, Ordering::Relaxed);
        h.shrunk.store(s.shrunk, Ordering::Relaxed);
        h.dropped.store(s.dropped, Ordering::Relaxed);
        h.inline_frees.store(s.inline_frees, Ordering::Relaxed);
        h.safe_run.store(
            u32::try_from(s.safe_run).unwrap_or(u32::MAX),
            Ordering::Relaxed,
        );
    }
}

impl DelayPolicy for PacketDelay {
    const DELAYS: bool = true;

    fn prepare(&mut self, streams: &[StreamDescriptor]) -> Result<(), NodeError> {
        if self.queue.is_some() {
            return Err(NodeError::Permanent("a delay stage starts once"));
        }
        let video = streams
            .iter()
            .position(|s| matches!(s.params, StreamParams::Video { .. }))
            .unwrap_or(0);
        let video = StreamIndex(u16::try_from(video).unwrap_or(0));
        let capacity = self.limits.capacity.max(1);
        self.queue = Some(DelayQueue::new(self.limits, video, streams.len()));
        self.dropped = Vec::with_capacity(capacity);
        let (to_reaper, reaper_rx) = sync_channel::<Batch>(BATCHES);
        let (back_tx, from_reaper) = sync_channel::<Batch>(BATCHES);
        for _ in 0..BATCHES - 1 {
            let _ = back_tx.try_send(Vec::with_capacity(capacity));
        }
        let thread = std::thread::Builder::new()
            .name("rbs-delay-reaper".into())
            .spawn(move || {
                while let Ok(mut batch) = reaper_rx.recv() {
                    batch.clear();
                    let _ = back_tx.try_send(batch);
                }
            })
            .map_err(|_| NodeError::Permanent("the delay reaper thread cannot start"))?;
        self.to_reaper = Some(to_reaper);
        self.from_reaper = Some(from_reaper);
        self.reaper = Some(thread);
        Ok(())
    }

    #[inline]
    fn push(&mut self, stream: usize, packet: &EncodedPacket, out: &mut Vec<RingEntry>) {
        let Some(q) = self.queue.as_mut() else { return };
        let entry = RingEntry {
            stream: StreamIndex(stream as u16),
            packet: packet.clone(),
        };
        q.push(entry, &mut self.dropped, &mut |r| {
            // `out` is reserved for the whole queue plus a tick's arrivals.
            if out.len() < out.capacity() {
                out.push(r);
            }
        });
    }

    fn tick(&mut self, now: Timestamp, out: &mut Vec<RingEntry>) {
        let Some(q) = self.queue.as_mut() else { return };
        let h = &self.handle;
        if h.end_now.swap(false, Ordering::Acquire) {
            q.clear(&mut self.dropped);
        }
        let cut = h.cut_at.swap(NONE, Ordering::Acquire);
        if cut != NONE {
            let lead = Duration::from_nanos(h.audio_lead_ns.load(Ordering::Relaxed));
            q.safe_cut(Timestamp::from_nanos(cut), lead, &mut self.dropped);
            q.audio_from(Timestamp::from_nanos(
                h.audio_from_ns.load(Ordering::Relaxed),
            ));
        }
        let back = h.back_at.load(Ordering::Acquire);
        if back != NONE {
            let lead = Duration::from_nanos(h.audio_lead_ns.load(Ordering::Relaxed));
            let back_to = q.back_to_program(Timestamp::from_nanos(back), lead, &mut |r| {
                if out.len() < out.capacity() {
                    out.push(r);
                }
            });
            if back_to {
                // Only clears the request this stage applied; a newer one stays.
                let _ = h
                    .back_at
                    .compare_exchange(back, NONE, Ordering::AcqRel, Ordering::Relaxed);
            }
        }
        let end = h.end_at.load(Ordering::Acquire);
        if end != NONE && !self.ending {
            q.end_at(Timestamp::from_nanos(end));
            self.ending = true;
        }
        q.release(now, &mut |r| {
            if out.len() < out.capacity() {
                out.push(r);
            }
        });
        self.hand_off();
        self.publish();
        if self.ending && self.queue.as_ref().is_some_and(DelayQueue::is_empty) {
            self.handle.drained.store(true, Ordering::Release);
        }
    }

    fn drained(&self) -> bool {
        self.queue.as_ref().is_none_or(DelayQueue::is_empty)
    }

    fn release(&mut self) {
        // Control thread: freeing the queued packets here is allowed.
        if let Some(mut q) = self.queue.take() {
            q.clear(&mut self.dropped);
        }
        self.dropped = Vec::new();
        self.to_reaper = None;
        self.from_reaper = None;
        if let Some(t) = self.reaper.take() {
            let _ = t.join();
        }
    }

    fn out_capacity(&self) -> usize {
        self.limits.capacity.max(1).saturating_mul(2)
    }
}
