//! The ingest adapter: the driver's port rules on an injected clock against the
//! test sender (no socket, no real time), then a few loopback socket tests of the
//! session (start, stop, binding, our own sender) with real time only as a hang
//! guard (ADR-0032).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::net::{SocketAddr, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use rbs_core::time::{Clock, MonotonicClock, Timestamp};
use rbs_ingest::conformance::ItemChecker;
use rbs_ingest::{
    ConfigError, IngestConfig, IngestItem, IngestMode, IngestState, LossReason, RefusalReason,
    STOP_BOUND, Secret, StartError,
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

#[test]
fn after_a_caught_panic_the_listener_serves_a_new_caller() {
    let mut r = Rig::new(recv_config(Mode::Listener), 1 << 20, |_| {});
    r.run(20 * MS, true);
    r.stream(10, true);
    assert!(r.driver.rx.is_connected());
    // What `io::run` does after catching a panic, then the listener's next bind.
    r.driver.state(IngestState::Lost(LossReason::NetworkError));
    r.driver.reset_after_panic();
    assert!(!r.driver.rx.is_connected());
    assert!(
        r.driver.rx.poll_transmit().is_none(),
        "nothing left for the old peer"
    );
    r.driver.state(IngestState::Listening);
    // A new caller (another socket id) connects and its stream flows.
    let mut peer = Peer::new(PEER, RX, false, 7);
    let now = r.now;
    peer.call(now);
    r.peer = peer;
    r.run(20 * MS, true);
    assert!(r.driver.rx.is_connected());
    let before = r.chunks().len();
    r.stream(10, true);
    r.run(300 * MS, true);
    assert_eq!(r.chunks().len() - before, 10);
    assert_eq!(
        r.states(),
        vec![
            IngestState::Listening,
            IngestState::Connected,
            IngestState::Lost(LossReason::NetworkError),
            IngestState::Listening,
            IngestState::Connected,
        ]
    );
}

// ---- Sessions on loopback sockets (real time only as a hang guard). ----

/// The hang guard of a stop: the port's bound plus a margin for a loaded machine.
const STOP_GUARD: Duration = Duration::from_millis(STOP_BOUND.as_millis() as u64 + 3000);
/// The hang guard of a wait for items.
const ITEM_GUARD: Duration = Duration::from_secs(10);

/// The owner's wake: counts rings so a test waits on them instead of sleeping.
#[derive(Default)]
struct Bell {
    rings: std::sync::Mutex<u64>,
    rang: std::sync::Condvar,
}

impl Bell {
    fn rings(&self) -> u64 {
        *lock(&self.rings)
    }

    /// Waits for a ring after `seen`, at most `d`.
    fn wait_past(&self, seen: u64, d: Duration) {
        let guard = lock(&self.rings);
        let _unused = self
            .rang
            .wait_timeout_while(guard, d, |n| *n == seen)
            .map(|(g, _)| drop(g));
    }
}

impl rbs_ingest::Wake for Bell {
    fn wake(&self) {
        *lock(&self.rings) += 1;
        self.rang.notify_all();
    }
}

fn session_config(mode: IngestMode, host: &str, port: u16, bell: &Arc<Bell>) -> IngestConfig {
    IngestConfig::new(
        mode,
        host,
        port,
        Arc::new(MonotonicClock::new()),
        Arc::clone(bell) as Arc<dyn rbs_ingest::Wake>,
    )
    .with_latency(Duration::from_millis(40))
}

/// A socket on a free loopback port, held by the test for as long as it needs the
/// port taken (never dropped and reused: another test could take the number).
fn hold_port() -> (UdpSocket, u16) {
    let socket = UdpSocket::bind("127.0.0.1:0").expect("a loopback port");
    let port = socket.local_addr().expect("bound").port();
    (socket, port)
}

/// A started listener session on a port the system picks (port 0 is refused by
/// the factory's validation, so the session is made directly), and that port.
fn listener_on_any_port(config: IngestConfig, bell: &Bell) -> (SrtIngestSession, u16) {
    let mut s = SrtIngestSession::new(config);
    s.start().unwrap();
    let mut items = Vec::new();
    take_until(&mut s, bell, &mut items, |i| !states_of(i).is_empty());
    assert_eq!(states_of(&items), vec![IngestState::Listening]);
    let port = lock(&s.control.local)
        .expect("bound while listening")
        .port();
    (s, port)
}

/// Takes items until `pred` holds for the whole list, waiting on the session's
/// wake between takes; panics after [`ITEM_GUARD`] (a hang guard).
fn take_until(
    s: &mut dyn IngestSession,
    bell: &Bell,
    items: &mut Vec<IngestItem>,
    pred: impl Fn(&[IngestItem]) -> bool,
) {
    let deadline = Instant::now() + ITEM_GUARD;
    loop {
        // Read the ring count before taking: a ring after it is never missed.
        let seen = bell.rings();
        s.take(items);
        if pred(items) {
            return;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        assert!(
            !left.is_zero(),
            "items so far: {:?}, {:?}",
            states_of(items),
            s.stats()
        );
        bell.wait_past(seen, left);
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

/// `stop` returns, and the thread has ended (its socket is closed).
fn stop_and_check(s: &mut SrtIngestSession) {
    let t = Instant::now();
    s.stop();
    assert!(t.elapsed() < STOP_GUARD, "stop hung");
    assert!(s.thread.is_none(), "the thread ended and was joined");
    assert!(lock(&s.control.local).is_none(), "the socket is closed");
}

#[test]
fn stop_wakes_a_blocked_receive_with_a_datagram() {
    // The wake-up itself, without timing: `request_stop` sends one datagram to the
    // bound address (an unspecified address is reached on loopback).
    let (socket, port) = hold_port();
    socket.set_read_timeout(Some(ITEM_GUARD)).unwrap();
    let control = io::Control::new();
    *lock(&control.local) = Some(SocketAddr::from(([0, 0, 0, 0], port)));
    control.request_stop();
    let mut buf = [0_u8; 8];
    let (n, _) = socket.recv_from(&mut buf).expect("the wake-up datagram");
    assert_eq!(&buf[..n], &[0]);
    assert!(control.stopped());
}

#[test]
fn create_validates_and_opens_nothing() {
    let bell = Arc::new(Bell::default());
    let f = SrtIngestFactory;
    let caps = f.probe().unwrap();
    assert!(caps.get(&rbs_ingest::caps::SCHEMES).is_some());
    let bad = session_config(IngestMode::Listener, "", 0, &bell);
    assert!(matches!(
        f.create(bad),
        Err(rbs_ingest::CreateError::InvalidConfig(
            ConfigError::InvalidPort
        ))
    ));
    let mut s = f
        .create(session_config(
            IngestMode::Listener,
            "127.0.0.1",
            9000,
            &bell,
        ))
        .unwrap();
    let mut items = Vec::new();
    assert_eq!(s.take(&mut items), 0);
    // Nothing bound and no thread before start.
    let s2 = SrtIngestSession::new(session_config(
        IngestMode::Listener,
        "127.0.0.1",
        9000,
        &bell,
    ));
    assert!(s2.thread.is_none() && lock(&s2.control.local).is_none());
    drop(s);
    let (mut s, _port) = listener_on_any_port(
        session_config(IngestMode::Listener, "127.0.0.1", 0, &bell),
        &bell,
    );
    assert_eq!(s.start(), Err(StartError::AlreadyStarted));
    stop_and_check(&mut s);
    s.stop();
}

#[test]
fn a_taken_port_is_refused_and_a_host_name_never_bound() {
    let bell = Arc::new(Bell::default());
    let (_holder, port) = hold_port();
    let mut s = SrtIngestFactory
        .create(session_config(
            IngestMode::Listener,
            "127.0.0.1",
            port,
            &bell,
        ))
        .unwrap();
    s.start().unwrap();
    let mut items = Vec::new();
    take_until(s.as_mut(), &bell, &mut items, |i| !states_of(i).is_empty());
    assert_eq!(
        states_of(&items)[0],
        IngestState::Refused(RefusalReason::PortInUse)
    );
    s.stop();
    // A host name is never resolved by a listener (refused before any bind).
    let mut s = SrtIngestFactory
        .create(session_config(
            IngestMode::Listener,
            "localhost",
            port,
            &bell,
        ))
        .unwrap();
    s.start().unwrap();
    let mut items = Vec::new();
    take_until(s.as_mut(), &bell, &mut items, |i| !states_of(i).is_empty());
    assert_eq!(
        states_of(&items)[0],
        IngestState::Refused(RefusalReason::BindFailed)
    );
}

#[test]
#[ignore = "slow: waits out the first 0.5 s bind back-off in real time"]
fn slow_a_listener_binds_again_once_its_port_is_free() {
    // The port is released and bound again by the session: a parallel test taking
    // the same number in between would make this fail, so it stays out of the
    // default run.
    let bell = Arc::new(Bell::default());
    let (holder, port) = hold_port();
    let mut s = SrtIngestFactory
        .create(session_config(
            IngestMode::Listener,
            "127.0.0.1",
            port,
            &bell,
        ))
        .unwrap();
    s.start().unwrap();
    let mut items = Vec::new();
    take_until(s.as_mut(), &bell, &mut items, |i| !states_of(i).is_empty());
    drop(holder);
    take_until(s.as_mut(), &bell, &mut items, |i| {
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
fn a_connecting_caller_stops_within_the_bound() {
    // A socket that never answers: the caller keeps repeating its handshake.
    let bell = Arc::new(Bell::default());
    let (_silent, port) = hold_port();
    let mut s = SrtIngestSession::new(session_config(IngestMode::Caller, "127.0.0.1", port, &bell));
    s.start().unwrap();
    let mut items = Vec::new();
    take_until(&mut s, &bell, &mut items, |i| !states_of(i).is_empty());
    assert_eq!(states_of(&items), vec![IngestState::Connecting]);
    stop_and_check(&mut s);
}

#[test]
fn receives_what_our_own_sender_sends() {
    use rbs_core::media::{Bytes as MediaBytes, ChunkKind, ContainerId, MuxChunk};
    use rbs_transport::{TransportConfig, TransportFactory, TransportInput, TransportItem};
    let bell = Arc::new(Bell::default());
    let clock = Arc::new(MonotonicClock::new());
    let (mut s, port) = listener_on_any_port(
        IngestConfig::new(
            IngestMode::Listener,
            "127.0.0.1",
            0,
            clock.clone(),
            Arc::clone(&bell) as Arc<dyn rbs_ingest::Wake>,
        )
        // Room for one NAK and retransmission round: a loaded runner can lose a
        // loopback datagram (Windows CI, 2026-12-20: 1 lost, dropped at 40 ms), and
        // this test checks the bytes arrive, not that nothing is ever lost.
        .with_latency(Duration::from_millis(500))
        .with_stream_id(Secret::new("studio-feed")),
        &bell,
    );
    let mut items = vec![IngestItem::State(IngestState::Listening)];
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
    let received = |i: &[IngestItem]| -> usize {
        i.iter()
            .map(|x| match x {
                IngestItem::Chunk(c) => c.data.len(),
                _ => 0,
            })
            .sum()
    };
    // The transport moves staged chunks to its I/O thread only when polled, so
    // the wait on the ingest's wake is cut into ticks that poll it.
    let deadline = Instant::now() + ITEM_GUARD;
    let mut events = Vec::new();
    loop {
        let seen = bell.rings();
        t.poll_events(&mut events);
        s.take(&mut items);
        if received(&items) >= total {
            break;
        }
        assert!(Instant::now() < deadline, "{:?}", s.stats());
        bell.wait_past(seen, Duration::from_millis(10));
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
    stop_and_check(&mut s);
    let st = s.stats();
    assert_eq!(st.connections, 1);
    assert_eq!(st.bytes_released, total as u64);
}
