//! The studio's device sends (ADR-0246; spec `recording.md`, "Device sends"): nothing of
//! a send exists until the host sets its tap and starts it, it plays its tap's pin
//! into a device output, a bus the canvas does not have is refused, a device that
//! cannot start is reported without stopping the studio, and stopping it hands the
//! device back. Reference adapters on a `TestClock`; tests wait for counts, never for a
//! duration.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.
use std::collections::BTreeSet;

use crate::support::*;
use rbs_audio::OutputMix;
use rbs_audio_io::{AudioBackend, EndpointId, OutputRequest};
use rbs_audio_io_test::OUTPUT;
use rbs_record::{DeviceSendTap, RecordError, Studio, StudioSettings};
use rbs_scene::model::{LeftOut, SourceId};

fn send_frames(studio: &Studio, tap: usize) -> u64 {
    studio
        .device_send(tap)
        .map_or(0, |m| m.stats.read().frames_out)
}

fn main_tap(feedback: BTreeSet<SourceId>) -> Option<DeviceSendTap> {
    Some(DeviceSendTap {
        bus: "main".to_owned(),
        feedback,
    })
}

#[test]
fn a_device_send_plays_its_tap_and_hands_the_device_back() {
    let Some(gpu) = gpu() else { return };
    let r = rig();
    let (mut col, canvas) = scene();
    let mic = col.sources().find(|s| s.name == "Microphone").unwrap().id;
    let (engine, clock) = engine_at_start();
    let mut studio = Studio::start(
        engine,
        gpu,
        &col,
        &r.adapters.sources,
        &StudioSettings::new(canvas),
    )
    .unwrap();
    assert!(run_until(&mut studio, &clock, |s| !s.sources().is_empty()));
    assert!(studio.can_send());

    // Nothing is set: nothing plays and nothing can start.
    assert!(studio.device_send(0).is_none());
    assert!(!studio.stop_device_send(0));
    assert!(!studio.set_device_send_volume(0, 0.5));
    let output = || {
        r.audio
            .open_output(&OutputRequest::new(EndpointId::new(OUTPUT)))
            .unwrap()
    };
    assert!(matches!(
        studio.start_device_send(0, output(), 1.0, OutputMix::Stereo),
        Err(RecordError::NotBound("device send"))
    ));
    // A bus the canvas does not have is refused, never played as `main`.
    assert!(!studio.set_device_send_tap(
        0,
        Some(DeviceSendTap {
            bus: "Chat".to_owned(),
            feedback: BTreeSet::new(),
        })
    ));
    assert!(!studio.set_device_send_tap(2, main_tap(BTreeSet::new())));

    // Send 1 plays `main` without the microphone.
    col.set_left_out(canvas, mic, LeftOut::of([1]).unwrap())
        .unwrap();
    studio.set_mix(&col);
    assert!(studio.set_device_send_tap(0, main_tap(BTreeSet::new())));
    let streams = r.audio.active_streams();
    studio
        .start_device_send(0, output(), 0.8, OutputMix::Mono)
        .unwrap();
    assert!(matches!(
        studio.start_device_send(0, output(), 1.0, OutputMix::Stereo),
        Err(RecordError::DeviceSendPlaying)
    ));
    let state = studio.device_send(0).unwrap();
    assert_eq!(state.failure, None);
    assert!(state.latency > StudioSettings::new(canvas).audio_graph.latency);
    let audio = std::sync::Arc::clone(&r.audio);
    assert!(run_until(&mut studio, &clock, |s| {
        audio.pump_outputs(240);
        send_frames(s, 0) >= 4_800
    }));
    assert_eq!(r.audio.active_streams(), streams + 1);
    assert!(studio.set_device_send_volume(0, 0.2));
    // The monitor is independent of the send.
    assert!(studio.monitor().is_none());

    // Stopping removes the node and hands the device back on this thread.
    assert!(studio.stop_device_send(0));
    assert!(studio.device_send(0).is_none());
    assert!(run_until(&mut studio, &clock, |_| audio.active_streams() == streams));
    assert!(studio.set_device_send_tap(0, None));
    studio.shutdown();
}

#[test]
fn a_send_device_that_cannot_start_is_reported_and_the_studio_runs_on() {
    let Some(gpu) = gpu() else { return };
    let r = rig();
    let (col, canvas) = scene();
    let (engine, clock) = engine_at_start();
    let mut studio = Studio::start(
        engine,
        gpu,
        &col,
        &r.adapters.sources,
        &StudioSettings::new(canvas),
    )
    .unwrap();
    let endpoint = EndpointId::new(OUTPUT);
    let output = r
        .audio
        .open_output(&OutputRequest::new(endpoint.clone()))
        .unwrap();
    assert!(r.audio.remove(&endpoint));
    assert!(studio.set_device_send_tap(1, main_tap(BTreeSet::new())));
    studio
        .start_device_send(1, output, 1.0, OutputMix::Stereo)
        .unwrap();
    let failure = studio.device_send(1).unwrap().failure;
    assert!(failure.is_some(), "{failure:?}");
    assert!(run_until(&mut studio, &clock, |s| s
        .sources()
        .iter()
        .all(|x| x.failed.is_none())));
    assert!(studio.stop_device_send(1));
    studio.shutdown();
}

#[test]
fn a_studio_without_audio_cannot_send() {
    let Some(gpu) = gpu() else { return };
    let r = rig();
    let (col, canvas) = scene();
    let (engine, _clock) = engine_at_start();
    let mut settings = StudioSettings::new(canvas);
    settings.audio = false;
    let mut studio = Studio::start(engine, gpu, &col, &r.adapters.sources, &settings).unwrap();
    assert!(!studio.can_send());
    assert!(studio.set_device_send_tap(0, main_tap(BTreeSet::new())));
    let output = r
        .audio
        .open_output(&OutputRequest::new(EndpointId::new(OUTPUT)))
        .unwrap();
    assert!(matches!(
        studio.start_device_send(0, output, 1.0, OutputMix::Stereo),
        Err(RecordError::NotBound("mixer"))
    ));
    studio.shutdown();
}
