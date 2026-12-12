//! One guest source's worker (spec `guest-source.md`, "The worker"; ADR-0139
//! decision 11): it takes the peer's frames, checks them, maps their times onto the
//! master clock, holds them in the jitter buffers and drives the decoders. Pictures
//! and sound leave through a [`GuestSink`], which the source's nodes read.
//!
//! [`GuestWorker::turn`] is one pass at a given time, so tests drive it on an
//! injected clock with fakes of the receiver and both decoders. [`spawn`] runs it on
//! its own thread, `rbs-guest-<n>`, only while the session is connected (P13).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use rbs_codec::{AudioDecoder, CreateError, VideoDecodeError, VideoDecoder, VideoDecoderConfig};
use rbs_core::media::{BitstreamFormat, Bytes, CodecId, EncodedPacket, Size, VideoFrame};
use rbs_core::time::{Clock, Timestamp};
use rbs_peer::{FrameTrack, PeerReceiver, ReceivedFrame};

use super::auto_target::{self, AutoTarget};
use super::checks::{FrameRate, MAX_GUEST_SIZE, ParamSets, opus_samples};
use super::jitter::{JitterBuffer, Pushed, Queued};
use super::{ClockMap, GuestBucketExt, TokenBucket, TrackTiming};

/// The longest wait between two turns.
pub const MAX_WAIT: Duration = Duration::from_millis(10);
/// A decoder not shown for this long is released (`backend-ports.md` invariant 10).
pub const HIDDEN_RELEASE: Duration = Duration::from_secs(2);
/// A picture handed on more than this before its stamp counts as early.
const EARLY: Duration = Duration::from_secs(1);
/// Missing sound up to this long is concealed; longer restarts the sound.
pub const MAX_CONCEAL: Duration = Duration::from_millis(100);
/// Concealment comes in multiples of 2.5 ms at 48 kHz.
const CONCEAL_STEP: u32 = 120;
/// Opus decodes at 48 kHz.
const OPUS_RATE: u64 = 48_000;
/// Most pictures an H.264 decoder can hold (a full DPB), for the held count.
const MAX_HELD: u64 = 16;
/// The least and the starting decode lead.
const MIN_LEAD: Duration = Duration::from_millis(5);
/// Added to the lead a late picture needed, so the next one is not late by a hair.
const LEAD_MARGIN: Duration = Duration::from_millis(1);
/// The frame interval assumed until two video frames showed it (30 fps).
const FIRST_FRAME_INTERVAL: Duration = Duration::from_nanos(33_333_333);
/// The frame intervals the lead cap accepts (250 fps to 10 fps).
const FRAME_INTERVAL_RANGE: (Duration, Duration) =
    (Duration::from_millis(4), Duration::from_millis(100));
/// The learned lead shrinks by this much per picture handed on time (3 ms a second at
/// 30 fps), so it settles near the least lead that keeps pictures on time.
const LEAD_DECAY: Duration = Duration::from_micros(100);
/// Decoder restarts back off from 1 s up to 30 s (ADR-0024).
const RESTART_BACKOFF: (Duration, Duration) = (Duration::from_secs(1), Duration::from_secs(30));

/// Where the worker's output goes: the source's picture and sound nodes.
pub trait GuestSink: Send {
    /// A decoded picture, due at its timestamp (its mapped master time plus the target).
    fn picture(&mut self, frame: VideoFrame);
    /// Decoded or concealed sound, interleaved at the decoder's format, whose first
    /// sample plays at master time `at`.
    fn sound(&mut self, at: Timestamp, samples: &[f32], channels: u16);
    /// The sound stopped for longer than can be concealed: the aligner starts over.
    fn sound_restart(&mut self);
    /// Once per turn, after the turn's sound: moves what is due on to the sound node.
    /// The worker turns at least every [`MAX_WAIT`], so the node is fed at that pace
    /// whatever the packet size.
    fn turned(&mut self) {}
    /// What the nodes counted, for the count line: read on the worker thread.
    fn node_counts(&self) -> NodeCounts {
        NodeCounts::default()
    }
}

/// What a guest source's nodes count (spec `guest-source.md`, "Counters").
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NodeCounts {
    /// Pictures the picture node took.
    pub shown: u64,
    /// The sum of how far the tick that took each was past its stamp, in nanoseconds.
    pub shown_age_ns: u64,
    /// Sound blocks the sound node dropped as older than its block.
    pub sound_late_blocks: u64,
    /// Pictures dropped from a full hand-off before the picture node took one.
    pub not_taken: u64,
}

/// Makes a video decoder session; the composition root picks the adapter.
pub type MakeVideoDecoder =
    Box<dyn FnMut(&VideoDecoderConfig) -> Result<Box<dyn VideoDecoder>, CreateError> + Send>;

/// Why the worker stopped. The host closes the pairing and shows the reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuestEnd {
    /// `guest_limits`: the peer sent more, or other, than the limits allow.
    Limits,
    /// `guest_disconnected`: the session ended.
    Disconnected,
}

impl GuestEnd {
    /// The reason id (`guest.status`).
    pub fn reason(self) -> &'static str {
        match self {
            Self::Limits => "guest_limits",
            Self::Disconnected => "guest_disconnected",
        }
    }
}

/// GPU surfaces the guest's decoder writes into, the port's most (backend-ports.md
/// invariant 9). A native picture holds one from decode until the importer's GPU work
/// on it ends: up to [`super::handoff::PICTURE_SLOTS`] waiting, the one the node
/// shows, those still being read on the GPU and the decoder's own output. The default
/// of 3 left none once three pictures waited, and the picture froze.
pub(crate) const DECODER_SURFACES: usize = 8;

/// Frames dropped or refused, by cause. Read on a cold thread and summarised in one
/// log line a minute, never per frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GuestCounts {
    /// Before this side was confirmed.
    pub gated: u64,
    /// Of a track kind the worker does not take.
    pub other_track: u64,
    /// Times that disagree or go back.
    pub outliers: u64,
    /// Before the clock map was valid.
    pub before_map: u64,
    /// Video while the source is not shown.
    pub hidden: u64,
    /// Refused by a jitter buffer (late, before a keyframe).
    pub jitter: u64,
    /// Keyframes this side asked the sender for.
    pub keyframe_asks: u64,
    /// Decoded pictures whose size differs from the SPS's.
    pub wrong_size: u64,
    /// Decoder failures (each makes a new decoder later).
    pub decoder_faults: u64,
    /// Sound stretches concealed.
    pub concealed: u64,
    /// Sound restarts after a gap too long to conceal.
    pub sound_restarts: u64,
    /// Sound packets the decoder refused.
    pub sound_corrupt: u64,
    /// Pictures handed on.
    pub pictures: u64,
    /// Pictures handed on after their stamp: the node shows them late, the sound is
    /// not (the decoder held them, or decoding took longer than its lead).
    pub late_pictures: u64,
    /// The sum of how late those were, in nanoseconds.
    pub late_ns: u64,
    /// Pictures handed on more than [`EARLY`] before their stamp: the node waits that
    /// long before it shows them (a Host view that stayed black, 12-09).
    pub early_pictures: u64,
    /// The most any picture was handed on before its stamp, in nanoseconds.
    pub early_max_ns: u64,
    /// Video frames that arrived after their release time (mapped plus the target):
    /// they leave at once and their pictures are late. The map follows the least
    /// delay of both tracks, so this is the video's extra delay beyond the target.
    pub video_late_arrivals: u64,
    /// The sum of how late those arrived, in nanoseconds.
    pub video_late_arrival_ns: u64,
    /// Video packets the decoder took.
    pub submitted: u64,
    /// The sum, over those packets, of the packets the decoder held after each one's
    /// drain (taken but no picture out yet): a decoder that outputs each picture at
    /// once adds 0, one that keeps `n` pictures adds `n`.
    pub held_sum: u64,
    /// Pictures the decoder dropped because every one of its GPU surfaces was still
    /// held downstream (`DecoderStats::dropped_no_surface`, summed over sessions).
    pub no_surface: u64,
    /// What the nodes counted.
    pub nodes: NodeCounts,
    /// The jitter target in use, in milliseconds (fixed or automatic).
    pub target_ms: u64,
    /// How often the automatic target rose (0 for a fixed one).
    pub target_rises: u64,
}

/// The settings of one worker.
#[derive(Debug, Clone, Copy)]
pub struct WorkerSettings {
    /// The jitter target: the `jitter_ms` setting, or `None` for the automatic
    /// target (ADR-0243 decision 3).
    pub target: Option<Duration>,
}

/// Video waiting for its decode, with the bytes it arrived in.
type VideoUnit = Arc<[u8]>;
/// Sound waiting for its release: the bytes and the RTP time.
type SoundUnit = (Arc<[u8]>, u64);

/// One guest source's worker state.
pub struct GuestWorker {
    rx: Box<dyn PeerReceiver>,
    sink: Box<dyn GuestSink>,
    clock: Arc<dyn Clock>,
    make_video: MakeVideoDecoder,
    audio_decoder: Box<dyn AudioDecoder>,
    bucket: TokenBucket,
    /// Media bytes taken from the pairing (ADR-0244 decision 8).
    received_bytes: u64,
    dropped_bytes: u64,
    video_timing: TrackTiming,
    audio_timing: TrackTiming,
    rate: FrameRate,
    params: ParamSets,
    map: ClockMap,
    /// The automatic target, when no `jitter_ms` is saved.
    auto: Option<AutoTarget>,
    video: JitterBuffer<VideoUnit>,
    audio: JitterBuffer<SoundUnit>,
    decoder: Option<Box<dyn VideoDecoder>>,
    /// Earliest time a new decoder may be made, after a fault.
    restart_at: Option<Timestamp>,
    backoff: Duration,
    lead: Duration,
    /// The lead late pictures showed the decoder needs: a decoder that hands a picture
    /// out only with a later submit, or a wake that came late, is covered by it.
    learned_lead: Duration,
    /// The video's frame interval, from the capture times of the last two frames.
    frame_interval: Duration,
    /// The capture time of the last video frame decoded.
    last_capture: Option<u64>,
    /// Pictures out of the current decoder session, against `counts.submitted`.
    out: u64,
    /// The current decoder session's `dropped_no_surface` already counted.
    no_surface_seen: u64,
    shown: bool,
    hidden_since: Option<Timestamp>,
    /// The RTP time where the last released sound ends.
    sound_end: Option<u64>,
    pcm: Vec<f32>,
    pictures: Vec<VideoFrame>,
    counts: GuestCounts,
    ended: Option<GuestEnd>,
}

impl GuestWorker {
    /// A worker for a connected session's receiver. Makes no video decoder until a
    /// shown picture needs one.
    pub fn new(
        rx: Box<dyn PeerReceiver>,
        sink: Box<dyn GuestSink>,
        clock: Arc<dyn Clock>,
        make_video: MakeVideoDecoder,
        audio_decoder: Box<dyn AudioDecoder>,
        settings: WorkerSettings,
    ) -> Self {
        let pcm = Vec::with_capacity(audio_decoder.max_frames() * 2);
        Self {
            rx,
            sink,
            clock,
            make_video,
            audio_decoder,
            bucket: TokenBucket::guest(),
            received_bytes: 0,
            dropped_bytes: 0,
            video_timing: TrackTiming::new(90_000),
            audio_timing: TrackTiming::new(OPUS_RATE),
            rate: FrameRate::new(),
            params: ParamSets::new(),
            map: ClockMap::with_config(super::clock_map::ClockMapConfig::GUEST),
            auto: settings.target.is_none().then(AutoTarget::new),
            video: JitterBuffer::new(settings.target.unwrap_or(auto_target::START), true),
            audio: JitterBuffer::new(settings.target.unwrap_or(auto_target::START), false),
            decoder: None,
            restart_at: None,
            backoff: RESTART_BACKOFF.0,
            lead: MIN_LEAD,
            learned_lead: Duration::ZERO,
            frame_interval: FIRST_FRAME_INTERVAL,
            last_capture: None,
            out: 0,
            no_surface_seen: 0,
            shown: true,
            hidden_since: None,
            sound_end: None,
            pcm,
            pictures: Vec::with_capacity(4),
            counts: GuestCounts::default(),
            ended: None,
        }
    }

    /// Why it stopped, once it did.
    pub fn ended(&self) -> Option<GuestEnd> {
        self.ended
    }

    /// The counts so far.
    pub fn counts(&self) -> GuestCounts {
        GuestCounts {
            nodes: self.sink.node_counts(),
            target_ms: self.video.target().as_millis() as u64,
            target_rises: self.auto.as_ref().map_or(0, AutoTarget::rises),
            ..self.counts
        }
    }

    /// Media bytes taken from the pairing so far (ADR-0244 decision 8).
    pub fn received_bytes(&self) -> u64 {
        self.received_bytes
    }

    /// The jitter target in use, in milliseconds.
    pub fn target_ms(&self) -> u32 {
        u32::try_from(self.video.target().as_millis()).unwrap_or(u32::MAX)
    }

    /// True while a video decoder session exists.
    pub fn decoding(&self) -> bool {
        self.decoder.is_some()
    }

    /// Whether a shown scene draws the source. Shown again: a keyframe is asked for
    /// and the next picture needs a new decoder (spec "Shown or not").
    pub fn set_shown(&mut self, shown: bool, now: Timestamp) {
        if shown == self.shown {
            return;
        }
        self.shown = shown;
        if shown {
            self.hidden_since = None;
            self.video.restart();
            self.rx.request_keyframe();
            self.counts.keyframe_asks += 1;
        } else {
            self.hidden_since = Some(now);
        }
    }

    /// One pass at `now`: takes what arrived, releases what is due. The next time it
    /// should run, at most [`MAX_WAIT`] away; `None` once it ended.
    pub fn turn(&mut self, now: Timestamp) -> Option<Timestamp> {
        if self.ended.is_some() {
            return None;
        }
        self.take_frames(now);
        if self.ended.is_none() && self.rx.ended() {
            self.ended = Some(GuestEnd::Disconnected);
        }
        if self.ended.is_some() {
            self.decoder = None;
            return None;
        }
        if self.video.keyframe_request(now) {
            self.rx.request_keyframe();
            self.counts.keyframe_asks += 1;
        }
        self.release_sound(now);
        self.sink.turned();
        self.release_video(now);
        self.take_frames(now);
        self.release_hidden(now);
        self.ended.is_none().then(|| self.next_wake(now))
    }

    fn next_wake(&self, now: Timestamp) -> Timestamp {
        let mut next = now + MAX_WAIT;
        if let Some(t) = self.audio.next_release() {
            next = next.min(t);
        }
        if let Some(t) = self.video.next_release() {
            next = next.min(Timestamp::from_nanos(
                t.as_nanos().saturating_sub(self.lead.as_nanos() as u64),
            ));
        }
        next.max(now)
    }

    fn take_frames(&mut self, now: Timestamp) {
        let dropped = self.rx.dropped().bytes;
        let grown = dropped.saturating_sub(self.dropped_bytes);
        self.dropped_bytes = dropped;
        if grown > 0 && !self.bucket.take(now, grown) {
            self.ended = Some(GuestEnd::Limits);
            return;
        }
        while self.ended.is_none() {
            let Some(frame) = self.rx.poll() else { break };
            self.frame(frame, now);
        }
    }

    /// Worker steps 1 to 7 for one frame.
    fn frame(&mut self, f: ReceivedFrame, now: Timestamp) {
        if !self.rx.confirmed() {
            self.counts.gated += 1;
            return;
        }
        if !self.bucket.take(now, f.data.len() as u64) {
            self.ended = Some(GuestEnd::Limits);
            return;
        }
        self.received_bytes += f.data.len() as u64;
        let video = match f.track {
            FrameTrack::Video => true,
            FrameTrack::Audio => false,
            _ => {
                self.counts.other_track += 1;
                return;
            }
        };
        let Some(capture) = self.timed(&f, video) else {
            return;
        };
        if video && (self.params.check(&f.data).is_err() || !self.rate.note(capture)) {
            self.ended = Some(GuestEnd::Limits);
            return;
        }
        self.map.observe(capture, now);
        let Some(mapped) = self.map.map(capture) else {
            self.counts.before_map += 1;
            if video {
                self.video.mark_lost();
            }
            return;
        };
        if let Some(auto) = &mut self.auto {
            let late = now.saturating_since(mapped);
            let (resyncs, step) = (self.map.resyncs(), self.map.last_step_ns());
            if let Some(target) = auto.observe(now, late, resyncs, step) {
                self.video.set_target(target);
                self.audio.set_target(target);
            }
        }
        let bytes = f.data.len();
        if video {
            let after = now.saturating_since(mapped + self.video.target());
            if !after.is_zero() {
                self.counts.video_late_arrivals += 1;
                self.counts.video_late_arrival_ns = self
                    .counts
                    .video_late_arrival_ns
                    .saturating_add(after.as_nanos() as u64);
            }
        }
        let pushed = if video {
            if !self.shown {
                self.counts.hidden += 1;
                self.video.mark_lost();
                return;
            }
            self.video.push(
                capture,
                mapped,
                f.keyframe,
                f.contiguous,
                bytes,
                f.data,
                now,
            )
        } else {
            let unit = (f.data, f.rtp_time);
            self.audio
                .push(capture, mapped, false, f.contiguous, bytes, unit, now)
        };
        if pushed != Pushed::Held {
            self.counts.jitter += 1;
        }
    }

    /// Step 4: the frame's checked capture time, or `None` for an outlier.
    fn timed(&mut self, f: &ReceivedFrame, video: bool) -> Option<u64> {
        let timing = if video {
            &mut self.video_timing
        } else {
            &mut self.audio_timing
        };
        match timing.check(f.rtp_time, f.capture_nanos) {
            super::Timed::At(t) => Some(t),
            super::Timed::Outlier => {
                self.counts.outliers += 1;
                if timing.refused() {
                    self.ended = Some(GuestEnd::Limits);
                }
                if video {
                    self.video.mark_lost();
                }
                None
            }
        }
    }

    fn release_sound(&mut self, now: Timestamp) {
        while let Some(q) = self.audio.pop_due(now) {
            self.sound_unit(q);
        }
    }

    fn sound_unit(&mut self, q: Queued<SoundUnit>) {
        let (data, rtp) = q.payload;
        let Some(samples) = opus_samples(&data) else {
            self.counts.sound_corrupt += 1;
            return;
        };
        let channels = self.audio_decoder.format().channels.channels() as u16;
        if let Some(end) = self.sound_end
            && rtp > end
        {
            self.conceal(rtp - end, q.release, channels);
        }
        self.sound_end = Some(rtp + u64::from(samples));
        let Ok(packet) = EncodedPacket::new(
            CodecId::Opus,
            BitstreamFormat::Raw,
            q.release,
            q.release,
            true,
            Bytes::from_owner(data),
        ) else {
            self.counts.sound_corrupt += 1;
            return;
        };
        match self.audio_decoder.decode(&packet, &mut self.pcm) {
            Ok(_) => self.sink.sound(q.release, &self.pcm, channels),
            Err(_) => self.counts.sound_corrupt += 1,
        }
    }

    /// Fills a gap of `missing` samples before the sound released at `at`.
    fn conceal(&mut self, missing: u64, at: Timestamp, channels: u16) {
        let max = MAX_CONCEAL.as_nanos() as u64 * OPUS_RATE / 1_000_000_000;
        if missing > max {
            self.counts.sound_restarts += 1;
            self.audio_decoder.reset();
            self.sink.sound_restart();
            return;
        }
        let frames = (missing / u64::from(CONCEAL_STEP)) * u64::from(CONCEAL_STEP);
        if frames == 0 {
            return;
        }
        self.counts.concealed += 1;
        let start = at - Duration::from_nanos(frames * 1_000_000_000 / OPUS_RATE);
        if self
            .audio_decoder
            .conceal(frames as usize, &mut self.pcm)
            .is_ok()
        {
            self.sink.sound(start, &self.pcm, channels);
        }
    }

    fn release_video(&mut self, now: Timestamp) {
        while let Some(q) = self.video.pop_due(now + self.lead) {
            if !self.ensure_decoder(now) {
                self.video.mark_lost();
                continue;
            }
            if let Some(last) = self.last_capture.replace(q.capture_ns)
                && q.capture_ns > last
            {
                self.frame_interval = Duration::from_nanos(q.capture_ns - last)
                    .clamp(FRAME_INTERVAL_RANGE.0, FRAME_INTERVAL_RANGE.1);
            }
            let started = self.clock.now();
            self.decode(q);
            let took = self.clock.now().saturating_since(started);
            self.lead = (took * 3 / 2)
                .max(self.learned_lead)
                .clamp(MIN_LEAD, self.max_lead());
        }
    }

    /// The longest decode lead: a picture handed on earlier than this waits in the
    /// hand-off longer than its slots hold at this frame rate, so the oldest, the next
    /// due, is dropped for room and the node never finds one due (owner's device test
    /// 2026-12-11: a slow first decode raised the lead to the 150 ms target, the Host
    /// view froze for 15 s while it decayed, `not_taken=579`). At most the target.
    fn max_lead(&self) -> Duration {
        let slots = u32::try_from(super::handoff::PICTURE_SLOTS - 1).unwrap_or(1);
        (self.frame_interval * slots)
            .min(self.video.target())
            .max(MIN_LEAD)
    }

    fn ensure_decoder(&mut self, now: Timestamp) -> bool {
        if self.decoder.is_some() {
            return true;
        }
        if self.restart_at.is_some_and(|t| now < t) {
            return false;
        }
        let max = self.params.size().unwrap_or(MAX_GUEST_SIZE);
        let config = VideoDecoderConfig::h264_annex_b(Size::new(
            max.width.max(max.height),
            max.width.max(max.height),
        ))
        .with_min_surfaces(DECODER_SURFACES);
        match (self.make_video)(&config) {
            Ok(d) => {
                self.decoder = Some(d);
                self.out = self.counts.submitted;
                self.no_surface_seen = 0;
                true
            }
            Err(_) => {
                self.fault(now);
                false
            }
        }
    }

    fn fault(&mut self, now: Timestamp) {
        self.counts.decoder_faults += 1;
        self.decoder = None;
        self.restart_at = Some(now + self.backoff);
        self.backoff = (self.backoff * 2).min(RESTART_BACKOFF.1);
        self.video.restart();
        self.rx.request_keyframe();
        self.counts.keyframe_asks += 1;
    }

    fn decode(&mut self, q: Queued<VideoUnit>) {
        let Ok(packet) = EncodedPacket::new(
            CodecId::H264,
            BitstreamFormat::AnnexB,
            q.release,
            q.release,
            q.keyframe,
            Bytes::from_owner(q.payload),
        ) else {
            return;
        };
        let Some(decoder) = self.decoder.as_mut() else {
            return;
        };
        let mut result = decoder.submit(&packet);
        if result == Err(VideoDecodeError::Busy) {
            let _ = decoder.drain(&mut self.pictures);
            result = decoder.submit(&packet);
        }
        match result {
            Ok(()) => {
                self.backoff = RESTART_BACKOFF.0;
                self.counts.submitted += 1;
            }
            Err(VideoDecodeError::NeedKeyframe | VideoDecodeError::InvalidInput(_)) => {
                self.video.mark_lost();
            }
            Err(_) => {
                let now = self.clock.now();
                self.fault(now);
                return;
            }
        }
        let drained = decoder.drain(&mut self.pictures);
        let no_surface = decoder.stats().dropped_no_surface;
        self.counts.no_surface += no_surface.saturating_sub(self.no_surface_seen);
        self.no_surface_seen = no_surface;
        if drained.is_err() {
            let now = self.clock.now();
            self.fault(now);
        }
        // A decoder that drops a picture would leave it counted as held for good; no
        // H.264 decoder holds more than a full DPB.
        self.out = (self.out + self.pictures.len() as u64)
            .max(self.counts.submitted.saturating_sub(MAX_HELD));
        self.counts.held_sum += self.counts.submitted.saturating_sub(self.out);
        self.hand_pictures();
    }

    fn hand_pictures(&mut self) {
        let size = self.params.size();
        let now = self.clock.now();
        let max_lead = self.max_lead();
        for frame in self.pictures.drain(..) {
            if size.is_some_and(|s| frame.format().size != s) {
                self.counts.wrong_size += 1;
                self.video.mark_lost();
                continue;
            }
            self.counts.pictures += 1;
            let early = frame.timestamp().saturating_since(now);
            if early > EARLY {
                self.counts.early_pictures += 1;
                self.counts.early_max_ns = self.counts.early_max_ns.max(early.as_nanos() as u64);
            }
            let late = now.saturating_since(frame.timestamp());
            if late.is_zero() {
                self.learned_lead = self.learned_lead.saturating_sub(LEAD_DECAY);
            } else {
                self.counts.late_pictures += 1;
                self.counts.late_ns = self.counts.late_ns.saturating_add(late.as_nanos() as u64);
                // This picture needed its lead plus how late it came; the next decode
                // starts that much earlier (at most one target before its release).
                self.learned_lead = (self.lead + late + LEAD_MARGIN).min(max_lead);
                self.lead = self.lead.max(self.learned_lead);
            }
            self.sink.picture(frame);
        }
    }

    fn release_hidden(&mut self, now: Timestamp) {
        if let Some(since) = self.hidden_since
            && self.decoder.is_some()
            && now.saturating_since(since) >= HIDDEN_RELEASE
        {
            self.decoder = None;
        }
    }
}

/// What the host and the worker share while it runs.
#[derive(Debug)]
pub struct WorkerFlags {
    /// Set by the host: a shown scene draws the source.
    pub shown: AtomicBool,
    /// Set by the worker: a video decoder runs.
    pub decoding: AtomicBool,
    /// Set by the worker: the jitter target in use, in milliseconds (ADR-0243
    /// decision 3); 0 before the worker ran.
    pub target_ms: AtomicU32,
    /// Set by the worker once per turn: media bytes taken so far (ADR-0244
    /// decision 8).
    pub received_bytes: AtomicU64,
}

impl Default for WorkerFlags {
    fn default() -> Self {
        Self {
            shown: AtomicBool::new(true),
            decoding: AtomicBool::new(false),
            target_ms: AtomicU32::new(0),
            received_bytes: AtomicU64::new(0),
        }
    }
}

/// What the thread reports when it stops: why (`None` after a stop) and the counts.
pub type OnEnd = Box<dyn FnOnce(Option<GuestEnd>, GuestCounts) + Send>;

/// Runs `worker` on its own thread `rbs-guest-<n>` until it ends or `stop` is set,
/// following `flags.shown` before each turn and writing `flags.decoding` after it. Calls `on_end` on that thread at the end.
pub fn spawn(
    n: u32,
    mut worker: GuestWorker,
    clock: Arc<dyn Clock>,
    stop: Arc<AtomicBool>,
    flags: Arc<WorkerFlags>,
    policy: Option<Arc<dyn rbs_core::thread::ThreadPolicy>>,
    on_end: OnEnd,
) -> std::io::Result<JoinHandle<()>> {
    std::thread::Builder::new()
        .name(format!("rbs-guest-{n}"))
        .spawn(move || {
            // Responsive class for the thread's life (ADR-0243 decision 2): jitter
            // releases and decodes wake on time under load.
            let name = format!("rbs-guest-{n}");
            let _class = policy.and_then(|p| {
                p.enter(&rbs_core::thread::ThreadRequest::new(
                    &name,
                    rbs_core::thread::ThreadClass::Responsive,
                ))
                .ok()
            });
            let mut line = super::count_line::CountLine::default();
            while !stop.load(Ordering::Relaxed) {
                let now = clock.now();
                worker.set_shown(flags.shown.load(Ordering::Relaxed), now);
                let next = worker.turn(now);
                flags.decoding.store(worker.decoding(), Ordering::Relaxed);
                flags.target_ms.store(worker.target_ms(), Ordering::Relaxed);
                flags
                    .received_bytes
                    .store(worker.received_bytes(), Ordering::Relaxed);
                if let Some(l) = line.due(now, worker.counts()) {
                    rbs_core::info!(rbs_core::log::Area::Remote, "guest worker {n}: {l}");
                }
                let Some(next) = next else { break };
                let wait = next.saturating_since(clock.now()).min(MAX_WAIT);
                if !wait.is_zero() {
                    std::thread::sleep(wait);
                }
            }
            on_end(worker.ended(), worker.counts());
        })
}
