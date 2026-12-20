//! Micro-benchmark of the SRT receive path per packet: parse, peer and socket
//! checks, store in the receive buffer, decrypt (AES-128-CTR) when encrypted,
//! timers, and the TSBPD release. No socket: the receiver is fed pre-built
//! 1316-byte data packets. Run with `cargo bench -p rbs-srt --bench recv`.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::hint::black_box;
use std::time::{Duration, Instant};

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use rbs_srt::bench::RecvBench;

const BATCH: usize = 20_000;

fn per_packet(c: &mut Criterion, name: &str, encrypted: bool) {
    let mut group = c.benchmark_group("recv");
    group.throughput(Throughput::Bytes(1316));
    group.bench_function(name, |b| {
        b.iter_custom(|iters| {
            let mut total = Duration::ZERO;
            let mut left = iters;
            while left > 0 {
                // Set-up (the handshake and building the packets) is not timed.
                let mut bench = RecvBench::new(encrypted, BATCH).unwrap();
                let n = left.min(BATCH as u64);
                let start = Instant::now();
                for _ in 0..n {
                    black_box(bench.step());
                }
                total += start.elapsed();
                left -= n;
            }
            total
        });
    });
    group.finish();
}

fn bench(c: &mut Criterion) {
    per_packet(c, "plain_packet", false);
    per_packet(c, "aes128_packet", true);
}

criterion_group!(benches, bench);
criterion_main!(benches);
