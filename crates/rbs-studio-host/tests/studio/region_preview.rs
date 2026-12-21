//! The Region section of Source settings shows a picture of the display (ADR-0103):
//! opening the window for a display source answers with its settings and then with a
//! picture of the monitor, and a region that is already set changes nothing about it.
//! The reference adapters on a `TestClock`; the wait ends on the awaited update, with a
//! bound only as a hang guard (ADR-0032). Needs a GPU adapter (software is fine).

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use rbs_audio_io_test::TestAudioBackend;
use rbs_capture_test::{TEST_APPLICATION, TestCaptureFactory};
use rbs_core::time::TestClock;
use rbs_engine::{Engine, EngineConfig};
use rbs_record::RecordAdapters;
use rbs_scene::model::SourceId;
use rbs_studio_host::studio_host::{Command, HostConfig, SourceKind, StudioHost, Update};

/// Hang guard only.
const LIMIT: Duration = Duration::from_secs(20);

/// The next update `pick` accepts. While none comes the studio's clock moves on, so
/// the engine renders the frames a grab of the running source waits for.
fn next<T>(
    rx: &Receiver<Update>,
    clock: &TestClock,
    mut pick: impl FnMut(&Update) -> Option<T>,
) -> T {
    let deadline = std::time::Instant::now() + LIMIT;
    loop {
        assert!(
            std::time::Instant::now() < deadline,
            "the host never answered"
        );
        match rx.recv_timeout(Duration::from_millis(5)) {
            Ok(u) => {
                if let Some(t) = pick(&u) {
                    return t;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => clock.advance(Duration::from_millis(20)),
            Err(e) => panic!("the host answered: {e}"),
        }
    }
}

/// [`next`] with the studio's clock kept at real time: 20 ms of clock per 20 ms of real
/// time, however many updates arrive in between. For a wait whose end is a frame the
/// GPU renders and reads back: [`next`] runs the clock up to four times faster than real
/// time and only while no update comes, so on a slow software adapter (WARP on the
/// Windows CI) a studio grab's wait (`GRAB_WAIT`, three seconds) of clock time could pass before any frame
/// was read back, on every try. At real time the wait is the one the product has.
fn next_at_real_time<T>(
    rx: &Receiver<Update>,
    clock: &TestClock,
    mut pick: impl FnMut(&Update) -> Option<T>,
) -> T {
    const STEP: Duration = Duration::from_millis(20);
    let deadline = std::time::Instant::now() + LIMIT;
    let mut ticked = std::time::Instant::now();
    loop {
        let now = std::time::Instant::now();
        assert!(now < deadline, "the host never answered");
        while now.duration_since(ticked) >= STEP {
            clock.advance(STEP);
            ticked += STEP;
        }
        match rx.recv_timeout(STEP) {
            Ok(u) => {
                if let Some(t) = pick(&u) {
                    return t;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(e) => panic!("the host answered: {e}"),
        }
    }
}

/// A started host on the reference adapters, `factory` capturing.
fn started(
    factory: Arc<TestCaptureFactory>,
) -> Option<(StudioHost, Receiver<Update>, Arc<TestClock>)> {
    let gpu = crate::gpu()?;
    let clock = Arc::new(TestClock::new());
    let engine_clock = Arc::clone(&clock);
    let (tx, rx) = mpsc::channel();
    let mut config = HostConfig::desktop();
    config.preview = None;
    let host = StudioHost::spawn(
        config,
        || {
            let mut a = RecordAdapters::new();
            a.sources.register_capture(factory).unwrap();
            a.sources
                .register_audio(Arc::new(TestAudioBackend::new()))
                .unwrap();
            (a, Vec::new())
        },
        move || Ok(gpu),
        move || {
            Engine::with_clock(
                engine_clock.clone(),
                EngineConfig::default().swap_timeout(LIMIT),
            )
        },
        crate::watch::forward(tx),
    )
    .unwrap();
    next(&rx, &clock, |u| match u {
        Update::Started { .. } => Some(()),
        Update::Failed(e) => panic!("{e}"),
        _ => None,
    });
    Some((host, rx, clock))
}

/// Adds the first listed target of `kind` (the test application for applications).
fn added(
    host: &StudioHost,
    rx: &Receiver<Update>,
    clock: &TestClock,
    kind: SourceKind,
) -> SourceId {
    let targets = crate::listed(host, rx, kind);
    let target = targets
        .iter()
        .find(|t| kind != SourceKind::Application || t.target == TEST_APPLICATION)
        .expect("a target is listed");
    host.send(crate::add_source(kind, target));
    next(rx, clock, |u| match u {
        Update::Sources(rows) => rows.iter().find(|r| r.kind == Some(kind)).map(|r| r.id),
        _ => None,
    })
}

/// A started host with one display source; returns it with its id.
fn with_display(
    factory: TestCaptureFactory,
    named: bool,
) -> Option<(StudioHost, Receiver<Update>, Arc<TestClock>, SourceId)> {
    let (host, rx, clock) = started(Arc::new(factory))?;
    let id = added(&host, &rx, &clock, SourceKind::Screen);
    if !named {
        // A source that names no adapter and no target (a default display, an
        // imported file): the keys are gone from its settings.
        let settings = ["adapter", "target"]
            .map(|k| (k.to_owned(), serde_json::Value::Null))
            .into();
        host.send(crate::set_settings(id, settings, 0));
        next(&rx, &clock, |u| match u {
            Update::Sources(_) => Some(()),
            _ => None,
        });
    }
    Some((host, rx, clock, id))
}

/// `varied`: the picture is not one flat colour (the adapter's grab is a gradient; the
/// test source's own frames are flat).
fn check_picture(factory: TestCaptureFactory, named: bool, varied: bool) {
    let Some((host, rx, clock, id)) = with_display(factory, named) else {
        return;
    };
    // The source already shows only the right half: the picker still needs the whole
    // picture to draw the region box on.
    host.send(Command::Api {
        call: Box::new(rbs_api::Command::SourceSetRegion(
            rbs_api::request::SetSourceRegion {
                source: id.get(),
                region: Some([640, 0, 0, 0]),
            },
        )),
        reply: rbs_studio_host::studio_host::ApiReply::Shown,
    });
    next(&rx, &clock, |u| match u {
        Update::Sources(_) => Some(()),
        Update::Error(e) => panic!("{e}"),
        _ => None,
    });
    host.send(Command::OpenSourceSettings(id, false));
    next(&rx, &clock, |u| match u {
        Update::SourceSettings(view) if view.id == id => Some(()),
        _ => None,
    });
    // At real time: without an adapter grab the picture is a frame of the running
    // source, read back within `GRAB_WAIT` of studio time, which `next` could run
    // through before WARP rendered one (Windows PR check, 2026-12-21).
    let picture = next_at_real_time(&rx, &clock, |u| match u {
        Update::RegionPreview {
            id: got, picture, ..
        } if *got == id => Some(picture.clone()),
        _ => None,
    });
    let picture = picture.expect("the Region section got no picture of the display");
    assert!(picture.width() > 0 && picture.height() > 0);
    // The whole 1280 x 720 display (16:9), not the 640 x 720 the region shows.
    assert_eq!(
        u64::from(picture.width()) * 720,
        u64::from(picture.height()) * 1280,
        "the picture is not the full capture: {} x {}",
        picture.width(),
        picture.height()
    );
    assert_eq!(
        picture.rgba().len(),
        picture.width() as usize * picture.height() as usize * 4
    );
    // Not an empty picture: the frame is opaque and, from the adapter, not flat.
    assert!(picture.rgba().chunks(4).all(|px| px[3] == 255));
    assert!(
        !varied
            || picture
                .rgba()
                .chunks(4)
                .any(|px| px[..3] != picture.rgba()[..3])
    );
    drop(host);
    while rx.recv_timeout(LIMIT).is_ok() {}
}

#[test]
fn opening_source_settings_of_a_display_answers_with_a_picture_of_it() {
    check_picture(TestCaptureFactory::new(), true, true);
}

/// The adapter's own one-shot grab fails (a session the OS refuses, a timeout): the
/// section still gets a picture, from the running source (ADR-0176).
#[test]
fn a_failed_adapter_grab_falls_back_to_the_running_source() {
    check_picture(
        TestCaptureFactory::new().with_failing_region_grab(),
        true,
        false,
    );
}

/// A display that names no adapter or target (a client's add of the default display,
/// an imported file) still gets a picture, from the running source: the adapter has
/// nothing to grab for it.
#[test]
fn a_display_without_adapter_or_target_gets_a_picture_of_the_running_source() {
    check_picture(TestCaptureFactory::new(), false, false);
}

/// First enable of Visible area on a display whose picture is the scaled studio frame
/// (owner, 2026-12-13): the section must learn the real capture size (1280 x 720 here),
/// not the scaled picture's (960 x 540), or its edges are counted at the wrong scale
/// and the first save crops wrongly. The size comes with the settings view or with a
/// `TargetListed` before the picture.
///
/// One host per test: on the Windows CI runner (WARP) a second studio host in the same
/// test process got no frame from a studio grab, on every try (the unnamed case, run
/// second in one test, failed there).
fn check_studio_grab_size(named: bool) {
    let factory = if named {
        TestCaptureFactory::new().with_failing_region_grab()
    } else {
        TestCaptureFactory::new()
    };
    let Some((host, rx, clock, id)) = with_display(factory, named) else {
        return;
    };
    // The display was just added: on a slow runner (WARP on the Windows CI) its first
    // frame can come after the grab's wait, and the section then gets no picture.
    // The clock runs at real time here (`next_at_real_time`), so the wait is the
    // product's three seconds, and the section is opened again until the running
    // source has a frame; the size is what is checked, not how fast the source
    // starts. `LIMIT` bounds the wait.
    let deadline = std::time::Instant::now() + 2 * LIMIT;
    let mut tries = 0;
    let (picture, known) = loop {
        assert!(
            std::time::Instant::now() < deadline,
            "no picture after {tries} tries (named: {named}); the host's region log:\n{}\ncapture log:\n{}",
            crate::watch::log_lines_with("region preview", 12),
            crate::watch::log_lines_with(" capture ", 20)
        );
        tries += 1;
        host.send(Command::OpenSourceSettings(id, false));
        let mut known = (0, 0);
        let picture = next_at_real_time(&rx, &clock, |u| match u {
            Update::SourceSettings(view) if view.id == id => {
                known = (view.pic_w, view.pic_h);
                None
            }
            Update::TargetListed {
                id: got,
                size: Some((w, h)),
                ..
            } if *got == id && known.0 == 0 => {
                known = (*w, *h);
                None
            }
            Update::RegionPreview {
                id: got, picture, ..
            } if *got == id => Some(picture.clone()),
            _ => None,
        });
        if let Some(picture) = picture {
            break (picture, known);
        }
    };
    assert!(
        picture.width() < 1280,
        "the picture was not scaled: the test proves nothing"
    );
    assert_eq!(known, (1280, 720), "named: {named}");
    drop(host);
    while rx.recv_timeout(LIMIT).is_ok() {}
}

#[test]
fn the_studio_grab_fallback_tells_the_section_the_real_capture_size() {
    check_studio_grab_size(true);
}

/// The same for a display that names no adapter or target: no adapter grab at all.
#[test]
fn the_studio_grab_of_an_unnamed_display_tells_the_real_capture_size() {
    check_studio_grab_size(false);
}

/// Opens Source settings of `id` and waits for its Region picture: the settings view's
/// capture width and the size of a `TargetListed` sent for it, in that order.
fn open_sizes(
    host: &StudioHost,
    rx: &Receiver<Update>,
    clock: &TestClock,
    id: SourceId,
) -> (u32, Option<(u32, u32)>) {
    host.send(Command::OpenSourceSettings(id, false));
    let (mut pic_w, mut listed) = (0, None);
    next(rx, clock, |u| match u {
        Update::SourceSettings(view) if view.id == id => {
            pic_w = view.pic_w;
            None
        }
        Update::TargetListed { id: got, size, .. } if *got == id && size.is_some() => {
            listed = *size;
            None
        }
        Update::RegionPreview { id: got, .. } if *got == id => Some(()),
        _ => None,
    });
    (pic_w, listed)
}

/// The adapter's own grab of a display whose capture size the host already knows from
/// a frame still tells the section that size before the scaled picture (owner,
/// 2026-12-13, Windows): the size went out only while no frame had told it, so a
/// section whose settings view came before the size took the 960-pixel grab as the
/// capture size and cropped at the wrong scale.
#[test]
fn the_adapter_grab_tells_a_known_capture_size_before_the_picture() {
    let Some((host, rx, clock, id)) = with_display(TestCaptureFactory::new(), true) else {
        return;
    };
    let target = crate::listed(&host, &rx, SourceKind::Screen)
        .into_iter()
        .next()
        .expect("a display is listed");
    let named = |on: bool| -> std::collections::BTreeMap<String, serde_json::Value> {
        [
            ("adapter", on.then(|| serde_json::json!(target.adapter))),
            ("target", on.then(|| serde_json::json!(target.target))),
        ]
        .map(|(k, v)| (k.to_owned(), v.unwrap_or(serde_json::Value::Null)))
        .into()
    };
    // Unnamed, the section's picture comes from the running source, whose frame tells
    // the host the capture size.
    host.send(crate::set_settings(id, named(false), 0));
    let deadline = std::time::Instant::now() + LIMIT;
    while open_sizes(&host, &rx, &clock, id).0 == 0 {
        assert!(std::time::Instant::now() < deadline, "no size from a frame");
    }
    // Named again: the adapter grabs, and the host knows the size already.
    host.send(crate::set_settings(id, named(true), 1));
    let (_, listed) = open_sizes(&host, &rx, &clock, id);
    assert_eq!(listed, Some((1280, 720)), "the capture size came first");
    drop(host);
    while rx.recv_timeout(LIMIT).is_ok() {}
}

/// An application on a desktop the OS does not draw now (ADR-0212, owner decision
/// 2026-12-03): Source settings says so and offers to show it, and the user's "Show
/// it and take a picture" grabs through `region_grab_shown`, never on its own.
#[test]
fn a_hidden_application_is_shown_for_its_picture_only_when_asked() {
    let factory = Arc::new(TestCaptureFactory::new().with_app_full_screen_elsewhere());
    let Some((host, rx, clock)) = started(Arc::clone(&factory)) else {
        return;
    };
    let id = added(&host, &rx, &clock, SourceKind::Application);
    host.send(Command::OpenSourceSettings(id, false));
    let view = next(&rx, &clock, |u| match u {
        Update::SourceSettings(view) if view.id == id => Some(view.clone()),
        _ => None,
    });
    assert!(view.can_show, "the test adapter can show it");
    // Where the app is comes from the grab worker's listing, before its picture.
    let mut hidden = false;
    next(&rx, &clock, |u| match u {
        Update::TargetListed {
            id: got, hidden: h, ..
        } if *got == id => {
            hidden = *h;
            None
        }
        Update::RegionPreview { id: got, .. } if *got == id => Some(()),
        _ => None,
    });
    assert!(hidden, "the test app is full screen elsewhere");
    assert_eq!(factory.shown_grabs(), 0, "opening the window shows nothing");
    host.send(Command::OpenSourceSettings(id, true));
    let picture = next(&rx, &clock, |u| match u {
        Update::RegionPreview {
            id: got, picture, ..
        } if *got == id => Some(picture.clone()),
        _ => None,
    });
    let shown = picture.expect("the shown app gave a picture");
    assert!(
        shown.rgba().chunks(4).any(|px| px[3] != 0),
        "a drawn picture"
    );
    assert_eq!(factory.shown_grabs(), 1);
    // Opened again while the app is still hidden: the picture taken on request
    // stands in for the all-clear grab, until the next Show (owner, 2026-12-03).
    host.send(Command::OpenSourceSettings(id, false));
    let again = next(&rx, &clock, |u| match u {
        Update::RegionPreview {
            id: got, picture, ..
        } if *got == id => Some(picture.clone()),
        _ => None,
    });
    assert_eq!(again.as_ref(), Some(&shown), "the kept picture");
    assert_eq!(factory.shown_grabs(), 1, "reopening shows nothing");
    drop(host);
    while rx.recv_timeout(LIMIT).is_ok() {}
}

/// Asks for the region of `id` until `done` accepts it; the windows are listed off
/// the control thread.
fn region_when(
    host: &StudioHost,
    rx: &Receiver<Update>,
    clock: &TestClock,
    id: SourceId,
    done: impl Fn(Option<[u32; 4]>) -> bool,
) -> Option<[u32; 4]> {
    for ticket in 1..1000 {
        host.send(Command::Api {
            call: Box::new(rbs_api::Command::SourceGetRegion(
                rbs_api::request::SourceRef { source: id.get() },
            )),
            reply: rbs_studio_host::studio_host::ApiReply::Ticket(ticket),
        });
        let answer = next(rx, clock, |u| match u {
            Update::ApiAnswer { ticket: t, result } if *t == ticket => Some(result.clone()),
            _ => None,
        });
        match answer {
            Ok(rbs_api::Response::SourceRegion(r)) if done(r.region) => return r.region,
            Ok(rbs_api::Response::SourceRegion(_)) => {}
            other => panic!("{other:?}"),
        }
    }
    panic!("the region never got there");
}

/// A new application source starts showing only the box around its windows
/// (ADR-0212, owner decision 2026-12-03); an app with no window listed keeps the
/// whole picture.
#[test]
fn a_new_application_source_starts_at_its_windows() {
    use rbs_capture::{WindowArea, WindowAreas, desktop_rect_in_framebuffer};
    let screen = (0, 0, 1280, 720);
    let window = |title: &str, edges| {
        let rect = desktop_rect_in_framebuffer((1280, 720), screen, edges).unwrap();
        WindowArea::new("Test application", title, rect)
    };
    let areas = WindowAreas::new(
        (1280, 720),
        vec![
            window("One", (100, 50, 500, 350)),
            window("Two", (300, 200, 800, 600)),
        ],
    );
    let factory = Arc::new(TestCaptureFactory::new().with_window_areas(areas));
    let Some((host, rx, clock)) = started(factory) else {
        return;
    };
    let id = added(&host, &rx, &clock, SourceKind::Application);
    let region = region_when(&host, &rx, &clock, id, |r| r.is_some());
    // Windows 100..400 x 50..350 and 300..800 x 200..600 in a 1280 x 720 picture.
    assert_eq!(region, Some([100, 50, 480, 120]));
    drop(host);
    while rx.recv_timeout(LIMIT).is_ok() {}
}

/// An app that shows no window on its display (full screen elsewhere) keeps the whole
/// picture.
#[test]
fn an_application_without_listed_windows_keeps_the_whole_picture() {
    use rbs_capture::WindowAreas;
    let factory = Arc::new(
        TestCaptureFactory::new().with_window_areas(WindowAreas::new((1280, 720), Vec::new())),
    );
    let Some((host, rx, clock)) = started(Arc::clone(&factory)) else {
        return;
    };
    let id = added(&host, &rx, &clock, SourceKind::Application);
    // Once the windows were listed, later turns of the control loop leave the region
    // unset.
    region_when(&host, &rx, &clock, id, |_| factory.area_lists() > 0);
    for _ in 0..3 {
        assert_eq!(region_when(&host, &rx, &clock, id, |_| true), None);
    }
    drop(host);
    while rx.recv_timeout(LIMIT).is_ok() {}
}

/// A source that delivered no frame yet (not shown or recorded, or a hidden app):
/// Source settings gets the capture size from the listing before the grab, whose
/// picture is scaled to 960 pixels. The window drew and applied the edges in the
/// grab's pixels, so the first save cropped at the wrong size (owner, 2026-12-03).
#[test]
fn a_source_without_frames_gets_its_capture_size_before_the_scaled_grab() {
    for kind in [
        SourceKind::Screen,
        SourceKind::Window,
        SourceKind::Application,
    ] {
        let Some((host, rx, clock)) = started(Arc::new(TestCaptureFactory::new())) else {
            return;
        };
        let id = added(&host, &rx, &clock, kind);
        host.send(Command::OpenSourceSettings(id, false));
        let mut listed = None;
        let grab = next(&rx, &clock, |u| match u {
            Update::TargetListed { id: got, size, .. } if *got == id => {
                listed = *size;
                None
            }
            Update::RegionPreview {
                id: got, picture, ..
            } if *got == id => Some(picture.clone()),
            _ => None,
        })
        .expect("a picture");
        let want = match kind {
            SourceKind::Window => (640, 360),
            _ => (1280, 720),
        };
        assert_eq!(listed, Some(want), "{kind:?}: the capture size came first");
        assert!(
            want.0 > 960 || grab.width() == want.0,
            "{kind:?}: the grab is scaled ({} wide)",
            grab.width()
        );
        drop(host);
        while rx.recv_timeout(LIMIT).is_ok() {}
    }
}
