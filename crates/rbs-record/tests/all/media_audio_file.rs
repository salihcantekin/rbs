//! An audio file source in the studio (ADR-0277 decision 4): the playback card and the
//! Media ended trigger read its play state and cursor, so they follow the sound the
//! studio plays: the cursor moves while it plays, also after a seek, and the state is
//! `Ended` at the end of the file with Loop off.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::sync::Arc;
use std::time::Duration;

use rbs_core::media::ContainerId;
use rbs_core::time::Clock;
use rbs_graph::node::NodeTypeId;
use rbs_media_decode_test::{ScriptClip, ScriptFactory};
use rbs_nodes::MediaPlayState;
use rbs_record::{OutputSettings, Studio, StudioSettings};
use rbs_scene::model::{ItemContent, Layout, SceneScope, SettingValue, Settings, SourceId};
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
    studio.media_control(song).map_or(Duration::ZERO, |c| c.cursor())
}

fn play_state(studio: &Studio, song: SourceId) -> Option<MediaPlayState> {
    studio.media_control(song).map(|c| c.state())
}

#[test]
fn an_audio_file_cursor_follows_the_sound_and_ends() {
    let Some(gpu) = gpu() else { return };
    let mut r = rig();
    r.adapters
        .sources
        .register_media(Arc::new(ScriptFactory::new(ScriptClip::music(2)).reusable_after_probe().with_sound_chunk_frames(std::env::var("CHUNK").map_or(1024, |v| v.parse().unwrap()))))
        .unwrap();
    r.adapters.probe();
    let (_dir, path) = temp_song("cursor");
    let (mut col, canvas) = scene();
    let (intro, _) = col.add_scene("Intro", SceneScope::Shared).unwrap();
    let mut settings = Settings::new();
    settings.insert(keys::PATH.to_owned(), SettingValue::Text(path));
    settings.insert(keys::LOOP.to_owned(), SettingValue::Bool(false));
    let (song, _) = col
        .add_source(
            "Song",
            NodeTypeId::new_static(types::AUDIO_FILE_SOURCE),
            settings,
        )
        .unwrap();
    col.add_item(
        intro,
        ItemContent::Source(song),
        Layout::new([0.0, 0.0], [1.0, 1.0]),
        None,
    )
    .unwrap();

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
    if std::env::var("MUTE").is_ok() {
        col.set_source_muted(song, true).unwrap();
        studio.update(&col, &r.adapters.sources).unwrap();
        let tm = clock.now();
        assert!(run_until(&mut studio, &clock, |_| clock.now() >= tm + Duration::from_millis(100)));
        col.set_source_muted(song, false).unwrap();
        studio.update(&col, &r.adapters.sources).unwrap();
        eprintln!("after mute {:?} {:?}", cursor(&studio, song), play_state(&studio, song));
    }
    let before = cursor(&studio, song);
    let t0 = clock.now();
    assert!(run_until(&mut studio, &clock, |_| clock.now() >= t0 + Duration::from_millis(200)));
    let after = cursor(&studio, song);
    eprintln!("before {before:?} after {after:?}");
    assert!(after >= before + Duration::from_millis(150), "{before:?} -> {after:?}");

    // A seek while playing: the cursor moves on from the new position.
    studio
        .media_control(song)
        .unwrap()
        .seek(Duration::from_millis(500))
        .unwrap();
    let t1 = clock.now();
    assert!(run_until(&mut studio, &clock, |_| clock.now() >= t1 + Duration::from_millis(500)));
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
    let t2 = clock.now();
    assert!(run_until(&mut studio, &clock, |_| clock.now() >= t2 + Duration::from_secs(1)));
    assert_eq!(play_state(&studio, song), Some(MediaPlayState::Ended));
    assert_eq!(cursor(&studio, song), Duration::from_secs(2));
}

#[test]
fn an_audio_file_added_while_running_plays_and_ends_after_play() {
    let Some(gpu) = gpu() else { return };
    let mut r = rig();
    r.adapters
        .sources
        .register_media(Arc::new(ScriptFactory::new(ScriptClip::music(2)).reusable_after_probe().with_sound_chunk_frames(std::env::var("CHUNK").map_or(1024, |v| v.parse().unwrap()))))
        .unwrap();
    r.adapters.probe();
    let (_dir, path) = temp_song("added");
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
    let mut settings = Settings::new();
    settings.insert(keys::PATH.to_owned(), SettingValue::Text(path));
    settings.insert(keys::LOOP.to_owned(), SettingValue::Bool(false));
    let (song, _) = col
        .add_source(
            "Song",
            NodeTypeId::new_static(types::AUDIO_FILE_SOURCE),
            settings,
        )
        .unwrap();
    col.add_item(
        live,
        ItemContent::Source(song),
        Layout::new([0.0, 0.0], [1.0, 1.0]),
        None,
    )
    .unwrap();
    let up = studio.update(&col, &r.adapters.sources).unwrap();
    assert!(up.failed.is_empty(), "{:?}", up.failed);
    assert!(run_until(&mut studio, &clock, |s| {
        play_state(s, song) == Some(MediaPlayState::Paused)
    }));
    studio.media_control(song).unwrap().play().unwrap();
    let step = |studio: &mut Studio, ms: u64| {
        let t = clock.now();
        assert!(run_until(studio, &clock, |_| clock.now() >= t + Duration::from_millis(ms)));
        eprintln!("+{ms}: {:?} {:?}", cursor(studio, song), play_state(studio, song));
    };
    for _ in 0..4 { step(&mut studio, 100); }
    col.set_source_muted(song, true).unwrap();
    studio.update(&col, &r.adapters.sources).unwrap();
    col.set_source_muted(song, false).unwrap();
    studio.update(&col, &r.adapters.sources).unwrap();
    for _ in 0..3 { step(&mut studio, 100); }
    studio.media_control(song).unwrap().seek(Duration::from_millis(1_500)).unwrap();
    eprintln!("seek answer {:?}", cursor(&studio, song));
    for _ in 0..3 { step(&mut studio, 100); }
    studio.media_control(song).unwrap().seek(Duration::from_millis(1_200)).unwrap();
    eprintln!("seek answer {:?}", cursor(&studio, song));
    for _ in 0..12 { step(&mut studio, 100); }
    assert!(run_until(&mut studio, &clock, |s| {
        cursor(s, song) >= Duration::from_millis(400)
    }));
    eprintln!("state after play {:?}", play_state(&studio, song));
    studio
        .media_control(song)
        .unwrap()
        .seek(Duration::from_millis(1_000))
        .unwrap();
    let t1 = clock.now();
    assert!(run_until(&mut studio, &clock, |_| clock.now() >= t1 + Duration::from_millis(500)));
    let moved = cursor(&studio, song);
    eprintln!("after seek {moved:?} {:?}", play_state(&studio, song));
    assert!(moved >= Duration::from_millis(1_200), "{moved:?}");
    assert!(run_until(&mut studio, &clock, |s| {
        play_state(s, song) == Some(MediaPlayState::Ended)
    }));
    let t2 = clock.now();
    assert!(run_until(&mut studio, &clock, |_| clock.now() >= t2 + Duration::from_secs(1)));
    assert_eq!(play_state(&studio, song), Some(MediaPlayState::Ended));
}

/// Scratch: the device sequence in real time on a wall clock.
#[test]
#[ignore = "slow: scratch, real time"]
fn zz_real_time_device_sequence() {
    use rbs_engine::{Engine, EngineConfig};
    let Some(gpu) = gpu() else { return };
    let mut r = rig();
    r.adapters
        .sources
        .register_media(Arc::new(
            ScriptFactory::new(ScriptClip::music(8))
                .opens_in_background()
                .reusable_after_probe()
                .with_sound_chunk_frames(4096),
        ))
        .unwrap();
    r.adapters.probe();
    let (_dir, path) = temp_song("rt");
    let (mut col, canvas) = scene();
    let live = col.canvas(canvas).unwrap().program.unwrap();
    let clock: Arc<dyn rbs_core::time::Clock> = Arc::new(rbs_core::time::MonotonicClock::new());
    let engine = Engine::with_clock(clock.clone(), EngineConfig::default());
    let mut studio = Studio::start(engine, gpu, &col, &r.adapters.sources, &StudioSettings::new(canvas)).unwrap();
    studio
        .start_output(&r.adapters, &OutputSettings::new("mem://rt", ContainerId::Matroska))
        .unwrap();
    let mut settings = Settings::new();
    settings.insert(keys::PATH.to_owned(), SettingValue::Text(path));
    let (song, _) = col
        .add_source("Song", NodeTypeId::new_static(types::AUDIO_FILE_SOURCE), settings)
        .unwrap();
    col.add_item(live, ItemContent::Source(song), Layout::new([0.0, 0.0], [1.0, 1.0]), None)
        .unwrap();
    studio.update(&col, &r.adapters.sources).unwrap();
    let start = std::time::Instant::now();
    let mut sleep = |studio: &mut Studio, ms: u64, label: &str| {
        let until = std::time::Instant::now() + Duration::from_millis(ms);
        while std::time::Instant::now() < until {
            let _ = studio.service();
            std::thread::sleep(Duration::from_millis(5));
        }
        eprintln!("t={} {label}: {:?} {:?}", start.elapsed().as_millis(), play_state(studio, song), cursor(studio, song));
    };
    sleep(&mut studio, 500, "added");
    studio.media_control(song).unwrap().play().unwrap();
    eprintln!("play answer {:?}", cursor(&studio, song));
    for _ in 0..4 { sleep(&mut studio, 1000, "playing"); }
    col.set_source_muted(song, true).unwrap();
    studio.update(&col, &r.adapters.sources).unwrap();
    col.set_source_muted(song, false).unwrap();
    studio.update(&col, &r.adapters.sources).unwrap();
    studio.media_control(song).unwrap().seek(Duration::from_millis(7_500)).unwrap();
    eprintln!("seek 7500 answer {:?}", cursor(&studio, song));
    sleep(&mut studio, 1500, "after seek");
    studio.media_control(song).unwrap().seek(Duration::from_millis(6_000)).unwrap();
    eprintln!("seek 6000 answer {:?}", cursor(&studio, song));
    for _ in 0..5 { sleep(&mut studio, 1000, "after seek"); }
    let mut s = col.source(song).unwrap().settings.clone();
    s.insert(keys::LOOP.to_owned(), SettingValue::Bool(false));
    col.set_source_settings(song, s).unwrap();
    studio.update(&col, &r.adapters.sources).unwrap();
    studio.media_control(song).unwrap().seek(Duration::from_millis(7_000)).unwrap();
    eprintln!("loop off, seek 7000 answer {:?}", cursor(&studio, song));
    for _ in 0..4 { sleep(&mut studio, 700, "to end"); }
}

