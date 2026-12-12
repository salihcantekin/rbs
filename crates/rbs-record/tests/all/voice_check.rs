//! A voice check on a running studio (ADR-0236 decisions 1 to 4): nothing of it exists
//! until it starts, the probe records the raw sound of an audio source, also one that
//! is off air, the recording is handed over once and the probe is gone, a cancel
//! removes it, and a second check is refused while one runs. Reference adapters on a
//! `TestClock`; tests wait for conditions, never sleep.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.
use crate::support::*;
use rbs_graph::node::NodeTypeId;
use rbs_record::{
    Studio, StudioSettings, VoiceCheckFailure, VoiceCheckRefused, VoiceCheckState, VoiceCheckStatus,
};
use rbs_scene::model::{ItemContent, Layout, SceneScope, Settings, SourceId};
use rbs_sources::types;

/// 0.1 s at the graph's 48 kHz.
const FRAMES: usize = 4_800;

fn studio(
    col: &rbs_scene::SceneCollection,
    canvas: rbs_scene::model::CanvasId,
    r: &Rig,
) -> (Studio, rbs_core::time::TestClock) {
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

/// Services the studio until the check ends; its final status.
fn finish(studio: &mut Studio, clock: &rbs_core::time::TestClock) -> VoiceCheckStatus {
    let mut end = None;
    for _ in 0..2_000 {
        let mut n = 0;
        assert!(run_until(studio, clock, |_| {
            n += 1;
            n > 2
        }));
        let s = studio.voice_check().unwrap();
        if matches!(
            s.state,
            VoiceCheckState::Recorded { .. } | VoiceCheckState::Failed(_)
        ) {
            end = Some(s);
            break;
        }
    }
    end.expect("the check ended")
}

#[test]
fn a_check_records_the_raw_sound_and_leaves_nothing_behind() {
    if gpu().is_none() {
        return;
    }
    let r = rig();
    let (col, canvas) = scene();
    let (mut studio, clock) = studio(&col, canvas, &r);
    assert!(run_until(&mut studio, &clock, |s| s
        .sources()
        .iter()
        .any(|x| x.name == "Microphone")));
    let mic: SourceId = col.sources().find(|s| s.name == "Microphone").unwrap().id;
    let nodes = studio.graph_node_count();
    assert!(studio.voice_check().is_none(), "nothing runs");
    assert!(studio.cancel_voice_check().is_none());

    let id = studio.start_voice_check(mic, FRAMES).unwrap();
    assert_eq!(
        studio.start_voice_check(mic, FRAMES),
        Err(VoiceCheckRefused::Busy)
    );
    studio.update(&col, &r.adapters.sources).unwrap();
    assert_eq!(studio.graph_node_count(), nodes + 1, "the probe");
    let end = finish(&mut studio, &clock);
    assert_eq!((end.id, end.source), (id, mic));
    let VoiceCheckState::Recorded { rate, channels } = end.state else {
        panic!("{end:?}");
    };
    assert_eq!(rate, 48_000);
    assert!(!channels.is_empty() && channels.len() <= 2);
    assert!(channels.iter().all(|c| c.len() == FRAMES));
    assert!(
        channels[0].iter().any(|s| *s != 0.0),
        "the reference microphone's tone is recorded"
    );
    assert_eq!(studio.graph_node_count(), nodes, "the probe is gone");
    assert!(studio.voice_check().is_none(), "reported once");

    // A cancel removes the probe too, and the next check gets a new id.
    let next = studio.start_voice_check(mic, FRAMES * 100).unwrap();
    assert_ne!(next, id);
    studio.update(&col, &r.adapters.sources).unwrap();
    let cancelled = studio.cancel_voice_check().unwrap();
    assert_eq!(
        cancelled.state,
        VoiceCheckState::Failed(VoiceCheckFailure::Cancelled)
    );
    assert_eq!(studio.graph_node_count(), nodes);
    let (_, errors) = studio.shutdown();
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn an_off_air_microphone_is_opened_for_the_check_and_rests_after() {
    if gpu().is_none() {
        return;
    }
    let r = rig();
    let (mut col, canvas) = scene();
    let (shelf, _) = col.add_scene("Shelf", SceneScope::Shared).unwrap();
    let (desk, _) = col
        .add_source(
            "Desk mic",
            NodeTypeId::new_static(types::AUDIO_INPUT_SOURCE),
            Settings::new(),
        )
        .unwrap();
    col.add_item(
        shelf,
        ItemContent::Source(desk),
        Layout::new([0.0, 0.0], [1.0, 1.0]),
        None,
    )
    .unwrap();
    let (mut studio, clock) = studio(&col, canvas, &r);
    assert!(run_until(&mut studio, &clock, |s| s
        .sources()
        .iter()
        .any(|x| x.name == "Microphone")));
    let nodes = studio.graph_node_count();

    studio.start_voice_check(desk, FRAMES).unwrap();
    studio.update(&col, &r.adapters.sources).unwrap();
    let end = finish(&mut studio, &clock);
    assert!(
        matches!(end.state, VoiceCheckState::Recorded { .. }),
        "{end:?}"
    );
    assert!(
        studio.listened_meters().is_empty(),
        "a checked source gets no level tap"
    );
    studio.update(&col, &r.adapters.sources).unwrap();
    assert_eq!(
        studio.graph_node_count(),
        nodes,
        "the source left the listened set"
    );
    let (_, errors) = studio.shutdown();
    assert!(errors.is_empty(), "{errors:?}");
}
