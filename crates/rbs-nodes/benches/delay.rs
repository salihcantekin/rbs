//! One output tick of the stream delay queue (hot path, P15; ADR-0250): the packets
//! of one 10 ms tick (a 30 fps video frame every third tick, about one 48 kHz AAC
//! packet a tick) pushed and the due ones released. `delayed`: a full 10 s queue
//! that never joined (packets pass unchanged). `safe`: after a safe cut, packets pass
//! at once, re-stamped, with the safe run taken.
//!
//! Run: `cargo bench -p rbs-nodes --bench delay`.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)] // Benchmark harness.

use std::hint::black_box;
use std::time::Duration;

use bytes::Bytes;
use criterion::{Criterion, criterion_group, criterion_main};
use rbs_core::media::{BitstreamFormat, CodecId, EncodedPacket, StreamIndex};
use rbs_core::time::Timestamp;
use rbs_nodes::delay::{DelayLimits, DelayQueue};
use rbs_nodes::replay::RingEntry;

const V: StreamIndex = StreamIndex(0);
const A: StreamIndex = StreamIndex(1);
const TICK: u64 = 10_000_000;
const VIDEO: u64 = 33_333_333;
const AUDIO: u64 = 21_333_333;

struct Feed {
    v: u64,
    a: u64,
    now: u64,
}

impl Feed {
    /// Pushes this tick's packets and releases the due ones.
    fn tick(&mut self, q: &mut DelayQueue, dropped: &mut Vec<RingEntry>, sent: &mut u64) {
        self.now += TICK;
        while self.v * VIDEO <= self.now {
            let t = Timestamp::from_nanos(self.v * VIDEO);
            let packet = EncodedPacket::new(
                CodecId::H264,
                BitstreamFormat::AnnexB,
                t,
                t,
                self.v.is_multiple_of(60),
                Bytes::from_static(&[0; 64]),
            )
            .unwrap();
            q.push(RingEntry { stream: V, packet }, dropped, &mut |_| {
                *sent += 1
            });
            self.v += 1;
        }
        while self.a * AUDIO <= self.now {
            let t = Timestamp::from_nanos(self.a * AUDIO);
            let packet = EncodedPacket::new(
                CodecId::Aac,
                BitstreamFormat::Raw,
                t,
                t,
                true,
                Bytes::from_static(&[0; 16]),
            )
            .unwrap()
            .with_duration(Duration::from_nanos(AUDIO));
            q.push(RingEntry { stream: A, packet }, dropped, &mut |_| {
                *sent += 1
            });
            self.a += 1;
        }
        q.release(Timestamp::from_nanos(self.now), &mut |e| {
            black_box(&e);
            *sent += 1;
        });
        dropped.clear();
    }
}

fn queue() -> DelayQueue {
    DelayQueue::new(
        DelayLimits {
            delay: Duration::from_secs(10),
            memory_limit: 64 << 20,
            capacity: 4_096,
            frame: Duration::from_nanos(VIDEO),
        },
        V,
        2,
    )
}

fn bench(c: &mut Criterion) {
    let mut group = c.benchmark_group("delay_tick");
    for safe in [false, true] {
        let name = if safe { "safe" } else { "delayed" };
        group.bench_function(name, |b| {
            let mut q = queue();
            let mut dropped = Vec::with_capacity(4_096);
            let mut feed = Feed { v: 0, a: 0, now: 0 };
            let mut sent = 0_u64;
            // Fill the 10 s queue first.
            for _ in 0..1_100 {
                feed.tick(&mut q, &mut dropped, &mut sent);
            }
            if safe {
                q.safe_cut(
                    Timestamp::from_nanos(feed.now),
                    Duration::ZERO,
                    &mut dropped,
                );
                for _ in 0..300 {
                    feed.tick(&mut q, &mut dropped, &mut sent);
                }
            }
            b.iter(|| feed.tick(&mut q, &mut dropped, &mut sent));
            black_box(sent);
        });
    }
    group.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
