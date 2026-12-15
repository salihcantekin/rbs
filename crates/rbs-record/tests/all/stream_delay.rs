//! A delayed stream on a running studio (ADR-0250): nothing reaches the destination
//! before the delay, a safe cut sends the safe picture at once with no gap in the
//! timeline, the safe cut owns the chain's hold, and Back to program rebuilds the
//! delay. Reference adapters on a `TestClock`; tests wait for counts and times.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.
use std::time::Duration;

use crate::support::*;
use rbs_core::pause::HoldPicture;
use rbs_core::time::{Clock, TestClock, Timestamp};
use rbs_nodes::delay::DelayMode;
use rbs_record::{HoldRefused, OutputSettings, StreamDelay, Studio, StudioSettings};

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

fn delayed_stream(seconds: u64) -> OutputSettings {
    let mut out = OutputSettings::packets("stream://live/app");
    out.holdable = true;
    out.delay = Some(StreamDelay {
        delay: Duration::from_secs(seconds),
        memory_limit: 64 << 20,
    });
    out
}

fn increasing(times: &[Timestamp]) -> bool {
    times.windows(2).all(|w| w[0] < w[1])
}

#[test]
fn a_delayed_stream_is_cut_to_safe_at_once_and_rebuilds_its_delay() {
    if gpu().is_none() {
        return;
    }
    let r = rig_with_keyframes();
    let (mut studio, clock) = start(&r);
    let started = clock.now();
    let live = studio
        .start_output(&r.adapters, &delayed_stream(2))
        .unwrap();

    // One second in, nothing reached the destination: the delay is two seconds.
    let one = started + Duration::from_secs(1);
    assert!(run_until(&mut studio, &clock, |_| clock.now() >= one));
    assert_eq!(r.stream_log.count(0), 0);
    assert_eq!(studio.output_delay(live).unwrap().mode, DelayMode::Delayed);
    assert!(run_until(&mut studio, &clock, |_| r.stream_log.count(0) >= 10));

    // Cut to safe: the safe picture's keyframe and what follows go out at once, not
    // two seconds later, and the queued program never does.
    let before = r.stream_log.count(0);
    let cut_at = studio.safe_cut(live).unwrap();
    assert!(run_until(&mut studio, &clock, |s| {
        s.output_delay(live)
            .is_some_and(|d| d.mode == DelayMode::Safe)
            && r.stream_log.count(0) >= before + 10
    }));
    assert!(clock.now() < cut_at + Duration::from_secs(1));
    assert!(studio.output_delay(live).unwrap().dropped > 0);
    assert_eq!(
        studio.hold_output(live, HoldPicture::Freeze),
        Err(HoldRefused::SafeCut),
        "the safe cut owns the chain's hold"
    );

    // Back to program: the delay is rebuilt, then the program goes out delayed again.
    studio.safe_return(live).unwrap();
    assert!(run_until(&mut studio, &clock, |s| {
        s.output_delay(live)
            .is_some_and(|d| d.mode == DelayMode::Delayed)
    }));
    let after = r.stream_log.count(0);
    assert!(run_until(&mut studio, &clock, |_| r.stream_log.count(0) >= after + 10));

    let video = pts_of(&r.stream_log, 0);
    let audio = pts_of(&r.stream_log, 1);
    assert!(increasing(&video), "{video:?}");
    assert!(increasing(&audio), "{audio:?}");
    assert_eq!(studio.output_delay(live).unwrap().inline_frees, 0);
    studio.shutdown();
}

#[test]
fn a_delayed_stream_sends_its_queue_before_its_tail_is_done() {
    if gpu().is_none() {
        return;
    }
    let r = rig_with_keyframes();
    let (mut studio, clock) = start(&r);
    let live = studio
        .start_output(&r.adapters, &delayed_stream(1))
        .unwrap();
    assert!(run_until(&mut studio, &clock, |_| r.stream_log.count(0) >= 5));
    assert!(studio.end_output(live));
    let ended = clock.now();
    assert!(!studio.output_tail_done(live), "a second is still queued");
    assert!(run_until(&mut studio, &clock, |s| s.output_tail_done(live)));
    assert!(clock.now() >= ended + Duration::from_millis(900));
    studio.shutdown();
}
