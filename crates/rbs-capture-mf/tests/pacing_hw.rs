//! Device measurement for camera pacing (ADR-0265): opens a real camera, reads it at a
//! fixed render rate once taking the newest frame at each tick (`latest_frame`, the old
//! behaviour) and once choosing the frame due at the tick (`frame_for_tick`), and prints
//! how many ticks repeated the previous picture in each mode.
//!
//! Hardware only and never part of a normal run: it is `#[ignore]`d, needs Windows,
//! `RBS_CAPTURE_HW=1` and a camera desktop apps may use. Run it on the device with
//! `cargo test -p rbs-capture-mf --test pacing_hw -- --ignored --nocapture`.
//! `RBS_CAMERA` picks the first camera whose name contains it (default: the first),
//! `RBS_PACING_SECS` sets the seconds per mode (default 30) and `RBS_PACING_FPS` the
//! render rate (default 30). `RBS_CAMERA_FPS` asks the camera for that frame rate
//! (default: the mode Windows picks, which on a Cam Link is 60 fps even with a 50p
//! input, converted by the device). `RBS_PACING_HOLD` keeps that many shown frames
//! referenced, as the capture node and the GPU importer's hand-back do in the app
//! (default 1, at most `FRAMES_IN_FLIGHT`). It sleeps between ticks like the render loop does: a
//! device measurement, not a timing test (ADR-0032 covers the deterministic ones in
//! `rbs-capture/tests/pacing_simulation.rs`).

#[cfg(windows)]
#[test]
#[ignore = "hardware: camera pacing measurement on a device (ADR-0265)"]
fn hardware_camera_pacing_counts_repeated_ticks() {
    use std::sync::Arc;
    use std::time::Duration;

    use rbs_capture::{CaptureFactory, CaptureRequest, TargetKind};
    use rbs_capture_mf::MfCaptureFactory;
    use rbs_core::media::MemoryKind;
    use rbs_core::time::{Clock, MonotonicClock, Timestamp};
    use rbs_core::timing::FrameRate;

    if std::env::var_os("RBS_CAPTURE_HW").is_none() {
        eprintln!("skipped: set RBS_CAPTURE_HW=1 on a Windows machine with a camera");
        return;
    }
    let want = std::env::var("RBS_CAMERA").unwrap_or_default();
    let secs: u64 = env_number("RBS_PACING_SECS", 30);
    let fps: u64 = env_number("RBS_PACING_FPS", 30);
    let camera_fps: u64 = env_number("RBS_CAMERA_FPS", 0);
    let hold =
        env_number("RBS_PACING_HOLD", 1).min(rbs_capture_mf::FRAMES_IN_FLIGHT as u64) as usize;

    let factory = MfCaptureFactory::new();
    let cameras = factory
        .enumerate(TargetKind::Camera)
        .expect("enumerate cameras");
    let camera = cameras
        .iter()
        .find(|c| c.name.contains(&want))
        .unwrap_or_else(|| panic!("no camera matching {want:?} in {cameras:?}"));
    let formats: Vec<_> = camera.modes.iter().map(|m| m.pixel_format).collect();
    eprintln!("camera: {} ({} modes)", camera.name, camera.modes.len());

    for paced in [false, true] {
        let clock = MonotonicClock::new();
        let mut request = CaptureRequest::new(camera.id.clone(), Arc::new(clock))
            .with_pixel_formats(&formats)
            .with_memory(&[MemoryKind::System]);
        if let Some(rate) = FrameRate::new(camera_fps as u32, 1) {
            request = request.with_frame_rate(rate);
        }
        let mut session = factory.open(&request).expect("open camera");
        session.start().expect("start camera");

        let period = Duration::from_nanos(1_000_000_000 / fps);
        let ticks = secs * fps;
        let mut shown = 0u64;
        let mut repeated = 0u64;
        let mut started = false;
        let mut last_ts: Option<Timestamp> = None;
        // Gaps between shown frames, in whole milliseconds.
        let mut gaps = std::collections::BTreeMap::<u64, u64>::new();
        let mut held = std::collections::VecDeque::new();
        let origin = clock.now();
        for n in 1..=ticks {
            let tick = Timestamp::from_nanos(origin.as_nanos() + n * period.as_nanos() as u64);
            let now = clock.now();
            if tick > now {
                std::thread::sleep(tick.saturating_since(now));
            }
            let frame = if paced {
                session.frame_for_tick(tick)
            } else {
                session.latest_frame()
            }
            .expect("read frame");
            match frame {
                Some(frame) => {
                    started = true;
                    shown += 1;
                    let ts = frame.timestamp();
                    if let Some(prev) = last_ts {
                        let ms = ts.saturating_since(prev).as_millis() as u64;
                        *gaps.entry(ms).or_default() += 1;
                    }
                    last_ts = Some(ts);
                    held.push_back(frame);
                    if held.len() > hold {
                        held.pop_front();
                    }
                }
                None if started => repeated += 1,
                None => {}
            }
        }
        drop(held);
        let stats = session.stats();
        eprintln!(
            "  camera frame rate asked: {camera_fps} (0 = default), frames held: {hold}, ring \
             slots: {}",
            rbs_capture_mf::RING_SLOTS
        );
        session.stop();
        let mode = if paced {
            "paced (frame_for_tick)"
        } else {
            "newest (latest_frame)"
        };
        eprintln!(
            "{mode}: {ticks} ticks at {fps} fps, {shown} new pictures, {repeated} repeated \
             ticks ({:.2}%), delivered {}, dropped {}",
            100.0 * repeated as f64 / (shown + repeated).max(1) as f64,
            stats.delivered,
            stats.dropped,
        );
        eprintln!("  gaps between shown frames (ms: count): {gaps:?}");
    }
}

#[cfg(windows)]
fn env_number(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|&v| v > 0)
        .unwrap_or(default)
}
