//! A return output (ADR-0206): an audio-only packet output on `rbs:return:<n>` encodes
//! what that tap carries, only while the tap exists, and its packets reach the
//! transport. Reference adapters on a `TestClock`; tests wait for block counts and
//! packet counts, never for a duration.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.
use crate::support::*;
use rbs_record::{
    OutputSettings, RecordError, ReturnSound, ReturnTap, Studio, StudioSettings, return_bus_name,
};

fn return_output(tap: usize) -> OutputSettings {
    let mut out = OutputSettings::packets("stream://return");
    out.video = None;
    out.audio_bus = Some(return_bus_name(tap));
    out
}

#[test]
fn a_return_output_sends_packets_while_its_tap_exists_and_not_without_one() {
    let Some(gpu) = gpu() else { return };
    let r = rig();
    let (col, canvas) = scene();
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

    // No tap, no output: the name is refused and nothing opens.
    assert!(matches!(
        studio.start_output(&r.adapters, &return_output(0)),
        Err(RecordError::UnknownBus(_))
    ));
    assert!(studio.outputs().is_empty());

    // The host's microphone on tap 0, the guest's own sources left out.
    assert!(studio.set_return_tap(
        0,
        Some(ReturnTap {
            sound: ReturnSound::Sources([mic].into()),
            excluded: Default::default(),
            gain: 1.0,
        })
    ));
    let id = studio.start_output(&r.adapters, &return_output(0)).unwrap();
    assert!(run_until(&mut studio, &clock, |_| {
        r.stream_log.sent_to("stream://return", 0).len() >= 5
    }));
    // Audio only: the stream the transport opened is the audio one.
    assert_eq!(r.stream_log.streams.lock().unwrap().len(), 1);

    // Stopped, then the tap can be cleared.
    studio.stop_output(id);
    assert!(studio.set_return_tap(0, None));
    let (_, errors) = studio.shutdown();
    assert!(errors.is_empty(), "{errors:?}");
}
