//! Bus filter chains (recording spec, "Bus filter chains"; ADR-0097 decision 6,
//! ADR-0092 decisions 2 and 6a): a chain on a bus changes only that bus, the master
//! chain feeds everything that hears `main`, a bus nobody reads runs nothing, a filter
//! keeps its node across reorders, an edit on air keeps the tracks of one recording on
//! one packet grid, and a device send runs its own instance. Reference adapters on a
//! `TestClock`; tests wait for block counts, never for a duration.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.
use std::collections::BTreeSet;

use crate::support::*;
use rbs_core::media::ContainerId;
use rbs_core::time::TestClock;
use rbs_graph::node::NodeTypeId;
use rbs_record::{AUDIO, DeviceSendTap, OutputSettings, Studio, StudioSettings};
use rbs_scene::SceneCollection;
use rbs_scene::model::{BusId, CanvasId, SettingValue, Settings};

fn gain(db: f64) -> (NodeTypeId, Settings) {
    let mut s = Settings::new();
    s.insert("gain".to_owned(), SettingValue::Float(db));
    (NodeTypeId::new_static(rbs_audio_filters::gain::GAIN), s)
}

fn start(r: &Rig, col: &SceneCollection, canvas: CanvasId) -> (Studio, TestClock) {
    let (engine, clock) = engine_at_start();
    let studio = Studio::start(
        engine,
        gpu().unwrap(),
        col,
        &r.adapters.sources,
        &StudioSettings::new(canvas),
    )
    .unwrap();
    (studio, clock)
}

fn wait(studio: &mut Studio, clock: &TestClock, n: u64) {
    let blocks = |s: &Studio| s.engine().worker_stats(AUDIO).unwrap().ticks();
    let t = blocks(studio);
    assert!(run_until(studio, clock, |s| blocks(s) >= t + n));
}

fn audio_only(url: &str, bus: Option<&str>) -> OutputSettings {
    let mut out = OutputSettings::new(url, ContainerId::Matroska);
    out.video = None;
    out.audio_bus = bus.map(str::to_owned);
    out
}

/// The microphone alone, sent to `main` and to a bus called Music.
fn mic_on_music() -> (SceneCollection, CanvasId, BusId) {
    let (mut col, canvas) = scene();
    let mic = col.sources().find(|s| s.name == "Microphone").unwrap().id;
    let (music, _) = col.add_bus(canvas, "Music").unwrap();
    col.set_send(canvas, mic, music, 1.0).unwrap();
    for other in col.sources().map(|s| s.id).collect::<Vec<_>>() {
        if other != mic {
            col.set_source_muted(other, true).unwrap();
        }
    }
    (col, canvas, music)
}

#[test]
fn a_gain_on_a_bus_changes_only_that_bus() {
    if gpu().is_none() {
        return;
    }
    let r = rig();
    let (mut col, canvas, music) = mic_on_music();
    let (mut studio, clock) = start(&r, &col, canvas);
    let music_meter = std::sync::Arc::clone(studio.bus_meter("Music").unwrap());
    let peaks = |studio: &mut Studio| {
        wait(studio, &clock, 5);
        let _ = music_meter.take();
        let _ = studio.master_meter().unwrap().take();
        wait(studio, &clock, 10);
        (
            music_meter.take().peak(0),
            studio.master_meter().unwrap().take().peak(0),
        )
    };
    let (music_before, main_before) = peaks(&mut studio);
    assert!(music_before > 0.0 && main_before > 0.0);
    assert_eq!(studio.bus_chain_len("Music"), 0);

    let (ty, settings) = gain(-30.0);
    col.add_bus_filter(canvas, music, ty, settings).unwrap();
    assert!(studio.set_mix(&col));
    assert_eq!(studio.bus_chain_len("Music"), 1);
    assert_eq!(studio.bus_chain_len("main"), 0);
    assert_eq!(
        studio.bus_latency("Music"),
        Some(0),
        "a gain adds no latency"
    );

    // The meter now reads the bus out, after the chain: Music is 30 dB down, `main`
    // is as it was.
    let (music_after, main_after) = peaks(&mut studio);
    assert!(
        music_after < music_before * 0.1,
        "{music_after} {music_before}"
    );
    assert!(main_after > main_before * 0.5, "{main_after} {main_before}");

    let (_, errors) = studio.shutdown();
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn the_master_chain_reaches_the_master_meter_and_a_stream_of_main() {
    if gpu().is_none() {
        return;
    }
    let r = rig();
    let (mut col, canvas, _) = mic_on_music();
    let (mut studio, clock) = start(&r, &col, canvas);
    studio
        .start_output(&r.adapters, &audio_only("mem://main", None))
        .unwrap();
    let master = |studio: &mut Studio| {
        wait(studio, &clock, 5);
        let _ = studio.master_meter().unwrap().take();
        wait(studio, &clock, 10);
        studio.master_meter().unwrap().take().peak(0)
    };
    let before = master(&mut studio);
    assert!(before > 0.0);

    let (ty, settings) = gain(-30.0);
    let (_, _) = col
        .add_bus_filter(canvas, BusId::MAIN, ty, settings)
        .unwrap();
    let (limiter, _) = col
        .add_bus_filter(
            canvas,
            BusId::MAIN,
            NodeTypeId::new_static(rbs_audio_filters::limiter::LIMITER),
            Settings::new(),
        )
        .unwrap();
    assert!(studio.set_mix(&col));
    assert_eq!(studio.bus_chain_len("main"), 2);
    assert!(studio.bus_out_scheduled("main"));
    // The limiter looks ahead 2 ms; nothing compensates it.
    assert_eq!(studio.bus_latency("main"), Some(2_000_000));
    assert!(
        studio.audio_filter_meter(limiter).is_some(),
        "a bus filter has a meter"
    );

    let after = master(&mut studio);
    assert!(after < before * 0.1, "{after} {before}");
    // The output of `main` keeps encoding through the chain.
    let packets = r.log.count(0);
    wait(&mut studio, &clock, 20);
    assert!(r.log.count(0) > packets);

    let (_, errors) = studio.shutdown();
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn a_bus_nobody_reads_runs_none_of_its_chain() {
    if gpu().is_none() {
        return;
    }
    let r = rig();
    let (mut col, canvas) = scene();
    // No source is sent to Spare, so no meter sink reads it.
    let (spare, _) = col.add_bus(canvas, "Spare").unwrap();
    let (ty, settings) = gain(-6.0);
    col.add_bus_filter(canvas, spare, ty, settings).unwrap();
    let (mut studio, clock) = start(&r, &col, canvas);
    wait(&mut studio, &clock, 5);
    assert_eq!(studio.bus_chain_len("Spare"), 1, "described, not scheduled");
    assert!(!studio.bus_out_scheduled("Spare"));

    // An output of Spare wakes its chain.
    studio
        .start_output(&r.adapters, &audio_only("mem://spare", Some("Spare")))
        .unwrap();
    assert!(studio.bus_out_scheduled("Spare"));

    let (_, errors) = studio.shutdown();
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn reordering_and_editing_keep_each_filter_node() {
    if gpu().is_none() {
        return;
    }
    let r = rig();
    let (mut col, canvas, music) = mic_on_music();
    let (ty, settings) = gain(-6.0);
    let (first, _) = col.add_bus_filter(canvas, music, ty, settings).unwrap();
    let (second, _) = col
        .add_bus_filter(
            canvas,
            music,
            NodeTypeId::new_static(rbs_audio_filters::limiter::LIMITER),
            Settings::new(),
        )
        .unwrap();
    let (mut studio, clock) = start(&r, &col, canvas);
    wait(&mut studio, &clock, 5);
    let nodes = |s: &Studio| {
        (
            s.bus_chain_node("Music", first).unwrap(),
            s.bus_chain_node("Music", second).unwrap(),
        )
    };
    let before = nodes(&studio);

    col.move_bus_filter(canvas, music, second, 0).unwrap();
    assert!(studio.set_mix(&col));
    assert_eq!(nodes(&studio), before, "a reorder only relinks");
    let (_, louder) = gain(-3.0);
    col.set_bus_filter_settings(canvas, music, first, louder)
        .unwrap();
    assert!(studio.set_mix(&col));
    assert_eq!(nodes(&studio), before, "values go through the sender");

    // Disabled: no node; enabled again: a new one.
    col.set_bus_filter_enabled(canvas, music, first, false)
        .unwrap();
    assert!(studio.set_mix(&col));
    assert!(studio.bus_chain_node("Music", first).is_none());
    assert_eq!(studio.bus_chain_len("Music"), 1);
    wait(&mut studio, &clock, 5);

    let (_, errors) = studio.shutdown();
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn a_filter_added_on_air_keeps_the_tracks_on_one_packet_grid() {
    if gpu().is_none() {
        return;
    }
    let r = rig();
    let (mut col, canvas, music) = mic_on_music();
    let (mut studio, clock) = start(&r, &col, canvas);
    let mut tracks = audio_only("mem://tracks", None);
    tracks.more_tracks = vec!["Music".to_owned()];
    studio.start_output(&r.adapters, &tracks).unwrap();
    wait(&mut studio, &clock, 20);

    // Added while recording: the Music track's bus out misses one block, which its
    // encoder's queue fills with silence at its time.
    let (ty, settings) = gain(-6.0);
    col.add_bus_filter(canvas, music, ty, settings).unwrap();
    assert!(studio.set_mix(&col));
    let before = r.log.count(1);
    let blocks = |s: &Studio| s.engine().worker_stats(AUDIO).unwrap().ticks();
    let t = blocks(&studio);
    assert!(run_until(&mut studio, &clock, |s| blocks(s) >= t + 30
        && r.log.count(1) >= before + 5));

    let (one, two) = (pts_of(&r.log, 0), pts_of(&r.log, 1));
    let n = one.len().min(two.len());
    assert!(
        n >= 10 && one.len().abs_diff(two.len()) <= 1,
        "{} {}",
        one.len(),
        two.len()
    );
    assert_eq!(one[..n], two[..n], "one grid, no gap on the edited track");

    let (_, errors) = studio.shutdown();
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn a_device_send_of_a_filtered_bus_runs_its_own_instance() {
    if gpu().is_none() {
        return;
    }
    let r = rig();
    let (mut col, canvas, _) = mic_on_music();
    let (ty, settings) = gain(-6.0);
    col.add_bus_filter(canvas, BusId::MAIN, ty, settings)
        .unwrap();
    let (mut studio, clock) = start(&r, &col, canvas);
    wait(&mut studio, &clock, 5);
    assert_eq!(studio.device_send_chain_len(0), 0, "no tap, no chain");

    assert!(studio.set_device_send_tap(
        0,
        Some(DeviceSendTap {
            bus: "main".to_owned(),
            feedback: BTreeSet::new(),
        })
    ));
    assert_eq!(studio.bus_chain_len("main"), 1);
    assert_eq!(studio.device_send_chain_len(0), 1, "its own instance");
    assert!(studio.set_device_send_tap(0, None));
    assert_eq!(studio.device_send_chain_len(0), 0);

    let (_, errors) = studio.shutdown();
    assert!(errors.is_empty(), "{errors:?}");
}
