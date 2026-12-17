//! A camera source comes back by itself when it is plugged in again (ADR-0264
//! decision 5): the host takes a return watch only once the source waits for its
//! target and no longer retries, reloads it on the wake, drops the watch with its
//! first frame, also for a source on air only in studio mode, and never registers
//! again in a loop for a device that comes back but does not open. A recording shows
//! the scene, so the source opens. Reference adapters and a `TestClock` that moves per
//! wait, or stands still where the back-off must not run out; no real time is waited
//! for, with a bound as a hang guard (ADR-0032). Needs a GPU adapter (software is
//! fine); skipped without one unless `RBS_REQUIRE_GPU` is set.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use rbs_capture::{CaptureError, TargetId};
use rbs_capture_test::{TEST_APPLICATION, TestCaptureFactory};
use rbs_core::fault::SourceFault;
use rbs_core::time::TestClock;
use rbs_scene::model::SourceId;
use rbs_studio_host::studio_host::{
    ApiReply, Command, RecordingUpdate, SceneList, SourceKind, SourceRow, SourceStatus, StudioHost,
    Update,
};

use crate::app_return::rows_where;

const CAMERA: &str = "test-camera-0";

/// Hang guard only.
const LIMIT: Duration = Duration::from_secs(20);

fn status(rows: &[SourceRow], kind: SourceKind) -> Option<&SourceStatus> {
    rows.iter()
        .find(|r| r.kind == Some(kind))
        .map(|r| &r.status)
}

fn gone(status: Option<&SourceStatus>) -> bool {
    matches!(
        status,
        Some(SourceStatus::Unavailable {
            fault: SourceFault::TargetGone,
            ..
        })
    )
}

fn running(status: Option<&SourceStatus>) -> bool {
    status == Some(&SourceStatus::Running)
}

/// Moves the test clock 33 ms per short wait for an update until `done`.
fn until(rx: &Receiver<Update>, clock: &TestClock, what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + LIMIT;
    while !done() {
        assert!(Instant::now() < deadline, "{what}");
        clock.advance(Duration::from_millis(33));
        if let Ok(Update::Failed(e)) = rx.recv_timeout(Duration::from_millis(10)) {
            panic!("{e}");
        }
    }
}

/// The next Sources rows `ok` accepts, with the clock standing still.
fn rows_frozen(rx: &Receiver<Update>, mut ok: impl FnMut(&[SourceRow]) -> bool) {
    let deadline = Instant::now() + LIMIT;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left).expect("the host answered") {
            Update::Sources(rows) if ok(&rows) => return,
            Update::Failed(e) => panic!("{e}"),
            _ => {}
        }
    }
}

/// The next scene list `ok` accepts; the clock moves per wait.
fn scenes_where(
    rx: &Receiver<Update>,
    clock: &TestClock,
    mut ok: impl FnMut(&SceneList) -> bool,
) -> SceneList {
    let deadline = Instant::now() + LIMIT;
    loop {
        assert!(Instant::now() < deadline, "the scene list never came");
        clock.advance(Duration::from_millis(33));
        match rx.recv_timeout(Duration::from_millis(10)) {
            Ok(Update::Scenes(list)) if ok(&list) => return list,
            Ok(Update::Failed(e)) => panic!("{e}"),
            _ => {}
        }
    }
}

/// Waits until every message sent before it was handled: a `source.targets` call is
/// answered in a later control round. The clock stands still.
fn barrier(host: &StudioHost, rx: &Receiver<Update>) {
    let _ = crate::listed(host, rx, SourceKind::Camera);
}

/// Adds the listed `target` of `kind` to the shown scene; returns its id.
fn add(
    host: &StudioHost,
    rx: &Receiver<Update>,
    clock: &TestClock,
    kind: SourceKind,
    target: &str,
) -> SourceId {
    let listed = crate::listed(host, rx, kind);
    let found = listed
        .iter()
        .find(|t| t.target == target)
        .expect("the target is listed");
    host.send(crate::add_source(kind, found));
    let rows = rows_where(rx, clock, |rows| status(rows, kind).is_some());
    rows.iter().find(|r| r.kind == Some(kind)).unwrap().id
}

/// A recording host with a camera source that runs.
struct Rig {
    host: StudioHost,
    rx: Receiver<Update>,
    clock: TestClock,
    factory: Arc<TestCaptureFactory>,
    id: SourceId,
    dir: std::path::PathBuf,
}

fn camera_running(name: &str) -> Option<Rig> {
    let gpu = crate::gpu()?;
    let dir = std::env::temp_dir().join(format!("rbs-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let clock = TestClock::new();
    let factory = Arc::new(TestCaptureFactory::new());
    let (host, rx) = crate::record::recording_host(gpu, &clock, Arc::clone(&factory));
    let id = add(&host, &rx, &clock, SourceKind::Camera, CAMERA);
    crate::record_into(&host, dir.join("take.mkv"), Some(crate::record::WORKING));
    rows_where(&rx, &clock, |rows| {
        running(status(rows, SourceKind::Camera))
    });
    assert_eq!(factory.return_watches(), 0, "no watch while it runs (P13)");
    Some(Rig {
        host,
        rx,
        clock,
        factory,
        id,
        dir,
    })
}

/// Unplugs the camera and waits until it waits for it: first the back-off retries
/// (no watch), then the reopen finds it gone for good and one watch is taken.
fn unplug(rx: &Receiver<Update>, clock: &TestClock, factory: &TestCaptureFactory) {
    assert!(factory.remove_target(&TargetId::new(CAMERA)));
    rows_where(rx, clock, |rows| {
        gone(status(rows, SourceKind::Camera)) && factory.return_watches() == 1
    });
}

#[test]
fn a_camera_comes_back_when_it_is_plugged_in_again() {
    let Some(Rig {
        host,
        rx,
        clock,
        factory,
        dir,
        ..
    }) = camera_running("camera-return")
    else {
        return;
    };
    unplug(&rx, &clock, &factory);
    assert_eq!(factory.return_registrations(), 1);

    // Plugged in again: the wake reloads it, the row runs, and its first frame ends
    // the watch.
    let opens = factory.opens();
    assert!(factory.restore_target(&TargetId::new(CAMERA)));
    rows_where(&rx, &clock, |rows| {
        running(status(rows, SourceKind::Camera))
    });
    until(
        &rx,
        &clock,
        "the wake did not reopen it, or the watch stayed",
        || factory.opens() > opens && factory.return_watches() == 0,
    );
    assert_eq!(
        factory.return_registrations(),
        1,
        "one watch for one return"
    );
    drop(host);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_camera_on_air_only_in_studio_mode_is_watched() {
    let Some(Rig {
        host,
        rx,
        clock,
        factory,
        dir,
        ..
    }) = camera_running("camera-return-studio")
    else {
        return;
    };
    // Studio mode with an empty scene in preview: the Sources list shows that scene,
    // and the camera is on air only.
    host.send(Command::SetStudioMode(true));
    scenes_where(&rx, &clock, |l| l.preview.is_some());
    host.send(Command::Api {
        call: Box::new(rbs_api::Command::SceneAdd(rbs_api::request::AddScene {
            name: Some("Empty".to_owned()),
        })),
        reply: ApiReply::Shown,
    });
    let list = scenes_where(&rx, &clock, |l| l.scenes.len() == 2);
    let program = list.program;
    let empty = list.scenes.iter().find(|s| s.id != program).unwrap().id;
    if list.preview != Some(empty) {
        host.send(Command::SwitchScene(empty));
        scenes_where(&rx, &clock, |l| l.preview == Some(empty));
    }

    // No row of the edited scene changes, but the camera's health does.
    assert!(factory.remove_target(&TargetId::new(CAMERA)));
    until(&rx, &clock, "the camera on air got no watch", || {
        factory.return_watches() == 1
    });
    let opens = factory.opens();
    assert!(factory.restore_target(&TargetId::new(CAMERA)));
    until(&rx, &clock, "the camera did not come back", || {
        factory.opens() > opens && factory.return_watches() == 0
    });
    assert_eq!(factory.return_registrations(), 1);
    drop(host);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_camera_that_comes_back_but_does_not_open_is_reloaded_once() {
    let Some(Rig {
        host,
        rx,
        clock,
        factory,
        id,
        dir,
    }) = camera_running("camera-return-once")
    else {
        return;
    };
    unplug(&rx, &clock, &factory);
    assert_eq!(factory.return_registrations(), 1);

    // Back, but its next open fails: one wake-driven reload, which fails for good.
    // The clock stands still, so nothing else opens it.
    assert!(factory.fail_next_open(&TargetId::new(CAMERA), CaptureError::TargetNotFound));
    let opens = factory.opens();
    assert!(factory.restore_target(&TargetId::new(CAMERA)));
    let deadline = Instant::now() + LIMIT;
    while factory.opens() == opens {
        assert!(Instant::now() < deadline, "the wake did not reopen it");
        std::thread::yield_now();
    }
    barrier(&host, &rx);
    barrier(&host, &rx);
    assert_eq!(factory.opens(), opens + 1, "one reload for one return");
    assert_eq!(
        factory.return_registrations(),
        1,
        "no new registration after a failed return"
    );

    // The user's Reload opens it; its first frame ends the watch.
    host.send(Command::Api {
        call: Box::new(rbs_api::Command::SourceReload(
            rbs_api::request::ReloadSource { source: id.get() },
        )),
        reply: ApiReply::Shown,
    });
    rows_where(&rx, &clock, |rows| {
        running(status(rows, SourceKind::Camera))
    });
    until(&rx, &clock, "the watch outlived the first frame", || {
        factory.return_watches() == 0
    });
    assert_eq!(factory.return_registrations(), 1);
    drop(host);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A source of `kind` whose device is there but whose first open fails with a
/// recoverable loss stays with the back-off: no watch, so no wake-driven reload.
fn present_but_failing_is_left_to_the_back_off(kind: SourceKind, target: &str, name: &str) {
    let Some(gpu) = crate::gpu() else { return };
    let dir = std::env::temp_dir().join(format!("rbs-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let clock = TestClock::new();
    let factory = Arc::new(TestCaptureFactory::new());
    let (host, rx) = crate::record::recording_host(gpu, &clock, Arc::clone(&factory));
    crate::record_into(&host, dir.join("take.mkv"), Some(crate::record::WORKING));
    let deadline = Instant::now() + LIMIT;
    loop {
        assert!(Instant::now() < deadline, "the recording never started");
        clock.advance(Duration::from_millis(33));
        match rx.recv_timeout(Duration::from_millis(10)) {
            Ok(Update::Recording(RecordingUpdate::Started { .. })) => break,
            Ok(Update::Failed(e)) => panic!("{e}"),
            _ => {}
        }
    }

    // From here the clock stands still, so the back-off never runs out.
    assert!(factory.fail_next_open(&TargetId::new(target), CaptureError::TargetLost));
    let listed = crate::listed(&host, &rx, kind);
    let found = listed
        .iter()
        .find(|t| t.target == target)
        .expect("the target is listed");
    let opens = factory.opens();
    host.send(crate::add_source(kind, found));
    rows_frozen(&rx, |rows| gone(status(rows, kind)));
    assert_eq!(factory.opens(), opens + 1, "one open, which failed");
    assert_eq!(factory.return_watches(), 0, "retrying: no watch");
    assert_eq!(factory.return_registrations(), 0);

    // The back-off opens it again: it was there all along.
    rows_where(&rx, &clock, |rows| running(status(rows, kind)));
    assert_eq!(factory.return_registrations(), 0);
    drop(host);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_present_camera_that_fails_to_open_gets_no_wake_while_it_retries() {
    present_but_failing_is_left_to_the_back_off(
        SourceKind::Camera,
        CAMERA,
        "camera-return-retrying",
    );
}

#[test]
fn a_present_application_that_fails_to_open_gets_no_wake_while_it_retries() {
    present_but_failing_is_left_to_the_back_off(
        SourceKind::Application,
        TEST_APPLICATION,
        "app-return-retrying",
    );
}
