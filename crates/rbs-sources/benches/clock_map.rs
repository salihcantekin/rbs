//! Hot-path numbers for the shared network timeline's clock map (ADR-0229 decision 7,
//! ADR-0243 decision 4): `ClockMap::observe` per received frame, averaged over a
//! stream of 30 frames a second with jitter, so the once-a-second refit is included.
//! Run `cargo bench -p rbs-sources --bench clock_map` on release.

use rbs_core::time::Timestamp;
use rbs_sources::guest::auto_target::AutoTarget;
use rbs_sources::timeline::{ClockMap, ClockMapConfig};

use criterion::{Criterion, criterion_group, criterion_main};

/// 120 s of 30 fps frames: sender time, arrival with a 40 ms offset and up to 30 ms
/// of jitter from a fixed pseudo-random sequence.
fn frames() -> Vec<(u64, Timestamp)> {
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    (0..3600u64)
        .map(|i| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let sender = 1_000_000_000 + i * 33_333_333;
            let jitter = seed % 30_000_000;
            (sender, Timestamp::from_nanos(sender + 40_000_000 + jitter))
        })
        .collect()
}

fn bench(c: &mut Criterion) {
    let stream = frames();
    c.bench_function("clock_map_observe_120s_30fps", |b| {
        b.iter(|| {
            let mut map = ClockMap::new();
            for &(sender, arrived) in &stream {
                map.observe(sender, arrived);
            }
            std::hint::black_box(map.map(stream[stream.len() - 1].0))
        });
    });
    c.bench_function("clock_map_observe_120s_30fps_guest", |b| {
        b.iter(|| {
            let mut map = ClockMap::with_config(ClockMapConfig::GUEST);
            for &(sender, arrived) in &stream {
                map.observe(sender, arrived);
            }
            std::hint::black_box(map.map(stream[stream.len() - 1].0))
        });
    });
}

/// The automatic jitter target's per-frame bookkeeping (ADR-0243 decision 3) over the
/// same stream: lateness against a fixed map, once-a-second roll included.
fn bench_auto_target(c: &mut Criterion) {
    let stream = frames();
    c.bench_function("auto_target_observe_120s_30fps", |b| {
        b.iter(|| {
            let mut auto = AutoTarget::new();
            for &(sender, arrived) in &stream {
                let late = arrived.saturating_since(Timestamp::from_nanos(sender + 40_000_000));
                auto.observe(arrived, late, 0, 0.0);
            }
            std::hint::black_box(auto.target())
        });
    });
}

criterion_group!(benches, bench, bench_auto_target);
criterion_main!(benches);
