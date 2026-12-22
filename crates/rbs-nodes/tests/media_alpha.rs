//! Placed media sources keep the picture's alpha (ADR-0280 decision 2): every run
//! opens with `keep_alpha`; when no adapter keeps the file's alpha the source plays it
//! opaque and remembers that, an alpha alternate is used when one keeps it, and an
//! armed stinger never falls back. A codec this build cannot play is a refused
//! setting unless another adapter failed (decision 3).
//!
//! No sleep: every wait is for a condition, bounded only by a hang guard.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use rbs_audio::AudioGraphConfig;
use rbs_core::media::AudioFormat;
use rbs_core::time::{TestClock, Timestamp};
use rbs_media_decode::MediaDecoderFactory;
use rbs_media_decode::pixel::CPU_UPLOAD;
use rbs_media_decode_test::{ScriptClip, ScriptFactory};
use rbs_nodes::{MediaPair, MediaPlayState as PlayState, media_pair, media_pair_probing};

fn config() -> AudioGraphConfig {
    AudioGraphConfig::new(AudioFormat::STEREO_48K, 480, Duration::from_millis(50)).unwrap()
}

fn path() -> PathBuf {
    PathBuf::from(r"C:\clips\clip.mov")
}

fn wait_until(mut ready: impl FnMut() -> bool) {
    // Hang guard only: the condition is reached by events, never by elapsed time.
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while std::time::Instant::now() < deadline {
        if ready() {
            return;
        }
        std::thread::yield_now();
    }
    panic!("hang guard: the media worker did not reach the condition");
}

fn background(factory: &Arc<ScriptFactory>, clock: &Arc<TestClock>) -> MediaPair {
    let pair = media_pair(factory.clone(), path(), true, true, clock.clone(), config());
    pair.control.set_open_in_background(true);
    pair
}

/// Wakes the picture node and waits for the run's open.
fn run(pair: &mut MediaPair) {
    pair.picture.wake(Timestamp::ZERO).unwrap();
    let control = pair.control.clone();
    wait_until(|| !control.is_opening());
}

fn alpha_clip(keeps: bool, id: &str) -> Arc<ScriptFactory> {
    Arc::new(
        ScriptFactory::with_pixel(id, ScriptClip::silent_frames(), CPU_UPLOAD)
            .with_alpha(keeps)
            .opens_in_background(),
    )
}

#[test]
fn a_placed_source_opens_keeping_alpha() {
    let clock = Arc::new(TestClock::new());
    let factory = alpha_clip(true, "org.rbs.media-decode.keeps");
    let mut pair = background(&factory, &clock);
    run(&mut pair);
    assert_eq!(pair.control.state(), PlayState::Playing);
    let target = factory.counts.last_target.lock().unwrap().clone().unwrap();
    assert!(target.keep_alpha);
    assert!(!pair.control.opened_opaque());
}

#[test]
fn no_adapter_keeps_the_alpha_so_it_plays_opaque_and_remembers() {
    let clock = Arc::new(TestClock::new());
    let factory = alpha_clip(false, "org.rbs.media-decode.drops");
    let mut pair = background(&factory, &clock);
    run(&mut pair);
    assert_eq!(pair.control.state(), PlayState::Playing);
    assert!(pair.control.opened_opaque());
    assert_eq!(factory.counts.opens.load(Ordering::Relaxed), 2);
    let target = factory.counts.last_target.lock().unwrap().clone().unwrap();
    assert!(!target.keep_alpha);

    // The next run opens opaque at once.
    pair.picture.standby();
    run(&mut pair);
    assert_eq!(factory.counts.opens.load(Ordering::Relaxed), 3);
}

#[test]
fn an_alternate_that_keeps_the_alpha_is_used() {
    let clock = Arc::new(TestClock::new());
    let drops = alpha_clip(false, "org.rbs.media-decode.drops");
    let keeps = alpha_clip(true, "org.rbs.media-decode.keeps");
    let mut pair = background(&drops, &clock);
    pair.control.set_alpha_alternates(vec![keeps.clone()]);
    run(&mut pair);
    assert_eq!(pair.control.state(), PlayState::Playing);
    assert!(!pair.control.opened_opaque());
    assert_eq!(keeps.counts.opens.load(Ordering::Relaxed), 1);
}

#[test]
fn a_probe_with_a_mixed_list_still_falls_back_to_opaque() {
    let clock = Arc::new(TestClock::new());
    let mut refusing = ScriptClip::silent_frames();
    refusing.unsupported = Some("HEVC".to_owned());
    let unsupported = Arc::new(
        ScriptFactory::with_pixel("org.rbs.media-decode.refuses", refusing, CPU_UPLOAD)
            .opens_in_background(),
    );
    let drops = alpha_clip(false, "org.rbs.media-decode.drops");
    let candidates: Vec<Arc<dyn MediaDecoderFactory>> = vec![unsupported, drops.clone()];
    let mut pair = media_pair_probing(candidates, path(), true, true, clock.clone(), config());
    run(&mut pair);
    assert_eq!(pair.control.state(), PlayState::Playing);
    assert!(pair.control.opened_opaque());
    assert_eq!(
        pair.control.adapter(),
        Some(rbs_core::registry::AdapterFactory::id(drops.as_ref()))
    );
}

#[test]
fn an_armed_stinger_never_falls_back_and_an_opaque_run_is_restarted() {
    let clock = Arc::new(TestClock::new());
    let factory = alpha_clip(false, "org.rbs.media-decode.drops");
    let mut pair = background(&factory, &clock);
    run(&mut pair);
    assert!(pair.control.opened_opaque());
    let opens = factory.counts.opens.load(Ordering::Relaxed);

    // Arming releases the opaque run; the next open must keep the alpha, and fails.
    pair.control.arm().unwrap();
    pair.control.service();
    let control = pair.control.clone();
    wait_until(|| {
        control.service();
        control.state() == PlayState::Unavailable
    });
    assert!(factory.counts.opens.load(Ordering::Relaxed) > opens);
    let target = factory.counts.last_target.lock().unwrap().clone().unwrap();
    assert!(target.keep_alpha, "an armed open fell back to opaque");
}

#[test]
fn a_codec_this_build_cannot_play_is_a_refused_setting() {
    let clock = Arc::new(TestClock::new());
    let missing = Arc::new(
        ScriptFactory::with_pixel(
            "org.rbs.media-decode.prores",
            ScriptClip::silent_frames(),
            CPU_UPLOAD,
        )
        .codec_not_available("Apple ProRes 4444")
        .opens_in_background(),
    );
    let mut refusing = ScriptClip::silent_frames();
    refusing.unsupported = Some("ap4h".to_owned());
    let unsupported = Arc::new(
        ScriptFactory::with_pixel("org.rbs.media-decode.platform", refusing, CPU_UPLOAD)
            .opens_in_background(),
    );
    let candidates: Vec<Arc<dyn MediaDecoderFactory>> = vec![unsupported, missing.clone()];
    let mut pair = media_pair_probing(candidates, path(), true, true, clock.clone(), config());
    run(&mut pair);
    assert_eq!(pair.control.state(), PlayState::Unavailable);
    assert_eq!(
        pair.control.open_failure().as_deref(),
        Some(rbs_nodes::MEDIA_NEEDS_DECODER)
    );

    // Next to a failure that may pass, it stays a failure, tried again.
    let mut failing = ScriptClip::silent_frames();
    failing.fail_open = Some("disk busy".to_owned());
    let failing = Arc::new(
        ScriptFactory::with_pixel("org.rbs.media-decode.fails", failing, CPU_UPLOAD)
            .opens_in_background(),
    );
    let candidates: Vec<Arc<dyn MediaDecoderFactory>> = vec![failing, missing];
    let mut pair = media_pair_probing(candidates, path(), true, true, clock.clone(), config());
    run(&mut pair);
    assert_eq!(pair.control.state(), PlayState::Unavailable);
    let failure = pair.control.open_failure().unwrap();
    assert!(failure.contains("Apple ProRes 4444"), "{failure}");
}
