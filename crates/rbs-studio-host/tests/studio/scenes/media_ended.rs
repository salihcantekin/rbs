//! A media-ended automation rule end to end (ADR-0200 decision 13, protocol 1.157):
//! the `media.state` topic and the automation thread. In the scenes tests for their
//! media-capable studio.

use super::*;

/// A media-ended rule (ADR-0200 decision 13, protocol 1.157): a film on air plays to
/// its end, the control thread publishes `media.state` `ended` for it, and the
/// automation thread runs the rule's action. A scripted three-picture film; the
/// worker queues every picture and ends without the test clock moving.
#[test]
fn a_film_that_plays_to_its_end_runs_a_media_ended_rule() {
    use rbs_core::media::Size;
    use rbs_core::timing::FrameRate;
    use rbs_graph::node::NodeTypeId;
    use rbs_media_decode_test::{ScriptClip, ScriptFactory, ScriptFrame};
    use rbs_scene::model::{SceneScope, SettingValue, Settings};

    let dir = std::env::temp_dir().join(format!("rbs-media-ended-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("film.mov");
    // The scripted adapter does not read it.
    std::fs::write(&file, b"film").unwrap();
    let mut settings = Settings::new();
    settings.insert(
        "path".to_owned(),
        SettingValue::Text(file.display().to_string()),
    );
    let mut doc = rbs_scene::SceneCollection::default();
    let fps = FrameRate::new(30, 1).unwrap();
    let (main, _) = doc.add_canvas("Main", Size::new(1280, 720), fps).unwrap();
    let (scene, _) = doc.add_scene("Scene", SceneScope::Shared).unwrap();
    doc.set_program(main, Some(scene)).unwrap();
    let (film, _) = doc
        .add_source("Film", NodeTypeId::new("org.rbs.source.media"), settings)
        .unwrap();
    let step = Duration::from_millis(100);
    let mut clip = ScriptClip::silent_frames();
    clip.frames = (0..3)
        .map(|i| ScriptFrame::rgba(16, 9, step * i, step, 1))
        .collect();
    clip.duration = Some(step * 3);
    let factory = Arc::new(ScriptFactory::new(clip));
    let Some((_host, _updates, _api, mut c)) = start_with_media(Some(doc), Some(factory)) else {
        return;
    };
    ok(&c.call(
        "events.subscribe",
        json!({"topics": ["automation.changed", "media.state"]}),
    ));
    let saved = c.call(
        "automation.set",
        json!({"rule": {"name": "After the film", "trigger": {"type": "org.rbs.trigger.media-ended",
                        "params": {"source": film.get()}},
                        "actions": [{"method": "scene.add", "params": {"name": "After the film"}}]}}),
    );
    let rule = ok(&saved)["id"].as_u64().unwrap();
    // On air only now, so the film starts after the rule is on.
    ok(&c.call(
        "item.add",
        json!({"source": film.get(), "scene": scene.get()}),
    ));
    let ended = c.event("media.state", |d| d["state"] == "ended");
    assert_eq!(ended["params"]["object"], film.get(), "{ended}");
    assert_eq!(ended["params"]["data"]["source"], film.get(), "{ended}");
    c.event("automation.changed", |d| {
        d["rules"].as_array().is_some_and(|r| {
            r.iter()
                .any(|r| r["rule"]["id"] == rule && r["last_run_ms"].is_u64())
        })
    });
    let names = ok(&c.call("scene.list", json!({})))["data"]["scenes"].clone();
    assert!(
        names
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["name"] == "After the film"),
        "{names}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
