//! A stream's video bitrate following the network (ADR-0090 decision 5, spec
//! `recording-protection.md`, "Adaptive stream bitrate"): which streams get the
//! encoder's bitrate channel, that a change reaches the encoder, and that a shared
//! encoder keeps the configured bitrate. Reference adapters on a `TestClock`.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.
use crate::support::*;
use rbs_codec::RateControl;
use rbs_core::media::ContainerId;
use rbs_core::time::TestClock;
use rbs_record::{
    AdaptState, AdaptUnavailable, OutputSettings, RecordError, Studio, StudioSettings,
};

const CONFIGURED: u64 = 6_000_000;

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

fn stream(rate_control: RateControl, adaptive: bool) -> OutputSettings {
    let mut out = OutputSettings::packets("stream://live/app");
    out.video.as_mut().unwrap().rate_control = rate_control;
    out.adaptive_bitrate = adaptive;
    out
}

fn cbr() -> RateControl {
    RateControl::Cbr {
        bitrate_bps: CONFIGURED,
    }
}

fn ready(current_bps: u64) -> Option<AdaptState> {
    Some(AdaptState::Ready {
        configured_bps: CONFIGURED,
        current_bps,
    })
}

fn last_bitrate(r: &Rig) -> Option<u64> {
    r.bitrates.lock().unwrap().last().copied()
}

#[test]
fn a_cbr_stream_gets_the_channel_and_a_change_reaches_its_encoder() {
    if gpu().is_none() {
        return;
    }
    let r = rig_with_bitrate();
    let (mut studio, clock) = start(&r);
    let live = studio
        .start_output(&r.adapters, &stream(cbr(), true))
        .unwrap();
    assert_eq!(studio.adaptive_bitrate(live), ready(CONFIGURED));
    assert!(run_until(&mut studio, &clock, |_| r.stream_log.count(0) >= 4));
    assert_eq!(last_bitrate(&r), None, "nothing asked yet");

    studio.set_adaptive_bitrate(live, 4_800_000).unwrap();
    assert_eq!(studio.adaptive_bitrate(live), ready(4_800_000));
    assert!(run_until(&mut studio, &clock, |_| last_bitrate(&r) == Some(4_800_000)));

    // Never above the configured bitrate.
    studio.set_adaptive_bitrate(live, 9_000_000).unwrap();
    assert_eq!(studio.adaptive_bitrate(live), ready(CONFIGURED));
    assert!(run_until(&mut studio, &clock, |_| last_bitrate(&r)
        == Some(CONFIGURED)));
    studio.shutdown();
}

#[test]
fn vbr_and_an_encoder_without_bitrate_changes_cannot_adapt() {
    if gpu().is_none() {
        return;
    }
    let r = rig_with_bitrate();
    let (mut studio, _clock) = start(&r);
    let vbr = RateControl::Vbr {
        target_bps: CONFIGURED,
        max_bps: 2 * CONFIGURED,
    };
    let live = studio
        .start_output(&r.adapters, &stream(vbr, true))
        .unwrap();
    assert_eq!(
        studio.adaptive_bitrate(live),
        Some(AdaptState::Unavailable(AdaptUnavailable::NotCbr))
    );
    assert!(matches!(
        studio.set_adaptive_bitrate(live, 3_000_000),
        Err(RecordError::NotBound(_))
    ));
    studio.shutdown();

    let r = rig();
    let (mut studio, _clock) = start(&r);
    let live = studio
        .start_output(&r.adapters, &stream(cbr(), true))
        .unwrap();
    assert_eq!(
        studio.adaptive_bitrate(live),
        Some(AdaptState::Unavailable(AdaptUnavailable::NotSupported))
    );
    studio.shutdown();
}

#[test]
fn a_recording_joining_the_streams_encoder_gets_the_configured_bitrate() {
    if gpu().is_none() {
        return;
    }
    let r = rig_with_bitrate();
    let (mut studio, clock) = start(&r);
    let live = studio
        .start_output(&r.adapters, &stream(cbr(), true))
        .unwrap();
    studio.set_adaptive_bitrate(live, 3_600_000).unwrap();
    assert!(run_until(&mut studio, &clock, |_| last_bitrate(&r) == Some(3_600_000)));

    // A recording with the stream's settings shares its encoder.
    let mut rec = OutputSettings::new("mem://rec", ContainerId::Matroska);
    rec.video = stream(cbr(), false).video;
    let rec = studio.start_output(&r.adapters, &rec).unwrap();
    assert!(studio.output(rec).unwrap().video_shared);
    assert_eq!(studio.adaptive_bitrate(rec), None, "a recording never asks");
    assert_eq!(
        studio.adaptive_bitrate(live),
        Some(AdaptState::Unavailable(AdaptUnavailable::Shared))
    );
    assert!(matches!(
        studio.set_adaptive_bitrate(live, 2_400_000),
        Err(RecordError::NotBound(_))
    ));
    assert!(run_until(&mut studio, &clock, |_| last_bitrate(&r)
        == Some(CONFIGURED)));

    // The stream's own again: it adapts from the configured bitrate.
    studio.stop_output(rec).unwrap();
    assert_eq!(studio.adaptive_bitrate(live), ready(CONFIGURED));
    studio.shutdown();
}

#[test]
fn a_stream_starting_on_a_recordings_encoder_is_shared_and_off_asks_nothing() {
    if gpu().is_none() {
        return;
    }
    let r = rig_with_bitrate();
    let (mut studio, _clock) = start(&r);
    let mut rec = OutputSettings::new("mem://rec", ContainerId::Matroska);
    rec.video = stream(cbr(), false).video;
    let rec = studio.start_output(&r.adapters, &rec).unwrap();
    let live = studio
        .start_output(&r.adapters, &stream(cbr(), true))
        .unwrap();
    assert!(studio.output(live).unwrap().video_shared);
    assert_eq!(
        studio.adaptive_bitrate(live),
        Some(AdaptState::Unavailable(AdaptUnavailable::Shared))
    );
    // It stays shared for the take: its start got no channel.
    studio.stop_output(rec).unwrap();
    assert_eq!(
        studio.adaptive_bitrate(live),
        Some(AdaptState::Unavailable(AdaptUnavailable::Shared))
    );
    studio.stop_output(live).unwrap();

    // The switch off: no state, and a change is refused.
    let plain = studio
        .start_output(&r.adapters, &stream(cbr(), false))
        .unwrap();
    assert_eq!(studio.adaptive_bitrate(plain), None);
    assert!(studio.set_adaptive_bitrate(plain, 3_000_000).is_err());
    studio.shutdown();
}
