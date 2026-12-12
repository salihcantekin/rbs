//! The UI pictures rest while no window shows them (ADR-0223): the preview nodes
//! leave the engine's graph, so the compositor and the video sources that only feed
//! them fall out of the plan, and come back on a wake or for an output. Reference
//! adapters on a `TestClock`; tests wait for conditions, never for a duration.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use crate::support::*;
use rbs_core::media::ContainerId;
use rbs_gpu::share::PreviewDesc;
use rbs_record::{OutputSettings, RENDER, Studio, StudioSettings};

fn picture_settings(canvas: rbs_scene::model::CanvasId) -> StudioSettings {
    let mut settings = StudioSettings::new(canvas);
    settings.audio = false;
    settings.preview = Some(PreviewDesc {
        width: 32,
        height: 18,
        surfaces: 3,
    });
    settings.picture_awake = false;
    settings
}

/// Nothing of the picture side runs: no render worker and no capture buffer.
fn resting(studio: &Studio, r: &Rig) -> bool {
    !studio.engine().has_worker(RENDER) && r.capture.live_buffers() == 0
}

#[test]
fn a_resting_picture_runs_nothing_and_keeps_its_sources_reported() {
    let Some(gpu) = gpu() else { return };
    let r = rig();
    let (col, canvas) = scene();
    let (engine, _clock) = engine_at_start();
    let settings = picture_settings(canvas);
    // Resting from the start: also where the platform has no picture, nothing fails.
    let mut studio = Studio::start(engine, gpu, &col, &r.adapters.sources, &settings).unwrap();
    assert!(!studio.picture_awake());
    assert!(resting(&studio, &r));
    assert_eq!(studio.preview(), None);
    // Resting is not a source state (decision 6).
    let names: Vec<String> = studio.sources().into_iter().map(|s| s.name).collect();
    assert_eq!(names, ["Display", "Camera"]);
    assert!(studio.sources().iter().all(|s| s.failed.is_none()));

    // A scene edit keeps it resting.
    studio.update(&col, &r.adapters.sources).unwrap();
    assert!(resting(&studio, &r));

    // A wake schedules the compositor and the sources again, without a rebuild.
    let failed = studio.set_picture_awake(true);
    assert!(studio.picture_awake());
    assert!(studio.engine().has_worker(RENDER));
    assert!(r.capture.live_buffers() > 0);
    if cfg!(any(windows, target_vendor = "apple")) {
        assert!(failed.is_empty(), "{failed:?}");
        assert!(studio.preview().is_some(), "a new endpoint");
    } else {
        // No picture on this platform: reported, and the studio runs on (decision 5).
        assert!(failed.iter().any(|f| f.node == "preview"), "{failed:?}");
        assert_eq!(studio.failure(), None);
    }

    // Resting again; a repeat applies nothing.
    assert!(studio.set_picture_awake(false).is_empty());
    assert!(resting(&studio, &r));
    assert_eq!(studio.preview(), None);
    assert!(studio.set_picture_awake(false).is_empty());
    let _ = studio.shutdown();
}

#[test]
fn an_output_started_while_resting_renders_and_the_picture_rests_after_it() {
    let Some(gpu) = gpu() else { return };
    let r = rig();
    let (col, canvas) = scene();
    let (engine, clock) = engine_at_start();
    let mut settings = picture_settings(canvas);
    settings.audio = true;
    let mut studio = Studio::start(engine, gpu, &col, &r.adapters.sources, &settings).unwrap();
    assert!(resting(&studio, &r));

    let out = OutputSettings::new("mem://rest", ContainerId::Matroska);
    let id = studio.start_output(&r.adapters, &out).unwrap();
    assert!(studio.engine().has_worker(RENDER));
    assert!(r.capture.live_buffers() > 0);
    assert!(
        run_until(&mut studio, &clock, |_| r.log.count(0) >= 3),
        "video packets"
    );

    let report = studio.stop_output(id).unwrap();
    assert_eq!(report.failure, None);
    assert!(resting(&studio, &r), "the last reader left");
    let _ = studio.shutdown();
}
