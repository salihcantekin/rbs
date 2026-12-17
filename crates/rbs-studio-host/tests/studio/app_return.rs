//! An application source comes back by itself when its application starts again
//! (ADR-0212 decision 9): the host holds a return watch only while the source waits
//! for its app and no longer retries, reloads it on the wake, and the row runs and the
//! watch goes with its first frame (ADR-0264 decision 5). A recording
//! shows the scene, so the source opens. Reference adapters and a `TestClock` that
//! moves per wait; no real time is waited for, with a bound as a hang guard
//! (ADR-0032). Needs a GPU adapter (software is fine); skipped without one unless
//! `RBS_REQUIRE_GPU` is set.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use rbs_capture::TargetId;
use rbs_capture_test::{TEST_APPLICATION, TestCaptureFactory};
use rbs_core::fault::SourceFault;
use rbs_core::time::TestClock;
use rbs_studio_host::studio_host::{
    ApiReply, Command, SourceKind, SourceRow, SourceStatus, Update,
};

/// Hang guard only.
const LIMIT: Duration = Duration::from_secs(20);

/// The next Sources rows `ok` accepts. The test clock moves 33 ms per wait so the
/// studio renders; no real time is waited for.
pub(crate) fn rows_where(
    rx: &Receiver<Update>,
    clock: &TestClock,
    mut ok: impl FnMut(&[SourceRow]) -> bool,
) -> Vec<SourceRow> {
    let deadline = std::time::Instant::now() + LIMIT;
    loop {
        assert!(
            std::time::Instant::now() < deadline,
            "the host never answered"
        );
        clock.advance(Duration::from_millis(33));
        match rx.recv_timeout(Duration::from_millis(10)) {
            Ok(Update::Sources(rows)) if ok(&rows) => return rows,
            Ok(Update::Failed(e)) => panic!("{e}"),
            _ => {}
        }
    }
}

fn status(rows: &[SourceRow]) -> Option<&SourceStatus> {
    rows.iter()
        .find(|r| r.kind == Some(SourceKind::Application))
        .map(|r| &r.status)
}

#[test]
fn an_application_source_returns_when_its_app_starts_again() {
    let Some(gpu) = crate::gpu() else { return };
    let dir = std::env::temp_dir().join(format!("rbs-app-return-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let clock = TestClock::new();
    let factory = Arc::new(TestCaptureFactory::new());
    let (host, rx) = crate::record::recording_host(gpu, &clock, Arc::clone(&factory));
    let apps = crate::listed(&host, &rx, SourceKind::Application);
    let app = apps
        .iter()
        .find(|t| t.target == TEST_APPLICATION)
        .expect("the test application is listed");
    assert!(app.display.is_some(), "an application names its display");
    host.send(crate::add_source(SourceKind::Application, app));
    let rows = rows_where(&rx, &clock, |rows| status(rows).is_some());
    let id = rows
        .iter()
        .find(|r| r.kind == Some(SourceKind::Application))
        .unwrap()
        .id;
    crate::record_into(&host, dir.join("take.mkv"), Some(crate::record::WORKING));
    rows_where(&rx, &clock, |rows| {
        status(rows) == Some(&SourceStatus::Running)
    });
    assert_eq!(factory.return_watches(), 0, "no watch while it runs (P13)");

    // The app quits: a reload finds it gone, and the host starts watching.
    assert!(factory.remove_target(&TargetId::new(TEST_APPLICATION)));
    host.send(Command::Api {
        call: Box::new(rbs_api::Command::SourceReload(
            rbs_api::request::ReloadSource { source: id.get() },
        )),
        reply: ApiReply::Shown,
    });
    // "Retrying…" while the back-off retries: no watch yet. Once the reopen finds it
    // gone for good, one watch waits for the app.
    rows_where(&rx, &clock, |rows| {
        matches!(
            status(rows),
            Some(
                SourceStatus::Failed(_)
                    | SourceStatus::Unavailable {
                        fault: SourceFault::TargetGone,
                        ..
                    }
            )
        ) && factory.return_watches() == 1
    });

    // The app starts again: the wake reloads the source at once. The clock stands
    // still, so no back-off retry of the studio opens it instead.
    let opens = factory.opens();
    assert!(factory.restore_target(&TargetId::new(TEST_APPLICATION)));
    let deadline = std::time::Instant::now() + LIMIT;
    while factory.opens() == opens {
        assert!(
            std::time::Instant::now() < deadline,
            "the wake did not reopen the source"
        );
        std::thread::yield_now();
    }
    // The reload leaves no stale failure: the row runs, and the first frame ends the
    // watch (P13).
    rows_where(&rx, &clock, |rows| {
        status(rows) == Some(&SourceStatus::Running)
    });
    let deadline = std::time::Instant::now() + LIMIT;
    while factory.return_watches() != 0 {
        assert!(
            std::time::Instant::now() < deadline,
            "the watch outlived the first frame"
        );
        clock.advance(Duration::from_millis(33));
        let _ = rx.recv_timeout(Duration::from_millis(10));
    }

    // Deleting the waiting source drops its watch.
    assert!(factory.remove_target(&TargetId::new(TEST_APPLICATION)));
    host.send(Command::Api {
        call: Box::new(rbs_api::Command::SourceReload(
            rbs_api::request::ReloadSource { source: id.get() },
        )),
        reply: ApiReply::Shown,
    });
    rows_where(&rx, &clock, |_| factory.return_watches() == 1);
    host.send(Command::Api {
        call: Box::new(rbs_api::Command::SourceDelete(
            rbs_api::request::SourceRef { source: id.get() },
        )),
        reply: ApiReply::Shown,
    });
    rows_where(&rx, &clock, |rows| status(rows).is_none());
    assert_eq!(
        factory.return_watches(),
        0,
        "a deleted source holds no watch"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
