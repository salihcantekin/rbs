//! A media-ended automation rule end to end (ADR-0200 decision 13, protocol 1.163):
//! a film on air plays to its end while the main canvas records, the control thread
//! publishes `media.state` `ended` to the automation thread, and the rule's action
//! runs. A scripted three-picture film and a `TestClock` that moves per wait; no real
//! time is waited for, with a bound as a hang guard (ADR-0032). Needs a GPU adapter
//! (software is fine); skipped without one unless `RBS_REQUIRE_GPU` is set.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::sync::Arc;
use std::time::{Duration, Instant};

use rbs_api::Command as Call;
use rbs_api::request::{AutomationCommand, MediaSource, SetRule};
use rbs_capture_test::TestCaptureFactory;
use rbs_core::media::Size;
use rbs_core::time::TestClock;
use rbs_core::timing::FrameRate;
use rbs_graph::node::NodeTypeId;
use rbs_media_decode_test::{ScriptClip, ScriptFactory, ScriptFrame};
use rbs_scene::model::{ItemContent, Layout, SceneScope, SettingValue, Settings};
use rbs_studio_host::studio_host::{HostConfig, Update};
use serde_json::json;

/// Hang guard only.
const LIMIT: Duration = Duration::from_secs(20);

#[test]
fn a_film_that_plays_to_its_end_runs_a_media_ended_rule() {
    let Some(gpu) = crate::gpu() else { return };
    let dir = std::env::temp_dir().join(format!("rbs-media-ended-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("film.mov");
    // The scripted adapter does not read it.
    std::fs::write(&file, b"film").unwrap();
    let mut settings = Settings::new();
    settings.insert(
        "path".to_owned(),
        SettingValue::Text(file.display().to_string()),
    );
    // Loop is on by default; a looping film never ends.
    settings.insert("loop".to_owned(), SettingValue::Bool(false));
    let mut doc = rbs_scene::SceneCollection::default();
    let fps = FrameRate::new(30, 1).unwrap();
    let (main, _) = doc.add_canvas("Main", Size::new(1280, 720), fps).unwrap();
    let (scene, _) = doc.add_scene("Scene", SceneScope::Shared).unwrap();
    doc.set_program(main, Some(scene)).unwrap();
    let (film, _) = doc
        .add_source("Film", NodeTypeId::new("org.rbs.source.media"), settings)
        .unwrap();
    doc.add_item(
        scene,
        ItemContent::Source(film),
        Layout::new([0.0, 0.0], [1280.0, 720.0]),
        None,
    )
    .unwrap();
    let step = Duration::from_millis(100);
    let mut clip = ScriptClip::silent_frames();
    clip.frames = (0..3)
        .map(|i| ScriptFrame::rgba(16, 9, step * i, step, 1))
        .collect();
    clip.duration = Some(step * 3);
    let clock = TestClock::new();
    let mut config = HostConfig::desktop();
    config.collection = Some(doc);
    let (host, rx) = crate::record::spawn_host_input(
        gpu,
        &clock,
        config,
        (false, false),
        Arc::new(TestCaptureFactory::new()),
        None,
        Some(Arc::new(ScriptFactory::new(clip))),
    );
    let rule = json!({"name": "After the film",
        "trigger": {"type": "org.rbs.trigger.media-ended", "params": {"source": film.get()}},
        "actions": [{"method": "scene.add", "params": {"name": "After the film"}}]});
    host.send(crate::window_call(Call::Automation(
        AutomationCommand::Set(SetRule {
            rule: rule.as_object().unwrap().clone(),
        }),
    )));
    // A recording draws the program, so the film on air plays; a new file waits for
    // Play.
    crate::record_into(&host, dir.join("take.mkv"), Some(crate::record::WORKING));
    host.send(crate::window_call(Call::MediaPlay(MediaSource {
        source: film.get(),
    })));
    let deadline = Instant::now() + LIMIT;
    loop {
        assert!(
            Instant::now() < deadline,
            "the rule never ran after the film"
        );
        clock.advance(Duration::from_millis(33));
        match rx.recv_timeout(Duration::from_millis(10)) {
            Ok(Update::Scenes(list)) if list.scenes.iter().any(|s| s.name == "After the film") => {
                break;
            }
            Ok(Update::Failed(e)) => panic!("{e}"),
            _ => {}
        }
    }
    drop(host);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Salih's Mac test (2026-12-18): a film in its own scene, put on air by hand, and a
/// rule that switches back when it ends. The hand-made cut starts the manual hold.
#[test]
fn a_film_put_on_air_by_hand_switches_back_when_it_ends() {
    let Some(gpu) = crate::gpu() else { return };
    let dir = std::env::temp_dir().join(format!("rbs-media-ended-hand-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("film.mov");
    std::fs::write(&file, b"film").unwrap();
    let mut settings = Settings::new();
    settings.insert(
        "path".to_owned(),
        SettingValue::Text(file.display().to_string()),
    );
    settings.insert("loop".to_owned(), SettingValue::Bool(false));
    let mut doc = rbs_scene::SceneCollection::default();
    let fps = FrameRate::new(30, 1).unwrap();
    let (main, _) = doc.add_canvas("Main", Size::new(1280, 720), fps).unwrap();
    let (desk, _) = doc.add_scene("Desk", SceneScope::Shared).unwrap();
    let (intro, _) = doc.add_scene("Intro", SceneScope::Shared).unwrap();
    doc.set_program(main, Some(desk)).unwrap();
    let (film, _) = doc
        .add_source("Film", NodeTypeId::new("org.rbs.source.media"), settings)
        .unwrap();
    doc.add_item(
        intro,
        ItemContent::Source(film),
        Layout::new([0.0, 0.0], [1280.0, 720.0]),
        None,
    )
    .unwrap();
    let step = Duration::from_millis(100);
    let mut clip = ScriptClip::silent_frames();
    clip.frames = (0..3)
        .map(|i| ScriptFrame::rgba(16, 9, step * i, step, 1))
        .collect();
    clip.duration = Some(step * 3);
    let clock = TestClock::new();
    let mut config = HostConfig::desktop();
    config.collection = Some(doc);
    let (host, rx) = crate::record::spawn_host_input(
        gpu,
        &clock,
        config,
        (false, false),
        Arc::new(TestCaptureFactory::new()),
        None,
        Some(Arc::new(ScriptFactory::new(clip))),
    );
    let rule = json!({"name": "Back to the desk",
        "trigger": {"type": "org.rbs.trigger.media-ended", "params": {"source": film.get()}},
        "actions": [{"method": "scene.switch", "params": {"scene": desk.get()}}]});
    host.send(crate::window_call(Call::Automation(
        AutomationCommand::Set(SetRule {
            rule: rule.as_object().unwrap().clone(),
        }),
    )));
    crate::record_into(&host, dir.join("take.mkv"), Some(crate::record::WORKING));
    host.send(crate::window_call(Call::SceneSwitch(
        rbs_api::request::SwitchScene {
            scene: intro.get(),
            kind: None,
            kind_id: None,
            duration_ms: None,
        },
    )));
    host.send(crate::window_call(Call::MediaPlay(MediaSource {
        source: film.get(),
    })));
    let deadline = Instant::now() + LIMIT;
    let mut on_intro = false;
    loop {
        assert!(
            Instant::now() < deadline,
            "the rule never switched back after the film"
        );
        clock.advance(Duration::from_millis(33));
        match rx.recv_timeout(Duration::from_millis(10)) {
            Ok(Update::Scenes(list)) => {
                if list.program == intro {
                    on_intro = true;
                } else if on_intro && list.program == desk {
                    break;
                }
            }
            Ok(Update::Failed(e)) => panic!("{e}"),
            _ => {}
        }
    }
    drop(host);
    let _ = std::fs::remove_dir_all(&dir);
}
