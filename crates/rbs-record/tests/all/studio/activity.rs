//! Source activity in the running studio (ADR-0152): a capture that runs only when
//! shown closes off screen and opens on the cut (phase 4, audit F-07), and a
//! background page runs hidden while placed.

use std::sync::atomic::Ordering;

use rbs_core::media::ContainerId;
use rbs_graph::node::NodeTypeId;
use rbs_record::{OutputSettings, Studio, StudioSettings};
use rbs_scene::model::{ItemContent, Layout, Settings};
use rbs_sources::types;

use crate::support::*;

#[test]
fn a_camera_that_runs_only_when_shown_closes_off_screen_and_opens_on_the_cut() {
    // ADR-0152 phase 4, audit F-07: a capture with `run: shown` holds no session while
    // no shown scene draws it, and opens again when its scene goes on air. A camera
    // with the default (`placed`) next to it stays open on the hidden scene.
    use rbs_scene::activity::{Run, SourceActivity};
    use rbs_scene::model::SceneScope;

    let Some(gpu) = gpu() else { return };
    let r = rig();
    let (mut col, main) = scene();
    let live = col.canvas(main).unwrap().program.unwrap();
    let (other, _) = col.add_scene("Other", SceneScope::Shared).unwrap();
    let small = Layout::new([0.0, 0.0], [20.0, 11.0]);
    let add_camera = |col: &mut rbs_scene::SceneCollection, name: &str| {
        let (id, _) = col
            .add_source(
                name,
                NodeTypeId::new_static(types::CAMERA_SOURCE),
                Settings::new(),
            )
            .unwrap();
        col.add_item(other, ItemContent::Source(id), small, None)
            .unwrap();
        id
    };
    let shy = add_camera(&mut col, "Shy camera");
    let warm = add_camera(&mut col, "Warm camera");
    col.set_source_activity(shy, SourceActivity::new(Some(Run::Shown), None, None))
        .unwrap();
    let (engine, clock) = engine_at_start();
    let mut settings = StudioSettings::new(main);
    settings.audio = false;
    let mut studio = Studio::start(engine, gpu, &col, &r.adapters.sources, &settings).unwrap();
    let names = |s: &Studio| -> Vec<String> { s.sources().into_iter().map(|x| x.name).collect() };
    let mut rec = OutputSettings::new("mem://main", ContainerId::Matroska);
    rec.audio = None;
    studio.start_output(&r.adapters, &rec).unwrap();
    let running = names(&studio);
    assert!(running.iter().any(|n| n == "Warm camera"), "{running:?}");
    assert!(!running.iter().any(|n| n == "Shy camera"), "{running:?}");
    let reached = run_until(&mut studio, &clock, |s| s.picture_size(warm).is_some());
    assert!(reached, "the warm camera opened");
    assert_eq!(studio.picture_size(shy), None);
    let buffers = r.capture.live_buffers();

    // On air: the shy camera opens.
    col.set_program(main, Some(other)).unwrap();
    studio.update(&col, &r.adapters.sources).unwrap();
    assert!(names(&studio).iter().any(|n| n == "Shy camera"));
    let reached = run_until(&mut studio, &clock, |s| s.picture_size(shy).is_some());
    assert!(reached, "the shy camera opened when shown");
    assert!(r.capture.live_buffers() > buffers);
    // Its warm-up is known once a picture came (ADR-0152 `warm_up_ms`).
    let reached = run_until(&mut studio, &clock, |s| s.warm_up(shy).is_some());
    assert!(reached, "no warm-up after the first picture");

    // Off air again, once the outgoing scene's transition ended: it closes; the warm
    // one stays.
    col.set_program(main, Some(live)).unwrap();
    studio.update(&col, &r.adapters.sources).unwrap();
    studio.end_transitions();
    studio.update(&col, &r.adapters.sources).unwrap();
    let running = names(&studio);
    assert!(!running.iter().any(|n| n == "Shy camera"), "{running:?}");
    assert!(running.iter().any(|n| n == "Warm camera"), "{running:?}");
    let reached = run_until(&mut studio, &clock, |_| r.capture.live_buffers() <= buffers);
    assert!(reached, "the shy camera is still open");
    assert_eq!(studio.picture_size(shy), None);
    assert!(
        studio.warm_up(shy).is_some(),
        "the last warm-up is kept while asleep"
    );
    let (_, errors) = studio.shutdown();
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn a_background_page_runs_hidden_while_placed_and_stops_when_it_no_longer_is_one() {
    // ADR-0149 decision 5, ADR-0152 decisions 4 and 7: `run: placed` keeps the page's
    // helper running, hidden, while its picture node is not scheduled; shown, the same
    // helper paints at full rate; back to the type's default, it stops.
    use std::sync::Arc;

    use crate::studio::fake_browser::FakeTree;
    use rbs_browser_ipc::control::Control;
    use rbs_core::media::video::Size;
    use rbs_scene::SceneCollection;
    use rbs_scene::activity::{Run, SourceActivity};
    use rbs_scene::model::{SceneScope, SettingValue};
    use rbs_sources::BrowserTree;
    use rbs_sources::types::keys;

    let Some(gpu) = gpu() else {
        return;
    };
    let r = rig();
    let mut col = SceneCollection::new();
    let (canvas, _) = col.add_canvas("Main", Size::new(W, H), FPS).unwrap();
    let (live, _) = col.add_scene("Live", SceneScope::Shared).unwrap();
    let (shelf, _) = col.add_scene("Shelf", SceneScope::Shared).unwrap();
    let mut settings = Settings::new();
    settings.insert(
        keys::URL.to_owned(),
        SettingValue::Text("https://example.com/".to_owned()),
    );
    settings.insert(keys::WIDTH.to_owned(), SettingValue::Int(64));
    settings.insert(keys::HEIGHT.to_owned(), SettingValue::Int(36));
    let (page, _) = col
        .add_source(
            "Page",
            NodeTypeId::new_static(types::BROWSER_SOURCE),
            settings,
        )
        .unwrap();
    let full = Layout::new([0.0, 0.0], [W as f32, H as f32]);
    col.add_item(shelf, ItemContent::Source(page), full, None)
        .unwrap();
    col.set_source_activity(page, SourceActivity::new(Some(Run::Placed), None, None))
        .unwrap();
    col.set_program(canvas, Some(live)).unwrap();

    let tree = FakeTree::new();
    let sent = || tree.sent.lock().unwrap().clone();

    let (engine, _clock) = engine_at_start();
    let mut studio = Studio::start_with_tree(
        engine,
        gpu,
        &col,
        &r.adapters.sources,
        &StudioSettings::new(canvas),
        Some(Arc::clone(&tree) as Arc<dyn BrowserTree>),
    )
    .unwrap();
    // Placed on a scene nothing shows: started by the studio, hidden.
    assert!(studio.browser_running(page));
    assert_eq!(tree.starts.load(Ordering::Relaxed), 1);
    assert_eq!(sent(), vec![Control::Shown(false)]);

    // On the program: the same helper, shown.
    let item = col
        .add_item(live, ItemContent::Source(page), full, None)
        .unwrap()
        .0;
    studio.update(&col, &r.adapters.sources).unwrap();
    assert!(studio.browser_running(page));
    assert_eq!(tree.starts.load(Ordering::Relaxed), 1);
    assert_eq!(sent(), vec![Control::Shown(false), Control::Shown(true)]);

    // Off the program again: the node leaves the schedule, the helper stays, hidden.
    col.remove_item(item).unwrap();
    studio.update(&col, &r.adapters.sources).unwrap();
    assert!(studio.browser_running(page));
    assert_eq!(tree.starts.load(Ordering::Relaxed), 1);
    assert_eq!(tree.stops.load(Ordering::Relaxed), 0);
    assert_eq!(sent().last(), Some(&Control::Shown(false)));

    // Back to the type's default (`run: shown`): nothing shows it, so it stops.
    col.set_source_activity(page, SourceActivity::default())
        .unwrap();
    studio.update(&col, &r.adapters.sources).unwrap();
    assert!(!studio.browser_running(page));
    assert_eq!(tree.stops.load(Ordering::Relaxed), 1);
    let (_, errors) = studio.shutdown();
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn a_camera_that_lingers_stays_open_off_screen_until_its_time_is_up() {
    // ADR-0152 phase 3: a `run: shown` camera with a 10 s linger keeps its session
    // after its scene goes off air, and the studio puts it to Standby once the engine
    // clock passes the end. The host's control loop asks `linger_due`/`linger_wait`.
    use std::time::Duration;

    use rbs_core::time::Clock;
    use rbs_scene::activity::{Run, SourceActivity};
    use rbs_scene::model::SceneScope;

    let Some(gpu) = gpu() else { return };
    let r = rig();
    let (mut col, main) = scene();
    let live = col.canvas(main).unwrap().program.unwrap();
    let (other, _) = col.add_scene("Other", SceneScope::Shared).unwrap();
    let (cam, _) = col
        .add_source(
            "Lingering camera",
            NodeTypeId::new_static(types::CAMERA_SOURCE),
            Settings::new(),
        )
        .unwrap();
    col.add_item(
        other,
        ItemContent::Source(cam),
        Layout::new([0.0, 0.0], [20.0, 11.0]),
        None,
    )
    .unwrap();
    col.set_source_activity(cam, SourceActivity::new(Some(Run::Shown), None, Some(10)))
        .unwrap();
    col.set_program(main, Some(other)).unwrap();
    let (engine, clock) = engine_at_start();
    let mut settings = StudioSettings::new(main);
    settings.audio = false;
    let mut studio =
        Studio::start(engine, gpu.clone(), &col, &r.adapters.sources, &settings).unwrap();
    let running = |s: &Studio| {
        s.sources()
            .into_iter()
            .any(|x| x.name == "Lingering camera")
    };
    let mut rec = OutputSettings::new("mem://main", ContainerId::Matroska);
    rec.audio = None;
    studio.start_output(&r.adapters, &rec).unwrap();
    let reached = run_until(&mut studio, &clock, |s| s.picture_size(cam).is_some());
    assert!(reached, "the camera opened on air");
    assert_eq!(
        studio.linger_wait(clock.now()),
        None,
        "nothing lingers on air"
    );

    // Off air: it lingers, still open.
    col.set_program(main, Some(live)).unwrap();
    studio.update(&col, &r.adapters.sources).unwrap();
    studio.end_transitions();
    studio.update(&col, &r.adapters.sources).unwrap();
    assert!(running(&studio));
    assert!(studio.is_lingering(cam));
    assert_eq!(
        studio.linger_wait(clock.now()),
        Some(Duration::from_secs(10))
    );
    assert!(!studio.linger_due(clock.now()));

    // A studio restart 4 s in hands the linger over: the new studio's clock is behind
    // the old one, and 6 s are left on it (ADR-0152 decision 8).
    clock.advance(Duration::from_secs(4));
    let handover = studio.scroll_handover();
    let (_, errors) = studio.shutdown();
    assert!(errors.is_empty(), "{errors:?}");
    let (engine, clock) = engine_at_start();
    settings.scroll_runs = Some(handover);
    let mut studio = Studio::start(engine, gpu, &col, &r.adapters.sources, &settings).unwrap();
    studio.start_output(&r.adapters, &rec).unwrap();
    assert!(studio.is_lingering(cam));
    assert!(running(&studio));
    assert_eq!(
        studio.linger_wait(clock.now()),
        Some(Duration::from_secs(6))
    );

    // Its time is up: the update the host makes puts it to Standby.
    clock.advance(Duration::from_secs(6));
    assert!(studio.linger_due(clock.now()));
    studio.update(&col, &r.adapters.sources).unwrap();
    assert!(!running(&studio));
    assert!(!studio.is_lingering(cam));
    assert_eq!(
        studio.linger_wait(clock.now()),
        None,
        "no wake is left armed"
    );
    let reached = run_until(&mut studio, &clock, |s| s.picture_size(cam).is_none());
    assert!(reached, "the camera closed after its linger");
    let (_, errors) = studio.shutdown();
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn a_continuing_scroll_keeps_its_run_while_its_source_waits_in_another_scene() {
    // ADR-0152 decision 6, phase 5: `on_return: continue` keeps the run while no shown
    // scene draws the item and its source is still placed; `restart` (the default)
    // ends it.
    use std::time::Duration;

    use rbs_core::media::ContainerId;
    use rbs_scene::activity::OnReturn;
    use rbs_scene::model::{SceneScope, Scroll, ScrollDirection};

    let Some(gpu) = gpu() else { return };
    let r = rig();
    let (mut col, canvas) = scene();
    let live = col.canvas(canvas).unwrap().program.unwrap();
    let (empty, _) = col.add_scene("Empty", SceneScope::Shared).unwrap();
    let cam_item = col.scene(live).unwrap().items[1].id;
    let cam = col.item(cam_item).unwrap().1.clone();
    let ticker = Scroll::new(ScrollDirection::Left, 20.0).with_on_return(OnReturn::Continue);
    col.set_item_layout(cam_item, None, cam.layout.with_scroll(Some(ticker)))
        .unwrap();
    let (engine, clock) = engine_at_start();
    let mut studio = Studio::start(
        engine,
        std::sync::Arc::clone(&gpu),
        &col,
        &r.adapters.sources,
        &StudioSettings::new(canvas),
    )
    .unwrap();
    let output = studio
        .start_output(
            &r.adapters,
            &OutputSettings::new("mem://scroll", ContainerId::Matroska),
        )
        .unwrap();
    studio.update(&col, &r.adapters.sources).unwrap();
    let key = *studio.scroll_runs().keys().next().unwrap();
    let run = *studio.scroll_runs().get(&key).unwrap();

    // Off air, still placed in "Live": the run is kept.
    col.set_program(canvas, Some(empty)).unwrap();
    clock.advance(Duration::from_millis(500));
    studio.update(&col, &r.adapters.sources).unwrap();
    studio.end_transitions();
    studio.update(&col, &r.adapters.sources).unwrap();
    assert_eq!(studio.scroll_runs().get(&key), Some(&run));
    // On air again: the same run, so the ticker is where it would be.
    col.set_program(canvas, Some(live)).unwrap();
    clock.advance(Duration::from_millis(500));
    studio.update(&col, &r.adapters.sources).unwrap();
    assert_eq!(studio.scroll_runs().get(&key), Some(&run));

    // With `restart` the run ends off air.
    let restart = cam
        .layout
        .with_scroll(Some(Scroll::new(ScrollDirection::Left, 20.0)));
    col.set_item_layout(cam_item, None, restart).unwrap();
    studio.update(&col, &r.adapters.sources).unwrap();
    col.set_program(canvas, Some(empty)).unwrap();
    studio.update(&col, &r.adapters.sources).unwrap();
    studio.end_transitions();
    studio.update(&col, &r.adapters.sources).unwrap();
    assert!(
        studio.scroll_runs().is_empty(),
        "{:?}",
        studio.scroll_runs()
    );
    studio.stop_output(output).unwrap();
    let (_, errors) = studio.shutdown();
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn a_source_grab_reads_one_frame_of_a_running_camera_and_never_opens_one() {
    // ADR-0176: the Region preview of a camera is one frame of the running source,
    // before its crops, at its own size; a camera in no shown scene is
    // not opened for it.
    let Some(gpu) = gpu() else { return };
    let r = rig();
    let (mut col, main) = scene();
    let cam = col
        .sources()
        .find(|s| s.type_id.as_str() == types::CAMERA_SOURCE)
        .map(|s| s.id)
        .unwrap();
    let (loose, _) = col
        .add_source(
            "Loose camera",
            NodeTypeId::new_static(types::CAMERA_SOURCE),
            Settings::new(),
        )
        .unwrap();
    let (engine, clock) = engine_at_start();
    let mut settings = StudioSettings::new(main);
    settings.audio = false;
    let mut studio = Studio::start(engine, gpu, &col, &r.adapters.sources, &settings).unwrap();
    let mut rec = OutputSettings::new("mem://main", ContainerId::Matroska);
    rec.audio = None;
    studio.start_output(&r.adapters, &rec).unwrap();
    let reached = run_until(&mut studio, &clock, |s| s.picture_size(cam).is_some());
    assert!(reached, "the camera opened");
    let size = studio.picture_size(cam).unwrap();

    // A camera in standby has no node: no grab, and it stays closed.
    let buffers = r.capture.live_buffers();
    assert!(
        studio
            .add_source_grab(&col, &r.adapters.sources, loose)
            .is_err()
    );
    assert_eq!(r.capture.live_buffers(), buffers);
    assert!(studio.pictures().is_empty());

    let (pid, slot) = studio
        .add_source_grab(&col, &r.adapters.sources, cam)
        .unwrap();
    let reached = run_until(&mut studio, &clock, |_| slot.is_ready());
    assert!(reached, "no frame came");
    let frame = slot.take().unwrap();
    assert_eq!(
        (frame.format().size.width, frame.format().size.height),
        size,
        "the frame is the picture's own size"
    );
    studio
        .remove_picture(&col, &r.adapters.sources, pid)
        .unwrap();
    assert!(studio.pictures().is_empty());
    assert_eq!(r.capture.live_buffers(), buffers);
    let (_, errors) = studio.shutdown();
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn a_shown_page_keeps_its_session_while_the_picture_rests() {
    // ADR-0223 decision 7: while no window shows the picture, a page a scene shows is
    // kept as a background page (hidden, session kept) instead of being stopped with
    // its picture node, also across a scene edit.
    use std::sync::Arc;

    use crate::studio::fake_browser::FakeTree;
    use rbs_browser_ipc::control::Control;
    use rbs_core::media::video::Size;
    use rbs_gpu::share::PreviewDesc;
    use rbs_scene::SceneCollection;
    use rbs_scene::model::{SceneScope, SettingValue};
    use rbs_sources::BrowserTree;
    use rbs_sources::types::keys;

    let Some(gpu) = gpu() else {
        return;
    };
    let r = rig();
    let mut col = SceneCollection::new();
    let (canvas, _) = col.add_canvas("Main", Size::new(W, H), FPS).unwrap();
    let (live, _) = col.add_scene("Live", SceneScope::Shared).unwrap();
    let mut page_settings = Settings::new();
    page_settings.insert(
        keys::URL.to_owned(),
        SettingValue::Text("https://example.com/".to_owned()),
    );
    page_settings.insert(keys::WIDTH.to_owned(), SettingValue::Int(64));
    page_settings.insert(keys::HEIGHT.to_owned(), SettingValue::Int(36));
    let (page, _) = col
        .add_source(
            "Page",
            NodeTypeId::new_static(types::BROWSER_SOURCE),
            page_settings,
        )
        .unwrap();
    let full = Layout::new([0.0, 0.0], [W as f32, H as f32]);
    col.add_item(live, ItemContent::Source(page), full, None)
        .unwrap();
    col.set_program(canvas, Some(live)).unwrap();

    let tree = FakeTree::new();
    let mut settings = StudioSettings::new(canvas);
    settings.audio = false;
    settings.preview = Some(PreviewDesc {
        width: 32,
        height: 18,
        surfaces: 3,
    });
    settings.picture_awake = false;
    let (engine, _clock) = engine_at_start();
    let mut studio = Studio::start_with_tree(
        engine,
        gpu,
        &col,
        &r.adapters.sources,
        &settings,
        Some(Arc::clone(&tree) as Arc<dyn BrowserTree>),
    )
    .unwrap();
    // On the program, resting: started by the studio as a background page.
    assert!(studio.browser_running(page));
    assert_eq!(tree.starts.load(Ordering::Relaxed), 1);
    assert_eq!(tree.stops.load(Ordering::Relaxed), 0);

    // A scene edit keeps the page and its session.
    studio.update(&col, &r.adapters.sources).unwrap();
    assert!(studio.browser_running(page));
    assert_eq!(tree.starts.load(Ordering::Relaxed), 1);
    assert_eq!(tree.stops.load(Ordering::Relaxed), 0);
    assert!(!tree.sent.lock().unwrap().contains(&Control::Shown(true)));
    let (_, errors) = studio.shutdown();
    assert!(errors.is_empty(), "{errors:?}");
}
