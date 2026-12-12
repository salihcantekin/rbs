//! Hot-path numbers for the guest source's picture hand-off (spec `guest-source.md`,
//! `hot-paths.md`): the render thread's `take_due` with nothing waiting (the idle path
//! of every tick), `take_due` of a waiting picture plus `give_back`, and the worker's
//! `publish`. Run `cargo bench -p rbs-sources --bench guest_handoff` on release.

use rbs_core::media::{
    Bytes, ColorSpace, PixelFormat, PlaneLayout, Size, SystemFrame, VideoFormat, VideoFrame,
};
use rbs_core::time::Timestamp;
use rbs_sources::guest::{Due, GuestPictures};

use criterion::{Criterion, criterion_group, criterion_main};

fn frame(at_ns: u64) -> VideoFrame {
    let format = VideoFormat::new(Size::new(2, 2), PixelFormat::Rgba8, ColorSpace::SRGB);
    let planes = [PlaneLayout {
        offset: 0,
        stride: 8,
    }];
    let f = match SystemFrame::new(format, Bytes::from(vec![0u8; 16]), &planes) {
        Ok(f) => f,
        Err(e) => panic!("bench frame: {e:?}"),
    };
    VideoFrame::system(Timestamp::from_nanos(at_ns), f, None)
}

fn bench(c: &mut Criterion) {
    let q = GuestPictures::new();
    let now = Timestamp::from_nanos(1_000_000_000);
    c.bench_function("guest_take_due_idle", |b| {
        b.iter(|| std::hint::black_box(q.take_due(now)));
    });

    // One waiting picture taken and given back per iteration, timed on its own; the
    // worker side (publish, which also frees what was given back) is not timed.
    c.bench_function("guest_take_due_and_give_back", |b| {
        b.iter_custom(|iters| {
            let mut total = std::time::Duration::ZERO;
            for _ in 0..iters {
                q.publish(frame(500));
                let start = std::time::Instant::now();
                if let Some(f) = std::hint::black_box(q.take_due(now)) {
                    let _ = q.give_back(f);
                }
                total += start.elapsed();
            }
            total
        });
    });

    // The node's call since the blank on a pairing's end: `take` (one load idle).
    c.bench_function("guest_take_idle", |b| {
        b.iter(|| std::hint::black_box(matches!(q.take(now), Due::Nothing)));
    });
    c.bench_function("guest_take_and_give_back", |b| {
        b.iter_custom(|iters| {
            let mut total = std::time::Duration::ZERO;
            for _ in 0..iters {
                q.publish(frame(500));
                let start = std::time::Instant::now();
                if let Due::Picture(f) = std::hint::black_box(q.take(now)) {
                    let _ = q.give_back(f);
                }
                total += start.elapsed();
            }
            total
        });
    });

    c.bench_function("guest_publish_worker", |b| {
        let mut t = 0;
        b.iter_batched(
            || {
                t += 1;
                frame(t)
            },
            |f| q.publish(f),
            criterion::BatchSize::SmallInput,
        );
    });
}

criterion_group!(benches, bench);
criterion_main!(benches);
