#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]
use std::sync::Arc;
use std::time::{Duration, Instant};
use rbs_audio::AudioGraphConfig;
use rbs_core::media::AudioFormat;
use rbs_core::registry::AdapterFactory;
use rbs_core::time::{Clock, MonotonicClock};
use rbs_media_decode_test::{ScriptClip, ScriptFactory};
use rbs_nodes::media_sound_only;

struct SlowOpen(Arc<ScriptFactory>, Duration);
impl rbs_core::registry::AdapterFactory for SlowOpen {
    fn id(&self) -> rbs_core::registry::AdapterId { self.0.id() }
    fn display_name(&self) -> &str { "slow" }
    fn probe(&self) -> Result<rbs_core::capability::CapabilitySet, rbs_core::registry::ProbeError> { self.0.probe() }
}
impl rbs_media_decode::MediaDecoderFactory for SlowOpen {
    fn open(&self, path: &std::path::Path) -> Result<Box<dyn rbs_media_decode::MediaDecoder>, rbs_media_decode::DecodeError> { std::thread::sleep(self.1); self.0.open(path) }
    fn open_for(&self, path: &std::path::Path, target: &rbs_media_decode::DecodeTarget) -> Result<Box<dyn rbs_media_decode::MediaDecoder>, rbs_media_decode::DecodeError> { std::thread::sleep(self.1); self.0.open_for(path, target) }
    fn reusable_after_probe(&self) -> bool { true }
}

#[test]
fn zz_script() {
    let slow = Duration::from_millis(std::env::var("SLOW").map_or(0, |v| v.parse().unwrap()));
    let factory = Arc::new(SlowOpen(Arc::new(ScriptFactory::new(ScriptClip::music(8)).opens_in_background().with_sound_chunk_frames(4096)), slow));
    let clock: Arc<dyn Clock> = Arc::new(MonotonicClock::new());
    let cfg = AudioGraphConfig::new(AudioFormat::STEREO_48K, 480, Duration::from_millis(50)).unwrap();
    let mut nodes = media_sound_only(vec![factory], true, "/x/s.mp3".into(), true, true, clock.clone(), cfg).unwrap();
    nodes.control.hold_until_play();
    nodes.sound.attach().unwrap();
    // (at ms, action)
    let script: Vec<(u64, &str)> = vec![
        (500, "state"), (600, "play"), (4600, "state"), (4700, "seek7500"), (6200, "state"),
        (6300, "seek6000"), (6350, "state"), (9300, "state"), (10300, "state"), (11300, "state"),
        (11400, "loopoff"), (11500, "seek7000"), (14000, "state"), (14100, "seek6000"), (18100, "state"),
        (18200, "loopon"), (21200, "loopoff"), (21300, "seek6500"), (21400, "play"), (21500, "state"),
        (24500, "state"), (26500, "state"), (26600, "seek5500"), (31600, "state"), (31700, "play"),
        (36700, "state"),
    ];
    let start = Instant::now();
    let mut next_block = clock.now();
    let (mut l, mut r) = (vec![0.0f32; 480], vec![0.0f32; 480]);
    let mut heard = 0u32;
    let mut i = 0;
    while i < script.len() {
        let now = clock.now();
        while next_block <= now {
            if nodes.sound.fill(next_block - Duration::from_millis(50), &mut [&mut l, &mut r], 480) { heard += 1; }
            next_block = next_block + Duration::from_millis(10);
        }
        nodes.control.service();
        let el = start.elapsed().as_millis() as u64;
        if el >= script[i].0 {
            let c = &nodes.control;
            match script[i].1 {
                "play" => c.play().unwrap(),
                "seek7500" => c.seek(Duration::from_millis(7500)).unwrap(),
                "seek7000" => c.seek(Duration::from_millis(7000)).unwrap(),
                "seek6000" => c.seek(Duration::from_millis(6000)).unwrap(),
                "seek6500" => c.seek(Duration::from_millis(6500)).unwrap(),
                "seek5500" => c.seek(Duration::from_millis(5500)).unwrap(),
                "loopoff" => c.set_loop(false).unwrap(),
                "loopon" => c.set_loop(true).unwrap(),
                _ => {}
            }
            eprintln!("t={el} {}: {:?} {} heard={heard}", script[i].1, c.state(), c.cursor().as_millis());
            i += 1;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}
