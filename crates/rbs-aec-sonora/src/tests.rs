#![allow(clippy::expect_used)]
use super::*;
use rbs_aec::block_len;

const RATE: u32 = 48_000;

/// Deterministic speech-like noise (xorshift through a one-pole low-pass).
fn noise(len: usize, seed: u32) -> Vec<f32> {
    let (mut s, mut lp) = (seed, 0.0f32);
    (0..len)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            lp = 0.9 * lp + 0.1 * ((s as f32 / u32::MAX as f32) - 0.5);
            lp * 3.0
        })
        .collect()
}

/// The reference through a 50 ms delay and a decaying room response.
fn room(reference: &[f32]) -> Vec<f32> {
    let ir: Vec<f32> = (0..400)
        .map(|k| (k as f32 * -0.015).exp() * if k % 7 == 0 { 0.3 } else { 0.05 })
        .collect();
    let delay = 2400;
    (0..reference.len())
        .map(|i| {
            ir.iter()
                .enumerate()
                .filter(|(k, _)| i >= delay + k)
                .map(|(k, h)| h * reference[i - delay - k])
                .sum()
        })
        .collect()
}

fn energy(s: &[f32]) -> f64 {
    s.iter().map(|x| f64::from(*x).powi(2)).sum()
}

#[test]
fn conforms_to_the_port() {
    rbs_aec::conformance::run_all(&SonoraAecFactory);
}

#[test]
#[ignore = "slow: 15 s of audio through the AEC in a debug build"]
fn slow_echo_is_cancelled_after_convergence() {
    let n = block_len(RATE);
    let blocks = 1500; // 15 s of audio, runs in well under a second
    let reference = noise(blocks * n, 12345);
    let echo = room(&reference);
    let mut aec = SonoraAecFactory
        .create(&AecSettings::new(RATE))
        .expect("create");
    let mut out = vec![0.0f32; n];
    let (mut e_in, mut e_out) = (0.0, 0.0);
    for b in 0..blocks {
        let r = &reference[b * n..(b + 1) * n];
        let c = &echo[b * n..(b + 1) * n];
        aec.analyze_reference(r).expect("reference");
        aec.cancel(c, &mut out).expect("cancel");
        if b >= blocks - 500 {
            e_in += energy(c);
            e_out += energy(&out);
        }
    }
    let erle = 10.0 * (e_in / e_out.max(1e-30)).log10();
    assert!(erle >= 25.0, "echo only {erle:.1} dB down");
}

#[test]
fn near_end_speech_passes_while_nothing_is_played() {
    let n = block_len(RATE);
    let blocks = 100;
    let near = noise(blocks * n, 4242);
    let silence = vec![0.0f32; n];
    let mut aec = SonoraAecFactory
        .create(&AecSettings::new(RATE))
        .expect("create");
    let mut out = vec![0.0f32; n];
    let (mut near_e, mut out_e) = (0.0, 0.0);
    for b in 0..blocks {
        let mic = &near[b * n..(b + 1) * n];
        aec.analyze_reference(&silence).expect("reference");
        aec.cancel(mic, &mut out).expect("cancel");
        if b >= 50 {
            near_e += energy(mic);
            out_e += energy(&out);
        }
    }
    let loss_db = 10.0 * (near_e / out_e.max(1e-30)).log10();
    assert!(
        loss_db.abs() < 3.0,
        "the microphone alone changed by {loss_db:.1} dB"
    );
}

#[test]
fn the_block_path_does_not_allocate() {
    let n = block_len(RATE);
    let reference = noise(300 * n, 1);
    let echo = room(&reference);
    let mut aec = SonoraAecFactory
        .create(&AecSettings::new(RATE))
        .expect("create");
    let mut out = vec![0.0f32; n];
    // Warm up: the first blocks may size lazy state.
    for b in 0..100 {
        aec.analyze_reference(&reference[b * n..(b + 1) * n])
            .expect("reference");
        aec.cancel(&echo[b * n..(b + 1) * n], &mut out)
            .expect("cancel");
    }
    let info = allocation_counter::measure(|| {
        for b in 100..300 {
            let _ = aec.analyze_reference(&reference[b * n..(b + 1) * n]);
            let _ = aec.cancel(&echo[b * n..(b + 1) * n], &mut out);
        }
    });
    assert_eq!(info.count_total, 0, "{info:?}");
}

#[test]
fn a_poisoned_canceller_passes_the_microphone_through() {
    let settings = AecSettings::new(RATE);
    let apm = AudioProcessing::builder()
        .config(Config {
            echo_canceller: Some(SonoraAec::default()),
            ..Default::default()
        })
        .capture_config(StreamConfig::new(RATE, 1))
        .render_config(StreamConfig::new(RATE, 1))
        .build();
    let mut aec = SonoraAecCanceller {
        settings,
        apm,
        reference_out: vec![0.0; block_len(RATE)],
        poisoned: false,
    };
    aec.poison_for_test();
    let mic = noise(block_len(RATE), 5);
    let mut out = vec![0.0f32; block_len(RATE)];
    assert!(aec.cancel(&mic, &mut out).is_err());
    assert_eq!(mic, out, "the microphone must not be silenced");
    assert!(aec.analyze_reference(&mic).is_err());
}
