//! One SRT source's worker (spec `srt-source.md`, "Worker pipeline", "Resets",
//! "Connection life", "Shown or not"; ADR-0275 decisions 3, 7, 8, 9 and 11).
//!
//! It takes the ingest session's items, demuxes them, validates every SPS and ADTS
//! header, maps stream time onto the master clock (PCR against release time), holds
//! the access units in a DTS-ordered queue until their decode time, decodes, sorts the
//! pictures by stamp and hands each on at its show time. Sound is decoded just before
//! its time and fed to the sound node stamped on the master clock.
//!
//! [`SrtWorker::turn`] is one pass at a given time: tests drive it on a `TestClock`
//! with `rbs-ingest-test`'s fake and fake decoders. [`spawn`] runs it on its own thread
//! `rbs-srt-<n>`, parked on the session's doorbell until its next due time, or with no
//! timer while nothing is due. The drain, reorder and release path logs nothing (counts
//! are summarised once a minute) and reuses its buffers: access units are the
//! demuxer's pooled `Vec`s, given back after decoding. One small allocation per
//! access unit remains: `Bytes::from` a pooled `Vec` whose length is not its capacity
//! allocates the shared header `bytes` keeps (freed when the decoder drops the packet;
//! the payload is not copied). The `EncodedPacket` the decoder ports take holds a
//! `Bytes`, so removing it would take a copy of every access unit into a reused
//! `BytesMut` instead, which costs more than the allocation it saves.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use rbs_codec::h264::{self, NAL_SPS, Sps, SpsError};
use rbs_codec::{
    AfterDecodeError, AudioDecoder, AudioDecoderConfig, AudioDecoderFactory, VideoDecodeError,
    VideoDecoder, VideoDecoderConfig,
};
use rbs_core::media::{
    AudioFormat, BitstreamFormat, Bytes, ChannelLayout, CodecId, EncodedPacket, Size, VideoFrame,
};
use rbs_core::time::{Clock, Timestamp};
use rbs_core::timing::SampleRate;
use rbs_ingest::{
    Backoff, IngestItem, IngestMode, IngestSession, IngestState, IngestStats, RefusalReason,
};
use rbs_mpegts::{AccessUnit, Demuxer, DiscontinuityKind, Event, Program, StreamKind};

use super::reasons;
use super::reorder::{DepthMeter, MAX_DEPTH, Reorder};
use super::timing::{Pull, ReleaseLog, SlackWindow, StreamClock};
use crate::guest::MakeVideoDecoder;

/// The margin kept between the last chunk of the least-slack access unit and its decode
/// (`H`, spec worker step 5): the clock map's residual jitter.
pub const HOLD: Duration = Duration::from_millis(20);
/// The decode time allowed between a picture's decode and its show time.
pub const DECODE_TIME: Duration = Duration::from_millis(10);
/// A stream with no IDR this long after connecting is refused (intra refresh).
pub const KEYFRAME_TIMEOUT: Duration = Duration::from_secs(10);
/// A lost connection keeps the last picture this long, then shows nothing.
pub const LOST_HOLD: Duration = Duration::from_secs(1);
/// Not shown this long, decoded pictures are released instead of published (ADR-0223).
pub const PICTURE_REST_AFTER: Duration = Duration::from_secs(2);
/// The encoded queue holds at most the latency plus this much stream time.
pub const QUEUE_EXTRA: Duration = Duration::from_secs(2);
/// The encoded queue holds at most this many bytes.
pub const MAX_QUEUE_BYTES: usize = 64 * 1024 * 1024;
/// The largest picture (`srt-source.md` worker step 3).
pub const MAX_SIZE: Size = Size::new(3840, 2160);
/// Native surfaces the decoder needs in flight (the port's cap, spec step 9).
pub const DECODER_SURFACES: usize = 8;
/// A PTS, DTS or PCR step larger than this is a discontinuity.
const JUMP_TICKS_90K: i64 = 90_000;
/// The same in 27 MHz ticks.
const JUMP_TICKS_27M: i64 = 27_000_000;
/// Sound is decoded and handed to the feed this long before its time.
const SOUND_LEAD: Duration = Duration::from_millis(30);
/// Sound frames the queue holds at most (about 10 s of 48 kHz AAC).
const MAX_SOUND_UNITS: usize = 512;
/// A sound gap up to this many AAC frames is concealed; longer restarts the sound.
const MAX_CONCEAL_FRAMES: i64 = 4;
/// Samples per AAC frame at the coded rate.
const AAC_FRAME: i64 = 1024;
/// How often a connected worker reads the port's counters for the status line.
const STATS_EVERY: Duration = Duration::from_secs(1);
/// How often the thread copies its counters to the shared status.
const STATUS_EVERY: Duration = Duration::from_millis(250);
/// Encoded units the queue reserves room for.
const QUEUE_RESERVE: usize = 512;

/// Timing parameters of one worker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkerConfig {
    /// Caller or listener (the reason for a loss differs).
    pub mode: IngestMode,
    /// The SRT latency (bounds the encoded queue).
    pub latency: Duration,
    /// `H`.
    pub hold: Duration,
    /// The decode time allowed.
    pub decode_time: Duration,
    /// Sound is played.
    pub sound: bool,
    /// A listener without a passphrase (the status line warns).
    pub open_listener: bool,
}

impl WorkerConfig {
    /// The defaults for `mode` and `latency`.
    pub fn new(mode: IngestMode, latency: Duration) -> Self {
        Self {
            mode,
            latency,
            hold: HOLD,
            decode_time: DECODE_TIME,
            sound: true,
            open_listener: false,
        }
    }
}

/// Where the worker's output goes: the source's picture and sound nodes.
pub trait SrtSink: Send {
    /// A picture due at its timestamp: published when the time is due.
    fn picture(&mut self, frame: VideoFrame);
    /// Decoded sound, interleaved, whose first sample plays at master time `at`.
    fn sound(&mut self, at: Timestamp, rate: u32, channels: u16, samples: &[f32]);
    /// The sender is gone: the picture node draws nothing until the next picture.
    fn blank(&mut self);
    /// Once per turn, after the turn's output.
    fn turned(&mut self) {}
}

/// The connection state the status line shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SrtState {
    /// Starting, or a caller connecting.
    #[default]
    Connecting,
    /// A listener waiting for a caller.
    Listening,
    /// A sender is connected.
    Connected,
    /// The sender left or the connection was lost: *Waiting for the sender*.
    Waiting,
    /// Refused (see the reason).
    Refused,
}

/// What the worker counted since it started (`srt-source.md`, "Resets" and the count
/// line).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SrtCounts {
    /// `Connected` states.
    pub connections: u32,
    /// Clock resets for a PTS or PCR jump or the TS discontinuity flag.
    pub discontinuities: u32,
    /// PMT, SPS or AAC format changes.
    pub format_changes: u32,
    /// Access units submitted with lost data inside.
    pub damaged_units: u64,
    /// Encoded queue overflows (each drops to the next IDR).
    pub overflows: u32,
    /// Access units dropped by an overflow or while waiting for an IDR.
    pub dropped_units: u64,
    /// Pictures drained after their show time.
    pub late_pictures: u64,
    /// Pictures decoded.
    pub pictures: u64,
    /// Pictures handed to the node.
    pub published: u64,
    /// Pictures released unshown while the source rests.
    pub rested: u64,
    /// AAC frames decoded.
    pub sound_frames: u64,
    /// AAC frames concealed.
    pub concealed_frames: u64,
    /// Decoder errors (either decoder).
    pub decode_errors: u64,
    /// Elementary streams of the program that are not read.
    pub ignored_streams: u32,
    /// Access units with no stamp or no clock to map them yet.
    pub unmapped_units: u64,
}

/// The source's state as the host shows it (status line, reasons). Cheap to copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SrtStatus {
    /// The connection state.
    pub state: SrtState,
    /// A wire reason id of [`reasons`], or `None` while the picture plays.
    pub reason: Option<&'static str>,
    /// What is unsupported, with [`reasons::UNSUPPORTED_CONTENT`]: `codec` names
    /// (`HEVC`), `profile`, `interlaced`, `chroma`, `bit depth`, `level`, `size`,
    /// `reorder depth`, `channels`, `audio profile` or `no keyframe`.
    pub detail: Option<&'static str>,
    /// Round-trip time.
    pub rtt_ms: Option<u32>,
    /// Packets lost per thousand received over the last second.
    pub loss_permille: Option<u32>,
    /// Received bit rate.
    pub bitrate_bps: Option<u64>,
    /// The effective SRT latency.
    pub effective_latency_ms: Option<u32>,
    /// A listener without a passphrase: anyone who reaches the port can send.
    pub open_listener: bool,
    /// A video decoder session is open.
    pub decoding: bool,
    /// The counts.
    pub counts: SrtCounts,
}

/// One encoded access unit waiting for its decode time.
struct VideoUnit {
    data: Vec<u8>,
    dts: i64,
    mapped_dts: Timestamp,
    mapped_pts: Timestamp,
    keyframe: bool,
    damaged: bool,
}

/// One AAC frame waiting for its play time.
struct SoundUnit {
    data: Vec<u8>,
    pts: i64,
    mapped_pts: Timestamp,
    rate: u32,
    channels: u8,
}

/// The connection phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Idle,
    Connected,
    /// Lost at this time; blanked once [`LOST_HOLD`] passed.
    Lost(Timestamp, bool),
}

/// One SRT source's worker. See the module docs.
pub struct SrtWorker {
    session: Box<dyn IngestSession>,
    started: bool,
    backoff: Backoff,
    retry_at: Option<Timestamp>,
    sink: Box<dyn SrtSink>,
    make_video: MakeVideoDecoder,
    aac: Option<Arc<dyn AudioDecoderFactory>>,
    config: WorkerConfig,
    items: Vec<IngestItem>,
    demux: Demuxer,
    releases: ReleaseLog,
    clock: StreamClock,
    slack: SlackWindow,
    pull: Pull,
    video_q: VecDeque<VideoUnit>,
    video_bytes: usize,
    sound_q: VecDeque<SoundUnit>,
    video: Option<Box<dyn VideoDecoder>>,
    audio: Option<Box<dyn AudioDecoder>>,
    audio_format: Option<(u32, u8)>,
    audio_out: Vec<f32>,
    next_sound_pts: Option<i64>,
    decoded: Vec<VideoFrame>,
    reorder: Reorder,
    depth: DepthMeter,
    sps: Vec<u8>,
    sps_size: Option<Size>,
    phase: Phase,
    connected_at: Option<Timestamp>,
    first_picture: bool,
    /// An IDR arrived since connecting (decoded or not: a capped source, or one whose
    /// decoder cannot open, still has a keyframe to start from).
    idr_seen: bool,
    program_seen: bool,
    /// Unsupported content: nothing is decoded until a new connection.
    refused: Option<&'static str>,
    /// Unsupported sound: video plays on.
    sound_refused: Option<&'static str>,
    drop_to_idr: bool,
    gap_pending: bool,
    last_pcr: Option<i64>,
    last_dts: Option<i64>,
    shown: bool,
    hidden_since: Option<Timestamp>,
    capped: bool,
    status: SrtStatus,
    stats_at: Option<Timestamp>,
    last_stats: IngestStats,
    counts: SrtCounts,
}

impl SrtWorker {
    /// A worker over `session` (not started yet: the first turn starts it).
    pub fn new(
        session: Box<dyn IngestSession>,
        sink: Box<dyn SrtSink>,
        make_video: MakeVideoDecoder,
        aac: Option<Arc<dyn AudioDecoderFactory>>,
        config: WorkerConfig,
    ) -> Self {
        let state = match config.mode {
            IngestMode::Caller => SrtState::Connecting,
            IngestMode::Listener => SrtState::Listening,
        };
        Self {
            session,
            started: false,
            backoff: Backoff::new(),
            retry_at: None,
            sink,
            make_video,
            aac,
            config,
            items: Vec::with_capacity(256),
            demux: Demuxer::new(),
            releases: ReleaseLog::default(),
            clock: StreamClock::default(),
            slack: SlackWindow::default(),
            pull: Pull::default(),
            video_q: VecDeque::with_capacity(QUEUE_RESERVE),
            video_bytes: 0,
            sound_q: VecDeque::with_capacity(QUEUE_RESERVE),
            video: None,
            audio: None,
            audio_format: None,
            audio_out: Vec::with_capacity(2048 * 2),
            next_sound_pts: None,
            decoded: Vec::with_capacity(8),
            reorder: Reorder::new(),
            depth: DepthMeter::default(),
            sps: Vec::with_capacity(64),
            sps_size: None,
            phase: Phase::Idle,
            connected_at: None,
            first_picture: false,
            idr_seen: false,
            program_seen: false,
            refused: None,
            sound_refused: None,
            drop_to_idr: false,
            gap_pending: false,
            last_pcr: None,
            last_dts: None,
            shown: true,
            hidden_since: None,
            capped: false,
            status: SrtStatus {
                state,
                open_listener: config.open_listener,
                ..SrtStatus::default()
            },
            stats_at: None,
            last_stats: IngestStats::default(),
            counts: SrtCounts::default(),
        }
    }

    /// The state the host shows.
    pub fn status(&self) -> SrtStatus {
        let mut s = self.status;
        s.counts = self.counts;
        s.decoding = self.video.is_some();
        s.detail = self.refused.or(self.sound_refused);
        if self.refused.is_some() || (self.sound_refused.is_some() && s.reason.is_none()) {
            s.reason = Some(reasons::UNSUPPORTED_CONTENT);
        }
        s
    }

    /// The counts.
    pub fn counts(&self) -> SrtCounts {
        self.counts
    }

    /// True while a video decoder session is open.
    pub fn decoding(&self) -> bool {
        self.video.is_some()
    }

    /// The depth in use.
    pub fn depth(&self) -> u8 {
        self.depth.depth()
    }

    /// Whether a shown scene draws the source.
    pub fn set_shown(&mut self, shown: bool, now: Timestamp) {
        if shown {
            self.hidden_since = None;
        } else if self.shown {
            self.hidden_since = Some(now);
        }
        self.shown = shown;
    }

    /// The decode cap leaves this source without a decoder: the decoder closes, and
    /// decoding starts again at the next IDR once the cap lifts.
    pub fn set_capped(&mut self, capped: bool) {
        if capped && self.video.is_some() {
            self.drop_video();
        }
        self.capped = capped;
    }

    /// Sound on or off (live key `sound`).
    pub fn set_sound(&mut self, on: bool) {
        if !on {
            self.sound_q.clear();
        }
        self.config.sound = on;
    }

    /// Stops the session (bounded by the port's `STOP_BOUND`).
    pub fn stop(&mut self) {
        self.session.stop();
    }

    fn resting(&self, now: Timestamp) -> bool {
        self.hidden_since
            .is_some_and(|t| now.saturating_since(t) >= PICTURE_REST_AFTER)
    }

    /// One pass at `now`: starts the session (with back-off after a failed start),
    /// takes its items, decodes and hands on what is due. Returns the next due time;
    /// `None` when nothing is due until the session rings.
    pub fn turn(&mut self, now: Timestamp) -> Option<Timestamp> {
        if !self.started && self.retry_at.is_none_or(|t| t <= now) {
            match self.session.start() {
                Ok(()) => {
                    self.started = true;
                    self.retry_at = None;
                }
                Err(_) => self.retry_at = Some(now + self.backoff.failed()),
            }
        }
        let mut items = std::mem::take(&mut self.items);
        items.clear();
        self.session.take(&mut items);
        for item in items.drain(..) {
            match item {
                IngestItem::State(s) => self.on_state(s, now),
                IngestItem::Chunk(c) => {
                    if self.phase != Phase::Connected {
                        continue;
                    }
                    let end = self.demux.bytes_fed() + c.data.len() as u64;
                    self.releases.push(end, c.release);
                    if c.after_gap {
                        self.gap_pending = true;
                    }
                    self.demux.feed(&c.data);
                    while let Some(event) = self.demux.poll() {
                        self.on_event(event, now);
                    }
                }
                _ => {}
            }
        }
        self.items = items;
        // A picture shown can let the next access unit decode (`decode_held`).
        loop {
            self.decode_due(now);
            if !self.release_due(now) {
                break;
            }
        }
        self.sound_due(now);
        self.check_time(now);
        self.read_stats(now);
        self.sink.turned();
        self.next_due(now)
    }

    /// The next time a turn has work without a ring, or `None`: an idle listener or
    /// a caller between the session's own state changes parks until rung (spec
    /// "Shown or not, and zero cost"). While connected the port's counters are read
    /// about once a second for the status line.
    fn next_due(&self, now: Timestamp) -> Option<Timestamp> {
        let mut next: Option<Timestamp> = None;
        let mut at = |t: Option<Timestamp>| {
            if let Some(t) = t {
                let t = t.max(now);
                next = Some(next.map_or(t, |n| n.min(t)));
            }
        };
        if let Some(pull) = self.pull.get()
            && !self.decode_held()
        {
            at(self.video_q.front().map(|u| sub_ns(u.mapped_dts, pull)));
        }
        if let Some(pull) = self.pull.get() {
            at(self
                .sound_q
                .front()
                .map(|u| sub_ns(u.mapped_pts, pull) + self.config.decode_time - SOUND_LEAD));
        }
        at(self.reorder.next_due());
        at(self.retry_at);
        if let Phase::Lost(t, false) = self.phase {
            at(Some(t + LOST_HOLD));
        }
        if self.phase == Phase::Connected {
            if !self.idr_seen {
                at(self.connected_at.map(|t| t + KEYFRAME_TIMEOUT));
            }
            at(self.stats_at.map(|t| t + STATS_EVERY));
        }
        // Only until the rest starts: a deadline already passed would be `now` again
        // after every turn, and the worker would never park (device test 2026-12-20).
        if let Some(h) = self.hidden_since
            && !self.resting(now)
        {
            at(Some(h + PICTURE_REST_AFTER));
        }
        next
    }

    fn on_state(&mut self, state: IngestState, now: Timestamp) {
        let listener = self.config.mode == IngestMode::Listener;
        match state {
            IngestState::Connected => {
                self.counts.connections += 1;
                self.reset_stream();
                self.phase = Phase::Connected;
                self.connected_at = Some(now);
                self.status.state = SrtState::Connected;
                self.status.reason = Some(reasons::WAITING_KEYFRAME);
            }
            IngestState::Listening => {
                self.status.state = SrtState::Listening;
                self.status.reason = Some(reasons::WAITING);
            }
            IngestState::Connecting => {
                // A caller retrying keeps the reason of its last failure.
                self.status.state = SrtState::Connecting;
            }
            IngestState::Lost(_) => {
                // A listener waits for the next caller; a caller reconnects.
                self.lose(now);
                self.status.state = SrtState::Waiting;
                self.status.reason = Some(if listener {
                    reasons::WAITING
                } else {
                    reasons::UNREACHABLE
                });
            }
            IngestState::Refused(r) => {
                // A listener refusing one caller keeps listening.
                if !listener {
                    self.status.state = SrtState::Refused;
                }
                self.status.reason = Some(refusal_reason(r));
            }
            _ => {}
        }
    }

    /// The connection ended: queues go, the last picture stays for [`LOST_HOLD`].
    fn lose(&mut self, now: Timestamp) {
        if self.phase == Phase::Connected {
            self.phase = Phase::Lost(now, false);
        }
        self.clear_queues();
    }

    /// A new connection: everything starts over (spec "Resets", `Connected`).
    fn reset_stream(&mut self) {
        self.demux.reset();
        self.releases.clear();
        self.drop_video();
        self.audio = None;
        self.audio_format = None;
        self.depth.reset();
        self.sps.clear();
        self.sps_size = None;
        self.first_picture = false;
        self.idr_seen = false;
        self.program_seen = false;
        self.refused = None;
        self.sound_refused = None;
        self.drop_to_idr = false;
        self.gap_pending = false;
        self.reset_clock();
    }

    /// Clock map, slack, pull and queues (spec "Resets", discontinuity).
    fn reset_clock(&mut self) {
        self.clock.reset();
        self.slack.reset();
        self.pull.reset();
        self.last_pcr = None;
        self.last_dts = None;
        self.next_sound_pts = None;
        self.clear_queues();
    }

    fn clear_queues(&mut self) {
        while let Some(u) = self.video_q.pop_front() {
            self.demux.recycle(u.data);
        }
        while let Some(u) = self.sound_q.pop_front() {
            self.demux.recycle(u.data);
        }
        self.video_bytes = 0;
    }

    fn drop_video(&mut self) {
        self.reorder.clear();
        self.decoded.clear();
        self.video = None;
        self.drop_to_idr = true;
    }

    fn discontinuity(&mut self) {
        self.counts.discontinuities += 1;
        self.reset_clock();
    }

    fn format_change(&mut self) {
        self.counts.format_changes += 1;
        self.reset_clock();
    }

    fn refuse(&mut self, what: &'static str) {
        if self.refused.is_none() {
            self.refused = Some(what);
            self.drop_video();
            self.audio = None;
            self.clear_queues();
        }
    }

    fn on_event(&mut self, event: Event, now: Timestamp) {
        match event {
            Event::Program(p) => self.on_program(&p),
            Event::AccessUnit(au) => match au.kind {
                StreamKind::H264 => self.on_video(au, now),
                StreamKind::AacAdts => self.on_sound(au),
            },
            Event::Pcr {
                value,
                discontinuity,
                offset,
            } => {
                let jumped = self
                    .last_pcr
                    .is_some_and(|l| value < l || value - l > JUMP_TICKS_27M);
                if discontinuity || jumped {
                    self.discontinuity();
                }
                self.last_pcr = Some(value);
                if let Some(release) = self.releases.release_of(offset + 1) {
                    self.clock.observe(value, release);
                }
            }
            Event::Discontinuity { kind, .. } => {
                if kind == DiscontinuityKind::Indicator {
                    self.discontinuity();
                }
            }
        }
    }

    fn on_program(&mut self, p: &Program) {
        if self.program_seen {
            // A PMT change: decoders, clock and queues start over.
            self.drop_video();
            self.audio = None;
            self.audio_format = None;
            self.format_change();
        }
        self.program_seen = true;
        self.counts.ignored_streams = u32::try_from(p.dropped.len()).unwrap_or(u32::MAX);
        if p.video.is_none() {
            let video_like = p
                .dropped
                .iter()
                .find(|s| is_video_type(s.stream_type))
                .map(|s| s.name());
            self.refuse(video_like.unwrap_or("no video"));
        }
    }

    fn on_video(&mut self, au: AccessUnit, now: Timestamp) {
        if self.refused.is_some() || self.phase != Phase::Connected {
            self.demux.recycle(au.data);
            return;
        }
        let damaged = au.loss || std::mem::take(&mut self.gap_pending);
        let (Some(pts), Some(dts)) = (au.pts, au.dts.or(au.pts)) else {
            self.counts.unmapped_units += 1;
            self.demux.recycle(au.data);
            return;
        };
        if let Some(what) = self.check_parameter_sets(&au.data) {
            self.refuse(what);
            self.demux.recycle(au.data);
            return;
        }
        self.depth.observe(pts, au.keyframe);
        if self.depth.seen_depth() > MAX_DEPTH {
            self.refuse("reorder depth");
            self.demux.recycle(au.data);
            return;
        }
        self.idr_seen |= au.keyframe;
        if self
            .last_dts
            .is_some_and(|l| (dts - l).abs() > JUMP_TICKS_90K)
        {
            self.discontinuity();
        }
        self.last_dts = Some(dts);
        if self.drop_to_idr && !au.keyframe {
            self.counts.dropped_units += 1;
            self.demux.recycle(au.data);
            return;
        }
        let release = self.releases.release_of(au.end_offset);
        let (Some(mapped_dts), Some(mapped_pts), Some(release)) =
            (self.clock.map(dts), self.clock.map(pts.max(dts)), release)
        else {
            self.counts.unmapped_units += 1;
            self.demux.recycle(au.data);
            return;
        };
        let slack = mapped_dts.as_nanos() as i64 - release.as_nanos() as i64;
        self.slack.observe(release, slack);
        if let Some(min) = self.slack.minimum(release) {
            self.pull.update(min, self.config.hold, now);
        }
        if au.keyframe {
            self.drop_to_idr = false;
        }
        self.push_video(VideoUnit {
            data: au.data,
            dts,
            mapped_dts,
            mapped_pts,
            keyframe: au.keyframe,
            damaged,
        });
    }

    /// Bounds the queue (latency + 2 s of stream time, 64 MiB): an overflow drops
    /// everything and waits for the next IDR, unless this unit is one.
    fn push_video(&mut self, unit: VideoUnit) {
        let span_limit = (self.config.latency + QUEUE_EXTRA).as_nanos() as i64 * 9 / 100_000;
        let span = self.video_q.front().map_or(0, |f| unit.dts - f.dts);
        if span > span_limit || self.video_bytes + unit.data.len() > MAX_QUEUE_BYTES {
            self.counts.overflows += 1;
            self.counts.dropped_units += self.video_q.len() as u64;
            while let Some(u) = self.video_q.pop_front() {
                self.demux.recycle(u.data);
            }
            self.video_bytes = 0;
            if !unit.keyframe {
                self.drop_to_idr = true;
                self.counts.dropped_units += 1;
                self.demux.recycle(unit.data);
                return;
            }
        }
        self.video_bytes += unit.data.len();
        self.video_q.push_back(unit);
    }

    /// Checks every SPS of an access unit against the allow list (spec step 3); a new
    /// SPS of another size or profile is a format change. `Some(what)` refuses.
    fn check_parameter_sets(&mut self, data: &[u8]) -> Option<&'static str> {
        for nal in h264::nal_units(data) {
            if h264::nal_type(nal) != Some(NAL_SPS) || nal == self.sps.as_slice() {
                continue;
            }
            let sps = match h264::parse_sps(nal) {
                Ok(sps) => sps,
                Err(SpsError::Unsupported(what)) => return Some(what),
                Err(_) => {
                    self.counts.decode_errors += 1;
                    continue;
                }
            };
            if let Some(what) = refused_sps(&sps) {
                return Some(what);
            }
            if let Some(r) = sps.restriction {
                self.depth.set_from_sps(r.max_num_reorder_frames);
            }
            if self.sps_size.is_some_and(|s| s != sps.size) && self.video.is_some() {
                self.drop_video();
                self.format_change();
            }
            self.sps_size = Some(sps.size);
            self.sps.clear();
            self.sps.extend_from_slice(nal);
        }
        None
    }

    fn on_sound(&mut self, au: AccessUnit) {
        if !self.config.sound || self.refused.is_some() || self.phase != Phase::Connected {
            self.demux.recycle(au.data);
            return;
        }
        let Some(header) = au.adts else {
            self.demux.recycle(au.data);
            return;
        };
        // AAC LC (HE-AAC is signalled as LC with SBR inside), 1 or 2 channels.
        let refusal = if header.object_type != 2 {
            Some("audio profile")
        } else if !(1..=2).contains(&header.channel_config) {
            Some("channels")
        } else {
            None
        };
        if refusal.is_some() {
            self.sound_refused = refusal;
            self.demux.recycle(au.data);
            return;
        }
        let pts = au.pts.or(self.next_sound_pts);
        let mapped = pts.and_then(|p| self.clock.map(p));
        let (Some(pts), Some(mapped_pts)) = (pts, mapped) else {
            self.counts.unmapped_units += 1;
            self.demux.recycle(au.data);
            return;
        };
        if self.sound_q.len() >= MAX_SOUND_UNITS {
            if let Some(u) = self.sound_q.pop_front() {
                self.demux.recycle(u.data);
            }
        }
        self.sound_q.push_back(SoundUnit {
            data: au.data,
            pts,
            mapped_pts,
            rate: header.sample_rate,
            channels: header.channel_config,
        });
    }

    /// True while `depth + 1` decoded pictures wait: the next access unit stays in
    /// the encoded queue until the lowest is shown, so a sender whose DTS runs further
    /// ahead of PTS than its reorder depth needs (a larger muxer shift) holds CPU
    /// bytes instead of decoder surfaces (spec step 9; [`Reorder::full`]).
    fn decode_held(&self) -> bool {
        self.video.is_some() && self.reorder.full(self.depth.depth())
    }

    /// Decodes every access unit whose decode time is due.
    fn decode_due(&mut self, now: Timestamp) {
        let Some(pull) = self.pull.get() else {
            return;
        };
        while let Some(front) = self.video_q.front() {
            if sub_ns(front.mapped_dts, pull) > now || self.decode_held() {
                break;
            }
            let Some(unit) = self.video_q.pop_front() else {
                break;
            };
            self.video_bytes = self.video_bytes.saturating_sub(unit.data.len());
            self.decode(unit, pull, now);
        }
    }

    fn decode(&mut self, unit: VideoUnit, pull: i64, now: Timestamp) {
        if self.capped {
            self.counts.dropped_units += 1;
            self.drop_to_idr = true;
            self.demux.recycle(unit.data);
            return;
        }
        if self.video.is_none() {
            if !unit.keyframe {
                self.counts.dropped_units += 1;
                self.demux.recycle(unit.data);
                return;
            }
            // SRT cannot ask the sender for a keyframe: a decode error must not freeze
            // the picture until the next IDR (ADR-0276).
            let config = VideoDecoderConfig::h264_annex_b(MAX_SIZE)
                .with_min_surfaces(DECODER_SURFACES)
                .with_after_error(AfterDecodeError::KeepDecoding);
            match (self.make_video)(&config) {
                Ok(d) => self.video = Some(d),
                Err(_) => {
                    self.counts.decode_errors += 1;
                    self.demux.recycle(unit.data);
                    return;
                }
            }
        }
        let decode_at = sub_ns(unit.mapped_dts, pull);
        let show_at = sub_ns(unit.mapped_pts, pull) + self.config.decode_time;
        if unit.damaged {
            self.counts.damaged_units += 1;
        }
        let keyframe = unit.keyframe;
        let bytes = Bytes::from(unit.data);
        let packet = EncodedPacket::new(
            CodecId::H264,
            BitstreamFormat::AnnexB,
            show_at,
            decode_at.min(show_at),
            keyframe,
            bytes,
        );
        let Ok(packet) = packet else {
            return;
        };
        let Some(video) = self.video.as_mut() else {
            return;
        };
        let mut result = video.submit(&packet);
        if matches!(result, Err(VideoDecodeError::Busy)) {
            let _ = video.drain(&mut self.decoded);
            result = video.submit(&packet);
        }
        match result {
            Ok(()) | Err(VideoDecodeError::NeedKeyframe) => {}
            Err(VideoDecodeError::FormatChanged) => {
                self.drop_video();
                self.format_change();
            }
            Err(e) => {
                self.counts.decode_errors += 1;
                if matches!(e, VideoDecodeError::DeviceLost)
                    || matches!(
                        e,
                        VideoDecodeError::Failed {
                            recoverable: false,
                            ..
                        }
                    )
                {
                    self.drop_video();
                }
            }
        }
        // The access unit's buffer goes back to the demuxer when nobody else holds it.
        if let Ok(m) = packet.data().clone().try_into_mut() {
            drop(packet);
            self.demux.recycle(Vec::from(m));
        }
        if let Some(video) = self.video.as_mut()
            && video.drain(&mut self.decoded).is_err()
        {
            self.counts.decode_errors += 1;
        }
        let depth = self.depth.depth();
        let rest = self.resting(now);
        for frame in self.decoded.drain(..) {
            self.counts.pictures += 1;
            if frame.timestamp() < now {
                self.counts.late_pictures += 1;
            }
            if keyframe && !self.first_picture {
                self.first_picture = true;
            }
            if let Some(early) = self.reorder.push(frame, depth) {
                hand_on(&mut *self.sink, &mut self.counts, early, rest);
            }
        }
        if self.first_picture && self.status.reason == Some(reasons::WAITING_KEYFRAME) {
            self.status.reason = None;
        }
    }

    /// Hands on every picture whose show time is due. True when any was.
    fn release_due(&mut self, now: Timestamp) -> bool {
        let rest = self.resting(now);
        let mut any = false;
        while let Some(frame) = self.reorder.pop_due(now) {
            hand_on(&mut *self.sink, &mut self.counts, frame, rest);
            any = true;
        }
        any
    }

    /// Decodes and feeds the sound due within [`SOUND_LEAD`].
    fn sound_due(&mut self, now: Timestamp) {
        let Some(pull) = self.pull.get() else {
            return;
        };
        while let Some(front) = self.sound_q.front() {
            // The pictures' show time: sound of the same stream time plays with them.
            let at = sub_ns(front.mapped_pts, pull) + self.config.decode_time;
            if at > now + SOUND_LEAD {
                break;
            }
            let Some(unit) = self.sound_q.pop_front() else {
                break;
            };
            self.play(unit, at);
        }
    }

    fn play(&mut self, unit: SoundUnit, at: Timestamp) {
        let format = (unit.rate, unit.channels);
        if self.audio_format != Some(format) {
            if self.audio_format.is_some() {
                self.counts.format_changes += 1;
            }
            self.audio = self.make_audio(format);
            self.audio_format = Some(format);
            self.next_sound_pts = None;
        }
        let Some(audio) = self.audio.as_mut() else {
            self.demux.recycle(unit.data);
            return;
        };
        let channels = u16::from(unit.channels);
        // A short gap is concealed (whole AAC frames); a long one starts the sound
        // over at the next frame.
        let frame_ticks = AAC_FRAME * 90_000 / i64::from(unit.rate.max(1));
        if let Some(expected) = self.next_sound_pts {
            let missing = (unit.pts - expected + frame_ticks / 2) / frame_ticks.max(1);
            if (1..=MAX_CONCEAL_FRAMES).contains(&missing) {
                let frames = AAC_FRAME as usize * missing as usize;
                if let Ok(n) = audio.conceal(frames, &mut self.audio_out) {
                    let rate = audio.format().sample_rate.hz();
                    let back =
                        Duration::from_nanos(frames as u64 * 1_000_000_000 / u64::from(unit.rate));
                    self.counts.concealed_frames += missing as u64;
                    if n > 0 {
                        self.sink.sound(at - back, rate, channels, &self.audio_out);
                    }
                }
            }
        }
        self.next_sound_pts = Some(unit.pts + frame_ticks);
        let packet = EncodedPacket::new(
            CodecId::Aac,
            BitstreamFormat::Raw,
            at,
            at,
            true,
            Bytes::from(unit.data),
        );
        let Ok(packet) = packet else {
            return;
        };
        match audio.decode(&packet, &mut self.audio_out) {
            Ok(n) if n > 0 => {
                self.counts.sound_frames += 1;
                let rate = audio.format().sample_rate.hz();
                self.sink.sound(at, rate, channels, &self.audio_out);
            }
            Ok(_) => {}
            Err(_) => self.counts.decode_errors += 1,
        }
        if let Ok(m) = packet.data().clone().try_into_mut() {
            drop(packet);
            self.demux.recycle(Vec::from(m));
        }
    }

    fn make_audio(&mut self, (rate, channels): (u32, u8)) -> Option<Box<dyn AudioDecoder>> {
        let layout = if channels == 1 {
            ChannelLayout::Mono
        } else {
            ChannelLayout::Stereo
        };
        let format = AudioFormat::new(SampleRate::new(rate)?, layout).ok()?;
        let decoder = self
            .aac
            .as_ref()?
            .create(&AudioDecoderConfig::new(CodecId::Aac, format));
        match decoder {
            Ok(d) => {
                let need = d.max_frames() * usize::from(channels.max(2));
                self.audio_out
                    .reserve(need.saturating_sub(self.audio_out.len()));
                Some(d)
            }
            Err(_) => {
                self.counts.decode_errors += 1;
                None
            }
        }
    }

    /// Time-driven states: the lost picture's hold, the keyframe wait's limit.
    fn check_time(&mut self, now: Timestamp) {
        if let Phase::Lost(at, false) = self.phase
            && now.saturating_since(at) >= LOST_HOLD
        {
            self.reorder.clear();
            self.sink.blank();
            self.phase = Phase::Lost(at, true);
        }
        // An IDR that arrived counts even if nothing decoded it (capped, or the
        // decoder failed to open): the stream is not intra refresh.
        if self.phase == Phase::Connected
            && !self.idr_seen
            && self.refused.is_none()
            && self
                .connected_at
                .is_some_and(|t| now.saturating_since(t) >= KEYFRAME_TIMEOUT)
        {
            self.refuse("no keyframe");
        }
    }

    /// The port's counters, about once a second, for the status line.
    fn read_stats(&mut self, now: Timestamp) {
        if self
            .stats_at
            .is_some_and(|t| now.saturating_since(t) < STATS_EVERY)
        {
            return;
        }
        self.stats_at = Some(now);
        let s = self.session.stats();
        let received = s
            .packets_received
            .saturating_sub(self.last_stats.packets_received);
        let lost = s.packets_lost.saturating_sub(self.last_stats.packets_lost);
        self.status.rtt_ms = s.rtt.map(|d| d.as_millis() as u32);
        self.status.loss_permille = (received > 0).then(|| (lost * 1000 / received) as u32);
        self.status.bitrate_bps = s.bitrate_bps;
        self.status.effective_latency_ms = s.effective_latency.map(|d| d.as_millis() as u32);
        self.last_stats = s;
    }
}

/// A picture leaves the worker: published, or released unshown while the source rests.
fn hand_on(sink: &mut dyn SrtSink, counts: &mut SrtCounts, frame: VideoFrame, rest: bool) {
    if rest {
        counts.rested += 1;
        drop(frame);
    } else {
        counts.published += 1;
        sink.picture(frame);
    }
}

fn sub_ns(t: Timestamp, ns: i64) -> Timestamp {
    Timestamp::from_nanos(t.as_nanos().saturating_sub(u64::try_from(ns).unwrap_or(0)))
}

/// The user-facing reason of a refusal (`ingest-port.md`, the reasons table).
pub fn refusal_reason(r: RefusalReason) -> &'static str {
    match r {
        RefusalReason::Passphrase => reasons::REJECTED_PASSPHRASE,
        RefusalReason::StreamId => reasons::REJECTED_STREAM_ID,
        RefusalReason::Busy => reasons::BUSY,
        RefusalReason::PortInUse => reasons::PORT_IN_USE,
        _ => reasons::UNREACHABLE,
    }
}

/// Whether an MPEG-TS stream type is video of a codec phase 1 refuses.
fn is_video_type(stream_type: u8) -> bool {
    matches!(
        stream_type,
        0x01 | 0x02 | 0x10 | 0x20 | 0x24 | 0x33 | 0xd1 | 0xea
    )
}

/// What the allow list refuses in an SPS (ADR-0275 decision 1; ADR-0139 decision 11):
/// Constrained Baseline, Main or High, 8-bit 4:2:0, level at most 5.2, at most
/// 3840 x 2160, reorder depth at most 3.
pub fn refused_sps(sps: &Sps) -> Option<&'static str> {
    if sps.chroma_format_idc != 1 {
        return Some("chroma");
    }
    if sps.bit_depth != 8 || sps.chroma_bit_depth != 8 {
        return Some("bit depth");
    }
    if sps.level_idc > 52 {
        return Some("level");
    }
    if !sps.is_allowed_profile() {
        return Some("profile");
    }
    if sps.size.width > MAX_SIZE.width || sps.size.height > MAX_SIZE.height {
        return Some("size");
    }
    if sps
        .restriction
        .is_some_and(|r| r.max_num_reorder_frames > MAX_DEPTH)
    {
        return Some("reorder depth");
    }
    None
}

/// The worker thread's doorbell: the session rings it, the control rings it to stop or
/// change a flag, and the thread parks on it until its next due time.
#[derive(Default)]
pub struct Doorbell {
    rung: Mutex<bool>,
    bell: Condvar,
}

impl Doorbell {
    /// Rings: the parked thread wakes.
    pub fn ring(&self) {
        if let Ok(mut r) = self.rung.lock() {
            *r = true;
            self.bell.notify_one();
        }
    }

    /// Parks until rung. [`SrtControl::stop`](super::SrtControl::stop) rings after
    /// setting the stop flag, and a ring before the park is kept, so no stop is lost.
    pub fn park_until_rung(&self) {
        let Ok(r) = self.rung.lock() else {
            return;
        };
        let parked = self
            .bell
            .wait_while(r, |rung| !*rung)
            .map(|mut r| *r = false);
        drop(parked);
    }

    /// Parks up to `timeout` or until rung.
    pub fn park(&self, timeout: Duration) {
        let Ok(r) = self.rung.lock() else {
            return;
        };
        let parked = self
            .bell
            .wait_timeout_while(r, timeout, |rung| !*rung)
            .map(|(mut r, _)| *r = false);
        drop(parked);
    }
}

impl rbs_ingest::Wake for Doorbell {
    fn wake(&self) {
        self.ring();
    }
}

/// What the host and the worker thread share while it runs.
#[derive(Debug)]
pub struct WorkerFlags {
    /// Set by the host: a shown scene draws the source.
    pub shown: AtomicBool,
    /// Set by the host: the decode cap leaves it without a decoder.
    pub capped: AtomicBool,
    /// Set by the host: sound is played (live key).
    pub sound: AtomicBool,
    /// Set by the thread: a video decoder runs.
    pub decoding: AtomicBool,
    /// Set by the host: the thread ends.
    pub stop: AtomicBool,
    /// Turns run (for tests and the count line).
    pub turns: AtomicU64,
}

impl Default for WorkerFlags {
    fn default() -> Self {
        Self {
            shown: AtomicBool::new(true),
            capped: AtomicBool::new(false),
            sound: AtomicBool::new(true),
            decoding: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            turns: AtomicU64::new(0),
        }
    }
}

/// Runs `worker` on its own thread `rbs-srt-<n>` until `flags.stop`, parked on `bell`
/// between turns, writing its status to `status` after each turn that changed it.
pub fn spawn(
    n: u32,
    mut worker: SrtWorker,
    clock: Arc<dyn Clock>,
    bell: Arc<Doorbell>,
    flags: Arc<WorkerFlags>,
    status: Arc<Mutex<SrtStatus>>,
    policy: Option<Arc<dyn rbs_core::thread::ThreadPolicy>>,
) -> std::io::Result<JoinHandle<()>> {
    std::thread::Builder::new()
        .name(format!("rbs-srt-{n}"))
        .spawn(move || {
            let name = format!("rbs-srt-{n}");
            let _class = policy.and_then(|p| {
                p.enter(&rbs_core::thread::ThreadRequest::new(
                    &name,
                    rbs_core::thread::ThreadClass::Responsive,
                ))
                .ok()
            });
            let mut minute = crate::timeline::count_line::MinuteWindow::default();
            let mut last = SrtStatus::default();
            let mut published = Timestamp::from_nanos(0);
            while !flags.stop.load(Ordering::Relaxed) {
                let now = clock.now();
                worker.set_shown(flags.shown.load(Ordering::Relaxed), now);
                worker.set_capped(flags.capped.load(Ordering::Relaxed));
                worker.set_sound(flags.sound.load(Ordering::Relaxed));
                let next = worker.turn(now);
                flags.turns.fetch_add(1, Ordering::Relaxed);
                flags.decoding.store(worker.decoding(), Ordering::Relaxed);
                // The status goes out when its state or reason changes, and its
                // counters at most four times a second: one short uncontended lock.
                let s = worker.status();
                let changed = (s.state, s.reason, s.detail, s.decoding)
                    != (last.state, last.reason, last.detail, last.decoding);
                if changed || now.saturating_since(published) >= STATUS_EVERY {
                    if let Ok(mut shared) = status.lock() {
                        *shared = s;
                    }
                    last = s;
                    published = now;
                }
                if minute.elapsed(now) {
                    let c = worker.counts();
                    rbs_core::info!(
                        rbs_core::log::Area::Capture,
                        "srt worker {n}: connections {}, discontinuities {}, format changes {}, damaged {}, overflows {}, dropped {}, unmapped {}, pictures {}, published {}, rested {}, late {}, decode errors {}",
                        c.connections,
                        c.discontinuities,
                        c.format_changes,
                        c.damaged_units,
                        c.overflows,
                        c.dropped_units,
                        c.unmapped_units,
                        c.pictures,
                        c.published,
                        c.rested,
                        c.late_pictures,
                        c.decode_errors
                    );
                }
                // Nothing due: parked until rung (a chunk, a state, a host flag or
                // the stop), with no timer (P13).
                match next {
                    Some(next) => {
                        let wait = next.saturating_since(clock.now());
                        if !wait.is_zero() {
                            bell.park(wait);
                        }
                    }
                    None => bell.park_until_rung(),
                }
            }
            worker.stop();
            flags.decoding.store(false, Ordering::Relaxed);
        })
}
