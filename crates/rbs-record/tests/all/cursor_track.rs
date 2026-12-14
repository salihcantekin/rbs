//! The studio's cursor track (ADR-0247 decision 6): it starts only with an input
//! monitor that reports the pointer, opens the cursor file beside the master with its
//! header, keeps the scheduled sources' mapping switches on while it records, and
//! lets them and the subscription go at stop. Skips without a GPU.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.
use crate::support::*;
use rbs_core::capability::{CapabilitySet, CapabilityValue};
use rbs_core::time::Timestamp;
use rbs_input::{EventMask, InputBackend, InputError, InputMonitor, InputSink, RunningInput, caps};
use rbs_record::{CursorTrackError, CursorTrackStart, Studio, StudioSettings};
use rbs_sources::types;

struct Backend;
struct Running;

impl RunningInput for Running {
    fn set_mask(&mut self, _: EventMask) {}
    fn stop(self: Box<Self>) {}
}

impl InputBackend for Backend {
    fn name(&self) -> &'static str {
        "scripted"
    }
    fn capabilities(&self) -> CapabilitySet {
        CapabilitySet::new()
            .with(caps::POINTER, CapabilityValue::Flag(true))
            .with(caps::BUTTONS, CapabilityValue::Flag(true))
    }
    fn start(&self, _: EventMask, _: InputSink) -> Result<Box<dyn RunningInput>, InputError> {
        Ok(Box::new(Running))
    }
}

#[test]
fn a_cursor_track_writes_its_header_and_holds_the_mapping_only_while_it_records() {
    let Some(gpu) = gpu() else { return };
    let monitor = InputMonitor::new(Box::new(Backend));
    let mut r = rig();
    r.adapters.sources.set_input(monitor.clone());
    let (col, canvas) = scene();
    let display = col
        .sources()
        .find(|s| s.type_id.as_str() == types::DISPLAY_SOURCE)
        .map(|s| s.id)
        .unwrap();
    let (engine, _clock) = engine_at_start();
    let mut studio = Studio::start(
        engine,
        gpu,
        &col,
        &r.adapters.sources,
        &StudioSettings::new(canvas),
    )
    .unwrap();
    assert!(
        !studio.pointer_mapping_on(display),
        "nothing asks for the mapping yet"
    );

    let dir = std::env::temp_dir().join(format!("rbs-cursor-studio-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let start = CursorTrackStart::new(dir.join("master.mp4"), Timestamp::ZERO, Some((1280, 720)));
    let name = studio
        .start_cursor_track(&r.adapters.sources, &start)
        .unwrap();
    assert_eq!(name, "master.cursor.jsonl");
    assert!(studio.cursor_track_running() && monitor.is_running());
    assert!(matches!(
        studio.start_cursor_track(&r.adapters.sources, &start),
        Err(CursorTrackError::Running)
    ));
    assert!(studio.stop_cursor_track());
    assert!(
        !studio.cursor_track_running() && !monitor.is_running(),
        "the subscription went"
    );
    assert!(!studio.pointer_mapping_on(display));
    let text = std::fs::read_to_string(dir.join(&name)).unwrap();
    let header = text.lines().next().unwrap();
    assert!(
        header.contains("\"kind\":\"rbs-cursor\"") && header.contains("[1280,720]"),
        "{header}"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn without_an_input_monitor_the_take_has_no_cursor_track() {
    let Some(gpu) = gpu() else { return };
    let r = rig();
    let (col, canvas) = scene();
    let (engine, _clock) = engine_at_start();
    let mut studio = Studio::start(
        engine,
        gpu,
        &col,
        &r.adapters.sources,
        &StudioSettings::new(canvas),
    )
    .unwrap();
    let start = CursorTrackStart::new(
        std::env::temp_dir().join("never.mp4"),
        Timestamp::ZERO,
        (2, 2),
    );
    let e = studio
        .start_cursor_track(&r.adapters.sources, &start)
        .unwrap_err();
    assert_eq!(e.skip_reason(), "input_unsupported");
    assert!(!studio.cursor_track_running());
    assert!(
        !std::env::temp_dir().join("never.cursor.jsonl").exists(),
        "no file without a track"
    );
}
