//! The replay buffer on a running studio (ADR-0088): arming adds a ring node fed by
//! encoder chains, its own or a recording's with equal settings (decision 2), a
//! requested clip starts at a keyframe, disarming removes what nobody else uses and
//! stops its workers. Reference adapters on a `TestClock`, as in `outputs.rs`.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.
use std::sync::atomic::Ordering;
use std::time::Duration;

use crate::support::*;
use rbs_core::media::ContainerId;
use rbs_core::time::TestClock;
use rbs_record::{
    AUDIO_ENCODER, AUDIO_ENCODER_2, OutputSettings, PauseRefused, REPLAY_RING, RecordError,
    ReplaySettings, Studio, StudioSettings, VIDEO_ENCODER, VIDEO_ENCODER_2, write_clip,
};

fn start(r: &Rig) -> (Studio, TestClock) {
    let (col, canvas) = scene();
    let (engine, clock) = engine_at_start();
    let studio = Studio::start(
        engine,
        gpu().unwrap(),
        &col,
        &r.adapters.sources,
        &StudioSettings::new(canvas),
    )
    .unwrap();
    (studio, clock)
}

fn settings() -> ReplaySettings {
    let out = OutputSettings::new("mem://rec", ContainerId::Matroska);
    ReplaySettings::new(
        out.video.clone().unwrap(),
        out.audio.clone(),
        Duration::from_secs(60),
        256 << 20,
    )
}

/// Workers of the first encoder chain (slot 0) and of the ring.
fn workers(studio: &Studio) -> [bool; 3] {
    [VIDEO_ENCODER, AUDIO_ENCODER, REPLAY_RING].map(|p| studio.engine().has_worker(p))
}

/// Workers of the second encoder chain (slot 1).
fn second_chain(studio: &Studio) -> [bool; 2] {
    [VIDEO_ENCODER_2, AUDIO_ENCODER_2].map(|p| studio.engine().has_worker(p))
}

fn recording() -> OutputSettings {
    OutputSettings::new("mem://rec", ContainerId::Matroska)
}

/// Packets the ring holds now.
fn held(studio: &Studio) -> u64 {
    studio.replay_status().map_or(0, |s| s.packets)
}

#[test]
fn arming_fills_the_buffer_and_a_clip_starts_at_a_keyframe() {
    if gpu().is_none() {
        return;
    }
    let r = rig();
    let (mut studio, clock) = start(&r);
    assert!(!studio.replay_armed());
    assert_eq!(
        workers(&studio),
        [false; 3],
        "disarmed: no worker (ADR-0013)"
    );

    studio.arm_replay(&r.adapters, &settings()).unwrap();
    assert!(studio.replay_armed());
    assert_eq!(workers(&studio), [true; 3]);
    assert!(matches!(
        studio.arm_replay(&r.adapters, &settings()),
        Err(RecordError::ReplayArmed)
    ));

    let reached = run_until(&mut studio, &clock, |s| {
        s.replay_status().is_some_and(|st| st.packets >= 12)
    });
    assert!(reached, "{:?}", studio.replay_status());

    studio.request_replay_clip(None).unwrap().unwrap();
    let mut clip = None;
    let reached = run_until(&mut studio, &clock, |s| {
        clip = clip.take().or_else(|| s.take_replay_clip());
        clip.is_some()
    });
    assert!(reached);
    let clip = clip.unwrap().unwrap();
    let first_video = clip
        .entries
        .iter()
        .find(|e| e.stream.0 == 0)
        .expect("a video packet");
    assert!(first_video.packet.keyframe());
    assert!(
        clip.rebased()
            .unwrap()
            .iter()
            .all(|e| e.packet.dts().as_nanos() < 60_000_000_000)
    );

    // The clip becomes a file: muxed as it is, timestamps from 0, a trailer, closed.
    let streams = studio.replay_streams().unwrap().to_vec();
    let file = write_clip(
        &r.adapters,
        &clip,
        &streams,
        "mem://clip",
        ContainerId::Matroska,
    )
    .unwrap();
    assert_eq!(file.packets as usize, clip.entries.len());
    assert_eq!(file.mux_drops, 0);
    assert_eq!(
        r.log.count(0),
        clip.entries.iter().filter(|e| e.stream.0 == 0).count()
    );
    assert_eq!(pts_of(&r.log, 0).first().map(|t| t.as_nanos()), Some(0));
    assert_eq!(r.log.trailers.load(Ordering::Relaxed), 1);
    assert_eq!(r.log.finished.load(Ordering::Relaxed), 1);

    assert!(studio.disarm_replay());
    assert!(!studio.disarm_replay(), "second disarm: nothing to do");
    assert_eq!(studio.replay_status(), None);
    let run = run_until(&mut studio, &clock, |s| !s.engine().has_worker(REPLAY_RING));
    assert!(run, "the ring's worker stopped");
    assert_eq!(workers(&studio), [false; 3]);
    let (reports, errors) = studio.shutdown();
    assert!(reports.is_empty());
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn a_recording_started_while_armed_shares_the_buffers_encoders() {
    if gpu().is_none() {
        return;
    }
    let r = rig();
    let (mut studio, clock) = start(&r);
    studio.arm_replay(&r.adapters, &settings()).unwrap();
    let sessions = r.video_sessions.load(Ordering::Relaxed);
    assert!(run_until(&mut studio, &clock, |s| held(s) >= 8));

    // "Match the recording": equal settings, so the recording joins the chain.
    let rec = studio.start_output(&r.adapters, &recording()).unwrap();
    let report = studio.output(rec).unwrap();
    assert!(report.video_shared && report.audio_shared, "{report:?}");
    assert_eq!(r.video_sessions.load(Ordering::Relaxed), sessions);
    assert_eq!(second_chain(&studio), [false; 2], "no second chain");
    assert!(run_until(&mut studio, &clock, |_| r.log.count(0) >= 8));

    // Disarming leaves the chain to the recording, which keeps delivering.
    assert!(studio.disarm_replay());
    assert!(run_until(&mut studio, &clock, |s| !s
        .engine()
        .has_worker(REPLAY_RING)));
    let before = r.log.count(0);
    assert!(run_until(&mut studio, &clock, |_| r.log.count(0) >= before + 8));
    assert_eq!(workers(&studio)[..2], [true, true]);

    let report = studio.stop_output(rec).unwrap();
    assert!(report.shutdown_errors.is_empty(), "{report:?}");
    assert!(run_until(&mut studio, &clock, |s| workers(s) == [false; 3]));
}

#[test]
fn arming_while_recording_shares_its_encoders_and_outlives_it() {
    if gpu().is_none() {
        return;
    }
    let r = rig();
    let (mut studio, clock) = start(&r);
    let rec = studio.start_output(&r.adapters, &recording()).unwrap();
    let sessions = r.video_sessions.load(Ordering::Relaxed);
    assert!(run_until(&mut studio, &clock, |_| r.log.count(0) >= 4));

    studio.arm_replay(&r.adapters, &settings()).unwrap();
    assert_eq!(
        r.video_sessions.load(Ordering::Relaxed),
        sessions,
        "the buffer opens no session"
    );
    assert_eq!(second_chain(&studio), [false; 2]);
    assert!(run_until(&mut studio, &clock, |s| held(s) >= 8));

    // The recording ends and stops: the chain is the buffer's now, not ended or
    // flushed, and the buffer keeps filling.
    assert!(studio.end_output(rec));
    assert!(run_until(&mut studio, &clock, |s| s.output_tail_done(rec)));
    let report = studio.stop_output(rec).unwrap();
    assert!(report.shutdown_errors.is_empty(), "{report:?}");
    assert_eq!(report.flush_lost, 0);
    assert_eq!(r.log.finished.load(Ordering::Relaxed), 1);
    let before = studio.replay_status().unwrap().bytes;
    assert!(run_until(&mut studio, &clock, |s| {
        s.replay_status().is_some_and(|st| st.bytes > before)
    }));

    // Once the shared encoder made a keyframe, a clip starts at it.
    assert!(run_until(&mut studio, &clock, |s| {
        s.replay_status().is_some_and(|st| st.held_ms > 0)
    }));
    studio.request_replay_clip(None).unwrap().unwrap();
    let mut clip = None;
    assert!(run_until(&mut studio, &clock, |s| {
        clip = clip.take().or_else(|| s.take_replay_clip());
        clip.is_some()
    }));
    let clip = clip.unwrap().unwrap();
    assert!(
        clip.entries
            .iter()
            .find(|e| e.stream.0 == 0)
            .is_some_and(|e| e.packet.keyframe())
    );

    assert!(studio.disarm_replay());
    assert!(run_until(&mut studio, &clock, |s| workers(s) == [false; 3]));
}

#[test]
fn the_buffer_and_a_stream_that_can_be_held_never_share() {
    if gpu().is_none() {
        return;
    }
    let r = rig();
    let (mut studio, clock) = start(&r);
    let mut live = recording();
    live.holdable = true;
    let live = studio.start_output(&r.adapters, &live).unwrap();
    let sessions = r.video_sessions.load(Ordering::Relaxed);

    // Equal settings, but a hold would reach the buffer: a chain of its own.
    studio.arm_replay(&r.adapters, &settings()).unwrap();
    assert_eq!(r.video_sessions.load(Ordering::Relaxed), 2 * sessions);
    assert_eq!(second_chain(&studio), [true; 2]);
    assert!(run_until(&mut studio, &clock, |s| held(s) >= 8));

    // And a holdable stream started while armed does not join the buffer's chain.
    studio.stop_output(live).unwrap();
    let mut again = recording();
    again.holdable = true;
    let again = studio.start_output(&r.adapters, &again).unwrap();
    assert!(!studio.output(again).unwrap().video_shared);
    assert!(
        studio
            .hold_output(again, rbs_core::pause::HoldPicture::Freeze)
            .is_ok()
    );

    studio.stop_output(again).unwrap();
    assert!(studio.disarm_replay());
    assert!(run_until(&mut studio, &clock, |s| {
        workers(s) == [false; 3] && second_chain(s) == [false; 2]
    }));
}

#[test]
fn a_recording_sharing_the_buffers_chain_pauses_at_its_output() {
    if gpu().is_none() {
        return;
    }
    let r = rig_with_keyframes();
    let (mut studio, clock) = start(&r);
    let mut rec = recording();
    rec.pausable = true;
    let rec = studio.start_output(&r.adapters, &rec).unwrap();
    studio.arm_replay(&r.adapters, &settings()).unwrap();
    assert_eq!(second_chain(&studio), [false; 2], "shared");
    assert!(run_until(&mut studio, &clock, |s| held(s) >= 8));

    // The pause cuts the recording's output, never the chain: the buffer keeps
    // filling while the recording is paused. A few packets' worth shows it; 4096 bytes
    // took the WARP runner over the 20 s guard (1617 bytes in 20 s).
    studio.pause_output(rec).unwrap();
    let before = studio.replay_status().unwrap().bytes;
    let mut last = None;
    assert!(
        run_until(&mut studio, &clock, |s| {
            let bytes = s.replay_status().map(|st| st.bytes);
            let paused = s.output_progress(rec).map(|p| p.paused);
            last = Some((bytes, paused));
            bytes.is_some_and(|b| b > before + 256) && paused == Some(true)
        }),
        "buffer bytes and recording paused at the end: {last:?}, bytes at the pause {before}"
    );
    assert!(!matches!(
        studio.resume_output(rec),
        Err(PauseRefused::NotRunning)
    ));

    studio.stop_output(rec).unwrap();
    assert!(studio.disarm_replay());
    assert!(run_until(&mut studio, &clock, |s| workers(s) == [false; 3]));
}
