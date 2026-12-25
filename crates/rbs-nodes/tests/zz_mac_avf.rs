//! Scratch (debug branch only): the audio-file worker on AVFoundation in real time.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

#[cfg(target_os = "macos")]
#[test]
#[ignore = "slow: scratch, real time"]
fn zz_mac_avf_wall() {
    use rbs_audio::AudioGraphConfig;
    use rbs_core::media::AudioFormat;
    use rbs_core::time::{Clock, MonotonicClock};
    use rbs_nodes::media_sound_only;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    let path = std::env::var("ZZ_FILE").expect("ZZ_FILE");
    let clock: Arc<dyn Clock> = Arc::new(MonotonicClock::new());
    let cfg =
        AudioGraphConfig::new(AudioFormat::STEREO_48K, 480, Duration::from_millis(50)).unwrap();
    let mut nodes = media_sound_only(
        vec![Arc::new(rbs_media_avf::AvfMediaFactory::new())],
        true,
        path.into(),
        std::env::var("ZZ_LOOP").is_ok(),
        true,
        clock.clone(),
        cfg,
    )
    .unwrap();
    nodes.control.hold_until_play();
    nodes.sound.attach().unwrap();
    let start = Instant::now();
    let mut next_block = clock.now();
    let mut l = vec![0.0f32; 480];
    let mut r = vec![0.0f32; 480];
    let mut heard = 0u32;
    let mut last_print = Duration::ZERO;
    let mut played = false;
    let mut sought = false;
    while start.elapsed() < Duration::from_secs(14) {
        let now = clock.now();
        while next_block <= now {
            let bt = next_block - Duration::from_millis(50);
            if nodes.sound.fill(bt, &mut [&mut l, &mut r], 480) {
                heard += 1;
            }
            next_block = next_block + Duration::from_millis(10);
        }
        nodes.control.service();
        if !played && start.elapsed() > Duration::from_millis(300) {
            played = true;
            nodes.control.play().unwrap();
            eprintln!("play");
        }
        if !sought && start.elapsed() > Duration::from_millis(3000) {
            sought = true;
            nodes.control.seek(Duration::from_millis(5000)).unwrap();
            eprintln!("seek 5000");
        }
        if start.elapsed() - last_print >= Duration::from_millis(250) {
            last_print = start.elapsed();
            eprintln!(
                "t={} state={:?} cursor={} heard={}",
                start.elapsed().as_millis(),
                nodes.control.state(),
                nodes.control.cursor().as_millis(),
                heard
            );
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}
