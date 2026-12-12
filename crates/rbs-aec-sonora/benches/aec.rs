#![allow(clippy::expect_used)]
//! Cost of one 10 ms block (reference plus microphone) at 48 kHz mono (ADR-0207).
use criterion::{Criterion, criterion_group, criterion_main};
use rbs_aec::{AecSettings, EchoCancellerFactory, block_len};
use rbs_aec_sonora::SonoraAecFactory;

fn bench(c: &mut Criterion) {
    let n = block_len(48_000);
    let mut aec = SonoraAecFactory
        .create(&AecSettings::new(48_000))
        .expect("create");
    let reference: Vec<f32> = (0..n).map(|i| ((i as f32) * 0.05).sin() * 0.3).collect();
    let mic: Vec<f32> = reference.iter().map(|x| x * 0.2).collect();
    let mut out = vec![0.0f32; n];
    c.bench_function("aec_block_48k", |b| {
        b.iter(|| {
            aec.analyze_reference(&reference).expect("reference");
            aec.cancel(&mic, &mut out).expect("cancel");
        })
    });
}
criterion_group!(benches, bench);
criterion_main!(benches);
