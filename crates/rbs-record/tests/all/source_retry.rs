//! A capture source whose target goes away (ADR-0264 decision 5): it says whether the
//! back-off will prepare it again (`retrying`), and a Reload that forgets its failure
//! shows it running at once, as the browser path does. Reference adapters on a
//! `TestClock`; tests wait for states, never for a duration.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use crate::support::*;
use rbs_capture::TargetId;
use rbs_core::fault::SourceFault;
use rbs_core::media::ContainerId;
use rbs_record::{OutputSettings, SourceState, Studio, StudioSettings};
use rbs_scene::model::SourceId;

const CAMERA: &str = "test-camera-0";

fn state(studio: &Studio, source: SourceId) -> Option<SourceState> {
    studio.sources().into_iter().find(|st| st.source == source)
}

#[test]
fn a_lost_camera_retries_then_waits_and_a_reload_shows_it_running() {
    let Some(gpu) = gpu() else { return };
    let r = rig();
    let (col, canvas) = scene();
    let camera = col.sources().find(|s| s.name == "Camera").unwrap().id;
    let (engine, clock) = engine_at_start();
    let mut studio = Studio::start(
        engine,
        gpu,
        &col,
        &r.adapters.sources,
        &StudioSettings::new(canvas),
    )
    .unwrap();
    // A recording shows the program, so the camera opens.
    studio
        .start_output(
            &r.adapters,
            &OutputSettings::new("mem://rec", ContainerId::Matroska),
        )
        .unwrap();
    assert!(run_until(&mut studio, &clock, |s| {
        s.source_frames(camera).is_some_and(|f| f > 0)
    }));
    let running = state(&studio, camera).unwrap();
    assert_eq!(running.failed, None);
    assert!(!running.retrying, "a running source does not retry");

    // Unplugged: the session loses it and the back-off will open it again.
    assert!(r.capture.remove_target(&TargetId::new(CAMERA)));
    assert!(run_until(&mut studio, &clock, |s| {
        state(s, camera).is_some_and(|st| st.failed.is_some() && st.retrying)
    }));
    // The reopen finds it gone: a permanent error waits for the user.
    assert!(run_until(&mut studio, &clock, |s| {
        state(s, camera).is_some_and(|st| st.failed.is_some() && !st.retrying)
    }));
    let gone = state(&studio, camera).unwrap();
    assert_eq!(gone.fault, Some(SourceFault::TargetGone));

    // Plugged in again and reloaded: no failure is left behind, and it delivers.
    assert!(r.capture.restore_target(&TargetId::new(CAMERA)));
    let frames = studio.source_frames(camera).unwrap();
    assert!(studio.reload_source(camera), "it had a failure record");
    let reloaded = state(&studio, camera).unwrap();
    assert_eq!(reloaded.failed, None, "a reload clears the old failure");
    assert_eq!(reloaded.fault, None);
    assert!(!reloaded.retrying);
    assert!(run_until(&mut studio, &clock, |s| {
        s.source_frames(camera).is_some_and(|f| f > frames)
    }));
    assert_eq!(state(&studio, camera).unwrap().failed, None, "it runs");
    // A healthy source has no record: a second reload changes nothing.
    assert!(!studio.reload_source(camera));
}
