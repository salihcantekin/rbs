#![allow(clippy::expect_used)] // test code
//! The suite every adapter passes: `run_all(&factory)`.

use crate::{AecError, AecSettings, EchoCancellerFactory, SUPPORTED_RATES, block_len};

/// Runs every check; panics with the failing check's name (test code only).
pub fn run_all(factory: &dyn EchoCancellerFactory) {
    rejects_unsupported_rate(factory);
    rejects_wrong_block_lengths(factory);
    accepts_every_supported_rate(factory);
    silence_in_silence_out(factory);
}

fn rejects_unsupported_rate(f: &dyn EchoCancellerFactory) {
    assert!(matches!(
        f.create(&AecSettings::new(44_100)),
        Err(AecError::UnsupportedRate(44_100))
    ));
}

fn rejects_wrong_block_lengths(f: &dyn EchoCancellerFactory) {
    let mut aec = f.create(&AecSettings::new(48_000)).expect("create");
    let n = block_len(48_000);
    let (ok, short) = (vec![0.0f32; n], vec![0.0f32; n - 1]);
    let mut out = vec![0.0f32; n];
    assert!(matches!(
        aec.analyze_reference(&short),
        Err(AecError::BadBlock { .. })
    ));
    assert!(matches!(
        aec.cancel(&short, &mut out),
        Err(AecError::BadBlock { .. })
    ));
    assert!(matches!(
        aec.cancel(&ok, &mut out[..n - 1]),
        Err(AecError::BadBlock { .. })
    ));
}

fn accepts_every_supported_rate(f: &dyn EchoCancellerFactory) {
    for rate in SUPPORTED_RATES {
        let mut aec = f.create(&AecSettings::new(rate)).expect("create");
        assert_eq!(aec.settings().sample_rate_hz, rate);
        let n = block_len(rate);
        let block = vec![0.1f32; n];
        let mut out = vec![0.0f32; n];
        aec.analyze_reference(&block).expect("reference");
        aec.cancel(&block, &mut out).expect("cancel");
        assert!(out.iter().all(|s| s.is_finite()));
    }
}

fn silence_in_silence_out(f: &dyn EchoCancellerFactory) {
    let mut aec = f.create(&AecSettings::new(48_000)).expect("create");
    let n = block_len(48_000);
    let (zero, mut out) = (vec![0.0f32; n], vec![1.0f32; n]);
    for _ in 0..50 {
        aec.analyze_reference(&zero).expect("reference");
        aec.cancel(&zero, &mut out).expect("cancel");
    }
    assert!(
        out.iter().all(|s| s.abs() < 1e-3),
        "silence must stay silent"
    );
}
