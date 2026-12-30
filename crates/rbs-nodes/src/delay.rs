//! The stream delay queue and the safe cut's drop and re-stamp (ADR-0250, spec
//! `docs/specs/recording.md`, "Stream delay").
//!
//! A delayed stream's output node puts every encoded packet in a [`DelayQueue`] and
//! writes what it releases. This module is pure logic with no threads and no clock:
//! the caller passes the tick time (`ctx.tick().time`) and a sink for released packets.
//!
//! - **Release** (decision 4): packets leave in arrival order; the head leaves when the
//!   tick time reaches its dts plus the current offset (the delay, or zero while safe).
//! - **Spike** (decision 4): when the reserved capacity or the memory limit would be
//!   exceeded, the oldest packet leaves early, never dropped; [`DelayStatus::shrunk`]
//!   counts it.
//! - **Safe cut** (decision 8): [`DelayQueue::safe_cut`] drops every queued packet and
//!   then drops arriving video until the first keyframe with pts at or after `J`, and
//!   every video packet with pts before `J` after it (leading pictures); each audio
//!   stream joins at its first packet at or after `J` plus the codec delay. Later
//!   packets leave at once, re-stamped so the destination's timeline has no gap.
//! - **Re-stamp** (decision 8): video keeps a signed offset per join: the join keyframe's
//!   new dts is one frame after the last dts sent, its pts stays above the highest pts
//!   sent, and later dts values are clamped above the last one written while they stay
//!   at or below their pts. Each audio stream has its own running clock. At a join of
//!   program (a cut's join and the end of a rebuild) sound takes the picture's offset,
//!   so both keep the sync they had at the encoders; only where that would overlap the
//!   sound already sent does it start at the end of the last packet instead. The safe
//!   run's sound passes in the rebuild loop start at the end of the last packet sent.
//!   Neither kind joins more than half a second behind the other's last packet: it
//!   jumps ahead to it and leaves a gap, so a loop without sound or a late keyframe
//!   cannot put sound and picture seconds apart for the rest of the stream.
//! - **Late keyframe**: sound that waits for a join keyframe and is older than it (plus
//!   the codec delay) is dropped when the keyframe arrives, as the picture of that time
//!   is, so the sound cannot run ahead of the picture.
//!
//! - **Rebuild** (decision 9): while safe, the queue keeps the *safe run*, the original
//!   packets from the join keyframe up to the next keyframe (one keyframe interval; a
//!   keyframe right after the join keyframe belongs to the run, which needs two pictures).
//!   [`DelayQueue::back_to_program`] joins the program at `R` like a cut joins at `J`,
//!   queues it with the full delay and, until its first packet is due, loops the safe
//!   run: video passes start with the run's keyframe and are joined by the video rule,
//!   audio passes are repeated back to back on each audio stream's clock. Audio up to
//!   the run's end is taken even when it arrives after the next keyframe, and after
//!   Back to program too: Restore delay returns as soon as the run holds two pictures,
//!   before its sound has left the audio encoder. A return made while the video run is
//!   still being taken ends the run at `R` less the codec delay. The audio loop starts
//!   once a packet past the run's end has arrived, so a pass is the whole run.
//! - **End** (decision 6): after [`DelayQueue::end_at`], packets past the end time are
//!   not taken; the stream is done when the queue is empty.
//!
//! Real-time contract: [`DelayQueue::new`] reserves all storage; `push`, `release`,
//! `safe_cut` and `clear` never grow it. Packets dropped in bulk go to a vector the
//! caller reserved for the reaper; if it is full they are freed in place and counted
//! in [`DelayStatus::inline_frees`] (should stay 0). A re-stamped packet is a new
//! [`EncodedPacket`] sharing the payload (`Bytes` clone, no copy, no allocation).

use std::collections::VecDeque;
use std::time::Duration;

use rbs_core::media::{EncodedPacket, StreamIndex};
use rbs_core::time::Timestamp;

use crate::replay::RingEntry;

/// The queue's bounds, set when the stream goes live (ADR-0250 decisions 2 and 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DelayLimits {
    /// The stream delay setting, 1 to 120 seconds.
    pub delay: Duration,
    /// Most payload bytes the queue may hold.
    pub memory_limit: usize,
    /// Most packets the queue may hold: the storage reserved at Go live.
    pub capacity: usize,
    /// One video frame at the stream's rate: the gap a join leaves between dts values.
    pub frame: Duration,
}

/// Where the queue is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DelayMode {
    /// Packets wait for the delay (filling until the first release, then full:
    /// [`DelayStatus::full`]).
    Delayed,
    /// A safe cut is waiting for its join keyframe; nothing leaves.
    Cutting,
    /// After a safe cut: packets leave at once (the delay is zero).
    Safe,
    /// Back to program: program packets fill the queue for one delay length while the
    /// safe run is looped (decision 9).
    Rebuilding,
}

/// What the queue holds now, for `stream.state` (ADR-0250 decision 13).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DelayStatus {
    /// Current mode.
    pub mode: DelayMode,
    /// Delayed and a packet left on time since the queue last started to fill: the
    /// delay is whole. Unlike `held`, it does not swing with which stream arrived last.
    pub full: bool,
    /// Time between the oldest and the newest queued packet.
    pub held: Duration,
    /// Payload bytes queued.
    pub bytes: usize,
    /// Packets queued.
    pub packets: usize,
    /// Packets released early because the queue was full (the delay shrank).
    pub shrunk: u64,
    /// Packets dropped by safe cuts and End now.
    pub dropped: u64,
    /// Packets that could not be re-stamped (an inconsistent time; dropped).
    pub unstamped: u64,
    /// Video packets in the stored safe run (decision 9): Back to program is taken
    /// once it holds two.
    pub safe_run: usize,
    /// Packets freed in place because the reaper vector was full.
    pub inline_frees: u64,
}

/// One join's state for one audio stream.
#[derive(Debug, Clone, Copy, Default)]
struct AudioClock {
    /// Signed nanoseconds subtracted from this stream's times.
    shift: i64,
    /// End of the last packet sent, after the shift.
    last_end: Option<u64>,
    /// The next released packet starts a join.
    join: bool,
    /// While cutting: this stream has reached its join time.
    open: bool,
    /// The pending join is a join of program: it takes the picture's offset.
    follow: bool,
    /// The safe run holds a packet of this stream.
    run_has: bool,
    /// The safe run's sound of this stream is complete: a packet at or past the run's
    /// end arrived.
    run_done: bool,
}

/// The video re-stamp.
#[derive(Debug, Clone, Copy, Default)]
struct VideoClock {
    shift: i64,
    last_dts: Option<u64>,
    max_pts: Option<u64>,
    join: bool,
}

/// Entries the safe run may hold, video and audio each; reserved in `new`. Two seconds
/// of 120 fps video, or of 48 kHz AAC, fit.
pub const SAFE_RUN_CAPACITY: usize = 256;

/// How far behind the other kind of stream a join may land, in nanoseconds, before it
/// jumps ahead to it (leaving a gap) instead of continuing back to back: the streams'
/// encoder delays differ by less, and a skew of seconds makes players lose sync and
/// transports drop the newer media (ADR-0250 decision 8).
const ALIGN_SLACK: i64 = 500_000_000;

/// `end_at` value meaning "not ending".
const NOT_ENDING: u64 = u64::MAX;

/// The delay queue of one destination output node.
#[derive(Debug)]
pub struct DelayQueue {
    entries: VecDeque<RingEntry>,
    limits: DelayLimits,
    video: StreamIndex,
    mode: DelayMode,
    /// The safe cut's join time `J`, in nanoseconds.
    cut_at: u64,
    /// The codec delay added to `J` for audio joins.
    audio_lead: u64,
    /// The earliest audio time a join takes before the codec delay: `J`, or later when
    /// the mixer first mixed the safe scene's sound after `J` (decision 8).
    audio_from: u64,
    /// The join keyframe has arrived.
    video_open: bool,
    /// The join keyframe's original (pts, dts), while its join is pending.
    join_key: Option<(u64, u64)>,
    /// A packet left on time since the queue last started to fill.
    full: bool,
    /// At least one join happened, so packets are re-stamped on release.
    joined: bool,
    vclock: VideoClock,
    /// Indexed by stream index; the video stream's slot is unused.
    aclocks: Vec<AudioClock>,
    bytes: usize,
    shrunk: u64,
    dropped: u64,
    unstamped: u64,
    inline_frees: u64,
    /// The safe run's original video packets, in decode order.
    run_v: Vec<RingEntry>,
    /// The safe run's original audio packets, in arrival order.
    run_a: Vec<RingEntry>,
    /// The safe run's video is still being taken (until the next keyframe or a full run).
    capturing: bool,
    /// The pts where the safe run's video ended; audio before it is taken even when it
    /// arrives after the video run closed, so the loop has its sound.
    run_end: u64,
    /// The earliest audio pts of the safe run (its join time plus the codec delay).
    run_a_from: u64,
    /// Loop cursors and the tick times their current passes started.
    vpos: usize,
    apos: usize,
    vbase: Option<u64>,
    abase: Option<u64>,
    /// Packets past this pts are not taken (End stream).
    end_at: u64,
}

impl DelayQueue {
    /// Creates a queue and reserves all its storage. `streams` is the number of the
    /// output's streams; `video` is the one whose keyframes start a join.
    pub fn new(limits: DelayLimits, video: StreamIndex, streams: usize) -> Self {
        Self {
            entries: VecDeque::with_capacity(limits.capacity.max(1)),
            limits,
            video,
            mode: DelayMode::Delayed,
            cut_at: 0,
            audio_lead: 0,
            audio_from: 0,
            video_open: false,
            join_key: None,
            full: false,
            joined: false,
            vclock: VideoClock::default(),
            aclocks: vec![AudioClock::default(); streams.max(usize::from(video.0) + 1)],
            bytes: 0,
            shrunk: 0,
            dropped: 0,
            unstamped: 0,
            inline_frees: 0,
            run_v: Vec::with_capacity(SAFE_RUN_CAPACITY),
            run_a: Vec::with_capacity(SAFE_RUN_CAPACITY),
            capturing: false,
            run_end: u64::MAX,
            run_a_from: 0,
            vpos: 0,
            apos: 0,
            vbase: None,
            abase: None,
            end_at: NOT_ENDING,
        }
    }

    /// What the queue holds now.
    pub fn status(&self) -> DelayStatus {
        let held = match (self.entries.front(), self.entries.back()) {
            (Some(a), Some(b)) => b.packet.dts().saturating_since(a.packet.dts()),
            _ => Duration::ZERO,
        };
        DelayStatus {
            mode: self.mode,
            full: self.mode == DelayMode::Delayed && self.full,
            held,
            bytes: self.bytes,
            packets: self.entries.len(),
            shrunk: self.shrunk,
            dropped: self.dropped,
            unstamped: self.unstamped,
            safe_run: self.run_v.len(),
            inline_frees: self.inline_frees,
        }
    }

    /// **Hot.** Takes one arriving packet. While a safe cut waits for its join, packets
    /// before the join are dropped into `dropped`. When the queue is full, the oldest
    /// packet is released early through `sink`. Does not allocate.
    pub fn push(
        &mut self,
        entry: RingEntry,
        dropped: &mut Vec<RingEntry>,
        sink: &mut impl FnMut(RingEntry),
    ) {
        if entry.packet.pts().as_nanos() > self.end_at {
            self.drop_one(entry, dropped);
            return;
        }
        if self.mode == DelayMode::Rebuilding && self.takes_run_audio(&entry) {
            self.run_a.push(entry);
            return;
        }
        if self.mode != DelayMode::Delayed && !self.admit(&entry, dropped) {
            self.drop_one(entry, dropped);
            return;
        }
        let len = entry.packet.data().len();
        while !self.entries.is_empty()
            && (self.entries.len() >= self.limits.capacity
                || self.bytes + len > self.limits.memory_limit)
        {
            if self.mode == DelayMode::Rebuilding {
                // The queue is full before the program is due: send it now.
                self.leave_loop();
            }
            self.shrunk += 1;
            self.pop_release(sink);
        }
        self.bytes += len;
        self.entries.push_back(entry);
    }

    /// **Hot.** Releases every packet that is due at `now`, oldest first.
    pub fn release(&mut self, now: Timestamp, sink: &mut impl FnMut(RingEntry)) {
        let now = now.as_nanos();
        let delay = duration_nanos(self.limits.delay);
        let offset = match self.mode {
            DelayMode::Delayed => delay,
            DelayMode::Cutting => return,
            DelayMode::Safe => 0,
            DelayMode::Rebuilding => {
                // The program's picture starts at its join keyframe: until that has
                // arrived, queued program sound alone does not end the loop.
                // While ending, the loop ends too, so the queue can drain.
                let due = (self.video_open || self.end_at != NOT_ENDING)
                    && self
                        .entries
                        .front()
                        .is_some_and(|h| h.packet.dts().as_nanos().saturating_add(delay) <= now);
                if !due {
                    self.play_loop(now, sink);
                    return;
                }
                self.leave_loop();
                delay
            }
        };
        while let Some(head) = self.entries.front() {
            if head.packet.dts().as_nanos().saturating_add(offset) > now {
                break;
            }
            self.pop_release(sink);
            self.full |= self.mode == DelayMode::Delayed;
        }
    }

    /// Starts a safe cut joining at `cut_at` (`J`): drops every queued packet into
    /// `dropped` and filters arriving packets until the join (ADR-0250 decision 8).
    /// `audio_lead` is the audio codec's delay. Does not allocate.
    pub fn safe_cut(
        &mut self,
        cut_at: Timestamp,
        audio_lead: Duration,
        dropped: &mut Vec<RingEntry>,
    ) {
        self.clear(dropped);
        self.mode = DelayMode::Cutting;
        self.full = false;
        self.cut_at = cut_at.as_nanos();
        self.audio_lead = duration_nanos(audio_lead);
        self.audio_from = self.cut_at;
        self.video_open = false;
        self.join_key = None;
        self.joined = true;
        self.vclock.join = true;
        for clock in &mut self.aclocks {
            clock.join = true;
            clock.open = false;
            clock.follow = true;
        }
        self.run_v.clear();
        self.run_a.clear();
        self.capturing = true;
        self.run_end = u64::MAX;
        for clock in &mut self.aclocks {
            clock.run_has = false;
            clock.run_done = false;
        }
    }

    /// Back to program joining at `back_at` (`R`, decision 9): program packets before
    /// the first keyframe at or after `R` are dropped, later ones wait for the full
    /// delay while the safe run is looped. Returns `false`, changing nothing, unless
    /// the queue is safe and its safe run holds at least two pictures (a lone IDR
    /// repeated back to back would repeat its `idr_pic_id`); the caller asks again.
    /// Safe packets still queued (pushed in this tick) leave through `sink` first, so
    /// none of them is taken for program.
    pub fn back_to_program(
        &mut self,
        back_at: Timestamp,
        audio_lead: Duration,
        sink: &mut impl FnMut(RingEntry),
    ) -> bool {
        if self.mode != DelayMode::Safe || self.run_v.len() < 2 {
            return false;
        }
        while !self.entries.is_empty() {
            self.pop_release(sink);
        }
        self.mode = DelayMode::Rebuilding;
        self.full = false;
        // The run's sound starts where the safe join's sound did.
        self.run_a_from = self.audio_from.saturating_add(self.audio_lead);
        let back_at = back_at.as_nanos();
        let audio_lead = duration_nanos(audio_lead);
        if self.capturing {
            // Returned while the run was still being taken (Restore delay returns at
            // two pictures): the safe sound lasts until the program's sound at `R`.
            self.capturing = false;
            // A run too short for a packet in that time still takes one (decision 3
            // of ADR-0270, `takes_run_audio`).
            self.run_end = back_at.saturating_sub(audio_lead).max(self.run_a_from);
        }
        self.cut_at = back_at;
        self.audio_lead = audio_lead;
        self.audio_from = self.cut_at;
        self.video_open = false;
        self.join_key = None;
        for clock in &mut self.aclocks {
            clock.open = false;
        }
        self.vpos = 0;
        self.apos = 0;
        self.vbase = None;
        self.abase = None;
        true
    }

    /// Audio of the join in progress passes only from `at` (plus the codec delay) when
    /// that is later than the join time: the safe scene's sound was first mixed then
    /// (ADR-0250 decision 8). An earlier `at` changes nothing; so does a stream that
    /// already joined. Does not allocate.
    pub fn audio_from(&mut self, at: Timestamp) {
        self.audio_from = self.audio_from.max(at.as_nanos());
    }

    /// From now on packets with pts past `at` are not taken (End stream, decision 6).
    pub fn end_at(&mut self, at: Timestamp) {
        self.end_at = at.as_nanos();
    }

    /// Whether nothing is left to send.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Releases the safe run's packets due at `now`: video passes paced by the run's
    /// dts, audio passes back to back by its pts and durations.
    fn play_loop(&mut self, now: u64, sink: &mut impl FnMut(RingEntry)) {
        let frame = duration_nanos(self.limits.frame);
        let run_v = std::mem::take(&mut self.run_v);
        if let (Some(first), Some(last)) = (run_v.first(), run_v.last()) {
            let start = first.packet.dts().as_nanos();
            let span = last.packet.dts().as_nanos().saturating_sub(start) + frame;
            let base = *self.vbase.get_or_insert(now);
            while let Some(e) = run_v.get(self.vpos) {
                let at = base + e.packet.dts().as_nanos().saturating_sub(start);
                if at > now {
                    break;
                }
                if self.vpos == 0 {
                    self.vclock.join = true;
                }
                match self.restamp(e) {
                    Some(out) => sink(out),
                    None => self.unstamped += 1,
                }
                self.vpos += 1;
                if self.vpos == run_v.len() {
                    self.vpos = 0;
                    self.vbase = Some(base + span);
                    break;
                }
            }
        }
        self.run_v = run_v;
        let done = self.run_audio_done();
        let run_a = std::mem::take(&mut self.run_a);
        if let Some(first) = run_a.first().filter(|_| done) {
            let start = first.packet.pts().as_nanos();
            let span = run_a
                .iter()
                .map(|e| audio_end(e.packet.pts().as_nanos(), e.packet.duration()))
                .max()
                .unwrap_or(start)
                .saturating_sub(start)
                .max(1);
            let base = *self.abase.get_or_insert(now);
            while let Some(e) = run_a.get(self.apos) {
                let at = base + e.packet.pts().as_nanos().saturating_sub(start);
                if at > now {
                    break;
                }
                if self.apos == 0 {
                    for clock in &mut self.aclocks {
                        clock.join = true;
                        clock.follow = false;
                    }
                }
                match self.restamp(e) {
                    Some(out) => sink(out),
                    None => self.unstamped += 1,
                }
                self.apos += 1;
                if self.apos == run_a.len() {
                    self.apos = 0;
                    self.abase = Some(base + span);
                    break;
                }
            }
        }
        self.run_a = run_a;
    }

    /// Keeps a released original packet in the safe run while it is being taken.
    fn capture(&mut self, entry: &RingEntry) {
        if self.mode != DelayMode::Safe {
            return;
        }
        let pts = entry.packet.pts().as_nanos();
        if entry.stream == self.video {
            if !self.capturing {
                return;
            }
            if entry.packet.keyframe() && self.run_v.len() >= 2 {
                // The next keyframe ends the run: one keyframe interval. One right after
                // the join keyframe does not: the run could never be returned from.
                self.capturing = false;
                self.run_end = pts;
                return;
            }
            if self.run_v.len() < self.run_v.capacity() {
                self.run_v.push(entry.clone());
            } else {
                self.capturing = false;
                self.run_end = pts;
            }
        } else if let Some(clock) = self.aclocks.get_mut(usize::from(entry.stream.0)) {
            if pts >= self.run_end {
                clock.run_done = true;
            } else if !self.run_v.is_empty() && self.run_a.len() < self.run_a.capacity() {
                // Audio can arrive later than the video of the same time: it is taken
                // up to the run's end even after the video run closed.
                clock.run_has = true;
                self.run_a.push(entry.clone());
            }
        }
    }

    /// While rebuilding: whether an arriving audio packet belongs to the safe run (its
    /// sound came out of the encoder after the return). A stream's run sound is
    /// complete at its first packet past the run's end; that packet is taken when the
    /// stream has none in the run yet, so a run shorter than a packet still has sound.
    fn takes_run_audio(&mut self, entry: &RingEntry) -> bool {
        if entry.stream == self.video
            || self.run_v.is_empty()
            || self.run_a.len() >= self.run_a.capacity()
        {
            return false;
        }
        let pts = entry.packet.pts().as_nanos();
        let (from, end) = (self.run_a_from, self.run_end);
        let Some(clock) = self.aclocks.get_mut(usize::from(entry.stream.0)) else {
            return false;
        };
        if clock.run_done || pts < from {
            return false;
        }
        if pts >= end {
            clock.run_done = true;
            if clock.run_has {
                return false;
            }
        }
        clock.run_has = true;
        true
    }

    /// Whether every audio stream's run sound is complete (or the run is full), so a
    /// loop pass is the whole run.
    fn run_audio_done(&self) -> bool {
        self.run_a.len() >= self.run_a.capacity()
            || self
                .aclocks
                .iter()
                .enumerate()
                .all(|(i, c)| i == usize::from(self.video.0) || c.run_done)
    }

    /// Ends the rebuild loop: the program joins from its next packets (decision 9).
    fn leave_loop(&mut self) {
        self.mode = DelayMode::Delayed;
        self.vclock.join = true;
        for clock in &mut self.aclocks {
            clock.join = true;
            clock.follow = true;
        }
    }

    /// Drops every queued packet into `dropped` (End now, and the start of a safe cut).
    pub fn clear(&mut self, dropped: &mut Vec<RingEntry>) {
        while let Some(old) = self.entries.pop_front() {
            self.drop_one(old, dropped);
        }
        self.bytes = 0;
    }

    /// Whether an arriving packet passes the safe cut's filter. When the join keyframe
    /// comes later than the join time, queued sound older than it is dropped into
    /// `dropped`: the picture of that time is never sent either.
    fn admit(&mut self, entry: &RingEntry, dropped: &mut Vec<RingEntry>) -> bool {
        let pts = entry.packet.pts().as_nanos();
        if entry.stream == self.video {
            if !self.video_open {
                if !(entry.packet.keyframe() && pts >= self.cut_at) {
                    return false;
                }
                self.video_open = true;
                self.join_key = Some((pts, entry.packet.dts().as_nanos()));
                if pts > self.audio_from {
                    self.audio_from = pts;
                    self.drop_audio_before(pts.saturating_add(self.audio_lead), dropped);
                }
                if self.mode == DelayMode::Cutting {
                    self.mode = DelayMode::Safe;
                }
            }
            // Leading pictures after the join keyframe show before it: program content.
            return pts >= self.cut_at;
        }
        let Some(clock) = self.aclocks.get_mut(usize::from(entry.stream.0)) else {
            return true;
        };
        if !clock.open {
            if pts < self.audio_from.saturating_add(self.audio_lead) {
                return false;
            }
            clock.open = true;
        }
        true
    }

    /// Drops queued audio with pts before `floor` and lets each audio stream join again
    /// at its first packet at or after it. Does not allocate.
    fn drop_audio_before(&mut self, floor: u64, dropped: &mut Vec<RingEntry>) {
        for _ in 0..self.entries.len() {
            let Some(e) = self.entries.pop_front() else {
                break;
            };
            if e.stream != self.video && e.packet.pts().as_nanos() < floor {
                self.bytes -= e.packet.data().len();
                self.drop_one(e, dropped);
            } else {
                self.entries.push_back(e);
            }
        }
        // Packets kept are at or past `floor`, and so is every later one of their
        // stream: the filter passes them again.
        for clock in &mut self.aclocks {
            clock.open = false;
        }
    }

    fn drop_one(&mut self, entry: RingEntry, dropped: &mut Vec<RingEntry>) {
        self.dropped += 1;
        if dropped.len() < dropped.capacity() {
            dropped.push(entry);
        } else {
            self.inline_frees += 1;
            drop(entry);
        }
    }

    fn pop_release(&mut self, sink: &mut impl FnMut(RingEntry)) {
        let Some(entry) = self.entries.pop_front() else {
            return;
        };
        self.bytes -= entry.packet.data().len();
        if !self.joined {
            self.note_sent(&entry);
            sink(entry);
            return;
        }
        self.capture(&entry);
        match self.restamp(&entry) {
            Some(out) => sink(out),
            None => self.unstamped += 1,
        }
    }

    /// Records the times of a packet sent before any join, so a later join continues
    /// from them.
    fn note_sent(&mut self, entry: &RingEntry) {
        let p = &entry.packet;
        if entry.stream == self.video {
            self.vclock.last_dts = Some(p.dts().as_nanos());
            self.vclock.max_pts = Some(
                self.vclock
                    .max_pts
                    .map_or(p.pts().as_nanos(), |m| m.max(p.pts().as_nanos())),
            );
        } else if let Some(clock) = self.aclocks.get_mut(usize::from(entry.stream.0)) {
            clock.last_end = Some(audio_end(p.pts().as_nanos(), p.duration()));
        }
    }

    /// The packet with its join's times, or `None` when they cannot be made valid.
    fn restamp(&mut self, entry: &RingEntry) -> Option<RingEntry> {
        let p = &entry.packet;
        let (pts, dts) = (p.pts().as_nanos(), p.dts().as_nanos());
        let (new_pts, new_dts) = if entry.stream == self.video {
            if self.vclock.join && p.keyframe() {
                self.join_video(pts, dts);
            }
            let v = &mut self.vclock;
            let new_pts = apply(pts, v.shift)?;
            let mut new_dts = apply(dts, v.shift)?;
            if let Some(last) = v.last_dts
                && new_dts <= last
                && last < new_pts
            {
                new_dts = last + 1;
            }
            v.last_dts = Some(new_dts);
            v.max_pts = Some(v.max_pts.map_or(new_pts, |m| m.max(new_pts)));
            (new_pts, new_dts)
        } else {
            let index = usize::from(entry.stream.0);
            if self.aclocks.get(index)?.join {
                self.join_audio(index, pts);
            }
            let clock = self.aclocks.get_mut(index)?;
            let new_pts = apply(pts, clock.shift)?;
            let new_dts = apply(dts, clock.shift)?.min(new_pts);
            clock.last_end = Some(audio_end(new_pts, p.duration()));
            (new_pts, new_dts)
        };
        let mut out = EncodedPacket::new(
            p.codec(),
            p.bitstream(),
            Timestamp::from_nanos(new_pts),
            Timestamp::from_nanos(new_dts),
            p.keyframe(),
            p.data().clone(),
        )
        .ok()?;
        if let Some(d) = p.duration() {
            out = out.with_duration(d);
        }
        Some(RingEntry {
            stream: entry.stream,
            packet: out,
        })
    }
}

impl DelayQueue {
    /// Sets the video offset of a join at the keyframe with these original times: one
    /// frame after the last dts sent, above the highest pts sent, and never far behind
    /// the sound sent meanwhile (a late keyframe).
    fn join_video(&mut self, pts: u64, dts: u64) {
        let v = &mut self.vclock;
        v.join = false;
        let frame = duration_nanos(self.limits.frame);
        let mut shift = match v.last_dts {
            Some(last) => signed(dts) - signed(last.saturating_add(frame)),
            None => 0,
        };
        if let Some(max) = v.max_pts {
            shift = shift.min(signed(pts) - signed(max) - 1);
        }
        if let Some(sound) = self
            .aclocks
            .iter()
            .filter_map(|c| c.last_end.map(|end| (end, c.shift)))
            .max()
        {
            shift = catch_up(shift, dts, sound);
        }
        self.vclock.shift = shift;
    }

    /// Sets audio stream `index`'s offset for a join whose first packet starts at `pts`
    /// (original time). A join of program takes the picture's offset (the picture's join
    /// is made first when its keyframe is queued but not yet sent), so sound and picture
    /// keep the sync they had; where that would overlap the sound already sent, the
    /// packet starts at the end of the last one sent. A loop pass starts at the end of
    /// the last one sent, or at the picture's last dts when that is later. A join of
    /// program is never far behind the video sent meanwhile: a gap in the sound (a late
    /// join) would otherwise put the sound behind the picture for the rest of the stream.
    fn join_audio(&mut self, index: usize, pts: u64) {
        let follow = self.aclocks[index].follow;
        if follow
            && self.vclock.join
            && let Some((kpts, kdts)) = self.join_key
        {
            self.join_video(kpts, kdts);
        }
        let picture = (follow && !self.vclock.join && self.vclock.last_dts.is_some())
            .then_some(self.vclock.shift);
        let clock = &mut self.aclocks[index];
        clock.join = false;
        clock.follow = false;
        let back_to_back = clock.last_end.map(|end| signed(pts) - signed(end));
        let mut shift = match (picture, back_to_back) {
            // A smaller shift is a later time: the later of the two never overlaps.
            (Some(p), Some(b)) => p.min(b),
            (Some(p), None) => p,
            (None, b) => b.unwrap_or(0),
        };
        if let Some(at) = self.vclock.last_dts {
            shift = if follow {
                catch_up(shift, pts, (at, self.vclock.shift))
            } else {
                // A loop pass of silence: never behind the picture sent meanwhile, so
                // the program's sound joins it without a jump.
                shift.min(signed(pts) - signed(at))
            };
        }
        self.aclocks[index].shift = shift;
    }
}

fn duration_nanos(d: Duration) -> u64 {
    u64::try_from(d.as_nanos()).unwrap_or(u64::MAX)
}

fn signed(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// The shift for a join of a packet at `t` that would continue back to back with
/// `shift`, given the other kind of stream's last time sent and current shift
/// (`other`): unchanged unless that lands more than [`ALIGN_SLACK`] behind it; then
/// the other stream's shift when that lands within the slack of it (the same mapping,
/// so sound and picture stay in sync), else exactly at its last time. Never later than
/// back to back, so a stream never overlaps itself.
fn catch_up(shift: i64, t: u64, other: (u64, i64)) -> i64 {
    let (at, other_shift) = other;
    let level = signed(t) - signed(at);
    let floor = level.saturating_add(ALIGN_SLACK);
    if shift <= floor {
        return shift;
    }
    if (level.saturating_sub(ALIGN_SLACK)..=floor).contains(&other_shift) {
        other_shift
    } else {
        level
    }
}

/// `t - shift`, or `None` below zero.
fn apply(t: u64, shift: i64) -> Option<u64> {
    let v = i128::from(t) - i128::from(shift);
    u64::try_from(v).ok()
}

/// End of an audio packet; without a duration, one nanosecond after its start, so the
/// next packet is never placed before it.
fn audio_end(pts: u64, duration: Option<Duration>) -> u64 {
    pts.saturating_add(duration.map_or(1, duration_nanos))
}

#[cfg(test)]
mod tests;
