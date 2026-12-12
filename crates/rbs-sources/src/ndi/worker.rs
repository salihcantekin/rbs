//! Pure NDI source worker (ADR-0229 decisions 6, 7, 8; spec `ndi-source.md`).
//!
//! Drains an [`NdiFeed`] at least every 10 ms (`MAX_WAIT`), validates untrusted sender
//! timestamps, maps them onto the studio's master clock with [`ClockMap`], holds video
//! and audio in separate [`HoldQueue`]s bounded by 2 s / 240 frames / 128 MiB per
//! receiver, applies 2 s `PICTURE_REST_AFTER` hysteresis to switch hidden sources to
//! `audio_only` while keeping sound continuous, and emits at most one diagnostic summary
//! per minute (rule 20).

use std::fmt::Write as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use rbs_core::media::{
    Bytes, ColorSpace, PixelFormat, PlaneLayout, Size, SystemFrame, VideoFormat, VideoFrame,
};
use rbs_core::time::Timestamp;

use super::feed::{NdiFeed, NdiLinkStatus, NdiPictureFrame, NdiSoundBlock};
use super::settings::{LATENCY_MAX_MS, LATENCY_MIN_MS};
use super::timing::{NdiTrackTiming, StampOutcome};
use crate::timeline::{ClockMap, HoldLimits, HoldQueue, HoldResult, MinuteWindow, sub};

/// Worker drains the shared-memory ring at least this often (spec invariant 3).
pub const MAX_WAIT: Duration = Duration::from_millis(10);
/// Not shown for this long switches the receiver to audio-only (ADR-0223, ADR-0229 decision 8).
pub const PICTURE_REST_AFTER: Duration = Duration::from_secs(2);
/// Maximum frames in one NDI jitter buffer (ADR-0229 decision 7).
pub const NDI_MAX_FRAMES: usize = 240;
/// Maximum payload bytes in one NDI jitter buffer (128 MiB, ADR-0229 decision 7).
pub const NDI_MAX_BYTES: usize = 128 * 1024 * 1024;
/// Maximum sender time span held in one NDI jitter buffer.
pub const NDI_MAX_HOLD: Duration = Duration::from_secs(2);

/// NDI jitter buffer bounds.
pub fn ndi_hold_limits() -> HoldLimits {
    HoldLimits {
        target_range: (
            Duration::from_millis(u64::from(LATENCY_MIN_MS)),
            Duration::from_millis(u64::from(LATENCY_MAX_MS)),
        ),
        max_hold: NDI_MAX_HOLD,
        max_frames: NDI_MAX_FRAMES,
        max_bytes: NDI_MAX_BYTES,
    }
}

/// Output sink of [`NdiWorker`] (implemented by the NDI picture/sound nodes and test fakes).
pub trait NdiSink: Send {
    /// Publishes a due picture frame for the render node.
    fn picture(&mut self, frame: VideoFrame);
    /// Blanks the picture node (e.g. helper lost or offline).
    fn blank(&mut self);
    /// Pushes interleaved `f32` sound stamped at master time `at`.
    fn sound(&mut self, at: Timestamp, samples: &[f32], sample_rate: u32, channels: u16);
    /// Resets the sound aligner (sample-rate/channel change or helper loss).
    fn sound_restart(&mut self);
    /// Called once at the end of every worker turn to pump the sound feed.
    fn turned(&mut self) {}
}

/// Live atomic flags shared between the studio control handle and the worker thread.
#[derive(Debug)]
pub struct NdiWorkerFlags {
    /// True while the source is shown in an active scene or preview.
    pub shown: AtomicBool,
    /// Live target latency in milliseconds (`40..=2000`).
    pub latency_ms: AtomicU32,
    /// Live sound enabled switch.
    pub sound_enabled: AtomicBool,
}

impl NdiWorkerFlags {
    /// Creates live flags initialized from settings.
    pub fn new(shown: bool, latency_ms: u32, sound_enabled: bool) -> Self {
        Self {
            shown: AtomicBool::new(shown),
            latency_ms: AtomicU32::new(latency_ms),
            sound_enabled: AtomicBool::new(sound_enabled),
        }
    }
}

/// Monotonic counters of one NDI worker (summarized once a minute, never per frame).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NdiCounts {
    /// Pictures published to the node.
    pub pictures: u64,
    /// Sound blocks published to the sound feed.
    pub sound_blocks: u64,
    /// Frames dropped as timestamp outliers.
    pub outliers: u64,
    /// Frames dropped for exceeding 120 fps.
    pub rate_dropped: u64,
    /// Frames dropped by the jitter buffers as late.
    pub jitter_late: u64,
    /// Frames dropped by the jitter buffers on overflow (byte/frame/time cap).
    pub jitter_overflow: u64,
    /// Mid-stream sound sample-rate or channel-count changes.
    pub sound_format_changes: u64,
    /// Receiver restarts requested due to 50 consecutive outliers.
    pub restarts: u64,
}

/// Snapshot of runtime status exposed to the studio host / control API.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NdiWorkerStatus {
    /// Helper-reported link status.
    pub link: NdiLinkStatus,
    /// Last published picture size (`(width, height)`).
    pub size: Option<(u32, u32)>,
    /// True if either track fell back to arrival-time stamping.
    pub arrival_fallback: bool,
    /// True when the receiver is currently in audio-only rest mode.
    pub video_resting: bool,
    /// True when the byte cap has dropped frames (UI suggests Low bandwidth).
    pub suggest_low_bandwidth: bool,
    /// Cumulative worker counters.
    pub counts: NdiCounts,
}

/// Pure, clock-injected NDI worker driving one receiver.
pub struct NdiWorker<F: NdiFeed, S: NdiSink> {
    feed: F,
    sink: S,
    flags: Arc<NdiWorkerFlags>,
    clock_map: ClockMap,
    video_timing: NdiTrackTiming,
    audio_timing: NdiTrackTiming,
    video_queue: HoldQueue<NdiPictureFrame>,
    audio_queue: HoldQueue<NdiSoundBlock>,
    last_audio_fmt: Option<(u32, u16)>,
    hidden_since: Option<Timestamp>,
    video_resting: bool,
    lost_handled: bool,
    last_size: Option<(u32, u32)>,
    counts: NdiCounts,
    minute: MinuteWindow,
    last_logged: NdiCounts,
}

impl<F: NdiFeed, S: NdiSink> NdiWorker<F, S> {
    /// Creates a new worker with `flags` and initial target latency.
    pub fn new(feed: F, sink: S, flags: Arc<NdiWorkerFlags>) -> Self {
        let target = Duration::from_millis(u64::from(flags.latency_ms.load(Ordering::Acquire)));
        let limits = ndi_hold_limits();
        Self {
            feed,
            sink,
            flags,
            clock_map: ClockMap::new(),
            video_timing: NdiTrackTiming::new(),
            audio_timing: NdiTrackTiming::new(),
            video_queue: HoldQueue::new(target, limits),
            audio_queue: HoldQueue::new(target, limits),
            last_audio_fmt: None,
            hidden_since: None,
            video_resting: false,
            lost_handled: false,
            last_size: None,
            counts: NdiCounts::default(),
            minute: MinuteWindow::default(),
            last_logged: NdiCounts::default(),
        }
    }

    /// Runs one pass at `now`: updates live settings and shown hysteresis, handles helper
    /// loss, drains incoming pictures and sound, releases due frames, and returns an
    /// optional once-a-minute summary line.
    pub fn turn(&mut self, now: Timestamp) -> Option<String> {
        let target =
            Duration::from_millis(u64::from(self.flags.latency_ms.load(Ordering::Acquire)));
        if target != self.video_queue.target() {
            self.video_queue.set_target(target);
            self.audio_queue.set_target(target);
        }

        self.update_shown_rest(now);

        if self.feed.is_lost() {
            if !self.lost_handled {
                self.lost_handled = true;
                self.video_queue.clear();
                self.audio_queue.clear();
                self.sink.blank();
                self.sink.sound_restart();
            }
            self.sink.turned();
            return self.maybe_summary(now);
        }
        self.lost_handled = false;

        while let Some(pic) = self.feed.poll_picture() {
            self.ingest_picture(pic, now);
        }
        while let Some(snd) = self.feed.poll_sound() {
            self.ingest_sound(snd, now);
        }

        self.drain_due(now);
        self.sink.turned();
        self.maybe_summary(now)
    }

    /// Current worker status snapshot.
    pub fn status(&self) -> NdiWorkerStatus {
        let mut counts = self.counts;
        let vc = self.video_queue.counts();
        let ac = self.audio_queue.counts();
        counts.jitter_late = vc.late + ac.late;
        counts.jitter_overflow = vc.overflow + ac.overflow;
        NdiWorkerStatus {
            link: self.feed.link_status(),
            size: self.last_size,
            arrival_fallback: self.video_timing.is_fallback() || self.audio_timing.is_fallback(),
            video_resting: self.video_resting,
            suggest_low_bandwidth: vc.overflow > 0,
            counts,
        }
    }

    /// Mutable access to the underlying feed (for tests).
    pub fn feed_mut(&mut self) -> &mut F {
        &mut self.feed
    }

    /// Mutable access to the underlying sink (for tests).
    pub fn sink_mut(&mut self) -> &mut S {
        &mut self.sink
    }

    fn update_shown_rest(&mut self, now: Timestamp) {
        let shown = self.flags.shown.load(Ordering::Acquire);
        if shown {
            self.hidden_since = None;
            if self.video_resting {
                self.video_resting = false;
                self.feed.set_video_enabled(true);
            }
        } else {
            let since = *self.hidden_since.get_or_insert(now);
            if !self.video_resting && now.saturating_since(since) >= PICTURE_REST_AFTER {
                self.video_resting = true;
                self.video_queue.clear();
                self.feed.set_video_enabled(false);
            }
        }
    }

    fn ingest_picture(&mut self, pic: NdiPictureFrame, now: Timestamp) {
        match self.video_timing.check(pic.timestamp_ns, now, true) {
            StampOutcome::Outlier => {
                self.counts.outliers += 1;
            }
            StampOutcome::RestartReceiver => {
                self.counts.outliers += 1;
                self.counts.restarts += 1;
                self.video_timing.reset();
                self.audio_timing.reset();
                self.clock_map.reset();
                self.feed.request_restart();
            }
            StampOutcome::RateExceeded => {
                self.counts.rate_dropped += 1;
            }
            StampOutcome::Accept {
                sender_ns,
                arrival_fallback,
            } => {
                let mapped = if arrival_fallback {
                    now
                } else {
                    self.clock_map.observe(sender_ns, now);
                    self.clock_map.map(sender_ns).unwrap_or(now)
                };
                let bytes = pic.data.len();
                let _ = self.video_queue.push(sender_ns, mapped, bytes, pic, now);
            }
        }
    }

    fn ingest_sound(&mut self, snd: NdiSoundBlock, now: Timestamp) {
        if !self.flags.sound_enabled.load(Ordering::Acquire) {
            return;
        }
        let fmt = (snd.sample_rate, snd.channels);
        if let Some(prev) = self.last_audio_fmt
            && prev != fmt
        {
            self.counts.sound_format_changes += 1;
            self.audio_queue.clear();
            self.audio_timing.reset();
            self.clock_map.reset();
            self.sink.sound_restart();
        }
        self.last_audio_fmt = Some(fmt);

        match self.audio_timing.check(snd.timestamp_ns, now, false) {
            StampOutcome::Outlier => {
                self.counts.outliers += 1;
            }
            StampOutcome::RestartReceiver => {
                self.counts.outliers += 1;
                self.counts.restarts += 1;
                self.audio_timing.reset();
                self.clock_map.reset();
                self.feed.request_restart();
            }
            StampOutcome::RateExceeded => {}
            StampOutcome::Accept {
                sender_ns,
                arrival_fallback,
            } => {
                let mapped = if arrival_fallback {
                    now
                } else {
                    self.clock_map.observe(sender_ns, now);
                    self.clock_map.map(sender_ns).unwrap_or(now)
                };
                let bytes = snd.samples.len() * 4;
                if matches!(
                    self.audio_queue.push(sender_ns, mapped, bytes, snd, now),
                    HoldResult::TooLate
                ) {
                    // Counted inside `audio_queue.counts().late`.
                }
            }
        }
    }

    fn drain_due(&mut self, now: Timestamp) {
        while let Some(held) = self.video_queue.pop_due(now) {
            let pic = held.payload;
            self.last_size = Some((pic.width, pic.height));
            if let Some(frame) = build_video_frame(pic, held.release) {
                self.counts.pictures += 1;
                self.sink.picture(frame);
            }
        }
        while let Some(held) = self.audio_queue.pop_due(now) {
            let snd = held.payload;
            if self.flags.sound_enabled.load(Ordering::Acquire) {
                self.counts.sound_blocks += 1;
                self.sink
                    .sound(held.release, &snd.samples, snd.sample_rate, snd.channels);
            }
        }
    }

    fn maybe_summary(&mut self, now: Timestamp) -> Option<String> {
        if !self.minute.elapsed(now) {
            return None;
        }
        let cur = self.status().counts;
        let last = std::mem::replace(&mut self.last_logged, cur);
        let causes = [
            ("outliers", sub(cur.outliers, last.outliers)),
            ("rate_dropped", sub(cur.rate_dropped, last.rate_dropped)),
            ("jitter_late", sub(cur.jitter_late, last.jitter_late)),
            (
                "jitter_overflow",
                sub(cur.jitter_overflow, last.jitter_overflow),
            ),
            (
                "sound_format_changes",
                sub(cur.sound_format_changes, last.sound_format_changes),
            ),
            ("restarts", sub(cur.restarts, last.restarts)),
        ];
        let pics = sub(cur.pictures, last.pictures);
        let snds = sub(cur.sound_blocks, last.sound_blocks);
        if pics == 0 && snds == 0 && causes.iter().all(|(_, n)| *n == 0) {
            return None;
        }
        let mut line = format!("pictures={pics} sound_blocks={snds}");
        for (name, n) in causes.iter().filter(|(_, n)| *n > 0) {
            let _ = write!(line, " {name}={n}");
        }
        Some(line)
    }
}

fn build_video_frame(pic: NdiPictureFrame, release: Timestamp) -> Option<VideoFrame> {
    let color_space = match pic.format {
        PixelFormat::Rgba8 => ColorSpace::SRGB,
        _ => pic.color_space,
    };
    let format = VideoFormat::new(Size::new(pic.width, pic.height), pic.format, color_space);
    let stride = pic.stride as usize;
    let bytes = Bytes::from(pic.data);
    let sys = match pic.format {
        PixelFormat::Nv12 => {
            let uv_offset = stride.checked_mul(pic.height as usize)?;
            let planes = [
                PlaneLayout { offset: 0, stride },
                PlaneLayout {
                    offset: uv_offset,
                    stride,
                },
            ];
            SystemFrame::new(format, bytes, &planes).ok()?
        }
        PixelFormat::Rgba8 => {
            let planes = [PlaneLayout { offset: 0, stride }];
            SystemFrame::new(format, bytes, &planes).ok()?
        }
        _ => return None,
    };
    Some(VideoFrame::system(release, sys, None))
}
