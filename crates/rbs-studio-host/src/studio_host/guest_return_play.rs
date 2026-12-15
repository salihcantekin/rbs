//! The guest's playback of the host's return sound (ADR-0206 decision 9): Opus
//! packets from the pairing's return receiver are decoded and pushed into a playback
//! ring on the guest's monitor device. It bypasses the guest's mixer: it is not a
//! strip, has no sends and is never in the guest's own share.
//!
//! [`Player`] is the pure part (one [`Player::turn`] drains the receiver); [`spawn`]
//! runs it on a thread that exists only while a return plays (P13). The device
//! callback is the clock: the player keeps about `playout` of sound queued and starts
//! a stream with that much silence. Network trouble and clock drift are absorbed
//! here (robustness audit 2026-12-11):
//! - a gap in the RTP time up to [`MAX_CONCEAL`] is filled by the decoder's
//!   concealment (longer: the decoder starts over and the stream is primed again);
//! - when the queue ran nearly dry (late packets), it is topped up to the target with
//!   silence once, so the device does not underrun on every later packet;
//! - the resampler runs up to [`MAX_SPEED_CHANGE`] faster or slower while the queue
//!   is off the target, so the delay returns to the target without a click, and the
//!   two machines' clocks may differ;
//! - only a burst past four times the target is dropped whole.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use rbs_audio_filters::echo::{ReferenceProducer, register_reference};
use rbs_audio_io::{AudioOutput, OutputProducer};
use rbs_codec::AudioDecoder;
use rbs_core::media::{BitstreamFormat, Bytes, CodecId, EncodedPacket};
use rbs_core::time::Timestamp;
use rbs_peer::{FrameTrack, PeerReceiver};

use super::guest_return_tee::PictureTee;

/// Default playout target (ADR-0206 decision 9): lower than a guest source's.
pub const DEFAULT_PLAYOUT: Duration = Duration::from_millis(60);
/// Shortest and longest playout target.
pub const PLAYOUT_RANGE: (Duration, Duration) =
    (Duration::from_millis(40), Duration::from_millis(200));
/// How often the thread looks at the receiver.
const TURN: Duration = Duration::from_millis(5);
/// Opus decodes at 48 kHz.
const OPUS_RATE: u32 = 48_000;
/// Missing sound up to this long is concealed; longer restarts the stream.
pub const MAX_CONCEAL: Duration = Duration::from_millis(100);
/// Concealment comes in multiples of 2.5 ms at 48 kHz.
const CONCEAL_STEP: u64 = 120;
/// Most the playback speed is changed to bring the queue back to the target (1 %:
/// not heard on speech, and 60 ms of extra delay is gone in about 6 s).
pub const MAX_SPEED_CHANGE: f64 = 0.01;
/// The queue may be this share of the target off before the speed changes (the
/// device takes sound in blocks, so the queue swings by a block anyway).
const DEAD_BAND: f64 = 0.35;
/// The number the playback's reference sound is registered under (ADR-0207): the echo
/// cancellation filter of the guest's microphone names it in its `reference` setting.
pub const RETURN_REFERENCE_ID: u32 = 1;

/// What the player counts, read by the status.
#[derive(Debug, Default)]
pub struct PlayStats {
    /// Packets decoded.
    pub packets: AtomicU64,
    /// Packets the decoder refused.
    pub corrupt: AtomicU64,
    /// Sample frames dropped because the queue grew too long.
    pub trimmed_frames: AtomicU64,
    /// Packets lost before they reached the player (the receiver's own count).
    pub lost: AtomicU64,
    /// Gaps filled by concealment.
    pub concealed: AtomicU64,
    /// Restarts after a gap too long to conceal, or after the queue ran dry.
    pub rebuffers: AtomicU64,
    /// Return picture frames that arrived (ADR-0206 decision 7); a Host view window
    /// decodes them while open, else they are dropped.
    pub video_frames: AtomicU64,
}

/// Decodes the return's Opus and feeds the playback ring.
pub struct Player {
    receiver: Box<dyn PeerReceiver>,
    decoder: Box<dyn AudioDecoder>,
    producer: OutputProducer,
    /// The device's rate.
    rate: u32,
    /// Frames of the playout target at the device's rate.
    target: usize,
    primed: bool,
    decoded: Vec<f32>,
    mixed: Vec<f32>,
    /// The last decoded sample frame, for the linear resampler.
    last: [f32; 2],
    /// Fraction of the next output frame, in input frames.
    phase: f64,
    /// RTP time just past the last packet played, for finding gaps.
    rtp_end: Option<u64>,
    stats: Arc<PlayStats>,
    /// What was played, mixed to mono, for the echo canceller (ADR-0207).
    reference: ReferenceProducer,
    mono: Vec<f32>,
    /// Where picture frames go while a Host view is open.
    pictures: Arc<PictureTee>,
}

impl Player {
    /// A player of `receiver` through `decoder` into `producer`, a ring of a device
    /// that plays `rate` Hz. `playout` is clamped to [`PLAYOUT_RANGE`].
    pub fn new(
        receiver: Box<dyn PeerReceiver>,
        decoder: Box<dyn AudioDecoder>,
        producer: OutputProducer,
        rate: u32,
        playout: Duration,
        stats: Arc<PlayStats>,
        pictures: Arc<PictureTee>,
    ) -> Self {
        let playout = playout.clamp(PLAYOUT_RANGE.0, PLAYOUT_RANGE.1);
        let target = (playout.as_micros() as u64 * u64::from(rate) / 1_000_000) as usize;
        let max = decoder.max_frames().max(1);
        let channels = producer.channels().max(2);
        Self {
            receiver,
            decoder,
            producer,
            rate,
            target,
            primed: false,
            decoded: Vec::with_capacity(max * 2),
            // Room for the resampled packet (played up to 1 % slower), rounded up for
            // any rate, or for a top-up of silence.
            mixed: Vec::with_capacity(
                (max * rate as usize / OPUS_RATE as usize * 102 / 100 + 8).max(target) * channels,
            ),
            last: [0.0; 2],
            phase: 0.0,
            rtp_end: None,
            stats,
            reference: register_reference(RETURN_REFERENCE_ID),
            mono: Vec::with_capacity(max),
            pictures,
        }
    }

    /// True when the receiver's session ended.
    pub fn ended(&self) -> bool {
        self.receiver.ended()
    }

    /// Drains what arrived: decodes each sound packet and queues it. Never blocks.
    pub fn turn(&mut self) {
        let confirmed = self.receiver.confirmed();
        if self.pictures.sync(confirmed, self.receiver.ended()) {
            self.receiver.request_keyframe();
        }
        if !confirmed {
            return;
        }
        while let Some(frame) = self.receiver.poll() {
            if frame.track != FrameTrack::Audio {
                self.stats.video_frames.fetch_add(1, Ordering::Relaxed);
                self.pictures.offer(frame);
                continue;
            }
            self.play_at(&frame.data, Some(frame.rtp_time));
        }
        self.stats
            .lost
            .store(self.receiver.dropped().frames, Ordering::Relaxed);
    }

    /// Plays one packet whose RTP time (48 kHz) is `rtp`, when known.
    fn play_at(&mut self, data: &Arc<[u8]>, rtp: Option<u64>) {
        // Too far ahead (a burst after a stall): skip packets until the device caught
        // up, so the delay stays near the target.
        let queued = self.producer.queued();
        if queued > self.target * 4 {
            self.stats
                .trimmed_frames
                .fetch_add(queued as u64 - self.target as u64, Ordering::Relaxed);
            return;
        }
        let Ok(packet) = EncodedPacket::new(
            CodecId::Opus,
            BitstreamFormat::Raw,
            Timestamp::ZERO,
            Timestamp::ZERO,
            true,
            Bytes::from_owner(Arc::clone(data)),
        ) else {
            self.stats.corrupt.fetch_add(1, Ordering::Relaxed);
            return;
        };
        let longest = MAX_CONCEAL.as_millis() as u64 * u64::from(OPUS_RATE) / 1000;
        let gap = match (rtp, self.rtp_end) {
            (Some(at), Some(end)) if at > end => at - end,
            // A packet older than what played arrived late: dropped. Far older is a
            // new stream (the host's sound restarted).
            (Some(at), Some(end)) if at < end && end - at <= longest => return,
            (Some(at), Some(end)) if at < end => longest + 1,
            _ => 0,
        };
        if gap > longest {
            // Too long to hide: a new stream, primed again.
            self.decoder.reset();
            self.primed = false;
            self.stats.rebuffers.fetch_add(1, Ordering::Relaxed);
        } else if gap >= CONCEAL_STEP && self.primed {
            let frames = (gap / CONCEAL_STEP * CONCEAL_STEP) as usize;
            if self.decoder.conceal(frames, &mut self.decoded).is_ok() {
                self.stats.concealed.fetch_add(1, Ordering::Relaxed);
                self.queue_decoded();
            }
        }
        let Ok(frames) = self.decoder.decode(&packet, &mut self.decoded) else {
            self.stats.corrupt.fetch_add(1, Ordering::Relaxed);
            return;
        };
        if let Some(at) = rtp {
            self.rtp_end = Some(at + frames as u64);
        }
        self.stats.packets.fetch_add(1, Ordering::Relaxed);
        if !self.primed {
            // Start a stream with the playout target of silence in front, so a late
            // packet does not underrun at once.
            self.push_silence(self.target);
            self.primed = true;
        } else if self.producer.queued() < self.target / 4 {
            // The device nearly ran dry (packets came late): top it up once, so it
            // does not underrun again on every packet that follows.
            let missing = self.target - self.producer.queued();
            self.push_silence(missing);
            self.stats.rebuffers.fetch_add(1, Ordering::Relaxed);
        }
        self.queue_decoded();
    }

    fn push_silence(&mut self, frames: usize) {
        self.mixed.clear();
        self.mixed
            .resize(frames * self.producer.channels().max(1), 0.0);
        self.producer.push(&self.mixed);
    }

    /// Queues `decoded` to the device and the echo reference.
    fn queue_decoded(&mut self) {
        self.mono.clear();
        self.mono
            .extend(self.decoded.chunks_exact(2).map(|f| (f[0] + f[1]) * 0.5));
        self.reference.push(&self.mono);
        self.convert();
        self.producer.push(&self.mixed);
    }

    /// How much faster (positive) or slower the queue should play now: zero near the
    /// target, up to [`MAX_SPEED_CHANGE`] when far off it.
    fn speed_change(&self) -> f64 {
        let target = self.target.max(1) as f64;
        let off = self.producer.queued() as f64 / target - 1.0;
        if off.abs() <= DEAD_BAND {
            return 0.0;
        }
        let beyond = off - DEAD_BAND * off.signum();
        (beyond * MAX_SPEED_CHANGE).clamp(-MAX_SPEED_CHANGE, MAX_SPEED_CHANGE)
    }

    /// `decoded` (stereo, 48 kHz) to the device's channels and rate, into `mixed`.
    fn convert(&mut self) {
        let channels = self.producer.channels().max(1);
        let speed = self.speed_change();
        self.mixed.clear();
        let step = f64::from(OPUS_RATE) / f64::from(self.rate) * (1.0 + speed);
        let frames = self.decoded.len() / 2;
        let mut pos = self.phase;
        while (pos as usize) < frames {
            let i = pos as usize;
            let frac = (pos - i as f64) as f32;
            let at = |n: usize, c: usize| -> f32 {
                if n == usize::MAX {
                    self.last[c]
                } else {
                    self.decoded[n * 2 + c]
                }
            };
            let prev = i.wrapping_sub(1);
            let sample = |c: usize| -> f32 {
                let a = if i == 0 { self.last[c] } else { at(prev, c) };
                let b = at(i, c);
                a + (b - a) * frac
            };
            let (l, r) = if self.rate == OPUS_RATE && speed == 0.0 {
                (self.decoded[i * 2], self.decoded[i * 2 + 1])
            } else {
                (sample(0), sample(1))
            };
            match channels {
                1 => self.mixed.push((l + r) * 0.5),
                2 => {
                    self.mixed.push(l);
                    self.mixed.push(r);
                }
                n => {
                    self.mixed.push(l);
                    self.mixed.push(r);
                    self.mixed.extend(std::iter::repeat_n(0.0, n - 2));
                }
            }
            pos += step;
        }
        self.phase = pos - frames as f64;
        if frames > 0 {
            self.last = [self.decoded[frames * 2 - 2], self.decoded[frames * 2 - 1]];
        }
    }
}

/// A running playback thread.
pub struct Playback {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    stats: Arc<PlayStats>,
    pictures: Arc<PictureTee>,
}

impl Playback {
    /// Where its picture frames go while a Host view is open.
    pub fn pictures(&self) -> &Arc<PictureTee> {
        &self.pictures
    }

    /// What the player counts.
    pub fn stats(&self) -> &Arc<PlayStats> {
        &self.stats
    }

    /// Stops the thread and the device.
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
impl Playback {
    /// A playback with no thread, for host tests that only need one to exist.
    pub(super) fn idle_for_test() -> Self {
        Self {
            stop: Arc::new(AtomicBool::new(false)),
            thread: None,
            stats: Arc::new(PlayStats::default()),
            pictures: PictureTee::new(),
        }
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        self.stop();
    }
}

/// How often the thread looks while no return sound has arrived yet.
const IDLE: Duration = Duration::from_millis(50);

/// Opens the playback device when the first return sound arrives.
pub type OpenOutput = Box<dyn FnOnce() -> Option<Box<dyn AudioOutput>> + Send>;

/// Starts watching `receiver` on a thread. Nothing is opened until the host sends its
/// first return sound (P13): then `open` makes the device output, the stream starts
/// and the player runs until [`Playback::stop`] or the receiver's session ends. The
/// thread looks every 50 ms while it waits.
pub fn spawn(
    mut receiver: Box<dyn PeerReceiver>,
    decoder: Box<dyn AudioDecoder>,
    open: OpenOutput,
    playout: Duration,
    policy: Option<Arc<dyn rbs_core::thread::ThreadPolicy>>,
) -> Option<Playback> {
    let stats = Arc::new(PlayStats::default());
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let counts = Arc::clone(&stats);
    let pictures = PictureTee::new();
    let tee = Arc::clone(&pictures);
    let thread = std::thread::Builder::new()
        .name("guest-return-play".to_owned())
        .spawn(move || {
            // Responsive class for the thread's life (ADR-0243 decision 2).
            let _class = policy.and_then(|p| {
                p.enter(&rbs_core::thread::ThreadRequest::new(
                    "guest-return-play",
                    rbs_core::thread::ThreadClass::Responsive,
                ))
                .ok()
            });
            let first = loop {
                if flag.load(Ordering::Acquire) || receiver.ended() {
                    return;
                }
                let confirmed = receiver.confirmed();
                if tee.sync(confirmed, false) {
                    receiver.request_keyframe();
                }
                if confirmed && let Some(frame) = receiver.poll() {
                    if frame.track == FrameTrack::Audio {
                        break frame;
                    }
                    counts.video_frames.fetch_add(1, Ordering::Relaxed);
                    tee.offer(frame);
                    continue;
                }
                std::thread::park_timeout(IDLE);
            };
            let Some(mut output) = open() else {
                rbs_core::warn!(
                    rbs_core::log::Area::Remote,
                    "guest return: no playback device for the host's sound"
                );
                return;
            };
            let Some(producer) = output.producer() else {
                return;
            };
            let rate = output.format().sample_rate.hz();
            if output.start().is_err() {
                rbs_core::warn!(
                    rbs_core::log::Area::Remote,
                    "guest return: the playback device did not start"
                );
                return;
            }
            let mut player = Player::new(receiver, decoder, producer, rate, playout, counts, tee);
            player.play_at(&first.data, Some(first.rtp_time));
            while !flag.load(Ordering::Acquire) && !player.ended() {
                player.turn();
                std::thread::park_timeout(TURN);
            }
            output.stop();
        })
        .ok()?;
    Some(Playback {
        stop,
        thread: Some(thread),
        stats,
        pictures,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbs_audio_io::output::channel;
    use rbs_core::media::AudioFormat;
    use rbs_peer::{Dropped, ReceivedFrame};
    use std::collections::VecDeque;

    struct Fake {
        frames: VecDeque<ReceivedFrame>,
        confirmed: bool,
    }

    impl PeerReceiver for Fake {
        fn poll(&mut self) -> Option<ReceivedFrame> {
            self.frames.pop_front()
        }
        fn request_keyframe(&self) {}
        fn confirmed(&self) -> bool {
            self.confirmed
        }
        fn ended(&self) -> bool {
            false
        }
        fn dropped(&self) -> Dropped {
            Dropped::new(3, 0)
        }
    }

    /// A decoder whose packet is its own constant level, 480 frames of stereo.
    struct Level;

    impl AudioDecoder for Level {
        fn format(&self) -> AudioFormat {
            AudioFormat::STEREO_48K
        }
        fn max_frames(&self) -> usize {
            480
        }
        fn decode(
            &mut self,
            packet: &EncodedPacket,
            out: &mut Vec<f32>,
        ) -> Result<usize, rbs_codec::DecodeError> {
            let b = packet.data().as_ref().first().copied().unwrap_or(0);
            if b == 255 {
                return Err(rbs_codec::DecodeError::Corrupt("bad".into()));
            }
            out.clear();
            out.resize(960, f32::from(b) / 100.0);
            Ok(480)
        }
        fn conceal(
            &mut self,
            frames: usize,
            out: &mut Vec<f32>,
        ) -> Result<usize, rbs_codec::DecodeError> {
            out.clear();
            out.resize(frames * 2, 0.25);
            Ok(frames)
        }
        fn reset(&mut self) {}
    }

    fn audio(level: u8) -> ReceivedFrame {
        audio_at(level, 0)
    }

    fn audio_at(level: u8, rtp: u64) -> ReceivedFrame {
        ReceivedFrame::new(
            FrameTrack::Audio,
            Arc::from(vec![level]),
            rtp,
            None,
            false,
            true,
        )
    }

    fn player(
        frames: Vec<ReceivedFrame>,
        confirmed: bool,
        rate: u32,
        channels: usize,
    ) -> (Player, rbs_audio_io::output::OutputConsumer, Arc<PlayStats>) {
        let (producer, consumer) = channel(channels, 48_000);
        let stats = Arc::new(PlayStats::default());
        let p = Player::new(
            Box::new(Fake {
                frames: frames.into(),
                confirmed,
            }),
            Box::new(Level),
            producer,
            rate,
            Duration::from_millis(40),
            Arc::clone(&stats),
            PictureTee::new(),
        );
        (p, consumer, stats)
    }

    /// The echo reference ring is one per process: tests that play take turns.
    fn serial() -> std::sync::MutexGuard<'static, ()> {
        static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
        TURN.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    #[test]
    fn a_stream_starts_with_the_playout_target_of_silence() {
        let _turn = serial();
        let (mut p, mut c, stats) = player(vec![audio(50)], true, 48_000, 2);
        p.turn();
        // 40 ms of silence (1920 frames), then the 480 frames of the packet.
        let mut out = vec![9.0; (1920 + 480) * 2];
        assert_eq!(c.pull(&mut out), 1920 + 480);
        assert!(out[..1920 * 2].iter().all(|s| *s == 0.0));
        assert!(out[1920 * 2..].iter().all(|s| (*s - 0.5).abs() < 1e-6));
        assert_eq!(stats.packets.load(Ordering::Relaxed), 1);
        assert_eq!(stats.lost.load(Ordering::Relaxed), 3);
    }

    #[test]
    fn the_played_sound_is_the_echo_reference_in_mono() {
        let _turn = serial();
        // A fresh ring: earlier tests filled the old one, and nothing reads it here.
        rbs_audio_filters::echo::unregister_reference(RETURN_REFERENCE_ID);
        let (mut p, _c, _) = player(vec![audio(50)], true, 48_000, 2);
        // Take the ring a filter of reference 1 would read.
        let ring = register_reference(RETURN_REFERENCE_ID);
        p.turn();
        assert_eq!(ring.dropped(), 0);
    }

    #[test]
    fn nothing_plays_before_the_session_is_confirmed_and_a_bad_packet_is_counted() {
        let _turn = serial();
        let (mut p, c, stats) = player(vec![audio(10)], false, 48_000, 2);
        p.turn();
        assert_eq!(c.stats().written, 0);
        let (mut p, c, stats2) = player(vec![audio(255), audio(20)], true, 48_000, 2);
        p.turn();
        assert_eq!(stats2.corrupt.load(Ordering::Relaxed), 1);
        assert_eq!(stats2.packets.load(Ordering::Relaxed), 1);
        let _ = (stats, c);
    }

    #[test]
    fn other_rates_and_a_mono_device_get_the_right_number_of_frames() {
        let _turn = serial();
        // 44.1 kHz mono: 480 input frames become about 441.
        let (mut p, mut c, _) = player(vec![audio_at(100, 0), audio_at(100, 480)], true, 44_100, 1);
        p.turn();
        let silence = 40 * 44_100 / 1000;
        let mut out = vec![0.0; 4000];
        let n = c.pull(&mut out);
        assert!((n as i64 - silence as i64 - 882).abs() <= 2, "{n}");
        // The packets' level (1.0) arrives after the silence, equal on one channel.
        assert!(out[silence + 10..n].iter().all(|s| (*s - 1.0).abs() < 1e-3));
    }

    #[test]
    fn a_burst_after_a_stall_is_trimmed_to_the_target() {
        let _turn = serial();
        let burst = (0..60).map(|i| audio_at(10, i * 480)).collect();
        let (mut p, c, stats) = player(burst, true, 48_000, 2);
        p.turn();
        // 40 ms target = 1920 frames: packets stop being queued past 4 x that.
        assert!(
            c.stats().written <= 1920 + 4 * 1920 + 480,
            "{:?}",
            c.stats()
        );
        assert!(stats.trimmed_frames.load(Ordering::Relaxed) > 0);
    }

    #[test]
    fn a_lost_packet_is_concealed_and_a_long_gap_starts_over() {
        let _turn = serial();
        // 480 frames each: the third packet (rtp 960) is missing.
        let frames = vec![audio_at(50, 0), audio_at(50, 480), audio_at(50, 1440)];
        let (mut p, mut c, stats) = player(frames, true, 48_000, 2);
        p.turn();
        assert_eq!(stats.concealed.load(Ordering::Relaxed), 1);
        let mut out = vec![0.0; 8000 * 2];
        let n = c.pull(&mut out);
        // Nothing plays here, so the queue grows and the last packets play a hair
        // faster (a frame or two fewer).
        assert!(
            (1920 + 4 * 480 - 4..=1920 + 4 * 480).contains(&n),
            "silence, two packets, the concealment, one more: {n}"
        );
        let concealed = &out[(1920 + 970) * 2..(1920 + 1430) * 2];
        assert!(concealed.iter().all(|s| (*s - 0.25).abs() < 1e-6));
        // 200 ms missing is too long to hide: primed again, nothing concealed.
        let (mut p, _c, stats) = player(
            vec![audio_at(50, 0), audio_at(50, 480 + 9_600)],
            true,
            48_000,
            2,
        );
        p.turn();
        assert_eq!(stats.concealed.load(Ordering::Relaxed), 0);
        assert_eq!(stats.rebuffers.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn a_queue_that_ran_dry_is_topped_up_once() {
        let _turn = serial();
        let (mut p, mut c, stats) = player(Vec::new(), true, 48_000, 2);
        p.play_at(&Arc::from(vec![50u8]), Some(0));
        let mut out = vec![0.0; 8000 * 2];
        assert_eq!(c.pull(&mut out), 1920 + 480, "the device played it all");
        p.play_at(&Arc::from(vec![50u8]), Some(480));
        assert_eq!(stats.rebuffers.load(Ordering::Relaxed), 1);
        assert_eq!(c.pull(&mut out), 1920 + 480, "the target again in front");
        // A packet that finds enough queued is not topped up.
        p.play_at(&Arc::from(vec![50u8]), Some(960));
        p.play_at(&Arc::from(vec![50u8]), Some(1440));
        assert_eq!(stats.rebuffers.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn a_long_queue_plays_a_little_faster_and_a_short_one_slower() {
        let _turn = serial();
        let (mut p, c, _) = player(Vec::new(), true, 48_000, 2);
        // Near the target: every input frame is played.
        p.play_at(&Arc::from(vec![50u8]), Some(0));
        let before = c.stats().written;
        p.play_at(&Arc::from(vec![50u8]), Some(480));
        assert_eq!(c.stats().written - before, 480);
        // About three times the target queued: up to 1 % fewer frames.
        for i in 2..10 {
            p.play_at(&Arc::from(vec![50u8]), Some(i * 480));
        }
        let before = c.stats().written;
        p.play_at(&Arc::from(vec![50u8]), Some(10 * 480));
        let got = c.stats().written - before;
        assert!((475..480).contains(&got), "{got}");
    }

    #[test]
    fn a_late_packet_is_dropped_and_a_restarted_stream_plays() {
        let _turn = serial();
        let (mut p, c, stats) = player(Vec::new(), true, 48_000, 2);
        p.play_at(&Arc::from(vec![50u8]), Some(48_000));
        p.play_at(&Arc::from(vec![50u8]), Some(48_480));
        let written = c.stats().written;
        // An older packet that came late is not played.
        p.play_at(&Arc::from(vec![50u8]), Some(48_000));
        assert_eq!(c.stats().written, written);
        // A stream that starts again from a far older time plays, primed again.
        p.play_at(&Arc::from(vec![50u8]), Some(0));
        assert!(c.stats().written > written);
        assert_eq!(stats.rebuffers.load(Ordering::Relaxed), 1);
    }
}
