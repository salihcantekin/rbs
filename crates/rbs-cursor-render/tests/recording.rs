//! Finding a recording's cursor layer in its manifest, loading the cursor file and
//! shapes, the finished layer's manifest entry and the owed-render search.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::path::PathBuf;

use rbs_core::timing::FrameRate;
use rbs_cursor_render::{JobError, LayerJob, Rendered, owed};
use rbs_manifest::{CURSOR_LAYER, FileTiming, ManifestFile, Pause, Picture, RecordingManifest};

const MS: u64 = 1_000_000;

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rbs-cursor-render-rec-{}-{name}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn manifest(cursor: Option<&str>) -> RecordingManifest {
    let mut m = RecordingManifest::new("2026-12-14T16:00:00.000Z", 5);
    let mut master = ManifestFile::listed("master", "take.mp4");
    master.cursor = cursor.map(str::to_owned);
    master.timing = Some(FileTiming {
        start_offset_ns: 40 * MS,
        duration_ns: 2_000 * MS,
        picture: Some(Picture {
            width: 1280,
            height: 720,
            frame_rate: FrameRate::FPS_30,
        }),
        sound: None,
    });
    m.files.push(master);
    m.pauses.push(Pause {
        at_file_ns: 1_000 * MS,
        from_ns: 1_000 * MS,
        to_ns: 1_500 * MS,
        join_error_ns: None,
    });
    m
}

/// A 1x1 opaque red PNG.
fn red_png() -> Vec<u8> {
    let mut out = Vec::new();
    let mut e = png::Encoder::new(&mut out, 1, 1);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    let mut w = e.write_header().unwrap();
    w.write_image_data(&[255, 0, 0, 255]).unwrap();
    w.finish().unwrap();
    out
}

#[test]
fn the_job_follows_the_master_and_its_pauses() {
    let dir = folder("job");
    let job = LayerJob::of(&dir, &manifest(Some("take.cursor.jsonl"))).unwrap();
    assert_eq!(job.master, "take.mp4");
    assert_eq!(job.cursor_file, dir.join("take.cursor.jsonl"));
    assert_eq!(job.shapes, dir.join("take.cursors"));
    assert_eq!(job.out, dir.join("take.cursor.mov"));
    assert_eq!(
        (job.size.width, job.size.height, job.size.frames),
        (1280, 720, 60)
    );
    assert_eq!(job.clock.master_ns(0), 40 * MS, "the master's offset");
    assert_eq!(job.clock.master_ns(960 * MS), 1_500 * MS, "after the pause");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_recording_without_a_usable_cursor_track_has_no_job() {
    let dir = folder("none");
    for m in [manifest(None), manifest(Some("../elsewhere.cursor.jsonl"))] {
        assert!(matches!(
            LayerJob::of(&dir, &m),
            Err(JobError::NoCursorTrack)
        ));
    }
    let mut no_timing = manifest(Some("take.cursor.jsonl"));
    no_timing.files[0].timing = None;
    assert!(matches!(
        LayerJob::of(&dir, &no_timing),
        Err(JobError::NoCursorTrack)
    ));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn shapes_load_from_the_folder_and_bad_names_fall_back() {
    let dir = folder("load");
    std::fs::create_dir_all(dir.join("take.cursors")).unwrap();
    std::fs::write(dir.join("take.cursors/s1.png"), red_png()).unwrap();
    std::fs::write(
        dir.join("take.cursor.jsonl"),
        concat!(
            "{\"kind\":\"rbs-cursor\",\"format\":1,\"canvas\":\"main\",\"size\":[1280,720],\"frame_duration\":\"1/30\"}\n",
            "{\"shape_def\":\"s1\",\"png\":\"s1.png\",\"size\":[1.0,1.0],\"hot\":[0.0,0.0],\"scale\":1.0,\"invert\":false}\n",
            "{\"shape_def\":\"s2\",\"png\":\"../secret.png\",\"size\":[1.0,1.0],\"hot\":[0.0,0.0],\"scale\":1.0,\"invert\":false}\n",
            "{\"shape\":\"s1\",\"t\":0}\n",
            "{\"t\":0,\"x\":10.0,\"y\":10.0,\"v\":true}\n",
        ),
    )
    .unwrap();
    let job = LayerJob::of(&dir, &manifest(Some("take.cursor.jsonl"))).unwrap();
    let layer = job.load(rbs_cursor_render::Style::default()).unwrap();
    assert_eq!(layer.size().frames, 60);
    assert_eq!(layer.shape_loaded(0), Some(true));
    assert_eq!(
        layer.shape_loaded(1),
        Some(false),
        "a name with a folder is not read"
    );

    std::fs::remove_file(dir.join("take.cursor.jsonl")).unwrap();
    assert!(matches!(
        job.load(rbs_cursor_render::Style::default()),
        Err(JobError::Io(_))
    ));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_finished_layer_is_listed_and_no_longer_owed() {
    let dir = folder("entry");
    let mut m = manifest(Some("take.cursor.jsonl"));
    assert!(owed(&m));
    assert!(!owed(&manifest(None)));
    let job = LayerJob::of(&dir, &m).unwrap();
    let entry = job.entry(&Rendered {
        frames: 60,
        samples: 60,
        pictures: 3,
        bytes: 100,
    });
    assert_eq!(entry.role, CURSOR_LAYER);
    assert_eq!(entry.file_name, "take.cursor.mov");
    assert_eq!(entry.of.as_deref(), Some("take.mp4"));
    let t = entry.timing.unwrap();
    assert_eq!((t.start_offset_ns, t.duration_ns), (40 * MS, 2_000 * MS));
    assert_eq!(t.picture, m.files[0].timing.unwrap().picture);
    m.files.push(job.entry(&Rendered {
        frames: 60,
        samples: 60,
        pictures: 3,
        bytes: 100,
    }));
    assert!(!owed(&m));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_paused_take_gets_the_master_frame_count() {
    // The master is 2 s of file time at 30 fps with a 500 ms pause inside (ADR-0124):
    // the paused span is not in the file, so the layer has the master's 60 frames and
    // its pictures follow the master time across the join (ADR-0259).
    let dir = folder("paused");
    let m = manifest(Some("take.cursor.jsonl"));
    assert_eq!(m.pauses.len(), 1);
    let job = LayerJob::of(&dir, &m).unwrap();
    assert_eq!(job.size.frames, 60);
    // The master starts 40 ms into the file; the join is at file time 1 s.
    assert_eq!(job.clock.master_ns(950 * MS), 990 * MS, "before the join");
    assert_eq!(
        job.clock.master_ns(960 * MS),
        1_500 * MS,
        "from the join on the pause is skipped"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}
