#![allow(clippy::unwrap_used)] // Tests fail by panicking.

use std::path::{Path, PathBuf};

use rbs_core::timing::FrameRate;
use rbs_manifest::{CURSOR_LAYER, FileTiming, ManifestFile, Picture, RecordingManifest};

use super::{existing_project, owed_in};

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rbs-owed-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A take `stem` in `dir` with its manifest `manifest`; `cursor_file` writes the
/// cursor file the master names, `layer` lists a made layer.
fn take(dir: &Path, manifest: &str, stem: &str, cursor_file: bool, layer: bool) {
    let cursor = format!("{stem}.cursor.jsonl");
    if cursor_file {
        std::fs::write(dir.join(&cursor), b"").unwrap();
    }
    let mut m = RecordingManifest::new("2026-12-18T10:00:00.000Z", 5);
    let mut master = ManifestFile::listed("master", &format!("{stem}.mkv"));
    master.cursor = Some(cursor);
    master.timing = Some(FileTiming {
        start_offset_ns: 0,
        duration_ns: 1_000_000_000,
        picture: Some(Picture {
            width: 64,
            height: 36,
            frame_rate: FrameRate::FPS_30,
        }),
        sound: None,
    });
    let master_name = master.file_name.clone();
    m.files.push(master);
    if layer {
        let mut l = ManifestFile::listed(CURSOR_LAYER, &format!("{stem}.cursor.mov"));
        l.of = Some(master_name);
        m.files.push(l);
    }
    rbs_manifest::write(dir, manifest, &m).unwrap();
}

#[test]
fn owed_layers_are_found_by_the_names_render_cursor_takes() {
    let dir = folder("found");
    // A plain take, owed: named by its manifest.
    take(&dir, "a.rbs.toml", "a", true, false);
    // A take folder, owed: named by the folder.
    let own = dir.join("b");
    std::fs::create_dir_all(&own).unwrap();
    take(&own, "recording.rbs.toml", "b", true, false);
    // Its layer is made: not owed.
    take(&dir, "c.rbs.toml", "c", true, true);
    // Its cursor data is gone: nothing to make it from.
    take(&dir, "d.rbs.toml", "d", false, false);
    // Not a manifest.
    std::fs::write(dir.join("e.mkv"), b"").unwrap();
    let mut names: Vec<String> = owed_in(&dir, 30).into_iter().map(|(n, _)| n).collect();
    names.sort();
    assert_eq!(names, ["a.rbs.toml", "b"]);
    let found = owed_in(&dir, 30);
    let b = found.iter().find(|(n, _)| n == "b").unwrap();
    assert_eq!(b.1, own.join("b.cursor.mov"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_search_reads_no_more_than_its_limit_and_a_missing_folder_finds_nothing() {
    let dir = folder("limit");
    for i in 0..4 {
        take(
            &dir,
            &format!("t{i}.rbs.toml"),
            &format!("t{i}"),
            true,
            false,
        );
    }
    assert_eq!(owed_in(&dir, 2).len(), 2);
    assert_eq!(owed_in(&dir, 30).len(), 4);
    assert!(owed_in(&dir.join("none"), 30).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_owed_layer_writes_the_project_format_the_take_already_has() {
    let dir = folder("project");
    assert_eq!(existing_project(&dir, "a.rbs.toml"), None);
    std::fs::write(dir.join("a.xml"), b"").unwrap();
    assert_eq!(
        existing_project(&dir, "a.rbs.toml"),
        Some(rbs_project::Format::Xmeml)
    );
    // A take folder's project is named after the folder.
    let own = dir.join("b");
    std::fs::create_dir_all(&own).unwrap();
    std::fs::write(own.join("b.fcpxml"), b"").unwrap();
    assert_eq!(
        existing_project(&own, "recording.rbs.toml"),
        Some(rbs_project::Format::Fcpxml)
    );
    let _ = std::fs::remove_dir_all(&dir);
}
