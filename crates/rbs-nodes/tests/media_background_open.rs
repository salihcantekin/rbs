//! A media file that opens slowly never blocks the control path (ADR-0108 decisions 3
//! and 7): the probe, the open, the seek and the first picture run on the source's
//! worker thread, the control path takes the result in `MediaControl::service`, a
//! failed open is reported and tried again after the ADR-0024 back-off, and a stuck
//! previous worker does not hold up the next start.
//!
//! No sleep: an `OpenGate` holds each open until the test releases it, and every wait
//! is for a condition, bounded only by a hang guard. The back-off moves on a
//! `TestClock`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use rbs_audio::AudioGraphConfig;
use rbs_core::media::AudioFormat;
use rbs_core::registry::AdapterFactory;
use rbs_core::time::{TestClock, Timestamp};
use rbs_media_decode::MediaDecoderFactory;
use rbs_media_decode::pixel::CPU_UPLOAD;
use rbs_media_decode_test::{OpenGate, ScriptClip, ScriptFactory};
use rbs_nodes::{MediaPair, MediaPlayState as PlayState, media_pair, media_pair_probing};

fn config() -> AudioGraphConfig {
    AudioGraphConfig::new(AudioFormat::STEREO_48K, 480, Duration::from_millis(50)).unwrap()
}

fn path() -> PathBuf {
    PathBuf::from(r"C:\clips\clip.mp4")
}

/// A pair for one known adapter that opens in the background, as the host builds it
/// for any adapter that reads the file.
fn background_pair(factory: &Arc<ScriptFactory>, clock: &Arc<TestClock>) -> MediaPair {
    let pair = media_pair(factory.clone(), path(), true, true, clock.clone(), config());
    pair.control.set_open_in_background(true);
    pair
}

fn wait_until(mut ready: impl FnMut() -> bool) {
    // Hang guard only: the condition is reached by events, never by elapsed time.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::time::Instant::now() < deadline {
        if ready() {
            return;
        }
        std::thread::yield_now();
    }
    panic!("hang guard: the media worker did not reach the condition");
}

#[test]
fn a_slow_open_does_not_block_the_wake_and_the_picture_follows_once_it_opens() {
    let clock = Arc::new(TestClock::new());
    let gate = OpenGate::new();
    let factory =
        Arc::new(ScriptFactory::new(ScriptClip::silent_frames()).opens_slowly(gate.clone()));
    let mut pair = background_pair(&factory, &clock);

    // The wake returns while the open is held at the gate.
    pair.picture.wake(Timestamp::ZERO).unwrap();
    assert!(gate.wait_for_opens(1), "the worker never reached the open");
    assert!(pair.control.is_opening());
    pair.control.service();
    assert!(pair.control.is_opening(), "service waited for the open");
    assert_ne!(pair.control.state(), PlayState::Unavailable);
    assert_eq!(pair.control.duration(), None, "known before the open");

    gate.release();
    let control = pair.control.clone();
    wait_until(|| !control.is_opening());
    assert_eq!(pair.control.state(), PlayState::Playing);
    assert_eq!(pair.control.open_failure(), None);
    assert_eq!(pair.control.adapter(), Some(factory.id()));
    assert_eq!(factory.counts.opens.load(Ordering::Relaxed), 1);

    // The picture node takes the run's rings and shows its first picture.
    clock.set(Timestamp::from_nanos(200_000_000));
    let picture = &pair.picture;
    wait_until(|| {
        picture
            .worker_settled_at()
            .is_some_and(|s| s >= Timestamp::from_nanos(200_000_000))
    });
    let _ = pair.picture.dequeue(Timestamp::from_nanos(200_000_000));
    assert!(
        pair.picture.last_mark().is_some(),
        "no picture after the open"
    );
}

#[test]
fn a_probe_in_the_background_keeps_the_first_adapter_that_yields_a_picture() {
    let clock = Arc::new(TestClock::new());
    let mut refusing = ScriptClip::silent_frames();
    refusing.unsupported = Some("HEVC".to_owned());
    let first = Arc::new(
        ScriptFactory::with_pixel("org.rbs.media-decode.refuses", refusing, CPU_UPLOAD)
            .opens_in_background(),
    );
    let second = Arc::new(
        ScriptFactory::with_pixel(
            "org.rbs.media-decode.opens",
            ScriptClip::silent_frames(),
            CPU_UPLOAD,
        )
        .opens_in_background(),
    );
    let candidates: Vec<Arc<dyn MediaDecoderFactory>> = vec![first.clone(), second.clone()];
    let mut pair = media_pair_probing(candidates, path(), true, true, clock.clone(), config());
    assert_eq!(pair.control.adapter(), None, "chosen before the probe");

    pair.picture.wake(Timestamp::ZERO).unwrap();
    let control = pair.control.clone();
    wait_until(|| !control.is_opening());
    assert_eq!(pair.control.adapter(), Some(second.id()));
    assert_eq!(pair.control.state(), PlayState::Playing);

    // The choice is kept: the next run opens only that adapter.
    pair.picture.standby();
    pair.picture.wake(Timestamp::ZERO).unwrap();
    wait_until(|| !control.is_opening());
    assert_eq!(first.counts.opens.load(Ordering::Relaxed), 1);
    assert_eq!(second.counts.opens.load(Ordering::Relaxed), 2);
}

#[test]
fn a_file_every_adapter_refuses_is_unavailable_with_the_most_specific_reason() {
    let clock = Arc::new(TestClock::new());
    let mut failing = ScriptClip::silent_frames();
    failing.fail_open = Some("broken file".to_owned());
    let no_picture = ScriptClip {
        frames: Vec::new(),
        ..ScriptClip::silent_frames()
    };
    let candidates: Vec<Arc<dyn MediaDecoderFactory>> = vec![
        Arc::new(
            ScriptFactory::with_pixel("org.rbs.media-decode.fails", failing, CPU_UPLOAD)
                .opens_in_background(),
        ),
        Arc::new(
            ScriptFactory::with_pixel("org.rbs.media-decode.no-picture", no_picture, CPU_UPLOAD)
                .opens_in_background(),
        ),
    ];
    let mut pair = media_pair_probing(candidates, path(), true, true, clock.clone(), config());
    pair.picture.wake(Timestamp::ZERO).unwrap();
    let control = pair.control.clone();
    wait_until(|| !control.is_opening());
    assert_eq!(pair.control.state(), PlayState::Unavailable);
    assert_eq!(
        pair.control.open_failure().as_deref(),
        Some("a file with a picture stream")
    );
    assert_eq!(pair.control.adapter(), None);
}

#[test]
fn a_failed_open_is_tried_again_after_the_back_off_and_clears_when_it_opens() {
    let clock = Arc::new(TestClock::new());
    let mut gone = ScriptClip::silent_frames();
    gone.fail_open = Some("the drive left".to_owned());
    let factory = Arc::new(ScriptFactory::new(gone).opens_in_background());
    let mut pair = background_pair(&factory, &clock);

    pair.picture.wake(Timestamp::ZERO).unwrap();
    let control = pair.control.clone();
    wait_until(|| !control.is_opening());
    assert_eq!(pair.control.state(), PlayState::Unavailable);
    assert_eq!(
        pair.control.open_failure().as_deref(),
        Some("the drive left")
    );
    assert_eq!(pair.picture.attempts(), 1);
    let delay = pair.picture.retry_after().unwrap();

    // Not before the back-off.
    pair.control.service();
    assert!(!pair.control.is_opening());
    assert_eq!(factory.counts.opens.load(Ordering::Relaxed), 1);

    // After it, `service` opens again; the failure stays reported meanwhile.
    clock.set(Timestamp::ZERO + delay + Duration::from_millis(1));
    pair.control.service();
    wait_until(|| !control.is_opening());
    assert_eq!(factory.counts.opens.load(Ordering::Relaxed), 2);
    assert_eq!(pair.control.state(), PlayState::Unavailable);
    assert_eq!(pair.picture.attempts(), 2);
}

#[test]
fn a_restart_does_not_wait_for_a_worker_stuck_in_its_open() {
    let clock = Arc::new(TestClock::new());
    let gate = OpenGate::new();
    let factory =
        Arc::new(ScriptFactory::new(ScriptClip::silent_frames()).opens_slowly(gate.clone()));
    let mut pair = background_pair(&factory, &clock);

    pair.picture.wake(Timestamp::ZERO).unwrap();
    assert!(gate.wait_for_opens(1));
    // Sleep and wake again while the first worker is still stuck: neither waits.
    pair.picture.standby();
    pair.picture.wake(Timestamp::ZERO).unwrap();
    assert!(pair.control.is_opening());
    // The new worker waits for the old one on its own thread, so only one decoder of
    // the source is ever opening.
    assert_eq!(gate.waiting(), 1);

    gate.release();
    let control = pair.control.clone();
    wait_until(|| !control.is_opening());
    assert_eq!(pair.control.state(), PlayState::Playing);
    assert_eq!(factory.counts.opens.load(Ordering::Relaxed), 2);
    // The stuck worker's decoder was closed once it returned.
    wait_until(|| factory.counts.alive.load(Ordering::Relaxed) == 1);
}
