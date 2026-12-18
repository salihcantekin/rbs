//! Cost of the lock-free hand-off between an OS capture callback thread and the render
//! thread: publishing a slot (producer side) and taking plus releasing it (render side).
//! The OS-specific parts (GPU copy, fence signal, OS callbacks) are outside this
//! measurement.

use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};
use rbs_capture::handoff::{FrameMeta, FramePacing, PACED_PENDING_LIMIT, Ring, paced_ring_slots};
use rbs_core::time::Timestamp;

fn handoff(c: &mut Criterion) {
    let ring = Ring::new(&[1, 2, 3, 4, 5]);
    let meta = FrameMeta::new(1, 1, 1, 1920, 1080).with_sync_value(1);
    c.bench_function("handoff/publish+take+release", |b| {
        b.iter(|| {
            if let Some(slot) = ring.claim() {
                ring.publish(slot, black_box(meta));
            }
            if let Some((slot, m)) = ring.take() {
                black_box(m);
                ring.release(slot as u64);
            }
        })
    });
    c.bench_function("handoff/take_none", |b| b.iter(|| black_box(ring.take())));

    // The paced read (ADR-0265) on a camera ring (three in flight, three waiting, one
    // filling): one frame per tick, 30 fps time line.
    let ids: Vec<u64> = (1..=paced_ring_slots(3) as u64).collect();
    let paced = Ring::new(&ids).with_pending_limit(PACED_PENDING_LIMIT);
    let mut pacing = FramePacing::new();
    let mut seq = 0u64;
    c.bench_function("handoff/publish+take_due+release", |b| {
        b.iter(|| {
            seq += 1;
            let time = seq * 33_333_333;
            if let Some(slot) = paced.claim() {
                paced.publish(slot, black_box(FrameMeta::new(time, seq, time, 1920, 1080)));
            }
            if let Some((slot, m)) = paced.take_due(&mut pacing, Timestamp::from_nanos(time + 1)) {
                black_box(m);
                paced.release(slot as u64);
            }
        })
    });
    c.bench_function("handoff/take_due_none", |b| {
        b.iter(|| {
            black_box(paced.take_due(&mut pacing, Timestamp::from_nanos(seq * 33_333_333 + 2)))
        })
    });
}

criterion_group!(benches, handoff);
criterion_main!(benches);
