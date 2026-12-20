//! Loopback tests of the receiver against a sans-IO test sender ([`peer`]) over a
//! scripted network, all on an injected clock: no socket, no sleep, no real time
//! (ADR-0032). The network delivers, drops, duplicates or delays each datagram as
//! the test's filter says.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod fixture;
pub(crate) mod peer;
mod robustness;

use std::collections::BTreeMap;
use std::net::SocketAddr;

use super::*;
use crate::test_fixtures as fx;
use peer::{Peer, PeerState};

/// Deterministic "random" bytes for tests (xorshift).
pub(crate) struct Seeded(pub u64);

impl Entropy for Seeded {
    fn fill(&mut self, buf: &mut [u8]) -> bool {
        for b in buf {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            *b = (self.0 >> 32) as u8;
        }
        true
    }
}

pub(crate) const RX: SocketAddr = SocketAddr::new(
    std::net::IpAddr::V4(std::net::Ipv4Addr::new(10, 0, 0, 1)),
    9000,
);
pub(crate) const PEER: SocketAddr = SocketAddr::new(
    std::net::IpAddr::V4(std::net::Ipv4Addr::new(10, 0, 0, 2)),
    5000,
);
const MS: Duration = Duration::from_millis(1);
const US: Duration = Duration::from_micros(1);

/// What the network does with one datagram.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fate {
    Deliver,
    Drop,
    Duplicate,
    Delay(Duration),
}

struct Dgram {
    from: SocketAddr,
    to: SocketAddr,
    data: Vec<u8>,
}

type Filter = Box<dyn FnMut(&Dgram) -> Fate>;

struct Net {
    queue: BTreeMap<(Duration, u64), Dgram>,
    n: u64,
    one_way: Duration,
    filter: Filter,
}

impl Net {
    fn put(&mut self, now: Duration, d: Dgram) {
        let fate = (self.filter)(&d);
        let at = now + self.one_way;
        self.n += 1;
        match fate {
            Fate::Drop => {}
            Fate::Deliver => {
                self.queue.insert((at, self.n), d);
            }
            Fate::Delay(extra) => {
                self.queue.insert((at + extra, self.n), d);
            }
            Fate::Duplicate => {
                let copy = Dgram {
                    from: d.from,
                    to: d.to,
                    data: d.data.clone(),
                };
                self.queue.insert((at, self.n), d);
                self.n += 1;
                self.queue.insert((at + MS, self.n), copy);
            }
        }
    }
}

/// A receiver and a test sender on one scripted network.
struct Pair {
    now: Duration,
    rx: Receiver,
    peer: Peer,
    net: Net,
    released: Vec<(Vec<u8>, Duration)>,
    gaps: Vec<bool>,
    events: Vec<Event>,
}

fn config(mode: Mode) -> Config {
    Config {
        mode,
        latency_ms: 120,
        passphrase: None,
        key_length: KeyLength::Aes128,
        stream_id: None,
    }
}

impl Pair {
    /// A receiver in `mode` and a sender that is the other side.
    fn new(rx: Config, peer_setup: impl FnOnce(&mut Peer)) -> Self {
        let now = Duration::from_secs(100);
        let listen = matches!(rx.mode, Mode::Caller(_));
        let mut peer = Peer::new(PEER, RX, listen, 7);
        peer_setup(&mut peer);
        let rx = Receiver::new(rx, Box::new(Seeded(42)), now);
        let mut pair = Self {
            now,
            rx,
            peer,
            net: Net {
                queue: BTreeMap::new(),
                n: 0,
                one_way: 5 * MS,
                filter: Box::new(|_| Fate::Deliver),
            },
            released: Vec::new(),
            gaps: Vec::new(),
            events: Vec::new(),
        };
        pair.peer.call(now);
        pair
    }

    fn filter(&mut self, f: impl FnMut(&Dgram) -> Fate + 'static) {
        self.net.filter = Box::new(f);
    }

    fn flush(&mut self) {
        while let Some(t) = self.rx.poll_transmit() {
            self.net.put(
                self.now,
                Dgram {
                    from: RX,
                    to: t.to,
                    data: t.data.clone(),
                },
            );
            self.rx.recycle(t.data);
        }
        for (to, data) in std::mem::take(&mut self.peer.out) {
            self.net.put(
                self.now,
                Dgram {
                    from: self.peer.addr,
                    to,
                    data,
                },
            );
        }
    }

    fn collect(&mut self) {
        let (released, gaps) = (&mut self.released, &mut self.gaps);
        self.rx.release(self.now, |p, at, gap| {
            released.push((p.to_vec(), at));
            gaps.push(gap);
        });
        while let Some(e) = self.rx.poll_event() {
            self.events.push(e);
        }
    }

    /// Runs the network and the receiver's timers until `until`.
    fn run_until(&mut self, until: Duration) {
        let mut guard = 0_u32;
        loop {
            guard += 1;
            assert!(guard < 10_000_000, "event loop does not progress");
            self.flush();
            let mut next = until;
            if let Some((&(t, _), _)) = self.net.queue.first_key_value() {
                next = next.min(t);
            }
            if let Some(t) = self.rx.poll_timeout() {
                next = next.min(t);
            }
            let next = next.max(self.now + US).min(until.max(self.now));
            if next > until || (next == self.now && next == until && self.net_due().is_none()) {
                self.rx.handle_timeout(self.now);
                self.collect();
                self.flush();
                break;
            }
            self.now = next;
            while let Some(d) = self.net_due() {
                if d.to == RX {
                    self.rx.handle(self.now, d.from, &d.data);
                } else if d.to == self.peer.addr {
                    self.peer.handle(self.now, d.from, &d.data);
                }
                self.flush();
            }
            self.rx.handle_timeout(self.now);
            self.collect();
            if self.now >= until {
                self.flush();
                break;
            }
        }
    }

    fn net_due(&mut self) -> Option<Dgram> {
        let (&key, _) = self.net.queue.first_key_value()?;
        (key.0 <= self.now).then(|| self.net.queue.remove(&key))?
    }

    fn run_for(&mut self, d: Duration) {
        let until = self.now + d;
        self.run_until(until);
    }

    fn connect(&mut self) {
        self.run_for(100 * MS);
        assert!(self.rx.is_connected(), "events: {:?}", self.events);
        assert_eq!(self.peer.state, PeerState::Connected);
    }

    /// Sends `n` packets 1 ms apart, then runs `tail`.
    fn stream(&mut self, n: u32, tail: Duration) -> Vec<u32> {
        let mut seqs = Vec::new();
        for i in 0..n {
            let now = self.now;
            seqs.push(self.peer.send(now, &payload(i)));
            self.run_for(MS);
        }
        self.run_for(tail);
        seqs
    }

    fn indices(&self) -> Vec<u32> {
        self.released
            .iter()
            .map(|(p, _)| u32::from_be_bytes([p[0], p[1], p[2], p[3]]))
            .collect()
    }
}

/// Seven TS packets stamped with `i`.
pub(crate) fn payload(i: u32) -> Vec<u8> {
    let mut p = vec![0_u8; 1316];
    for (k, b) in p.iter_mut().enumerate() {
        *b = (k as u32).wrapping_mul(31).wrapping_add(i) as u8;
    }
    p[..4].copy_from_slice(&i.to_be_bytes());
    p
}

fn is_data(d: &Dgram) -> Option<u32> {
    packet::parse_data(&d.data).map(|p| p.seq)
}

#[test]
fn listener_receives_a_plain_stream_in_order_at_its_release_time() {
    let mut p = Pair::new(config(Mode::Listener), |_| {});
    p.connect();
    assert_eq!(
        p.events,
        vec![Event::Connected {
            latency_ms: 120,
            encrypted: false
        }]
    );
    let start = p.now;
    p.stream(300, 300 * MS);
    assert_eq!(p.indices(), (0..300).collect::<Vec<_>>());
    for (i, (payload_bytes, at)) in p.released.iter().enumerate() {
        assert_eq!(payload_bytes, &payload(i as u32));
        // Sent at start + i ms, released 120 ms (the latency) after its timestamp
        // on the sender's clock as mapped at the handshake (5 ms one-way delay).
        let sent = start + i as u32 * MS;
        assert_eq!(*at, sent + 120 * MS + 5 * MS, "packet {i}");
    }
    let s = p.rx.stats();
    assert_eq!((s.packets, s.lost, s.dropped, s.duplicates), (300, 0, 0, 0));
    assert!(s.rtt_us >= 9_000 && s.rtt_us <= 12_000, "rtt {}", s.rtt_us);
    // ACKs reached the sender and covered everything.
    assert_eq!(
        p.peer.acks.last().unwrap().0,
        packet::seq_add(p.peer.isn, 300)
    );
}

#[test]
fn caller_receives_from_a_listening_sender() {
    let mut p = Pair::new(config(Mode::Caller(PEER)), |peer| peer.latency_ms = 300);
    p.connect();
    assert_eq!(
        p.events,
        vec![Event::Connected {
            latency_ms: 300,
            encrypted: false
        }],
        "the larger of both latencies"
    );
    p.stream(100, 400 * MS);
    assert_eq!(p.indices(), (0..100).collect::<Vec<_>>());
    assert_eq!(p.rx.stats().latency_ms, 300);
}

#[test]
fn encrypted_streams_in_both_modes_and_every_key_length() {
    for len in [KeyLength::Aes128, KeyLength::Aes192, KeyLength::Aes256] {
        for listener in [true, false] {
            let mut cfg = config(if listener {
                Mode::Listener
            } else {
                Mode::Caller(PEER)
            });
            cfg.passphrase = Some(b"correct horse battery".to_vec().into());
            cfg.key_length = len;
            let mut p = Pair::new(cfg, |peer| {
                peer.passphrase = Some(b"correct horse battery".to_vec());
                peer.key_length = len;
            });
            p.connect();
            assert_eq!(
                p.events[0],
                Event::Connected {
                    latency_ms: 120,
                    encrypted: true
                }
            );
            p.stream(50, 200 * MS);
            assert_eq!(p.indices(), (0..50).collect::<Vec<_>>(), "{len:?}");
            assert_eq!(p.released[7].0, payload(7));
            assert_eq!(p.rx.stats().undecryptable, 0);
        }
    }
}

#[test]
fn key_refresh_continues_across_the_switch() {
    let mut cfg = config(Mode::Listener);
    cfg.passphrase = Some(b"correct horse battery".to_vec().into());
    let mut p = Pair::new(cfg, |peer| {
        peer.passphrase = Some(b"correct horse battery".to_vec());
    });
    p.connect();
    p.stream(20, Duration::ZERO);
    let now = p.now;
    p.peer.announce_key(now);
    p.stream(20, Duration::ZERO);
    p.peer.switch_key();
    p.stream(20, Duration::ZERO);
    // And once more, back to the even key.
    let now = p.now;
    p.peer.announce_key(now);
    p.stream(5, Duration::ZERO);
    p.peer.switch_key();
    p.stream(20, 200 * MS);
    let mut want: Vec<u32> = Vec::new();
    for n in [20, 20, 20, 5, 20] {
        want.extend(0..n);
    }
    assert_eq!(p.indices(), want);
    assert_eq!(p.rx.stats().key_refreshes, 2);
    assert_eq!(p.rx.stats().undecryptable, 0);
    assert_eq!(p.peer.kmrsp.len(), 3, "the handshake's and each refresh's");
    assert!(
        p.peer.kmrsp.iter().all(|k| k.len() > 4),
        "echoed, not an error state"
    );
}

#[test]
fn key_refresh_with_a_new_salt_derives_at_most_once_a_second() {
    let mut cfg = config(Mode::Listener);
    cfg.passphrase = Some(b"correct horse battery".to_vec().into());
    let mut p = Pair::new(cfg, |peer| {
        peer.passphrase = Some(b"correct horse battery".to_vec());
    });
    p.connect();
    assert_eq!(p.rx.stats().key_derivations, 1);
    let kmreq = |p: &Pair, seed: u64| {
        let mut keys = RxKeys::new(b"correct horse battery");
        let km = keys.generate(KeyLength::Aes128, &mut Seeded(seed)).unwrap();
        let mut out = Vec::new();
        packet::write_ext(
            &mut out,
            ctrl::EXT_KMREQ,
            p.peer.ts(p.now),
            p.peer.remote_id,
        );
        km.write(&mut out);
        out
    };
    // A flood of new salts right after the handshake's derivation: none derives.
    let now = p.now;
    for seed in 100..200 {
        let req = kmreq(&p, seed);
        p.rx.handle(now, PEER, &req);
    }
    assert_eq!(p.rx.stats().key_derivations, 1);
    assert_eq!(p.rx.stats().rate_limited, 100);
    assert_eq!(p.rx.stats().key_refreshes, 0);
    // A second later one derives; the rest of that second's flood does not.
    let later = now + Duration::from_secs(1);
    for seed in 200..300 {
        let req = kmreq(&p, seed);
        p.rx.handle(later, PEER, &req);
    }
    assert_eq!(p.rx.stats().key_derivations, 2);
    assert_eq!(p.rx.stats().key_refreshes, 1);
    assert_eq!(p.rx.stats().rate_limited, 199);
}

#[test]
fn losses_reorder_and_duplicates_are_repaired_in_order() {
    let mut p = Pair::new(config(Mode::Listener), |_| {});
    p.connect();
    let mut first_seen = std::collections::HashSet::new();
    let mut n = 0_u32;
    p.filter(move |d| {
        let Some(seq) = is_data(d) else {
            return Fate::Deliver;
        };
        n += 1;
        let first = first_seen.insert(seq);
        match seq % 17 {
            _ if !first => Fate::Deliver,
            3 | 11 => Fate::Drop,
            5 => Fate::Duplicate,
            7 => Fate::Delay(3 * MS),
            _ if n.is_multiple_of(41) => Fate::Drop,
            _ => Fate::Deliver,
        }
    });
    p.stream(500, 400 * MS);
    assert_eq!(p.indices(), (0..500).collect::<Vec<_>>());
    let s = p.rx.stats();
    assert!(s.lost > 50, "{s:?}");
    // Delayed packets are gaps too, filled by the late original.
    assert!(s.retransmitted > 40 && s.retransmitted <= s.lost, "{s:?}");
    assert!(s.duplicates > 20, "{s:?}");
    assert_eq!(s.dropped, 0);
    assert!(!p.peer.naks.is_empty());
}

#[test]
fn a_packet_never_repaired_is_dropped_at_its_release_time_and_counted() {
    let mut p = Pair::new(config(Mode::Listener), |_| {});
    p.connect();
    let lost = packet::seq_add(p.peer.isn, 10);
    p.peer.refuse_rexmit.push(lost);
    p.filter(move |d| {
        if is_data(d) == Some(lost) {
            Fate::Drop
        } else {
            Fate::Deliver
        }
    });
    p.stream(40, 300 * MS);
    let want: Vec<u32> = (0..40).filter(|i| *i != 10).collect();
    assert_eq!(p.indices(), want);
    let s = p.rx.stats();
    assert_eq!((s.dropped, s.lost), (1, 1));
    // The packet after the gap still left at its own time, not later.
    let (_, at) = &p.released[10];
    let (_, before) = &p.released[9];
    assert_eq!(*at - *before, 2 * MS);
    let gaps: Vec<usize> = (0..p.gaps.len()).filter(|i| p.gaps[*i]).collect();
    assert_eq!(gaps, vec![10], "the packet after the hole says so");
}

#[test]
fn the_sender_drop_request_fills_the_gap() {
    let mut p = Pair::new(config(Mode::Listener), |_| {});
    p.connect();
    let lost = packet::seq_add(p.peer.isn, 3);
    p.peer.refuse_rexmit.push(lost);
    p.filter(move |d| {
        if is_data(d) == Some(lost) {
            Fate::Drop
        } else {
            Fate::Deliver
        }
    });
    p.stream(6, Duration::ZERO);
    let mut out = Vec::new();
    packet::write_dropreq(&mut out, lost, lost, p.peer.ts(p.now), p.peer.remote_id);
    p.rx.handle(p.now, PEER, &out);
    p.run_for(300 * MS);
    assert_eq!(p.indices(), vec![0, 1, 2, 4, 5]);
    assert_eq!(p.gaps, vec![false, false, false, true, false]);
    let s = p.rx.stats();
    assert_eq!((s.sender_dropped, s.dropped), (1, 0));
}

#[test]
fn timestamps_crossing_the_32_bit_wrap_keep_their_release_times() {
    let mut p = Pair::new(config(Mode::Listener), |peer| {
        // The sender's clock wraps 50 ms into the stream.
        peer.ts_offset = u32::MAX - 150_000;
    });
    p.connect();
    let start = p.now;
    p.stream(200, 200 * MS);
    assert_eq!(p.indices(), (0..200).collect::<Vec<_>>());
    for (i, (_, at)) in p.released.iter().enumerate() {
        assert_eq!(*at, start + i as u32 * MS + 125 * MS, "packet {i}");
    }
}

#[test]
fn wrong_passphrase_is_refused_before_any_data() {
    // Listener side: the caller gets REJ_BADSECRET.
    let mut cfg = config(Mode::Listener);
    cfg.passphrase = Some(b"the right passphrase".to_vec().into());
    let mut p = Pair::new(cfg, |peer| {
        peer.passphrase = Some(b"a wrong passphrase".to_vec())
    });
    p.run_for(100 * MS);
    assert_eq!(p.peer.rejection, Some(reject::BADSECRET));
    assert!(!p.rx.is_connected());
    assert_eq!(p.rx.stats().refused, 1);
    // A caller without a passphrase to an encrypted listener: REJ_UNSECURE.
    let mut cfg = config(Mode::Listener);
    cfg.passphrase = Some(b"the right passphrase".to_vec().into());
    let mut p = Pair::new(cfg, |_| {});
    p.run_for(100 * MS);
    assert_eq!(p.peer.rejection, Some(reject::UNSECURE));
    // Caller side: the listening sender rejects, the receiver reports it once.
    let mut cfg = config(Mode::Caller(PEER));
    cfg.passphrase = Some(b"a wrong passphrase".to_vec().into());
    let mut p = Pair::new(cfg, |peer| {
        peer.passphrase = Some(b"the right passphrase".to_vec());
    });
    p.run_for(100 * MS);
    assert_eq!(p.events, vec![Event::Refused(Refusal::BadSecret)]);
    assert!(p.rx.is_idle());
}

#[test]
fn stream_id_must_match_exactly_when_set() {
    let mut cfg = config(Mode::Listener);
    cfg.stream_id = Some(b"studio-a".to_vec().into());
    let mut p = Pair::new(cfg, |peer| peer.stream_id = Some(b"studio-b".to_vec()));
    p.run_for(100 * MS);
    assert_eq!(p.peer.rejection, Some(reject::FORBIDDEN));
    let mut cfg = config(Mode::Listener);
    cfg.stream_id = Some(b"studio-a".to_vec().into());
    let mut p = Pair::new(cfg, |peer| peer.stream_id = Some(b"studio-a".to_vec()));
    p.connect();
    // An empty stream id on the listener accepts any caller.
    let mut p = Pair::new(config(Mode::Listener), |peer| {
        peer.stream_id = Some(b"anything at all".to_vec());
    });
    p.connect();
    // Caller side: the refused stream id is a refusal that is not retried.
    let mut cfg = config(Mode::Caller(PEER));
    cfg.stream_id = Some(b"nope".to_vec().into());
    let mut p = Pair::new(cfg, |peer| peer.stream_id = Some(b"yes".to_vec()));
    p.run_for(100 * MS);
    assert_eq!(p.events, vec![Event::Refused(Refusal::StreamId)]);
}

/// Hand-made caller handshakes from `from`.
fn induction(from_id: u32) -> Vec<u8> {
    let mut out = Vec::new();
    packet::write_control(&mut out, ctrl::HANDSHAKE, 0, 0, 0);
    Handshake {
        version: 4,
        encryption: 0,
        extension: hs::UDT_DGRAM,
        isn: 1,
        mtu: 1500,
        flow_window: 8192,
        kind: hs::INDUCTION,
        socket_id: from_id,
        cookie: 0,
        peer_ip: [0; 4],
    }
    .write(&mut out);
    out
}

fn conclusion(from_id: u32, cookie: u32, km: Option<&KeyMaterial>) -> Vec<u8> {
    let mut out = Vec::new();
    packet::write_control(&mut out, ctrl::HANDSHAKE, 0, 0, 0);
    Handshake {
        version: 5,
        encryption: 0,
        extension: hs::EXT_HSREQ,
        isn: 1,
        mtu: 1500,
        flow_window: 8192,
        kind: hs::CONCLUSION,
        socket_id: from_id,
        cookie,
        peer_ip: [0; 4],
    }
    .write(&mut out);
    packet::write_hsreq(&mut out, 120);
    if let Some(km) = km {
        packet::write_ext_head(&mut out, hs::CMD_KMREQ, km.len() / 4);
        km.write(&mut out);
    }
    out
}

/// Sends an induction from `from` and returns the cookie of the answer.
fn cookie_for(rx: &mut Receiver, now: Duration, from: SocketAddr) -> Option<u32> {
    rx.handle(now, from, &induction(99));
    let t = rx.poll_transmit()?;
    let c = packet::parse_control(&t.data).unwrap();
    Some(Handshake::parse(c.cif).unwrap().cookie)
}

fn answer_kind(rx: &mut Receiver) -> Option<u32> {
    let t = rx.poll_transmit()?;
    let c = packet::parse_control(&t.data).unwrap();
    Some(Handshake::parse(c.cif).unwrap().kind)
}

#[test]
fn a_second_caller_is_busy_1407_before_any_key_derivation() {
    let mut cfg = config(Mode::Listener);
    cfg.passphrase = Some(b"correct horse battery".to_vec().into());
    let mut p = Pair::new(cfg, |peer| {
        peer.passphrase = Some(b"correct horse battery".to_vec());
    });
    p.connect();
    assert_eq!(p.rx.stats().key_derivations, 1);
    let other: SocketAddr = "10.0.0.3:6000".parse().unwrap();
    let now = p.now;
    let cookie = cookie_for(&mut p.rx, now, other).unwrap();
    let mut km_keys = RxKeys::new(b"correct horse battery");
    let km = km_keys.generate(KeyLength::Aes128, &mut Seeded(5)).unwrap();
    p.rx.handle(now, other, &conclusion(77, cookie, Some(&km)));
    assert_eq!(
        answer_kind(&mut p.rx),
        Some(hs::REJECT_FIRST + reject::CONFLICT)
    );
    assert_eq!(
        p.rx.stats().key_derivations,
        1,
        "no PBKDF2 for a busy refusal"
    );
    assert!(p.rx.is_connected());
    // The stream still flows.
    p.stream(10, 200 * MS);
    assert_eq!(p.indices(), (0..10).collect::<Vec<_>>());
}

#[test]
fn a_repeated_conclusion_gets_the_same_answer() {
    let seen = std::rc::Rc::new(std::cell::RefCell::new(None));
    let mut p = Pair::new(config(Mode::Listener), |_| {});
    let record = seen.clone();
    p.filter(move |d| {
        if let Some(c) = packet::parse_control(&d.data) {
            if c.kind == ctrl::HANDSHAKE && d.from == PEER {
                if let Some(h) = Handshake::parse(c.cif) {
                    if h.kind == hs::CONCLUSION {
                        *record.borrow_mut() = Some(d.data.clone());
                    }
                }
            }
        }
        Fate::Deliver
    });
    p.connect();
    let conclusion = seen.borrow().clone().unwrap();
    let now = p.now;
    p.rx.handle(now, PEER, &conclusion);
    assert_eq!(answer_kind(&mut p.rx), Some(hs::CONCLUSION));
    assert!(p.rx.is_connected());
    assert_eq!(p.rx.stats().refused, 0);
}

#[test]
fn handshakes_are_rate_limited_per_address_and_in_total() {
    let now = Duration::from_secs(50);
    let mut rx = Receiver::new(config(Mode::Listener), Box::new(Seeded(1)), now);
    let one: SocketAddr = "192.0.2.1:4000".parse().unwrap();
    let answered = (0..15)
        .filter(|_| cookie_for(&mut rx, now, one).is_some())
        .count();
    assert_eq!(answered, 10);
    assert_eq!(rx.stats().rate_limited, 5);
    // Next second: allowed again.
    assert!(cookie_for(&mut rx, now + Duration::from_secs(1), one).is_some());
    // Inductions are limited only per address: one HMAC each, no state.
    let later = now + Duration::from_secs(2);
    let answered = (0..80_u8)
        .filter(|i| {
            let from = SocketAddr::from(([198, 51, 100, *i], 4000));
            cookie_for(&mut rx, later, from).is_some()
        })
        .count();
    assert_eq!(answered, 80);
    // A rate-limited conclusion never reaches the key derivation.
    let mut cfg = config(Mode::Listener);
    cfg.passphrase = Some(b"correct horse battery".to_vec().into());
    let mut rx = Receiver::new(cfg, Box::new(Seeded(1)), now);
    let cookie = cookie_for(&mut rx, now, one).unwrap();
    let mut keys = RxKeys::new(b"correct horse battery");
    let km = keys.generate(KeyLength::Aes128, &mut Seeded(5)).unwrap();
    for _ in 0..9 {
        rx.handle(now, one, &conclusion(5, cookie ^ 1, Some(&km)));
    }
    rx.handle(now, one, &conclusion(5, cookie, Some(&km)));
    assert_eq!(
        rx.stats().key_derivations,
        0,
        "the 11th handshake this second"
    );
    assert!(!rx.is_connected());
    // A wrong cookie never reaches it either.
    let next = now + Duration::from_secs(1);
    rx.handle(next, one, &conclusion(5, cookie ^ 1, Some(&km)));
    assert_eq!(rx.stats().key_derivations, 0);
    rx.handle(next, one, &conclusion(5, cookie, Some(&km)));
    assert_eq!(rx.stats().key_derivations, 1);
    assert!(rx.is_connected());
}

#[test]
fn spoofed_inductions_do_not_starve_a_real_caller() {
    let now = Duration::from_secs(50);
    let mut cfg = config(Mode::Listener);
    cfg.passphrase = Some(b"correct horse battery".to_vec().into());
    let mut rx = Receiver::new(cfg, Box::new(Seeded(1)), now);
    // Far more inductions in one second than the total limit, from spoofed addresses.
    for i in 0..=255_u8 {
        for j in 0..2_u8 {
            let from = SocketAddr::from(([203, 0, 113, i], 4000 + u16::from(j)));
            assert!(cookie_for(&mut rx, now, from).is_some());
        }
    }
    let real: SocketAddr = "192.0.2.9:5000".parse().unwrap();
    let cookie = cookie_for(&mut rx, now, real).unwrap();
    let mut keys = RxKeys::new(b"correct horse battery");
    let km = keys.generate(KeyLength::Aes128, &mut Seeded(5)).unwrap();
    rx.handle(now, real, &conclusion(5, cookie, Some(&km)));
    assert_eq!(answer_kind(&mut rx), Some(hs::CONCLUSION));
    assert!(rx.is_connected());
    assert_eq!(rx.stats().rate_limited, 0);
}

#[test]
fn conclusions_with_a_valid_cookie_are_limited_in_total() {
    let now = Duration::from_secs(50);
    let mut cfg = config(Mode::Listener);
    cfg.passphrase = Some(b"correct horse battery".to_vec().into());
    let mut rx = Receiver::new(cfg, Box::new(Seeded(1)), now);
    // 50 callers with valid cookies and no key material: cheap refusals that still
    // count against the total.
    for i in 0..50_u8 {
        let from = SocketAddr::from(([198, 51, 100, i], 4000));
        let cookie = cookie_for(&mut rx, now, from).unwrap();
        rx.handle(now, from, &conclusion(5, cookie, None));
        assert_eq!(
            answer_kind(&mut rx),
            Some(hs::REJECT_FIRST + reject::UNSECURE)
        );
    }
    let real: SocketAddr = "192.0.2.9:5000".parse().unwrap();
    let cookie = cookie_for(&mut rx, now, real).unwrap();
    let mut keys = RxKeys::new(b"correct horse battery");
    let km = keys.generate(KeyLength::Aes128, &mut Seeded(5)).unwrap();
    rx.handle(now, real, &conclusion(5, cookie, Some(&km)));
    assert!(
        rx.poll_transmit().is_none(),
        "the 51st conclusion is dropped"
    );
    assert_eq!(rx.stats().rate_limited, 1);
    assert_eq!(rx.stats().key_derivations, 0);
    // A wrong cookie does not count against the total.
    let next = now + Duration::from_secs(1);
    for _ in 0..5 {
        rx.handle(next, real, &conclusion(5, cookie ^ 1, Some(&km)));
    }
    rx.handle(next, real, &conclusion(5, cookie, Some(&km)));
    assert_eq!(rx.stats().key_derivations, 1);
    assert!(rx.is_connected());
}

#[test]
fn listener_keeps_no_state_for_a_caller_before_its_conclusion() {
    let now = Duration::from_secs(50);
    let mut rx = Receiver::new(config(Mode::Listener), Box::new(Seeded(1)), now);
    for i in 0..40_u8 {
        let from = SocketAddr::from(([203, 0, 113, i], 4000));
        cookie_for(&mut rx, now, from).unwrap();
    }
    assert!(matches!(rx.state, State::Listening));
    assert!(
        rx.poll_timeout().is_none(),
        "nothing to wait for: blocks in recv"
    );
}

#[test]
fn datagrams_from_another_address_or_socket_are_ignored() {
    let mut p = Pair::new(config(Mode::Listener), |_| {});
    p.connect();
    let ignored = p.rx.stats().ignored;
    let mut forged = Vec::new();
    packet::write_data(
        &mut forged,
        p.peer.next_seq,
        1,
        false,
        p.peer.ts(p.now),
        p.peer.remote_id,
        &payload(999),
    );
    let stranger: SocketAddr = "10.0.0.9:5000".parse().unwrap();
    let now = p.now;
    p.rx.handle(now, stranger, &forged);
    let mut wrong_id = forged.clone();
    wrong_id[12..16].copy_from_slice(&0x1234_5678_u32.to_be_bytes());
    p.rx.handle(now, PEER, &wrong_id);
    let mut shutdown = Vec::new();
    packet::write_short_control(&mut shutdown, ctrl::SHUTDOWN, 0, 0, p.peer.remote_id);
    p.rx.handle(now, stranger, &shutdown);
    assert_eq!(p.rx.stats().ignored, ignored + 3);
    assert!(p.rx.is_connected());
    p.stream(5, 200 * MS);
    assert_eq!(
        p.indices(),
        (0..5).collect::<Vec<_>>(),
        "nothing forged released"
    );
}

#[test]
fn silence_and_shutdown_end_the_connection() {
    let mut p = Pair::new(config(Mode::Listener), |_| {});
    p.connect();
    p.stream(5, Duration::ZERO);
    p.run_for(4900 * MS);
    assert!(p.rx.is_connected(), "not yet five silent seconds");
    p.run_for(200 * MS);
    assert_eq!(p.events.last(), Some(&Event::Lost(LostReason::Silence)));
    assert!(matches!(p.rx.state, State::Listening), "listens again");
    // A new caller can connect afterwards.
    let mut p = Pair::new(config(Mode::Caller(PEER)), |_| {});
    p.connect();
    let now = p.now;
    p.peer.shutdown(now);
    p.run_for(20 * MS);
    assert_eq!(p.events.last(), Some(&Event::Lost(LostReason::PeerClosed)));
    assert!(p.rx.is_idle(), "a caller waits for `connect`");
    p.rx.connect(p.now);
    assert!(!p.rx.is_idle());
}

#[test]
fn caller_gives_up_after_the_handshake_timeout() {
    let mut p = Pair::new(config(Mode::Caller(PEER)), |_| {});
    p.filter(|_| Fate::Drop);
    p.run_for(2900 * MS);
    assert!(p.events.is_empty());
    p.run_for(200 * MS);
    assert_eq!(p.events, vec![Event::Refused(Refusal::NoAnswer)]);
}

#[test]
fn sequence_numbers_beyond_the_window_are_dropped_not_stored() {
    let mut p = Pair::new(config(Mode::Listener), |_| {});
    p.connect();
    let window = p.rx.window() as u32;
    let far = packet::seq_add(p.peer.isn, window + 5);
    let mut pkt = Vec::new();
    packet::write_data(
        &mut pkt,
        far,
        1,
        false,
        p.peer.ts(p.now),
        p.peer.remote_id,
        &payload(1),
    );
    let now = p.now;
    p.rx.handle(now, PEER, &pkt);
    assert_eq!(p.rx.stats().beyond_window, 1);
    p.run_for(MS);
    // No NAK for the whole window: nothing was stored, no gap recorded.
    assert!(p.peer.naks.is_empty());
    assert_eq!(p.rx.window(), slots_for(120));
}

#[test]
fn an_ackack_for_an_ack_never_sent_is_ignored() {
    let mut p = Pair::new(config(Mode::Listener), |_| {});
    p.connect();
    p.stream(20, 50 * MS);
    let rtt = p.rx.stats().rtt_us;
    let now = p.now;
    for ack_no in [0, 5000, u32::MAX] {
        let mut out = Vec::new();
        packet::write_short_control(&mut out, ctrl::ACKACK, ack_no, 0, p.peer.remote_id);
        p.rx.handle(now + 90 * MS, PEER, &out);
    }
    assert_eq!(p.rx.stats().rtt_us, rtt, "no RTT sample from unknown ACKs");
    // A NAK or an ACK sent to the receiver (it sends no data) changes nothing.
    let mut ack = Vec::new();
    packet::write_control(&mut ack, ctrl::ACK, 1, 0, p.peer.remote_id);
    packet::put_word(&mut ack, packet::seq_add(p.peer.isn, 1_000_000));
    p.rx.handle(now, PEER, &ack);
    p.run_for(200 * MS);
    assert_eq!(p.indices(), (0..20).collect::<Vec<_>>());
}

#[test]
fn no_datagram_makes_it_panic() {
    let mut cfg = config(Mode::Listener);
    cfg.passphrase = Some(b"correct horse battery".to_vec().into());
    let mut seeds: Vec<(Receiver, Option<SocketAddr>)> = Vec::new();
    let now = Duration::from_secs(10);
    seeds.push((Receiver::new(cfg, Box::new(Seeded(3)), now), None));
    seeds.push((
        Receiver::new(config(Mode::Caller(PEER)), Box::new(Seeded(4)), now),
        Some(PEER),
    ));
    let mut connected = Pair::new(config(Mode::Listener), |_| {});
    connected.connect();
    let conn_rx = connected.rx;
    seeds.push((conn_rx, Some(PEER)));
    let mut templates: Vec<Vec<u8>> = vec![
        fx::one("caller_induction"),
        fx::one("caller_conclusion"),
        fx::one("refresh_kmreq"),
        fx::one("listener_conclusion"),
        fx::one("caller_data"),
    ];
    templates.push(induction(1));
    let mut rng = Seeded(0x00DE_C0DE);
    let byte = |rng: &mut Seeded| {
        let mut b = [0];
        rng.fill(&mut b);
        b[0]
    };
    for (rx, from) in &mut seeds {
        for i in 0..8_000_u32 {
            let t = now + Duration::from_micros(u64::from(i) * 300);
            let mut d = if i % 2 == 0 {
                let len = usize::from(byte(&mut rng)) * 7 % 1600;
                (0..len).map(|_| byte(&mut rng)).collect::<Vec<_>>()
            } else {
                let mut d = templates[i as usize % templates.len()].clone();
                let flips = 1 + usize::from(byte(&mut rng) % 8);
                for _ in 0..flips {
                    if d.is_empty() {
                        break;
                    }
                    let at =
                        (usize::from(byte(&mut rng)) << 8 | usize::from(byte(&mut rng))) % d.len();
                    d[at] ^= byte(&mut rng) | 1;
                }
                if byte(&mut rng) % 4 == 0 {
                    let cut = usize::from(byte(&mut rng)) % (d.len() + 1);
                    d.truncate(cut);
                }
                d
            };
            if i % 3 == 0 && d.len() >= 16 {
                // Some header-valid control packets with garbage bodies.
                d[0] |= 0x80;
            }
            let src =
                from.unwrap_or_else(|| SocketAddr::from(([192, 0, 2, (i % 200) as u8], 1000)));
            rx.handle(t, src, &d);
            rx.handle_timeout(t);
            rx.release(t, |_, _, _| {});
            while let Some(x) = rx.poll_transmit() {
                rx.recycle(x.data);
            }
            while rx.poll_event().is_some() {}
        }
    }
}
