#![allow(missing_docs)] // criterion_group! generates undocumented items.
#![allow(clippy::unwrap_used, clippy::expect_used)] // Benches fail by panicking.

//! Texture pool hot path (perf audit R-18): the acquire and release of a compositor's
//! canvas each tick, with the end-of-tick trim.

use criterion::{Criterion, criterion_group, criterion_main};
use rbs_gpu::{GpuContext, GpuRequest, TextureDesc, TexturePool};

fn bench(c: &mut Criterion) {
    let ctx = match GpuContext::new(&GpuRequest {
        allow_software: true,
        ..GpuRequest::default()
    }) {
        Ok(ctx) => ctx,
        Err(e) => {
            eprintln!("SKIPPED pool benchmarks: {e}");
            return;
        }
    };
    let mut pool = TexturePool::new();
    // Other descriptions in the pool, as a scene with sources and filters has.
    let others: Vec<_> = (1..12u32)
        .map(|i| {
            pool.acquire(&ctx, &TextureDesc::canvas(16 * i, 16))
                .unwrap()
        })
        .collect();
    let desc = TextureDesc::canvas(1920, 1080);
    let mut held = pool.acquire(&ctx, &desc).unwrap();
    c.bench_function("pool_canvas_tick", |b| {
        b.iter(|| {
            let next = pool.acquire(&ctx, &desc).unwrap();
            pool.release(held).unwrap();
            held = next;
            pool.trim_idle(120);
        });
    });
    drop(others);
}

criterion_group!(benches, bench);
criterion_main!(benches);
