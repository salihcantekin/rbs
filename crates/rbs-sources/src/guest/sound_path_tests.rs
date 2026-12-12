//! The guest sound path end to end on a `TestClock`: received Opus packets through
//! the worker, the jitter buffer, the decoder (a fake that makes a tone from the
//! packet number), the hand-off's sound feed and the sound node, read by an audio
//! thread at the graph latency (spec `guest-source.md`, Tests). No socket.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::collections::VecDeque;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rbs_audio::AudioGraphConfig;
use rbs_codec::{AudioDecoder, CreateError, DecodeError, VideoDecoder, VideoDecoderConfig};
use rbs_core::media::{AudioFormat, EncodedPacket};
use rbs_core::time::{Clock, TestClock, Timestamp};
use rbs_peer::{Dropped, FrameTrack, PeerReceiver, ReceivedFrame};

use super::handoff::{GuestPictures, NodeSink};
use super::worker::{GuestWorker, MakeVideoDecoder, WorkerSettings};
use crate::browser_sound::{BrowserSound, BrowserSoundNode};

const SENDER_AHEAD: u64 = 1_000_000_000_000;
const DELAY: u64 = 30_000_000;
const TARGET: Duration = Duration::from_millis(150);
const PACKET: u64 = 960;
const STEP_NS: u64 = 250_000;

fn tone(sample: u64) -> f32 {
    (0.5 * (std::f64::consts::TAU * 440.0 * sample as f64 / 48_000.0).sin()) as f32
}

/// The right channel: the sample's number, modulo one second, as a level.
fn mark(sample: u64) -> f32 {
    (sample % 48_000) as f32 / 48_000.0
}

/// A small deterministic generator.
struct Lcg(u64);

impl Lcg {
    fn below(&mut self, max: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        if max == 0 { 0 } else { (self.0 >> 33) % max }
    }
}

type Wire = Arc<Mutex<VecDeque<(u64, ReceivedFrame)>>>;

struct Rx {
    wire: Wire,
    clock: Arc<TestClock>,
}

impl PeerReceiver for Rx {
    fn poll(&mut self) -> Option<ReceivedFrame> {
        let now = self.clock.now().as_nanos();
        let mut w = self.wire.lock().unwrap();
        if w.front().is_some_and(|(at, _)| *at <= now) {
            return w.pop_front().map(|(_, f)| f);
        }
        None
    }
    fn request_keyframe(&self) {}
    fn confirmed(&self) -> bool {
        true
    }
    fn ended(&self) -> bool {
        false
    }
    fn dropped(&self) -> Dropped {
        Dropped::new(0, 0)
    }
}

/// Decodes packet `n` (carried after the TOC byte) to the tone's samples
/// `n * 960 ..`, stereo.
struct ToneDecoder;

impl AudioDecoder for ToneDecoder {
    fn format(&self) -> AudioFormat {
        AudioFormat::STEREO_48K
    }
    fn max_frames(&self) -> usize {
        5760
    }
    fn decode(&mut self, p: &EncodedPacket, out: &mut Vec<f32>) -> Result<usize, DecodeError> {
        let data = p.data();
        let n = u64::from_le_bytes(data[1..9].try_into().unwrap());
        out.clear();
        for f in 0..PACKET {
            let sample = n * PACKET + f;
            out.extend_from_slice(&[tone(sample), mark(sample)]);
        }
        Ok(PACKET as usize)
    }
    fn conceal(&mut self, frames: usize, out: &mut Vec<f32>) -> Result<usize, DecodeError> {
        out.clear();
        out.resize(frames * 2, 0.0);
        Ok(frames)
    }
    fn reset(&mut self) {}
}

/// What one run saw after its first five seconds.
#[derive(Debug, Default)]
struct Heard {
    blocks: u64,
    silent_blocks: u64,
    /// Sample steps larger than the tone can make.
    clicks: u64,
    skipped: u64,
    late: u64,
    dropped: u64,
    /// The largest distance between the sample heard and the one due (its capture
    /// time mapped plus the target), in samples, without drift.
    worst_offset: u64,
    /// The mean of that distance, signed: positive is heard late.
    mean_offset: f64,
    offsets: u64,
}

/// `seconds` of 20 ms sound from a sender whose clock runs `ppm` fast against this
/// side's, each packet `jitter_ns` late at most on the network; the worker wakes up
/// to `wake_ns` after the time it asked for, as an OS sleep does.
fn run(seconds: u64, ppm: i64, jitter_ns: u64, wake_ns: u64) -> Heard {
    let clock = Arc::new(TestClock::new());
    clock.set(Timestamp::from_nanos(5_000_000_000));
    let start = clock.now().as_nanos();
    let config = AudioGraphConfig::default();
    let sound = BrowserSound::new(config, Arc::clone(&clock) as Arc<dyn Clock>);
    let mut node = BrowserSoundNode::new(Arc::clone(&sound));
    node.attach();
    let sink = NodeSink::new(GuestPictures::new(), Arc::clone(&sound));
    let wire: Wire = Arc::default();
    let make: MakeVideoDecoder = Box::new(|_: &VideoDecoderConfig| {
        Err::<Box<dyn VideoDecoder>, CreateError>(CreateError::InvalidConfig("none".into()))
    });
    let mut worker = GuestWorker::new(
        Box::new(Rx {
            wire: Arc::clone(&wire),
            clock: Arc::clone(&clock),
        }),
        Box::new(sink),
        Arc::clone(&clock) as Arc<dyn Clock>,
        make,
        Box::new(ToneDecoder),
        WorkerSettings {
            target: Some(TARGET),
        },
    );
    let mut rng = Lcg(7);
    let period = config.period().as_nanos() as u64;
    let latency = config.latency.as_nanos() as u64;
    let frames = config.block_frames as usize;
    let end = start + seconds * 1_000_000_000;
    let mut sent = 0u64;
    let mut last_arrival = 0u64;
    let mut wake = start;
    let mut next_block = start / period + 1;
    let mut heard = Heard::default();
    let mut last: Option<f32> = None;
    let (mut l, mut r) = (vec![0.0; frames], vec![0.0; frames]);
    while clock.now().as_nanos() < end {
        let now = clock.now().as_nanos();
        // The sender: packet n is made at its time n * 20 ms, on its own clock.
        loop {
            let sender_ns = sent * 20_000_000;
            let made = start + (sender_ns as i128 * 1_000_000 / (1_000_000 + ppm as i128)) as u64;
            if made > now {
                break;
            }
            let capture = SENDER_AHEAD + sender_ns;
            let mut data = vec![31u8 << 3];
            data.extend_from_slice(&sent.to_le_bytes());
            let rtp = sent * PACKET;
            let f = ReceivedFrame::new(
                FrameTrack::Audio,
                Arc::from(data),
                rtp,
                Some(capture),
                false,
                true,
            );
            // In order, as the peer's depacketizer hands frames on.
            let at = (made + DELAY + rng.below(jitter_ns + 1)).max(last_arrival);
            last_arrival = at;
            wire.lock().unwrap().push_back((at, f));
            sent += 1;
        }
        if now >= wake {
            let next = worker.turn(clock.now()).unwrap().as_nanos();
            wake = next.max(now) + rng.below(wake_ns + 1);
        }
        // The audio thread takes block t at t + latency.
        while next_block * period + latency <= now {
            let t = next_block * period;
            let wrote = node.fill(Timestamp::from_nanos(t), &mut [&mut l, &mut r], frames);
            if t > start + 5_000_000_000 {
                heard.blocks += 1;
                heard.silent_blocks += u64::from(!wrote);
                for (i, s) in l.iter().enumerate() {
                    // Sample `n` was made at `start + n / 48 kHz` and is due one delay
                    // plus the target later.
                    let at = t + i as u64 * 1_000_000_000 / 48_000;
                    let due = (at - start - DELAY - TARGET.as_nanos() as u64) * 48 / 1_000_000;
                    let heard_n = (r[i] * 48_000.0).round() as i64;
                    let off = (heard_n - (due % 48_000) as i64).rem_euclid(48_000);
                    if ppm == 0 && wrote && (500..47_500).contains(&(due % 48_000)) {
                        heard.worst_offset = heard.worst_offset.max(off.min(48_000 - off) as u64);
                        let signed = if off > 24_000 { off - 48_000 } else { off };
                        // A later sample heard than the one due: the sound is early.
                        heard.mean_offset -= signed as f64;
                        heard.offsets += 1;
                    }
                    if last.is_some_and(|p| (s - p).abs() > 0.06) {
                        heard.clicks += 1;
                    }
                    last = Some(*s);
                }
            }
            next_block += 1;
        }
        clock.advance(Duration::from_nanos(STEP_NS));
    }
    let stats = sound.stats();
    heard.skipped = stats.skipped_blocks.load(Ordering::Relaxed);
    heard.late = stats.late_blocks.load(Ordering::Relaxed);
    heard.dropped = stats.dropped_blocks.load(Ordering::Relaxed);
    heard.mean_offset /= heard.offsets.max(1) as f64;
    heard
}

#[test]
fn steady_sound_plays_without_a_click_at_its_due_time() {
    let heard = run(20, 0, 0, 0);
    assert!(heard.blocks > 1_400, "{heard:?}");
    assert_eq!((heard.silent_blocks, heard.clicks), (0, 0), "{heard:?}");
    // 960 samples (one packet, 20 ms) early on average and up to 55 ms before
    // 2026-11-28: the edge clock clamped each packet to end by the time it was handed
    // on, which is the time of its first sample.
    assert!(heard.worst_offset <= 2, "{heard:?}");
    assert!(heard.mean_offset.abs() < 1.0, "{heard:?}");
}

#[test]
fn network_jitter_drift_and_late_wakes_do_not_click() {
    // Skipped blocks every few seconds before 2026-11-28: the feed rendered only when a
    // packet came, 20 ms after the block, and the node had passed some of them.
    for (ppm, jitter, wake) in [
        (80, 8_000_000, 2_000_000),
        (-300, 8_000_000, 2_000_000),
        (300, 30_000_000, 5_000_000),
        (0, 60_000_000, 1_000_000),
        (200, 0, 16_000_000),
    ] {
        let heard = run(20, ppm, jitter, wake);
        assert!(heard.blocks > 1_400, "{ppm} {jitter} {wake}: {heard:?}");
        assert_eq!(
            (heard.silent_blocks, heard.clicks, heard.skipped),
            (0, 0, 0),
            "{ppm} ppm, jitter {jitter} ns, wake {wake} ns: {heard:?}"
        );
    }
}
