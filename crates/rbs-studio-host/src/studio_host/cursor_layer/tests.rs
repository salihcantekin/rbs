#![allow(clippy::unwrap_used)] // Tests fail by panicking.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use rbs_cursor_render::Control;

use super::{Gate, LayerOrder, keeps_manifest, render};

#[test]
fn the_gate_reports_progress_in_per_mille_and_stops_when_asked() {
    let gate = Gate::default();
    gate.progress(1, 4);
    assert_eq!(gate.per_mille.load(Ordering::Relaxed), 250);
    gate.progress(9, 0);
    assert_eq!(gate.per_mille.load(Ordering::Relaxed), 1000);
    assert!(gate.keep_going());
    gate.stop.store(true, Ordering::Release);
    assert!(!gate.keep_going());
}

#[test]
fn a_live_output_holds_the_render_until_it_ends() {
    let gate = Arc::new(Gate::default());
    gate.live.store(true, Ordering::Release);
    let worker = Arc::clone(&gate);
    let handle = std::thread::spawn(move || worker.keep_going());
    // The worker waits; ending the output lets it go on (no sleep for timing:
    // the join is the condition, its bound is the test runner's).
    gate.live.store(false, Ordering::Release);
    handle.thread().unpark();
    assert!(handle.join().unwrap_or(false));
}

const MS: u64 = 1_000_000;

/// A recording folder with a master, its cursor file and shapes, and a manifest
/// listing `extra` files besides the master.
fn take(name: &str, extra: Option<&str>) -> (LayerOrder, rbs_cursor_render::LayerJob) {
    use rbs_core::timing::FrameRate;
    use rbs_manifest::{FileTiming, ManifestFile, Picture, RecordingManifest};
    let dir = std::env::temp_dir().join(format!("rbs-host-layer-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("take.cursors")).unwrap();
    std::fs::write(
        dir.join("take.cursor.jsonl"),
        concat!(
            "{\"kind\":\"rbs-cursor\",\"format\":1,\"canvas\":\"main\",\"size\":[64,36],\"frame_duration\":\"1/30\"}\n",
            "{\"shape_def\":\"s1\",\"png\":\"s1.png\",\"size\":[1.0,1.0],\"hot\":[0.0,0.0],\"scale\":1.0,\"invert\":false}\n",
            "{\"shape\":\"s1\",\"t\":0}\n",
            "{\"t\":0,\"x\":4.0,\"y\":3.0,\"v\":true}\n",
        ),
    )
    .unwrap();
    std::fs::write(dir.join("take.cursors").join("s1.png"), b"png").unwrap();
    let mut m = RecordingManifest::new("2026-12-15T22:00:00.000Z", 5);
    let mut master = ManifestFile::listed("master", "take.mkv");
    master.cursor = Some("take.cursor.jsonl".into());
    master.timing = Some(FileTiming {
        start_offset_ns: 0,
        duration_ns: 100 * MS,
        picture: Some(Picture {
            width: 64,
            height: 36,
            frame_rate: FrameRate::FPS_30,
        }),
        sound: None,
    });
    m.files.push(master);
    if let Some(role) = extra {
        m.files.push(ManifestFile::listed(role, "cam.mkv"));
    }
    rbs_manifest::write(&dir, "take.rbs.toml", &m).unwrap();
    let job = rbs_cursor_render::LayerJob::of(&dir, &m).unwrap();
    let order = LayerOrder {
        dir,
        manifest_name: "take.rbs.toml".into(),
        manifest: m,
        project: None,
        pause_markers: false,
        size: 1.0,
    };
    (order, job)
}

fn made(
    _: &mut rbs_cursor_render::Layer,
    path: &std::path::Path,
    _: &Gate,
) -> Result<rbs_cursor_render::Rendered, rbs_cursor_render::RenderError> {
    std::fs::write(path, b"mov").unwrap();
    Ok(rbs_cursor_render::Rendered {
        frames: 3,
        samples: 3,
        pictures: 1,
        bytes: 3,
    })
}

#[test]
fn a_made_layer_leaves_only_the_two_videos() {
    let (order, job) = take("plain", None);
    render(&job, &order, made, &Gate::default()).unwrap();
    let left: Vec<String> = std::fs::read_dir(&order.dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(left, ["take.cursor.mov"], "the master is not written here");
    std::fs::remove_dir_all(&order.dir).unwrap();
}

#[test]
fn a_manifest_with_more_in_it_stays_without_the_cursor_key() {
    let (order, job) = take("iso", Some("video"));
    render(&job, &order, made, &Gate::default()).unwrap();
    assert!(!job.cursor_file.exists() && !job.shapes.exists());
    let text = std::fs::read_to_string(order.dir.join("take.rbs.toml")).unwrap();
    let m = rbs_manifest::RecordingManifest::from_toml(&text).unwrap();
    assert!(m.files.iter().all(|f| f.cursor.is_none()), "{text}");
    assert!(!rbs_cursor_render::owed(&m), "the layer is listed as made");
    std::fs::remove_dir_all(&order.dir).unwrap();
}

#[test]
fn a_layer_not_made_keeps_every_file() {
    let (order, job) = take("stopped", None);
    let stopped = |_: &mut rbs_cursor_render::Layer, _: &std::path::Path, _: &Gate| {
        Err(rbs_cursor_render::RenderError::Stopped)
    };
    assert!(render(&job, &order, stopped, &Gate::default()).is_err());
    assert!(job.cursor_file.exists() && job.shapes.exists());
    assert!(order.dir.join("take.rbs.toml").exists());
    std::fs::remove_dir_all(&order.dir).unwrap();
}

#[test]
fn an_editor_project_keeps_the_manifest_and_the_layer_alone_does_not() {
    let (order, _) = take("rules", None);
    assert!(!keeps_manifest(&order.manifest, false));
    assert!(keeps_manifest(&order.manifest, true));
    let mut with_layer = order.manifest.clone();
    with_layer.files.push(rbs_manifest::ManifestFile::listed(
        rbs_manifest::CURSOR_LAYER,
        "x.mov",
    ));
    assert!(!keeps_manifest(&with_layer, false));
    std::fs::remove_dir_all(&order.dir).unwrap();
}

#[test]
fn a_file_the_cursor_file_does_not_name_stays_with_its_folder() {
    let (order, job) = take("stray", None);
    std::fs::write(job.shapes.join("notes.txt"), b"mine").unwrap();
    render(&job, &order, made, &Gate::default()).unwrap();
    assert!(job.shapes.join("notes.txt").exists());
    assert!(!job.shapes.join("s1.png").exists() && !job.cursor_file.exists());
    std::fs::remove_dir_all(&order.dir).unwrap();
}

#[test]
fn a_failed_editor_project_still_clears_the_data_and_keeps_the_manifest() {
    let (mut order, job) = take("project", None);
    // The manifest is not complete, so the project cannot be written.
    order.project = Some(rbs_project::Format::Fcpxml);
    let answer = render(&job, &order, made, &Gate::default());
    assert!(answer.is_err(), "{answer:?}");
    assert!(!job.cursor_file.exists() && !job.shapes.exists());
    let text = std::fs::read_to_string(order.dir.join("take.rbs.toml")).unwrap();
    let m = rbs_manifest::RecordingManifest::from_toml(&text).unwrap();
    assert!(!rbs_cursor_render::owed(&m), "{text}");
    std::fs::remove_dir_all(&order.dir).unwrap();
}
