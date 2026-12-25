#![allow(clippy::unwrap_used, clippy::expect_used)]
use std::sync::Arc;
use std::time::{Duration, Instant};
use rbs_audio::AudioGraphConfig;
use rbs_core::media::AudioFormat;
use rbs_core::time::{Clock, MonotonicClock};
use rbs_media_decode::InterleavedPcm;
use rbs_core::registry::AdapterFactory;
use rbs_media_decode_test::{ScriptClip, ScriptFactory};
use rbs_nodes::media_sound_only;

#[test]
fn scratch_wall_clock() {
    let rate: usize = std::env::var("RATE").map_or(48_000, |v| v.parse().unwrap());
    let secs = 2usize;
    let samples = vec![0.5f32; rate * secs * 2];
    let clip = ScriptClip {
        frames: Vec::new(),
        audio: Some(InterleavedPcm { sample_rate: rate as u32, channels: 2, samples }),
        duration: Some(Duration::from_secs(secs as u64)),
        ..ScriptClip::silent_frames()
    };
    let clock: Arc<dyn Clock> = Arc::new(MonotonicClock::new());
    let cfg = AudioGraphConfig::new(AudioFormat::STEREO_48K, 480, Duration::from_millis(50)).unwrap();
    let probing = std::env::var("PROBING").is_ok();
    let mut nodes = media_sound_only(vec![Arc::new(SlowOpen(Arc::new(ScriptFactory::new(clip).opens_in_background().reusable_after_probe().with_sound_chunk_frames(std::env::var("CHUNK").map_or(1024, |v| v.parse().unwrap()))), Duration::from_millis(std::env::var("SLOW").map_or(0, |v| v.parse().unwrap()))))], probing,
        "/x/song.mp3".into(), false, true, clock.clone(), cfg).unwrap();
    if std::env::var("BG").is_ok() { nodes.control.set_open_in_background(true); }
    if std::env::var("HOLD").is_ok() { nodes.control.hold_until_play(); }
    nodes.sound.attach().unwrap();
    let start = Instant::now();
    let mut next_block = clock.now();
    let mut l = vec![0.0f32; 480];
    let mut r = vec![0.0f32; 480];
    let mut heard = 0;
    let mut last_print = Duration::ZERO;
    let mut played = false;
    let mut sought = false;
    let mut sought2=false; while start.elapsed() < Duration::from_secs(6) {
        let now = clock.now();
        while next_block <= now {
            let bt = next_block - Duration::from_millis(50);
            if nodes.sound.fill(bt, &mut [&mut l, &mut r], 480) { heard += 1; }
            next_block = next_block + Duration::from_millis(10);
        }
        nodes.control.service();
        if !played && start.elapsed() > Duration::from_millis(100) { played = true; nodes.control.play().unwrap(); }
        if !sought && start.elapsed() > Duration::from_millis(800) { sought = true; nodes.control.seek(Duration::from_millis(500)).unwrap(); }
        if !sought2 && start.elapsed() > Duration::from_millis(3500) { sought2 = true; nodes.control.seek(Duration::from_millis(1000)).unwrap(); eprintln!("seek after end"); }
        if start.elapsed() > Duration::from_millis(4000) && nodes.control.state() != rbs_nodes::MediaPlayState::Playing && sought2 { let _ = nodes.control.play(); }
        if start.elapsed() - last_print >= Duration::from_millis(200) {
            last_print = start.elapsed();
            eprintln!("t={:?} state={:?} cursor={:?} heard={}", start.elapsed().as_millis(), nodes.control.state(), nodes.control.cursor().as_millis(), heard);
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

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
