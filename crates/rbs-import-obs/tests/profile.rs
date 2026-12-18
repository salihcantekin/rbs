//! Profile import (ADR-0131 decisions 4, 5 and 10): output facts per mode, the stream
//! key kept out of every printable form, and hotkeys as shortcuts. Fixtures are
//! hand-written for this repository. Set `UPDATE_GOLDEN=1` to rewrite a golden file,
//! then review the diff.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use rbs_graph::node::NodeTypeId;
use rbs_import_obs::discover::read_profile;
use rbs_import_obs::{
    Catalogue, ImportPlan, Lookup, LookupTarget, Mappers, Options, Outcome, plan,
};
use rbs_params::Field;
use rbs_ui::shortcut::Platform;

const SHOW: &str = include_str!("fixtures/show.json");

struct Every;

impl Catalogue for Every {
    fn has(&self, _: &NodeTypeId) -> bool {
        true
    }
    fn fields(&self, _: &NodeTypeId) -> Option<&'static [Field]> {
        None
    }
}

/// Knows nothing about files or devices; runs on Windows.
struct OnWindows;

impl Lookup for OnWindows {
    fn picture_size(&self, _: &Path) -> Option<(u32, u32)> {
        None
    }
    fn file_exists(&self, _: &Path) -> bool {
        false
    }
    fn targets(&self, _: &NodeTypeId) -> Vec<LookupTarget> {
        Vec::new()
    }
    fn platform(&self) -> Platform {
        Platform::Windows
    }
}

fn fixture(dir: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(dir)
}

fn run(dir: &str, options: &Options) -> ImportPlan {
    let files = read_profile(&fixture(dir)).unwrap();
    plan(
        SHOW.as_bytes(),
        Some(&files),
        &Mappers::builtin(),
        &Every,
        &OnWindows,
        options,
    )
    .unwrap()
}

fn summary(p: &ImportPlan) -> String {
    let mut s = String::new();
    let f = p.profile.as_ref().unwrap();
    writeln!(s, "profile {:?}", f.name).unwrap();
    writeln!(s, "{:#?}", f.output).unwrap();
    writeln!(s, "stream key {}", p.secrets.stream_key.is_some()).unwrap();
    for k in &p.shortcuts {
        writeln!(
            s,
            "shortcut {} {} from {}",
            k.command_for("C"),
            k.chord,
            k.obs_action
        )
        .unwrap();
    }
    writeln!(s, "profile and hotkey report").unwrap();
    for e in &p.report.entries {
        if matches!(e.area.as_str(), "profile" | "setting" | "hotkey") {
            writeln!(s, "- {e}").unwrap();
        }
    }
    s
}

fn golden(name: &str, actual: &str) {
    let path = fixture(name);
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path).unwrap_or_default();
    assert_eq!(
        expected, actual,
        "golden {name} differs; run with UPDATE_GOLDEN=1 and review the diff"
    );
}

#[test]
fn an_advanced_profile_imports_as_the_golden() {
    golden(
        "advanced.plan.txt",
        &summary(&run("advanced", &Options::default())),
    );
}

#[test]
fn a_simple_profile_imports_as_the_golden() {
    golden(
        "simple.plan.txt",
        &summary(&run("simple", &Options::default())),
    );
}

#[test]
fn credentials_appear_only_in_the_secrets() {
    let p = run("advanced", &Options::default());
    assert_eq!(
        p.secrets.stream_key.as_ref().map(|k| k.expose()),
        Some("live_SECRET-KEY-42")
    );
    let printed = format!("{p:?}\n{}", p.report);
    for secret in ["SECRET-KEY", "SECRET-PASSWORD", "\"me\""] {
        assert!(!printed.contains(secret), "{secret} in {printed}");
    }
}

#[test]
fn parts_left_out_are_not_in_the_plan_and_are_reported() {
    let options = Options {
        recording: false,
        stream_server: false,
        replay: false,
        audio_settings: false,
        hotkeys: false,
        ..Options::default()
    };
    let p = run("advanced", &options);
    let out = &p.profile.as_ref().unwrap().output;
    assert!(out.recording.is_none() && out.stream.is_none());
    assert!(out.replay.is_none() && out.audio.is_none());
    assert!(p.secrets.stream_key.is_none());
    assert!(p.shortcuts.is_empty());
    assert!(p.report.with_outcome(Outcome::NotChosen).count() >= 6);

    let key_only_off = Options {
        stream_key: false,
        ..Options::default()
    };
    let p = run("advanced", &key_only_off);
    assert!(p.secrets.stream_key.is_none());
    assert!(p.profile.unwrap().output.stream.unwrap().server.is_some());
}

/// ADR-0170 decision 14: OBS track 1 is `main`, every other track an output uses is a
/// bus named after the track, and each source's track bits become its sends.
#[test]
fn obs_tracks_become_buses_and_each_source_sends_to_its_tracks() {
    let ini = std::fs::read_to_string(fixture("advanced/basic.ini"))
        .unwrap()
        .replace(
            "RecTracks=3",
            "RecTracks=7\nTrack2Name=Voice\nTrack3Name=main",
        )
        .replace("TrackIndex=1", "TrackIndex=2");
    // Desktop Audio on tracks 3 and 4 (off track 1), Mic/Aux on tracks 1 and 2.
    let show = SHOW
        .replacen("\"mixers\": 255", "\"mixers\": 12", 1)
        .replacen("\"mixers\": 255", "\"mixers\": 3", 1);
    let p = plan(
        show.as_bytes(),
        Some(&rbs_import_obs::ProfileFiles::from_ini(ini)),
        &Mappers::builtin(),
        &Every,
        &OnWindows,
        &Options::default(),
    )
    .unwrap();
    let out = &p.profile.as_ref().unwrap().output;
    assert_eq!(out.tracks.recording, vec![1, 2, 3]);
    assert_eq!(
        out.recording.as_ref().unwrap().audio_tracks,
        vec!["main", "Voice", "main 2"],
        "an OBS track named like main is renamed"
    );
    assert_eq!(
        out.stream.as_ref().unwrap().audio_bus.as_deref(),
        Some("Voice")
    );

    let c = &p.collection;
    let canvas = c.canvases().next().unwrap();
    let names: Vec<&str> = canvas.buses.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(names, ["Voice", "main 2"], "track 4 is used by no output");
    let bus = |name: &str| canvas.buses.iter().find(|b| b.name == name).unwrap().id;
    let source = |name: &str| c.sources().find(|s| s.name == name).unwrap().id;
    let desktop = &canvas.sends[&source("Desktop Audio")];
    assert_eq!(desktop.level(rbs_scene::model::BusId::MAIN), 0.0);
    assert_eq!(desktop.level(bus("main 2")), 1.0);
    assert_eq!(desktop.level(bus("Voice")), 0.0);
    let mic = &canvas.sends[&source("Mic/Aux")];
    assert_eq!(mic.level(rbs_scene::model::BusId::MAIN), 1.0);
    assert_eq!(mic.level(bus("Voice")), 1.0);
    assert_eq!(mic.level(bus("main 2")), 0.0);
    let report = p.report.to_string();
    assert!(!report.contains("one track"), "{report}");
}

#[test]
fn without_a_profile_track_one_is_still_main() {
    let show = SHOW.replacen("\"mixers\": 255", "\"mixers\": 2", 1);
    let p = plan(
        show.as_bytes(),
        None,
        &Mappers::builtin(),
        &Every,
        &OnWindows,
        &Options::default(),
    )
    .unwrap();
    let canvas = p.collection.canvases().next().unwrap();
    assert!(canvas.buses.is_empty());
    let desktop = p
        .collection
        .sources()
        .find(|s| s.name == "Desktop Audio")
        .unwrap()
        .id;
    assert_eq!(
        canvas.sends[&desktop].level(rbs_scene::model::BusId::MAIN),
        0.0
    );
}
