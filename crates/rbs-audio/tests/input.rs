//! Input node: alignment, drift correction, offsets, gaps and late audio (audio graph
//! spec "Input node", ADR-0037 decisions 4 to 6).

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

mod support;

use std::time::Duration;

use rbs_audio::{AudioGraphConfig, InputParams};
use rbs_core::media::ChannelLayout;
use rbs_core::timing::SampleRate;
use support::{Rig, Script};

const SETTLE: Duration = Duration::from_secs(4);

fn rig(script: Script) -> Rig {
    Rig::new(script, AudioGraphConfig::default(), InputParams::NONE)
}

#[test]
fn a_perfect_device_is_aligned_from_the_first_block() {
    let mut r = rig(Script::default());
    r.run(300);
    let c = r.stats.read();
    assert!(r.max_error_after(Duration::from_millis(100)) < 50e-6);
    assert_eq!(c.resyncs, 0);
    assert_eq!(r.silent_blocks_after(Duration::from_millis(100)), 0);
}

#[test]
fn drift_is_corrected_without_resyncs() {
    for drift in [1e-4, -1e-4, 1e-3, -1e-3] {
        let mut r = rig(Script {
            drift,
            ..Script::default()
        });
        r.run(2_000); // 20 s
        let c = r.stats.read();
        assert_eq!(c.resyncs, 0, "drift {drift}");
        let e = r.max_error_after(SETTLE);
        // Steady state is drift / gain (0.2 ms at 100 ppm, 2 ms at 1000 ppm).
        let bound = (drift.abs() / rbs_audio::STEER_GAIN) * 1.2 + 100e-6;
        assert!(e < bound, "drift {drift}: error {e} s");
        assert_eq!(r.silent_blocks_after(SETTLE), 0, "drift {drift}");
    }
}

#[test]
fn timestamp_jitter_does_not_resync_or_misalign() {
    let mut r = rig(Script {
        drift: 1e-4,
        jitter: Duration::from_millis(1),
        ..Script::default()
    });
    r.run(2_000);
    let c = r.stats.read();
    assert_eq!(c.resyncs, 0);
    assert_eq!(c.gaps_filled + c.overlaps_dropped, 0);
    assert!(r.max_error_after(SETTLE) < 1e-3);
}

#[test]
fn a_44_1_khz_stereo_device_is_converted_and_aligned() {
    let mut r = rig(Script {
        rate: SampleRate::HZ_44100,
        channels: ChannelLayout::Stereo,
        packet: 441,
        drift: -1e-4,
        ..Script::default()
    });
    r.run(1_000);
    assert_eq!(r.stats.read().resyncs, 0);
    assert!(r.max_error_after(SETTLE) < 0.5e-3);
    // The level survives conversion and the stereo matrix.
    let rms = r.seen.lock().unwrap().last().unwrap().rms;
    assert!(
        (rms - support::AMPLITUDE / 2f64.sqrt()).abs() < 0.01,
        "{rms}"
    );
}

#[test]
fn a_delay_offset_plays_the_source_later() {
    let mut r = Rig::new(
        Script::default(),
        AudioGraphConfig::default(),
        InputParams::delayed(Duration::from_millis(30)),
    );
    r.run(300);
    // The probe measures against `block time - offset`.
    assert!(r.max_error_after(Duration::from_millis(200)) < 50e-6);
}

#[test]
fn an_advance_offset_plays_the_source_earlier() {
    let mut r = Rig::new(
        Script::default(),
        AudioGraphConfig::default(),
        InputParams::advanced(Duration::from_millis(30)),
    );
    r.run(300);
    assert!(r.max_error_after(Duration::from_millis(200)) < 50e-6);
    assert_eq!(r.silent_blocks_after(Duration::from_millis(200)), 0);
}

#[test]
fn an_offset_change_while_running_moves_the_source() {
    let mut r = rig(Script::default());
    r.run(200);
    r.params
        .send(InputParams::delayed(Duration::from_millis(3)));
    r.run(1_000);
    // A 3 ms change is below the resync threshold: it slews, then holds. The probe
    // measures against offset 0, so the error settles at -3 ms, within the copy
    // mode's band plus a frame at the graph rate (ADR-0220).
    let last = r.seen.lock().unwrap().last().unwrap().error;
    let bound = rbs_audio::COPY_BAND.as_secs_f64() + 1.0 / 48_000.0;
    assert!((last + 3e-3).abs() < bound, "{last}");
    assert_eq!(r.stats.read().resyncs, 0);
}

#[test]
fn a_gap_inside_a_run_is_filled_and_keeps_alignment() {
    let mut r = rig(Script {
        // 30 ms missing after 2 s.
        gaps: vec![(96_000, 1_440)],
        ..Script::default()
    });
    r.run(500);
    let c = r.stats.read();
    assert_eq!(c.gaps_filled, 1_440);
    assert_eq!(c.resyncs, 0);
    assert!(r.max_error_after(Duration::from_millis(2_100)) < 50e-6);
}

#[test]
fn late_audio_is_silence_and_sync_is_kept() {
    let mut r = rig(Script {
        // From 2 s to 3 s the device delivers 40 ms later: 1 ms + 40 ms + 10 ms packet
        // exceeds the 50 ms latency, so every block in that second is late.
        late: Some((96_000, 144_000, Duration::from_millis(40))),
        ..Script::default()
    });
    r.run(500);
    let c = r.stats.read();
    assert!(c.late_frames > 0);
    // Audio the position passed is dropped, not played late.
    assert!(c.overlaps_dropped > 0);
    assert_eq!(c.resyncs, 0);
    // Once audio arrives in time again it is in sync, with no further silence.
    assert!(r.silent_blocks_after(Duration::from_millis(3_200)) == 0);
    assert!(r.max_error_after(Duration::from_millis(3_200)) < 50e-6);
}

#[test]
fn audio_late_by_less_than_the_look_ahead_is_silence_without_losing_sync() {
    let mut r = rig(Script {
        // 39 ms later: each packet arrives inside the resampler's look-ahead (32 frames,
        // about 0.67 ms) of its block's end, so the last frames of each block are silent.
        late: Some((96_000, 144_000, Duration::from_millis(39))),
        ..Script::default()
    });
    r.run(500);
    let c = r.stats.read();
    assert!(c.late_frames > 0);
    assert_eq!(c.resyncs, 0);
    assert_eq!(c.discarded_frames, 0);
    assert!(r.silent_blocks_after(Duration::from_millis(3_200)) == 0);
    assert!(r.max_error_after(Duration::from_millis(2_000)) < 50e-6);
}

#[test]
fn a_flagged_gap_shorter_than_the_tolerance_is_filled() {
    let mut r = rig(Script {
        // 1.5 ms (72 frames) missing after 2 s: inside the map tolerance, but flagged.
        gaps: vec![(96_000, 72)],
        ..Script::default()
    });
    r.run(300);
    let c = r.stats.read();
    assert_eq!(c.gaps_filled, 72);
    assert_eq!(c.resyncs, 0);
    assert!(r.max_error_after(Duration::from_millis(2_100)) < 50e-6);
}

#[test]
fn a_stray_timestamp_restarts_the_map_and_it_realigns() {
    // A packet 3 s ahead restarts the map twice: there, and at the next (correct)
    // packet. One 2 s behind restarts it once; the position, locked at the stray's
    // time, then runs past the FIFO and carries the head back to the right time.
    for (off, resyncs) in [(3.0, 2), (-2.0, 1)] {
        let mut r = rig(Script {
            // One packet after 2 s claims a time `off` seconds away: too far to bridge.
            stray: Some((96_000, 96_480, off)),
            ..Script::default()
        });
        r.run(400);
        let c = r.stats.read();
        assert_eq!(c.resyncs, resyncs, "offset {off}: {c:?}");
        assert!(c.discarded_frames > 0, "offset {off}");
        assert_eq!(r.silent_blocks_after(Duration::from_millis(2_300)), 0);
        assert!(r.max_error_after(Duration::from_millis(2_300)) < 50e-6);
    }
}

#[test]
fn late_audio_in_small_packets_is_dropped_not_mapped() {
    let mut r = rig(Script {
        // 1 ms packets 49.5 ms late: the position runs past more than one packet, so
        // several consecutive runs land behind the head, the later ones within the map
        // tolerance. None of them may move the map.
        packet: 48,
        late: Some((96_000, 144_000, Duration::from_micros(49_500))),
        ..Script::default()
    });
    r.run(500);
    let c = r.stats.read();
    assert!(c.overlaps_dropped > 0);
    assert_eq!(c.resyncs, 0, "{c:?}");
    assert!(r.max_error_after(Duration::from_millis(2_000)) < 50e-6);
}

#[test]
fn a_perfect_device_at_the_graph_rate_is_copied_without_slews() {
    // ADR-0220: lock on a whole frame, copy mode, no slew without drift.
    let mut r = rig(Script::default());
    r.run(300);
    let c = r.stats.read();
    assert_eq!(c.slews, 0);
    assert_eq!(c.correction_ppm, 0);
    assert!(
        c.copy_frames >= 290 * 480,
        "{} frames copied",
        c.copy_frames
    );
    assert!(r.max_error_after(Duration::from_millis(100)) < 50e-6);
}

#[test]
fn a_drifting_device_at_the_graph_rate_copies_and_slews_one_frame_at_a_time() {
    for drift in [1e-4, -1e-4, 1e-3, -1e-3] {
        let mut r = rig(Script {
            drift,
            ..Script::default()
        });
        r.run(500);
        let c0 = r.stats.read();
        r.run(1_500); // 15 s
        let c = r.stats.read();
        assert_eq!(c.resyncs, 0, "drift {drift}");
        // One slew per frame of drift, give or take the movement inside the band.
        let slews = (c.slews - c0.slews) as f64;
        let wanted = drift.abs() * 15.0 * 48_000.0;
        let band = rbs_audio::COPY_BAND.as_secs_f64() * 48_000.0;
        assert!(
            (slews - wanted).abs() < 2.0 * band + 2.0,
            "drift {drift}: {slews} slews, {wanted} wanted"
        );
        let copied = (c.copy_frames - c0.copy_frames) as f64;
        let out = 1_500.0 * 480.0;
        assert!(
            copied / out > 1.0 - drift.abs() * 500.0 - 0.05,
            "drift {drift}: {copied} of {out} frames copied"
        );
        // The band, plus the time map's own lag behind a drifting device (it moves a
        // sixteenth of the error per 10 ms block: drift x 160 ms, the same under the
        // sinc's law), plus two frames.
        let map_lag = drift.abs() * 0.16;
        let bound = rbs_audio::COPY_BAND.as_secs_f64() + map_lag + 2.0 / 48_000.0;
        assert!(
            r.max_error_after(SETTLE) < bound,
            "drift {drift}: error {}",
            r.max_error_after(SETTLE)
        );
        assert_eq!(r.silent_blocks_after(SETTLE), 0, "drift {drift}");
    }
}

#[test]
fn timestamp_jitter_at_the_port_limit_does_not_add_many_slews() {
    // The port promises timestamps within 2 ms; the time map's noise may add a few
    // same-direction slews at the band's edge (ADR-0220 review round 2).
    let mut r = rig(Script {
        drift: 1e-4,
        jitter: Duration::from_millis(2),
        ..Script::default()
    });
    r.run(500);
    let c0 = r.stats.read();
    r.run(1_500);
    let c = r.stats.read();
    assert_eq!(c.resyncs, 0);
    let slews = (c.slews - c0.slews) as f64;
    let wanted = 1e-4 * 15.0 * 48_000.0;
    assert!(
        slews < 2.0 * wanted + 24.0,
        "{slews} slews, {wanted} from drift"
    );
}

#[test]
fn a_44_1_khz_device_in_a_44_1_khz_graph_copies() {
    let config = AudioGraphConfig::new(
        rbs_core::media::AudioFormat::new(SampleRate::HZ_44100, ChannelLayout::Stereo).unwrap(),
        441,
        rbs_audio::DEFAULT_LATENCY,
    )
    .unwrap();
    let mut r = Rig::new(
        Script {
            rate: SampleRate::HZ_44100,
            packet: 441,
            drift: 1e-4,
            ..Script::default()
        },
        config,
        InputParams::NONE,
    );
    r.run(1_000);
    let c = r.stats.read();
    assert_eq!(c.resyncs, 0);
    assert!(c.copy_frames > 900 * 441, "{} copied", c.copy_frames);
    assert!(c.slews > 0);
}
