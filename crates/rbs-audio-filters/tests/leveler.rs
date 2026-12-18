//! Leveler (ADR-0092 decisions 5 and 6, ADR-0271): it rides a quiet or loud programme
//! toward the target within its limits, holds below the gate, moves its gain no faster
//! than the slew limit per sample, and does not allocate.

#![allow(clippy::expect_used)]

use rbs_audio_filters::leveler::{LEVELER, Leveler, LevelerDsp};
use rbs_audio_filters::{AudioDsp, AudioFilterType, DspSetup, conformance};
use rbs_core::media::AudioFormat;
use rbs_params::{Value, Values};

const FRAMES: usize = 480;
const RATE: f32 = 48_000.0;

fn setup() -> DspSetup {
    DspSetup::new(AudioFormat::STEREO_48K, FRAMES as u32)
}

fn values(pairs: &[(&str, Value)]) -> Values {
    Values::from_pairs(&Leveler as &dyn AudioFilterType, pairs.iter().copied()).expect("valid")
}

/// A 1 kHz sine of peak `amp`, sample `n`. A full-scale 1 kHz sine on both channels
/// is about 0 LUFS (K-weighting adds 0.69 dB at 1 kHz).
fn sine(amp: f32, n: usize) -> f32 {
    amp * (2.0 * std::f32::consts::PI * 1000.0 * n as f32 / RATE).sin()
}

/// Feeds `seconds` of a sine of peak `amp` to both channels; returns the input and
/// output of the left channel.
fn run(dsp: &mut LevelerDsp, amp: f32, seconds: f32, start: usize) -> (Vec<f32>, Vec<f32>) {
    let total = (seconds * RATE) as usize;
    let (mut ins, mut outs) = (Vec::with_capacity(total), Vec::with_capacity(total));
    let mut n = start;
    while ins.len() < total {
        let mut l: Vec<f32> = (0..FRAMES).map(|i| sine(amp, n + i)).collect();
        let mut r = l.clone();
        ins.extend_from_slice(&l);
        dsp.process(&mut [&mut l[..], &mut r[..]], FRAMES);
        outs.extend_from_slice(&l);
        n += FRAMES;
    }
    (ins, outs)
}

#[test]
fn it_is_in_the_catalogue_conforms_and_has_no_latency() {
    assert!(rbs_audio_filters::registry().find(LEVELER).is_some());
    assert_eq!(conformance::check_type(&Leveler), Vec::<String>::new());
    assert_eq!(Leveler.latency_frames(setup()), 0);
}

#[test]
fn a_quiet_programme_is_raised_up_to_max_boost() {
    // About -30 LUFS against a -14 target: wants +19 dB, gets the 10 dB max boost.
    let v = values(&[
        ("max_boost", Value::Number(10.0)),
        ("speed", Value::Choice(2)),
    ]);
    let mut dsp = LevelerDsp::new(setup(), &v);
    run(&mut dsp, 0.03, 20.0, 0);
    assert!(
        (dsp.gain_db() - 10.0).abs() < 0.05,
        "gain {}",
        dsp.gain_db()
    );
}

#[test]
fn a_loud_programme_is_lowered_to_the_target_within_max_reduction() {
    // About -6 LUFS against -14: lowered by about 8 dB, inside 12.
    let v = values(&[("speed", Value::Choice(2))]);
    let mut dsp = LevelerDsp::new(setup(), &v);
    run(&mut dsp, 0.5, 30.0, 0);
    let st = dsp.short_term();
    let gain = dsp.gain_db();
    assert!(
        gain < -6.0 && gain > -10.0,
        "gain {gain} for input {st} LUFS"
    );
    assert!((st + gain + 14.0).abs() < 0.5, "output {} LUFS", st + gain);
    // Max reduction 2 dB caps it.
    let v = values(&[
        ("speed", Value::Choice(2)),
        ("max_reduction", Value::Number(2.0)),
    ]);
    let mut dsp = LevelerDsp::new(setup(), &v);
    run(&mut dsp, 0.5, 30.0, 0);
    assert!((dsp.gain_db() + 2.0).abs() < 0.05, "gain {}", dsp.gain_db());
}

#[test]
fn below_the_gate_the_gain_holds() {
    let v = values(&[
        ("max_boost", Value::Number(10.0)),
        ("speed", Value::Choice(2)),
    ]);
    let mut dsp = LevelerDsp::new(setup(), &v);
    // Room noise at about -60 LUFS, under the -50 gate: nothing is raised.
    run(&mut dsp, 0.001, 10.0, 0);
    assert_eq!(dsp.gain_db(), 0.0);
    // A loud passage brings the gain down; the silence after it keeps that gain.
    run(&mut dsp, 0.5, 10.0, 0);
    let held = dsp.gain_db();
    assert!(held < -2.0, "gain {held}");
    run(&mut dsp, 0.0, 10.0, 0);
    // The short-term window empties within 3 s; the gain still moves for a step or
    // two of smoothing, then holds.
    let after = dsp.gain_db();
    run(&mut dsp, 0.0, 5.0, 0);
    assert_eq!(dsp.gain_db(), after);
}

#[test]
fn the_gain_moves_smoothly_within_the_slew_limit() {
    // Fast: 6 dB/s. A level jump makes the gain move; the per-sample change of the
    // applied gain (output over input) stays within 6 dB/s.
    let v = values(&[
        ("max_boost", Value::Number(20.0)),
        ("speed", Value::Choice(2)),
    ]);
    let mut dsp = LevelerDsp::new(setup(), &v);
    let (i1, o1) = run(&mut dsp, 0.02, 4.0, 0);
    let (i2, o2) = run(&mut dsp, 0.6, 4.0, i1.len());
    let ins: Vec<f32> = i1.into_iter().chain(i2).collect();
    let outs: Vec<f32> = o1.into_iter().chain(o2).collect();
    let per_sample = 6.0 / RATE;
    let mut last: Option<(usize, f32)> = None;
    for (n, (x, y)) in ins.iter().zip(&outs).enumerate() {
        if x.abs() < 0.01 {
            continue;
        }
        let g = 20.0 * (y / x).log10();
        if let Some((m, h)) = last {
            let bound = per_sample * (n - m) as f32 + 1.0e-3;
            assert!((g - h).abs() <= bound, "sample {n}: {h} -> {g} dB");
        }
        last = Some((n, g));
    }
}

#[test]
fn process_and_set_do_not_allocate() {
    let mut dsp = LevelerDsp::new(setup(), &values(&[]));
    let other = values(&[
        ("target", Value::Number(-23.0)),
        ("speed", Value::Choice(1)),
    ]);
    let mut l: Vec<f32> = (0..FRAMES).map(|n| sine(0.3, n)).collect();
    let mut r = l.clone();
    let info = allocation_counter::measure(|| {
        for _ in 0..40 {
            dsp.set(&other);
            dsp.process(&mut [&mut l[..], &mut r[..]], FRAMES);
        }
    });
    assert_eq!(info.count_total, 0);
}
