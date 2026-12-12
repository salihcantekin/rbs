//! Block cost of the echo cancellation filter at 48 kHz stereo, 480 frames (ADR-0207, P15).
//!
//! Run: `cargo bench -p rbs-audio-filters --bench echo`.

#![allow(clippy::expect_used)]

use std::hint::black_box;
use std::sync::Arc;

use criterion::{Criterion, criterion_group, criterion_main};
use rbs_aec_sonora::SonoraAecFactory;
use rbs_audio_filters::echo::{EchoCancel, install_canceller_factory, register_reference};
use rbs_audio_filters::{AudioFilterType, DspSetup};
use rbs_core::media::AudioFormat;
use rbs_params::Values;

const FRAMES: usize = 480;

fn bench(c: &mut Criterion) {
    install_canceller_factory(Arc::new(SonoraAecFactory));
    let producer = register_reference(0);
    let setup = DspSetup::new(AudioFormat::STEREO_48K, FRAMES as u32);
    let mut dsp = EchoCancel
        .make(
            setup,
            &Values::defaults(&EchoCancel as &dyn AudioFilterType),
        )
        .expect("make");
    let reference: Vec<f32> = (0..FRAMES).map(|i| (i as f32 * 0.05).sin() * 0.3).collect();
    let mic: Vec<f32> = reference.iter().map(|x| x * 0.2).collect();
    c.bench_function("echo_cancel_block", |b| {
        let (mut l, mut r) = (mic.clone(), mic.clone());
        b.iter(|| {
            producer.push(&reference);
            l.copy_from_slice(&mic);
            r.copy_from_slice(&mic);
            dsp.process(&mut [&mut l[..], &mut r[..]], FRAMES);
            black_box((&l, &r));
        });
    });
}

criterion_group!(benches, bench);
criterion_main!(benches);
