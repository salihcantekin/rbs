//! The audio file source's sound-only worker (ADR-0277 decision 4): no picture node,
//! the worker writes the cursor, the control path sets the end hold, the loop follows
//! the sound pass, and the pause release frees the decoder. The fake adapter is
//! `rbs-media-decode-test`. No sleep: the test moves the `TestClock` and waits until
//! the worker has settled at that time.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use rbs_audio::AudioGraphConfig;
use rbs_core::media::AudioFormat;
use rbs_core::time::{TestClock, Timestamp};
use rbs_media_decode::{InterleavedPcm, MediaDecoderFactory};
use rbs_media_decode_test::{OpenGate, ScriptClip, ScriptFactory};
use rbs_nodes::{MediaPlayState as PlayState, MediaSoundOnly, media_sound_only};

const BLOCK: usize = 480;
const LATENCY: Duration = Duration::from_millis(50);

fn ms(n: u64) -> Timestamp {
    Timestamp::from_nanos(n * 1_000_000)
}

/// 0.3 s of 48 kHz stereo with no picture stream: 0.25 for the first 100 ms, then
/// 0.5, then 0.75.
fn steps() -> ScriptClip {
    let per = 4_800;
    let mut samples = Vec::new();
    for level in [0.25f32, 0.5, 0.75] {
        samples.extend(std::iter::repeat_n(level, per * 2));
    }
    ScriptClip {
        frames: Vec::new(),
        audio: Some(InterleavedPcm {
            sample_rate: 48_000,
            channels: 2,
            samples,
        }),
        duration: Some(Duration::from_millis(300)),
        ..ScriptClip::silent_frames()
    }
}

fn config() -> AudioGraphConfig {
    AudioGraphConfig::new(AudioFormat::STEREO_48K, BLOCK as u32, LATENCY).unwrap()
}

struct Rig {
    nodes: MediaSoundOnly,
    clock: Arc<TestClock>,
    /// Blocks heard, by block time in ms.
    blocks: BTreeMap<u64, Vec<f32>>,
}

fn build(
    factory: Arc<dyn MediaDecoderFactory>,
    loop_playback: bool,
) -> (MediaSoundOnly, Arc<TestClock>) {
    let clock = Arc::new(TestClock::new());
    let nodes = media_sound_only(
        vec![factory],
        false,
        std::path::PathBuf::from(r"C:\music\song.mp3"),
        loop_playback,
        true,
        clock.clone(),
        config(),
    )
    .expect("one adapter");
    (nodes, clock)
}

fn rig(loop_playback: bool) -> Rig {
    rig_ranged(loop_playback, None)
}

fn rig_ranged(loop_playback: bool, range: Option<(u64, u64)>) -> Rig {
    let (nodes, clock) = build(Arc::new(ScriptFactory::new(steps())), loop_playback);
    if let Some((start, end)) = range {
        nodes
            .control
            .set_range(
                Duration::from_millis(start),
                Some(Duration::from_millis(end)),
            )
            .unwrap();
    }
    let mut rig = Rig {
        nodes,
        clock,
        blocks: BTreeMap::new(),
    };
    // The sound node is the only node: preparing it starts the worker (on air, so
    // it plays), and its first fill teaches the block grid (multiples of 10 ms).
    rig.nodes.sound.attach().unwrap();
    let mut l = [0.0f32; BLOCK];
    let mut r = [0.0f32; BLOCK];
    rig.nodes
        .sound
        .fill(Timestamp::ZERO, &mut [&mut l, &mut r], BLOCK);
    rig
}

/// Yields until the media worker reached the condition (a hang guard only).
fn wait_until(ready: impl FnMut() -> bool) {
    rbs_test_support::wait_until(
        "the media worker to reach the condition",
        rbs_test_support::HANG_GUARD,
        ready,
    );
}

impl Rig {
    /// Runs ticks every 10 ms from `from` to `to` (exclusive): the control path's
    /// service, then the sound node's block from one latency before.
    fn run(&mut self, from: u64, to: u64) {
        for t in (from..to).step_by(10) {
            self.clock.set(ms(t));
            let control = &self.nodes.control;
            wait_until(|| {
                control.worker_ended()
                    || control.is_released()
                    || control.worker_settled_at().is_some_and(|s| s >= ms(t))
            });
            self.nodes.control.service();
            if t >= 50 {
                let mut l = vec![0.0f32; BLOCK];
                let mut r = vec![0.0f32; BLOCK];
                let written = self
                    .nodes
                    .sound
                    .fill(ms(t) - LATENCY, &mut [&mut l, &mut r], BLOCK);
                if written {
                    self.blocks.insert(t - 50, l);
                }
            }
        }
    }

    fn block(&self, at: u64) -> &[f32] {
        self.blocks
            .get(&at)
            .unwrap_or_else(|| panic!("no block at {at} ms"))
    }

    /// Blocks of exactly `level`.
    fn count(&self, level: f32) -> usize {
        self.blocks.values().filter(|b| all(b, level)).count()
    }

    fn underruns(&self) -> u64 {
        self.nodes
            .sound
            .stats()
            .sound_underruns
            .load(Ordering::Relaxed)
    }
}

fn all(block: &[f32], level: f32) -> bool {
    block.iter().all(|s| *s == level)
}

#[test]
fn an_audio_file_plays_to_its_end_and_holds_ended_without_a_picture_node() {
    let mut rig = rig(false);
    rig.run(0, 600);
    // Anchored one lead (150 ms) after the start.
    assert!(all(rig.block(150), 0.25));
    assert!(all(rig.block(240), 0.25));
    assert!(all(rig.block(250), 0.5));
    assert!(all(rig.block(350), 0.75));
    assert!(all(rig.block(440), 0.75));
    assert!(!rig.blocks.contains_key(&450));
    assert_eq!(rig.count(0.25) + rig.count(0.5) + rig.count(0.75), 30);
    assert_eq!(rig.underruns(), 0);
    assert_eq!(rig.nodes.control.state(), PlayState::Ended);
    assert_eq!(rig.nodes.control.cursor(), Duration::from_millis(300));
    wait_until(|| !rig.nodes.control.decoder_held());
}

#[test]
fn the_worker_writes_the_heard_position_not_the_lead() {
    let mut rig = rig(false);
    rig.run(0, 260);
    // At 250 ms master time the heard media time is 100 ms (anchor 150 ms); the
    // worker has cut sound one lead further, which the cursor must not show.
    let cursor = rig.nodes.control.cursor();
    assert!(
        cursor >= Duration::from_millis(90) && cursor <= Duration::from_millis(110),
        "{cursor:?}"
    );
}

#[test]
fn pause_and_play_skip_and_double_nothing() {
    let mut rig = rig(false);
    rig.run(0, 210);
    // At 200 ms the instant is 250 ms: media 100 ms.
    rig.nodes.control.pause().unwrap();
    rig.run(210, 400);
    assert_eq!(rig.nodes.control.state(), PlayState::Paused);
    assert_eq!(rig.nodes.control.cursor(), Duration::from_millis(100));
    assert!(rig.blocks.range(250..400).next().is_none());
    rig.nodes.control.play().unwrap();
    rig.run(400, 900);
    // Every 10 ms of the file is heard once.
    assert_eq!(rig.count(0.25), 10);
    assert_eq!(rig.count(0.5), 10);
    assert_eq!(rig.count(0.75), 10);
    assert_eq!(rig.underruns(), 0);
    assert_eq!(rig.nodes.control.state(), PlayState::Ended);
}

#[test]
fn a_looping_audio_file_starts_again_with_no_gap() {
    let mut rig = rig(true);
    rig.run(0, 900);
    // Pass one from 150 ms, pass two from 450 ms, pass three from 750 ms.
    assert!(all(rig.block(440), 0.75));
    assert!(all(rig.block(450), 0.25));
    assert!(all(rig.block(550), 0.5));
    assert!(all(rig.block(750), 0.25));
    for t in (150..850).step_by(10) {
        assert!(rig.blocks.contains_key(&t), "gap at {t} ms");
    }
    assert_eq!(rig.underruns(), 0);
    assert_eq!(rig.nodes.control.state(), PlayState::Playing);
}

#[test]
fn the_play_range_end_ends_an_audio_file() {
    let mut rig = rig_ranged(false, Some((0, 200)));
    rig.run(0, 600);
    assert_eq!(rig.count(0.25), 10);
    assert_eq!(rig.count(0.5), 10);
    assert_eq!(rig.count(0.75), 0);
    assert_eq!(rig.nodes.control.state(), PlayState::Ended);
}

#[test]
fn the_pause_release_frees_the_decoder_of_a_paused_audio_file() {
    let mut rig = rig(false);
    rig.nodes
        .control
        .set_pause_release(Duration::from_millis(200));
    rig.run(0, 210);
    rig.nodes.control.pause().unwrap();
    rig.run(210, 450);
    assert!(
        !rig.nodes.control.is_released(),
        "200 ms after 250 ms is 450 ms"
    );
    rig.run(450, 470);
    assert!(rig.nodes.control.is_released());
    wait_until(|| !rig.nodes.control.decoder_held());
    assert_eq!(rig.nodes.control.state(), PlayState::Paused);
    assert_eq!(rig.nodes.control.cursor(), Duration::from_millis(100));
    // Play opens the file again at the cursor.
    rig.nodes.control.play().unwrap();
    rig.run(470, 1_000);
    assert_eq!(rig.count(0.25), 10);
    assert_eq!(rig.count(0.5), 10);
    assert_eq!(rig.count(0.75), 10);
}

#[test]
fn restart_from_the_end_hold_plays_the_file_again() {
    let mut rig = rig(false);
    rig.run(0, 500);
    assert_eq!(rig.nodes.control.state(), PlayState::Ended);
    rig.nodes.control.restart().unwrap();
    rig.run(500, 1_000);
    assert_eq!(rig.count(0.25), 20);
    assert_eq!(rig.count(0.75), 20);
}

#[test]
fn a_file_with_no_sound_is_refused_as_a_setting() {
    let silent = ScriptClip {
        frames: Vec::new(),
        audio: None,
        ..ScriptClip::silent_frames()
    };
    let (mut nodes, _clock) = build(Arc::new(ScriptFactory::new(silent)), false);
    let err = nodes.sound.attach().unwrap_err();
    assert_eq!(err.to_string(), "a file with a sound stream");
}

#[test]
fn an_audio_file_reads_no_picture() {
    let factory = Arc::new(ScriptFactory::new(ScriptClip {
        // A video file: its pictures must not be read under `sound_only`.
        frames: ScriptClip::silent_frames().frames,
        ..steps()
    }));
    let (nodes, clock) = build(factory.clone(), false);
    let mut rig = Rig {
        nodes,
        clock,
        blocks: BTreeMap::new(),
    };
    rig.nodes.sound.attach().unwrap();
    let mut l = [0.0f32; BLOCK];
    let mut r = [0.0f32; BLOCK];
    rig.nodes
        .sound
        .fill(Timestamp::ZERO, &mut [&mut l, &mut r], BLOCK);
    rig.run(0, 300);
    assert!(all(rig.block(150), 0.25));
    let target = factory.counts.last_target.lock().unwrap().clone();
    assert!(target.is_some_and(|t| t.sound_only));
}

#[test]
fn play_and_seek_sent_while_the_file_opens_start_when_it_has_opened() {
    // An adapter that reads the file may take seconds to open it (the Mac's took 4 to 9
    // s in a test process): a play sent meanwhile starts from the cursor once the file
    // is open, it does not skip what played "during" the open.
    let gate = OpenGate::new();
    let factory = Arc::new(ScriptFactory::new(steps()).opens_slowly(gate.clone()));
    let (nodes, clock) = build(factory, false);
    let mut rig = Rig {
        nodes,
        clock,
        blocks: BTreeMap::new(),
    };
    rig.nodes.control.set_open_in_background(true);
    // Added while the studio runs: it waits for Play.
    rig.nodes.control.hold_until_play();
    rig.nodes.sound.attach().unwrap();
    let mut l = [0.0f32; BLOCK];
    let mut r = [0.0f32; BLOCK];
    rig.nodes
        .sound
        .fill(Timestamp::ZERO, &mut [&mut l, &mut r], BLOCK);
    assert!(gate.wait_for_opens(1));
    rig.clock.set(ms(20));
    rig.nodes.control.play().unwrap();
    // The open takes 400 ms.
    rig.clock.set(ms(400));
    gate.release();
    let control = &rig.nodes.control;
    wait_until(|| control.worker_settled_at().is_some_and(|s| s >= ms(400)));
    assert!(
        rig.nodes.control.cursor() < Duration::from_millis(10),
        "{:?}",
        rig.nodes.control.cursor()
    );
    rig.run(400, 1_100);
    // Heard from one lead after the open: the whole file, from its start.
    assert!(all(rig.block(550), 0.25), "{:?}", &rig.block(550)[..4]);
    assert_eq!(rig.count(0.25), 10);
    assert_eq!(rig.count(0.5), 10);
    assert_eq!(rig.count(0.75), 10);
    assert_eq!(rig.nodes.control.state(), PlayState::Ended);
}

#[test]
fn a_seek_sent_while_the_file_opens_answers_and_plays_from_its_position() {
    let gate = OpenGate::new();
    let factory = Arc::new(ScriptFactory::new(steps()).opens_slowly(gate.clone()));
    let (nodes, clock) = build(factory, false);
    let mut rig = Rig {
        nodes,
        clock,
        blocks: BTreeMap::new(),
    };
    rig.nodes.control.set_open_in_background(true);
    rig.nodes.control.hold_until_play();
    rig.nodes.sound.attach().unwrap();
    let mut l = [0.0f32; BLOCK];
    let mut r = [0.0f32; BLOCK];
    rig.nodes
        .sound
        .fill(Timestamp::ZERO, &mut [&mut l, &mut r], BLOCK);
    assert!(gate.wait_for_opens(1));
    rig.clock.set(ms(20));
    rig.nodes.control.play().unwrap();
    rig.nodes.control.seek(Duration::from_millis(100)).unwrap();
    // No worker has read the seek yet: the answer is the new position, not 0.
    assert_eq!(rig.nodes.control.cursor(), Duration::from_millis(100));
    rig.clock.set(ms(400));
    gate.release();
    let control = &rig.nodes.control;
    wait_until(|| control.worker_settled_at().is_some_and(|s| s >= ms(400)));
    rig.run(400, 1_000);
    // From 100 ms of the file: the 0.5 part first, nothing of the 0.25 part.
    assert!(all(rig.block(550), 0.5), "{:?}", &rig.block(550)[..4]);
    assert_eq!(rig.count(0.25), 0);
    assert_eq!(rig.count(0.5), 10);
    assert_eq!(rig.count(0.75), 10);
}
