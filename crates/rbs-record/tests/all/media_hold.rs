//! Which media files wait for Play (owner, 2026-11-20; ADR-0108 decision 10): a file
//! the studio loads with its collection plays the first time its scene goes on air
//! (an intro clip after launch), and a file added while the studio runs waits on its
//! first picture until Play.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::sync::Arc;

use rbs_core::media::ContainerId;
use rbs_graph::node::NodeTypeId;
use rbs_media_decode_test::{ScriptClip, ScriptFactory};
use rbs_nodes::MediaPlayState;
use rbs_record::{OutputSettings, Studio, StudioSettings};
use rbs_scene::SceneCollection;
use rbs_scene::model::{
    ItemContent, Layout, SceneId, SceneScope, SettingValue, Settings, SourceId,
};
use rbs_sources::types::{self, keys};

use crate::support::*;

struct RemoveDir(std::path::PathBuf);

impl Drop for RemoveDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp_clip(name: &str) -> (RemoveDir, String) {
    let dir = std::env::temp_dir().join(format!(
        "rbs-record-media-hold-{name}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("intro.mp4");
    std::fs::write(&file, b"not-decoded").unwrap();
    (RemoveDir(dir), file.to_string_lossy().into_owned())
}

/// Adds a media source (Loop off, the default return edge: restart) to `scene`.
fn add_clip(col: &mut SceneCollection, scene: SceneId, path: &str) -> SourceId {
    let mut settings = Settings::new();
    settings.insert(keys::PATH.to_owned(), SettingValue::Text(path.to_owned()));
    settings.insert(keys::LOOP.to_owned(), SettingValue::Bool(false));
    let (id, _) = col
        .add_source(
            "Intro video",
            NodeTypeId::new_static(types::MEDIA_SOURCE),
            settings,
        )
        .unwrap();
    col.add_item(
        scene,
        ItemContent::Source(id),
        Layout::new([0.0, 0.0], [W as f32, H as f32]),
        None,
    )
    .unwrap();
    id
}

fn wait_for_state(studio: &mut Studio, clip: SourceId, want: MediaPlayState) {
    // Hang guard only: the state is reached by the worker's events, never by time.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut last = None;
    while std::time::Instant::now() < deadline {
        let _ = studio.service();
        last = studio.media_control(clip).map(|c| c.state());
        if last == Some(want) {
            return;
        }
        std::thread::yield_now();
    }
    panic!("hang guard: the clip stayed {last:?}, wanted {want:?}");
}

fn start_recording(studio: &mut Studio, r: &Rig) {
    studio
        .start_output(
            &r.adapters,
            &OutputSettings::new("mem://media-hold", ContainerId::Matroska),
        )
        .unwrap();
}

fn rig_with_clips() -> Rig {
    let mut r = rig();
    r.adapters
        .sources
        .register_media(Arc::new(ScriptFactory::new(ScriptClip::silent_frames())))
        .unwrap();
    r.adapters.probe();
    r
}

#[test]
fn a_loaded_clip_plays_the_first_time_its_scene_goes_on_air() {
    // Salih's intro: the collection has an Intro scene with a clip set to restart when
    // shown. After launch the first switch to Intro plays it without a Play press.
    let Some(gpu) = gpu() else { return };
    let r = rig_with_clips();
    let (_dir, path) = temp_clip("loaded");
    let (mut col, canvas) = scene();
    let live = col.canvas(canvas).unwrap().program.unwrap();
    let (intro, _) = col.add_scene("Intro", SceneScope::Shared).unwrap();
    let clip = add_clip(&mut col, intro, &path);

    let (engine, _clock) = engine_at_start();
    let mut studio = Studio::start(
        engine,
        gpu,
        &col,
        &r.adapters.sources,
        &StudioSettings::new(canvas),
    )
    .unwrap();
    start_recording(&mut studio, &r);
    assert!(studio.media_control(clip).is_none(), "not shown yet");

    col.set_program(canvas, Some(intro)).unwrap();
    let up = studio.update(&col, &r.adapters.sources).unwrap();
    assert!(up.failed.is_empty(), "{:?}", up.failed);
    wait_for_state(&mut studio, clip, MediaPlayState::Playing);

    // Back to Live and to Intro again: it still restarts and plays.
    col.set_program(canvas, Some(live)).unwrap();
    studio.update(&col, &r.adapters.sources).unwrap();
    studio.end_transitions();
    studio.settle_transitions(&r.adapters.sources);
    col.set_program(canvas, Some(intro)).unwrap();
    studio.update(&col, &r.adapters.sources).unwrap();
    wait_for_state(&mut studio, clip, MediaPlayState::Playing);
}

#[test]
fn a_clip_added_while_running_waits_for_play() {
    // The owner's rule of 2026-11-20 stays: a file the user adds to the scene on air
    // shows its first picture and waits for Play.
    let Some(gpu) = gpu() else { return };
    let r = rig_with_clips();
    let (_dir, path) = temp_clip("added");
    let (mut col, canvas) = scene();
    let live = col.canvas(canvas).unwrap().program.unwrap();

    let (engine, _clock) = engine_at_start();
    let mut studio = Studio::start(
        engine,
        gpu,
        &col,
        &r.adapters.sources,
        &StudioSettings::new(canvas),
    )
    .unwrap();
    start_recording(&mut studio, &r);

    let clip = add_clip(&mut col, live, &path);
    let up = studio.update(&col, &r.adapters.sources).unwrap();
    assert!(up.failed.is_empty(), "{:?}", up.failed);
    wait_for_state(&mut studio, clip, MediaPlayState::Paused);

    studio.media_control(clip).unwrap().play().unwrap();
    wait_for_state(&mut studio, clip, MediaPlayState::Playing);
}
