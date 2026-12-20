//! The ingest adapter: the driver's port rules on an injected clock against the
//! test sender (no socket, no real time), then a few loopback socket tests of the
//! session (start, stop, binding, our own sender) with real time only as a hang
//! guard (ADR-0032).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::net::UdpSocket;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use rbs_core::time::{Clock, MonotonicClock, Timestamp};
use rbs_ingest::conformance::ItemChecker;
use rbs_ingest::{
    ConfigError, IngestConfig, IngestItem, IngestMode, IngestState, LossReason, RefusalReason,
    Secret, StartError,
};

use super::driver::{Driver, Shared, timestamp};
use super::*;
use crate::packet;
use crate::recv::tests::peer::Peer;
use crate::recv::tests::{PEER, RX, Seeded, payload};

const MS: Duration = Duration::from_millis(1);

type DropFilter = Box<dyn FnMut(&[u8]) -> bool>;

/// A driver and a test sender wired back to back, delivering at once; the test
/// filter may drop datagrams.
struct Rig {
    now: Duration,
    driver: Driver,
    shared: Arc<Shared>,
    peer: Peer,
    rings: Arc<AtomicU32>,
    checker: ItemChecker,
    items: Vec<IngestItem>,
    drop: DropFilter,
}

fn recv_config(mode: Mode) -> recv::Config {
    recv::Config {
        mode,
        latency_ms: 120,
        passphrase: None,
        key_length: KeyLength::Aes128,
        stream_id: None,
    }
}

impl Rig {
    fn new(cfg: recv::Config, bound: usize, setup: impl FnOnce(&mut Peer)) -> Self {
        let now = Duration::from_secs(20);
        let mode = match cfg.mode {
            Mode::Caller(_) => IngestMode::Caller,
            Mode::Listener => IngestMode::Listener,
        };
        let rx = Receiver::new(cfg, Box::new(Seeded(11)), now);
        let shared = Shared::new(bound);
        let rings = Arc::new(AtomicU32::new(0));
        let counter = Arc::clone(&rings);
        let mut driver = Driver::new(
            rx,
            mode,
            Arc::clone(&shared),
            Arc::new(move || {
                counter.fetch_add(1, Ordering::Relaxed);
            }),
        );
        match mode {
            IngestMode::Listener => driver.state(IngestState::Listening),
            IngestMode::Caller => driver.state(IngestState::Connecting),
        }
        let mut peer = Peer::new(PEER, RX, mode == IngestMode::Caller, 3);
        setup(&mut peer);
        peer.call(now);
        Self {
            now,
            driver,
            shared,
            peer,
            rings,
            checker: ItemChecker::new(mode),
            items: Vec::new(),
            drop: Box::new(|_| false),
        }
    }

    /// Moves datagrams both ways until quiet.
    fn exchange(&mut self) {
        for _ in 0..16 {
            let mut moved = false;
            while let Some(t) = self.driver.rx.poll_transmit() {
                moved = true;
                if !(self.drop)(&t.data) {
                    self.peer.handle(self.now, RX, &t.data);
                }
                self.driver.rx.recycle(t.data);
            }
            for (_, d) in std::mem::take(&mut self.peer.out) {
                moved = true;
                if !(self.drop)(&d) {
                    self.driver.datagram(self.now, PEER, &d);
                }
            }
            if !moved {
                break;
            }
        }
    }

    /// Runs 1 ms ticks for `d`, taking items every tick when `take`.
    fn run(&mut self, d: Duration, take: bool) {
        let end = self.now + d;
        while self.now < end {
            self.now += MS;
            self.exchange();
            self.driver.timer(self.now);
            self.exchange();
            if take {
                self.take();
            }
        }
    }

    fn take(&mut self) {
        let start = self.items.len();
        lock(&self.shared.outbox).take(&mut self.items);
        let at = timestamp(self.now);
        for item in &self.items[start..] {
            if let Err(v) = self.checker.check(item, at) {
                panic!("{v}");
            }
        }
    }

    fn stream(&mut self, n: u32, take: bool) {
        for i in 0..n {
            let now = self.now;
            self.peer.send(now, &payload(i));
            self.run(MS, take);
        }
    }

    fn chunks(&self) -> Vec<&rbs_ingest::IngestChunk> {
        self.items
            .iter()
            .filter_map(|i| match i {
                IngestItem::Chunk(c) => Some(c),
                _ => None,
            })
            .collect()
    }

    fn states(&self) -> Vec<IngestState> {
        self.items
            .iter()
            .filter_map(|i| match i {
                IngestItem::State(s) => Some(*s),
                _ => None,
            })
            .collect()
    }
}

#[test]
fn chunks_come_out_at_their_release_time_in_batches_with_one_ring_each() {
    let mut r = Rig::new(recv_config(Mode::Listener), 1 << 20, |_| {});
    r.run(20 * MS, true);
    let rings_before = r.rings.load(Ordering::Relaxed);
    let start = r.now;
    r.stream(300, true);
    r.run(300 * MS, true);
    let chunks = r.chunks();
    assert_eq!(chunks.len(), 300);
    for (i, c) in chunks.iter().enumerate() {
        assert_eq!(c.data, payload(i as u32));
        assert!(!c.after_gap);
    }
    // 300 packets over 600 ms: at most one data ring per 5 ms.
    let rings = r.rings.load(Ordering::Relaxed) - rings_before;
    let elapsed = (r.now - start).as_millis() as u32;
    assert!(rings <= elapsed / 5 + 1, "{rings} rings in {elapsed} ms");
    assert!(rings >= 50, "{rings}");
    assert_eq!(
        r.states(),
        vec![IngestState::Listening, IngestState::Connected]
    );
    let s = *lock(&r.shared.stats);
    assert_eq!(s.connections, 1);
    assert_eq!(s.bytes_released, 300 * 1316);
    assert_eq!(s.effective_latency, Some(Duration::from_millis(120)));
    assert!(s.rtt.is_some());
}

#[test]
fn a_packet_lost_for_good_marks_the_next_chunk_and_is_counted() {
    let mut r = Rig::new(recv_config(Mode::Listener), 1 << 20, |_| {});
    r.run(20 * MS, true);
    let lost = packet::seq_add(r.peer.isn, 7);
    r.peer.refuse_rexmit.push(lost);
    r.drop = Box::new(move |d| packet::parse_data(d).is_some_and(|p| p.seq == lost));
    r.stream(20, true);
    r.run(300 * MS, true);
    let chunks = r.chunks();
    assert_eq!(chunks.len(), 19);
    let gaps: Vec<usize> = (0..19).filter(|i| chunks[*i].after_gap).collect();
    assert_eq!(gaps, vec![7]);
    let s = *lock(&r.shared.stats);
    assert_eq!((s.packets_lost, s.packets_dropped), (1, 1));
}

#[test]
fn an_owner_that_does_not_take_loses_the_oldest_chunks_never_states() {
    let mut r = Rig::new(recv_config(Mode::Listener), 5 * 1316, |_| {});
    r.run(20 * MS, false);
    r.stream(100, false);
    r.run(300 * MS, false);
    r.take();
    let chunks = r.chunks();
    assert_eq!(chunks.len(), 5, "bounded by bytes");
    assert!(chunks[0].after_gap);
    assert_eq!(chunks[4].data, payload(99), "the newest are kept");
    assert_eq!(
        r.states(),
        vec![IngestState::Listening, IngestState::Connected]
    );
    assert_eq!(lock(&r.shared.stats).packets_dropped, 95);
}

#[test]
fn listener_refuses_a_wrong_passphrase_then_serves_the_right_one() {
    let mut cfg = recv_config(Mode::Listener);
    cfg.passphrase = Some(b"correct horse battery".to_vec().into());
    let mut r = Rig::new(cfg, 1 << 20, |p| {
        p.passphrase = Some(b"wrong passphrase!".to_vec())
    });
    r.run(20 * MS, true);
    // A second sender with the right passphrase, from the same address.
    r.peer = Peer::new(PEER, RX, false, 4);
    r.peer.passphrase = Some(b"correct horse battery".to_vec());
    let now = r.now;
    r.peer.call(now);
    r.run(20 * MS, true);
    r.stream(10, true);
    r.run(200 * MS, true);
    assert_eq!(
        r.states(),
        vec![
            IngestState::Listening,
            IngestState::Refused(RefusalReason::Passphrase),
            IngestState::Connected
        ]
    );
    assert_eq!(r.chunks().len(), 10);
    // The end of the connection: lost, then listening again.
    let now = r.now;
    r.peer.shutdown(now);
    r.run(5 * MS, true);
    let states = r.states();
    assert_eq!(
        states[states.len() - 2..],
        [
            IngestState::Lost(LossReason::PeerClosed),
            IngestState::Listening
        ]
    );
}

#[test]
fn a_caller_refused_for_its_passphrase_reports_a_final_refusal() {
    let mut cfg = recv_config(Mode::Caller(PEER));
    cfg.passphrase = Some(b"wrong passphrase!".to_vec().into());
    let mut r = Rig::new(cfg, 1 << 20, |p| {
        p.passphrase = Some(b"correct horse battery".to_vec());
    });
    r.run(50 * MS, true);
    assert_eq!(
        r.states(),
        vec![
            IngestState::Connecting,
            IngestState::Refused(RefusalReason::Passphrase)
        ]
    );
    assert!(RefusalReason::Passphrase.is_final());
    assert_eq!(
        r.driver.outcomes.back(),
        Some(&super::driver::Outcome::Refused(RefusalReason::Passphrase))
    );
}

// ---- Sessions on loopback sockets (real time only as a hang guard). ----

fn free_port() -> u16 {
    UdpSocket::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn session_config(mode: IngestMode, host: &str, port: u16) -> IngestConfig {
    IngestConfig::new(
        mode,
        host,
        port,
        Arc::new(MonotonicClock::new()),
        Arc::new(|| {}),
    )
    .with_latency(Duration::from_millis(40))
}

/// Takes items until `pred` holds for the whole list, or panics after 10 s.
fn take_until(
    s: &mut Box<dyn IngestSession>,
    items: &mut Vec<IngestItem>,
    pred: impl Fn(&[IngestItem]) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !pred(items) {
        s.take(items);
        assert!(
            Instant::now() < deadline,
            "items so far: {:?}, {:?}",
            states_of(items),
            s.stats()
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn states_of(items: &[IngestItem]) -> Vec<IngestState> {
    items
        .iter()
        .filter_map(|i| match i {
            IngestItem::State(s) => Some(*s),
            _ => None,
        })
        .collect()
}

#[test]
fn create_validates_and_opens_nothing() {
    let f = SrtIngestFactory;
    let caps = f.probe().unwrap();
    assert!(caps.get(&rbs_ingest::caps::SCHEMES).is_some());
    let mut bad = session_config(IngestMode::Listener, "", 9000);
    bad.port = 0;
    assert!(matches!(
        f.create(bad),
        Err(rbs_ingest::CreateError::InvalidConfig(
            ConfigError::InvalidPort
        ))
    ));
    let port = free_port();
    let mut s = f
        .create(session_config(IngestMode::Listener, "127.0.0.1", port))
        .unwrap();
    // Nothing bound before start.
    drop(UdpSocket::bind(("127.0.0.1", port)).unwrap());
    let mut items = Vec::new();
    assert_eq!(s.take(&mut items), 0);
    s.start().unwrap();
    assert_eq!(s.start(), Err(StartError::AlreadyStarted));
    take_until(&mut s, &mut items, |i| !states_of(i).is_empty());
    assert_eq!(states_of(&items), vec![IngestState::Listening]);
    let t = Instant::now();
    s.stop();
    assert!(
        t.elapsed() < Duration::from_millis(500),
        "woken, not timed out"
    );
    // The port is free again at once.
    drop(UdpSocket::bind(("127.0.0.1", port)).unwrap());
    s.stop();
}

#[test]
fn a_taken_port_is_refused_and_bound_once_free() {
    let port = free_port();
    let holder = UdpSocket::bind(("127.0.0.1", port)).unwrap();
    let mut s = SrtIngestFactory
        .create(session_config(IngestMode::Listener, "127.0.0.1", port))
        .unwrap();
    s.start().unwrap();
    let mut items = Vec::new();
    take_until(&mut s, &mut items, |i| !states_of(i).is_empty());
    assert_eq!(
        states_of(&items)[0],
        IngestState::Refused(RefusalReason::PortInUse)
    );
    s.stop();
    drop(holder);
    // A host name is never resolved by a listener.
    let mut s = SrtIngestFactory
        .create(session_config(IngestMode::Listener, "localhost", port))
        .unwrap();
    s.start().unwrap();
    let mut items = Vec::new();
    take_until(&mut s, &mut items, |i| !states_of(i).is_empty());
    assert_eq!(
        states_of(&items)[0],
        IngestState::Refused(RefusalReason::BindFailed)
    );
}

#[test]
#[ignore = "slow: waits out the first 0.5 s bind back-off in real time"]
fn slow_a_listener_binds_again_once_its_port_is_free() {
    let port = free_port();
    let holder = UdpSocket::bind(("127.0.0.1", port)).unwrap();
    let mut s = SrtIngestFactory
        .create(session_config(IngestMode::Listener, "127.0.0.1", port))
        .unwrap();
    s.start().unwrap();
    let mut items = Vec::new();
    take_until(&mut s, &mut items, |i| !states_of(i).is_empty());
    drop(holder);
    take_until(&mut s, &mut items, |i| {
        states_of(i).contains(&IngestState::Listening)
    });
    assert_eq!(
        states_of(&items),
        vec![
            IngestState::Refused(RefusalReason::PortInUse),
            IngestState::Listening
        ]
    );
}

#[test]
fn a_connecting_caller_stops_at_once() {
    // Nothing listens on this port: the caller keeps repeating its handshake.
    let port = free_port();
    let mut s = SrtIngestFactory
        .create(session_config(IngestMode::Caller, "127.0.0.1", port))
        .unwrap();
    s.start().unwrap();
    let mut items = Vec::new();
    take_until(&mut s, &mut items, |i| !states_of(i).is_empty());
    assert_eq!(states_of(&items), vec![IngestState::Connecting]);
    let t = Instant::now();
    drop(s);
    assert!(t.elapsed() < Duration::from_millis(500));
}

#[test]
fn receives_what_our_own_sender_sends() {
    use rbs_core::media::{Bytes as MediaBytes, ChunkKind, ContainerId, MuxChunk};
    use rbs_transport::{TransportConfig, TransportFactory, TransportInput, TransportItem};
    let port = free_port();
    let clock = Arc::new(MonotonicClock::new());
    let mut s = SrtIngestFactory
        .create(
            IngestConfig::new(
                IngestMode::Listener,
                "127.0.0.1",
                port,
                clock.clone(),
                Arc::new(|| {}),
            )
            .with_latency(Duration::from_millis(40))
            .with_stream_id(Secret::new("studio-feed")),
        )
        .unwrap();
    s.start().unwrap();
    let mut items = Vec::new();
    take_until(&mut s, &mut items, |i| !states_of(i).is_empty());
    let mut t = crate::SrtTransportFactory
        .create(
            &TransportConfig::new(
                format!("srt://127.0.0.1:{port}"),
                TransportInput::Container(ContainerId::MpegTs),
            )
            .with_secret(rbs_transport::Secret::new("studio-feed")),
        )
        .unwrap();
    t.start(&[]).unwrap();
    let mut sent = Vec::new();
    for i in 0..60_u32 {
        let mut ts = vec![0x47_u8; 188 * 14];
        for (k, p) in ts.chunks_mut(188).enumerate() {
            p[1..5].copy_from_slice(&i.to_be_bytes());
            p[5] = k as u8;
        }
        sent.extend_from_slice(&ts);
        let kind = ChunkKind::Media {
            // Every chunk a keyframe: the sender drops chunks older than its
            // queue limit that waited for the connection, up to a keyframe.
            keyframe: true,
            timestamp: Timestamp::from_nanos(u64::from(i) * 1_000_000),
        };
        t.send(TransportItem::Chunk(&MuxChunk::new(
            kind,
            MediaBytes::from(ts),
        )))
        .unwrap();
    }
    let total = sent.len();
    // The transport moves staged chunks to its I/O thread when polled.
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut events = Vec::new();
    let received = |i: &[IngestItem]| -> usize {
        i.iter()
            .map(|x| match x {
                IngestItem::Chunk(c) => c.data.len(),
                _ => 0,
            })
            .sum()
    };
    while received(&items) < total {
        t.poll_events(&mut events);
        s.take(&mut items);
        assert!(Instant::now() < deadline, "{:?}", s.stats());
        std::thread::sleep(Duration::from_millis(2));
    }
    let mut got = Vec::new();
    let mut checker = ItemChecker::new(IngestMode::Listener);
    for item in &items {
        checker.check(item, clock.now()).unwrap();
        if let IngestItem::Chunk(c) = item {
            got.extend_from_slice(&c.data);
            assert!(!c.after_gap);
        }
    }
    assert_eq!(got, sent);
    assert_eq!(
        states_of(&items),
        vec![IngestState::Listening, IngestState::Connected]
    );
    let _ = t.finish(Duration::from_millis(500));
    drop(t);
    s.stop();
    let st = s.stats();
    assert_eq!(st.connections, 1);
    assert_eq!(st.bytes_released, total as u64);
}
