//! An audio file source in the studio (ADR-0277 decision 4): the playback card and the
//! Media ended trigger read its play state and cursor, so they follow the sound the
//! studio plays: the cursor moves while it plays, also after a seek, and the state is
//! `Ended` at the end of the file with Loop off.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::sync::Arc;
use std::time::Duration;

use rbs_core::media::ContainerId;
use rbs_core::time::{Clock, TestClock};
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

fn temp_song(name: &str) -> (RemoveDir, String) {
    let dir = std::env::temp_dir().join(format!(
        "rbs-record-audio-file-{name}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("song.mp3");
    std::fs::write(&file, b"not-decoded").unwrap();
    (RemoveDir(dir), file.to_string_lossy().into_owned())
}

fn cursor(studio: &Studio, song: SourceId) -> Duration {
    studio
        .media_control(song)
        .map_or(Duration::ZERO, |c| c.cursor())
}

fn play_state(studio: &Studio, song: SourceId) -> Option<MediaPlayState> {
    studio.media_control(song).map(|c| c.state())
}

/// Adds the song to `scene` (Loop off), registers the scripted sound-only adapter.
fn rig_with_song(name: &str) -> (Rig, RemoveDir, String) {
    let mut r = rig();
    r.adapters
        .sources
        .register_media(Arc::new(
            ScriptFactory::new(ScriptClip::music(2)).reusable_after_probe(),
        ))
        .unwrap();
    r.adapters.probe();
    let (dir, path) = temp_song(name);
    (r, dir, path)
}

fn add_song(col: &mut SceneCollection, scene: SceneId, path: &str) -> SourceId {
    let mut settings = Settings::new();
    settings.insert(keys::PATH.to_owned(), SettingValue::Text(path.to_owned()));
    settings.insert(keys::LOOP.to_owned(), SettingValue::Bool(false));
    let (song, _) = col
        .add_source(
            "Song",
            NodeTypeId::new_static(types::AUDIO_FILE_SOURCE),
            settings,
        )
        .unwrap();
    col.add_item(
        scene,
        ItemContent::Source(song),
        Layout::new([0.0, 0.0], [1.0, 1.0]),
        None,
    )
    .unwrap();
    song
}

/// Runs the studio for `ms` of the test clock.
fn run_for(studio: &mut Studio, clock: &TestClock, ms: u64) {
    let until = clock.now() + Duration::from_millis(ms);
    assert!(run_until(studio, clock, |_| clock.now() >= until));
}

#[test]
fn an_audio_file_cursor_follows_the_sound_and_ends() {
    let Some(gpu) = gpu() else { return };
    let (r, _dir, path) = rig_with_song("cursor");
    let (mut col, canvas) = scene();
    let (intro, _) = col.add_scene("Intro", SceneScope::Shared).unwrap();
    let song = add_song(&mut col, intro, &path);
    let (engine, clock) = engine_at_start();
    let mut studio = Studio::start(
        engine,
        gpu,
        &col,
        &r.adapters.sources,
        &StudioSettings::new(canvas),
    )
    .unwrap();
    studio
        .start_output(
            &r.adapters,
            &OutputSettings::new("mem://audio-file", ContainerId::Matroska),
        )
        .unwrap();
    // Loaded with the collection: it plays the first time its scene goes on air.
    col.set_program(canvas, Some(intro)).unwrap();
    let up = studio.update(&col, &r.adapters.sources).unwrap();
    assert!(up.failed.is_empty(), "{:?}", up.failed);
    assert!(run_until(&mut studio, &clock, |s| {
        play_state(s, song) == Some(MediaPlayState::Playing)
            && cursor(s, song) >= Duration::from_millis(300)
    }));
    let before = cursor(&studio, song);
    run_for(&mut studio, &clock, 200);
    let after = cursor(&studio, song);
    assert!(
        after >= before + Duration::from_millis(150),
        "{before:?} -> {after:?}"
    );

    // A seek while playing answers with its position and moves on from it.
    let control = studio.media_control(song).unwrap();
    control.seek(Duration::from_millis(500)).unwrap();
    assert_eq!(control.cursor(), Duration::from_millis(500));
    run_for(&mut studio, &clock, 500);
    let moved = cursor(&studio, song);
    assert!(
        moved >= Duration::from_millis(700) && moved <= Duration::from_millis(1_000),
        "{moved:?}"
    );
    assert_eq!(play_state(&studio, song), Some(MediaPlayState::Playing));

    // The end of the file with Loop off: Ended at the end, and it stays Ended.
    assert!(run_until(&mut studio, &clock, |s| {
        play_state(s, song) == Some(MediaPlayState::Ended)
    }));
    assert_eq!(cursor(&studio, song), Duration::from_secs(2));
    run_for(&mut studio, &clock, 1_000);
    assert_eq!(play_state(&studio, song), Some(MediaPlayState::Ended));
    assert_eq!(cursor(&studio, song), Duration::from_secs(2));
}

#[test]
fn an_audio_file_added_while_running_waits_then_plays_to_its_end() {
    let Some(gpu) = gpu() else { return };
    let (r, _dir, path) = rig_with_song("added");
    let (mut col, canvas) = scene();
    let live = col.canvas(canvas).unwrap().program.unwrap();
    let (engine, clock) = engine_at_start();
    let mut studio = Studio::start(
        engine,
        gpu,
        &col,
        &r.adapters.sources,
        &StudioSettings::new(canvas),
    )
    .unwrap();
    studio
        .start_output(
            &r.adapters,
            &OutputSettings::new("mem://audio-file-added", ContainerId::Matroska),
        )
        .unwrap();
    // Added on air while the studio runs: it waits at 0 for Play (owner, 2026-11-20).
    let song = add_song(&mut col, live, &path);
    let up = studio.update(&col, &r.adapters.sources).unwrap();
    assert!(up.failed.is_empty(), "{:?}", up.failed);
    assert!(run_until(&mut studio, &clock, |s| {
        play_state(s, song) == Some(MediaPlayState::Paused)
    }));
    assert_eq!(cursor(&studio, song), Duration::ZERO);
    studio.media_control(song).unwrap().play().unwrap();
    run_for(&mut studio, &clock, 400);
    // Muting and unmuting changes the document; the file keeps its place.
    col.set_source_muted(song, true).unwrap();
    studio.update(&col, &r.adapters.sources).unwrap();
    col.set_source_muted(song, false).unwrap();
    studio.update(&col, &r.adapters.sources).unwrap();
    let before = cursor(&studio, song);
    run_for(&mut studio, &clock, 300);
    let after = cursor(&studio, song);
    assert!(
        after >= before + Duration::from_millis(250),
        "{before:?} -> {after:?}"
    );
    assert!(run_until(&mut studio, &clock, |s| {
        play_state(s, song) == Some(MediaPlayState::Ended)
    }));
    // A seek from the end holds the new position, paused, until Play.
    let control = studio.media_control(song).unwrap();
    control.seek(Duration::from_millis(1_000)).unwrap();
    assert_eq!(control.cursor(), Duration::from_millis(1_000));
    assert!(run_until(&mut studio, &clock, |s| {
        play_state(s, song) == Some(MediaPlayState::Paused)
    }));
    studio.media_control(song).unwrap().play().unwrap();
    assert!(run_until(&mut studio, &clock, |s| {
        play_state(s, song) == Some(MediaPlayState::Ended)
    }));
    assert_eq!(cursor(&studio, song), Duration::from_secs(2));
}
