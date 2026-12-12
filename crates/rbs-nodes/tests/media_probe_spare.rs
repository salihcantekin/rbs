//! The probe's decoder kept for the first run (ADR-0218 decision 3). One test in its
//! own binary: the cap on kept decoders is process-wide, so no other test may keep one
//! at the same time. No sleep: the `TestClock` moves the grace.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use rbs_audio::AudioGraphConfig;
use rbs_core::media::AudioFormat;
use rbs_core::time::{TestClock, Timestamp};
use rbs_media_decode::MediaDecoderFactory;
use rbs_media_decode_test::{ScriptClip, ScriptFactory};
use rbs_nodes::{MEDIA_MAX_SPARES, MEDIA_SPARE_GRACE, MediaPair, media_live_spares, media_pair};

fn pair(factory: &Arc<ScriptFactory>, clock: &Arc<TestClock>) -> MediaPair {
    let config =
        AudioGraphConfig::new(AudioFormat::STEREO_48K, 480, Duration::from_millis(50)).unwrap();
    media_pair(
        factory.clone(),
        std::path::PathBuf::from(r"C:\clips\clip.mp4"),
        true,
        true,
        clock.clone(),
        config,
    )
}

fn wait_until(mut ready: impl FnMut() -> bool) {
    for _ in 0..20_000_000 {
        if ready() {
            return;
        }
        std::thread::yield_now();
    }
    panic!("hang guard: the media worker did not reach the condition");
}

/// What the probe does: open and read one picture.
fn probe(factory: &ScriptFactory) -> Box<dyn rbs_media_decode::MediaDecoder> {
    let mut decoder = factory
        .open(std::path::Path::new(r"C:\clips\clip.mp4"))
        .unwrap();
    assert!(decoder.next_picture().unwrap().is_some());
    decoder
}

#[test]
fn the_first_run_takes_the_probe_decoder_and_a_stale_one_is_dropped() {
    let clock = Arc::new(TestClock::new());

    // Taken: the first run within the grace opens nothing more, and the run starts at
    // the cursor (the worker seeks after the probe's read).
    let factory = Arc::new(ScriptFactory::new(ScriptClip::silent_frames()).reusable_after_probe());
    let mut taken = pair(&factory, &clock);
    assert!(taken.control.keep_probe_decoder(probe(&factory)));
    assert!(taken.control.has_probe_decoder());
    assert_eq!(media_live_spares(), 1);
    taken.control.set_on_air(true).unwrap();
    taken.picture.wake(Timestamp::ZERO).unwrap();
    clock.set(Timestamp::from_nanos(10_000_000));
    let picture = &taken.picture;
    wait_until(|| {
        picture
            .worker_settled_at()
            .is_some_and(|s| s >= Timestamp::from_nanos(10_000_000))
    });
    assert_eq!(
        factory.counts.opens.load(Ordering::Relaxed),
        1,
        "opened again"
    );
    assert_eq!(
        *factory.counts.last_seek.lock().unwrap(),
        Some(Duration::ZERO),
        "the run seeks the probe's decoder to the cursor"
    );
    assert!(!taken.control.has_probe_decoder());
    assert_eq!(media_live_spares(), 0);
    let _ = taken.picture.dequeue(Timestamp::from_nanos(10_000_000));
    assert!(
        taken.picture.last_mark().is_some(),
        "the first picture shows"
    );

    // Stale: a source that stays Standby lets the decoder go after the grace.
    let idle_factory = Arc::new(ScriptFactory::new(ScriptClip::silent_frames()));
    let idle = pair(&idle_factory, &clock);
    assert!(idle.control.keep_probe_decoder(probe(&idle_factory)));
    idle.control.service();
    assert!(idle.control.has_probe_decoder(), "dropped inside the grace");
    clock.set(Timestamp::from_nanos(10_000_000) + MEDIA_SPARE_GRACE + Duration::from_millis(1));
    idle.control.service();
    assert!(!idle.control.has_probe_decoder());
    assert_eq!(
        idle_factory.counts.alive.load(Ordering::Relaxed),
        0,
        "decoder not dropped"
    );
    assert_eq!(media_live_spares(), 0);

    // Capped: a collection of many files keeps at most MEDIA_MAX_SPARES decoders.
    let many: Vec<_> = (0..=MEDIA_MAX_SPARES)
        .map(|_| {
            let f = Arc::new(ScriptFactory::new(ScriptClip::silent_frames()));
            let p = pair(&f, &clock);
            let kept = p.control.keep_probe_decoder(probe(&f));
            (f, p, kept)
        })
        .collect();
    let kept = many.iter().filter(|(_, _, kept)| *kept).count();
    assert_eq!(kept, MEDIA_MAX_SPARES);
    assert_eq!(media_live_spares(), MEDIA_MAX_SPARES);
    let refused = many.iter().find(|(_, _, kept)| !*kept).unwrap();
    assert_eq!(
        refused.0.counts.alive.load(Ordering::Relaxed),
        0,
        "refused one kept"
    );
    drop(many);
    assert_eq!(media_live_spares(), 0, "a removed source keeps its decoder");
}
