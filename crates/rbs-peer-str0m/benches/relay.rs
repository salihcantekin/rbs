//! What the relay adds per datagram on the owner thread (ADR-0243 decision 1, P15):
//! wrapping a 1,150-byte media datagram for the relay (ChannelData and, before the
//! channel is bound, a Send indication) and unwrapping one that arrives. The direct
//! path's cost for the same datagram is the `to_vec` copy the engine does anyway,
//! measured as `direct_copy`. Run `cargo bench -p rbs-peer-str0m --bench relay`.

#![allow(missing_docs, clippy::unwrap_used)]

use std::hint::black_box;
use std::net::SocketAddr;
use std::time::Instant;

use criterion::{Criterion, criterion_group, criterion_main};
use rbs_peer_str0m::turn::{Inbound, TurnClient};

fn bench(c: &mut Criterion) {
    let server: SocketAddr = "203.0.113.5:3478".parse().unwrap();
    let relayed: SocketAddr = "203.0.113.5:50000".parse().unwrap();
    let peer: SocketAddr = "198.51.100.7:40000".parse().unwrap();
    let data = vec![0x80u8; 1150];
    let id = [1u8; 12];
    let mut out = Vec::with_capacity(1300);
    c.bench_function("direct_copy_1150", |b| b.iter(|| black_box(data.to_vec())));
    let bound = TurnClient::allocated_for_bench(server, relayed, peer, true);
    c.bench_function("relay_wrap_channel_data_1150", |b| {
        b.iter(|| {
            bound.wrap(peer, &data, &mut out, &id);
            black_box(out.clone())
        })
    });
    let unbound = TurnClient::allocated_for_bench(server, relayed, peer, false);
    c.bench_function("relay_wrap_send_indication_1150", |b| {
        b.iter(|| {
            unbound.wrap(peer, &data, &mut out, &id);
            black_box(out.clone())
        })
    });
    let mut bound = bound;
    let mut framed = Vec::new();
    bound.wrap(peer, &data, &mut framed, &id);
    let now = Instant::now();
    c.bench_function("relay_unwrap_channel_data_1150", |b| {
        b.iter(|| match bound.handle(server, black_box(&framed), now) {
            Inbound::Data(_, d) => black_box(d.len()),
            _ => 0,
        })
    });
}

criterion_group!(benches, bench);
criterion_main!(benches);
