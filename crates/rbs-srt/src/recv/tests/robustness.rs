//! Robustness of the untrusted-input parsers and of the receiver (ADR-0275 decision 6,
//! "Fuzzing"): seeded property tests over random bytes and over mutations of the libsrt
//! capture. Nothing may panic, every parser must end, and the receiver's queues and
//! buffer must stay bounded. Deterministic (fixed seeds, injected clock), milliseconds.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;
use crate::crypto::kk;
use crate::recv::buffer;

/// xorshift64* with a fixed seed.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }
    fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.next() as u8).collect()
    }
}

/// Random damage to `base`: bit flips, byte overwrites, truncation, extension, or a
/// whole replacement.
fn mutate(rng: &mut Rng, base: &[u8]) -> Vec<u8> {
    let mut out = base.to_vec();
    match rng.below(8) {
        0 => {
            let n = rng.below(out.len() + 1);
            out.truncate(n);
        }
        1 => {
            let n = rng.below(64);
            out.extend(rng.bytes(n));
        }
        2 => {
            let n = rng.below(1500);
            out = rng.bytes(n);
        }
        _ => {}
    }
    if !out.is_empty() {
        for _ in 0..rng.below(6) {
            let at = rng.below(out.len());
            match rng.below(3) {
                0 => out[at] ^= 1 << rng.below(8),
                1 => out[at] = rng.next() as u8,
                // Max out a length-like byte.
                _ => out[at] = 0xff,
            }
        }
    }
    out
}

fn corpus() -> Vec<Vec<u8>> {
    [
        "caller_induction",
        "caller_conclusion",
        "caller_data",
        "listener_induction",
        "listener_conclusion",
        "listener_data",
        "refresh_conclusion",
        "refresh_kmreq",
        "refresh_data",
        "refresh_data_odd",
    ]
    .iter()
    .flat_map(|l| fx::all(l))
    .collect()
}

fn run_all_parsers(buf: &[u8]) {
    if let Some(c) = packet::parse_control(buf) {
        let _ = Handshake::parse(c.cif);
        let _ = packet::parse_ack(c.cif);
        let n = packet::nak_ranges(c.cif).count();
        assert!(
            n <= c.cif.len() / 4,
            "a NAK yields at most one range per word"
        );
        let mut count = 0;
        for (_, content) in packet::extensions(c.cif) {
            count += 1;
            assert!(content.len() <= c.cif.len());
            let _ = packet::parse_hs_srt(content);
            let _ = packet::hsrsp_receiver_delay(content);
            let mut sid = Vec::new();
            let ok = packet::read_stream_id(content, &mut sid);
            assert!(!ok || sid.len() <= packet::MAX_STREAM_ID);
            let _ = KeyMaterial::parse(content);
        }
        assert!(count <= c.cif.len() / 4);
    }
    if let Some(d) = packet::parse_data(buf) {
        assert!(d.payload.len() <= buf.len());
    }
}

#[test]
fn parsers_never_panic_on_random_and_mutated_bytes() {
    let corpus = corpus();
    assert!(corpus.len() >= 10);
    for seed in 0..400 {
        let mut rng = Rng::new(seed);
        let n = rng.below(1500);
        run_all_parsers(&rng.bytes(n));
        // Every length around the headers.
        for len in 0..80 {
            let mut b = rng.bytes(len);
            if len > 0 && rng.below(2) == 0 {
                b[0] |= 0x80;
            }
            run_all_parsers(&b);
        }
        for base in &corpus {
            run_all_parsers(&mutate(&mut rng, base));
        }
    }
    // Truncation at every length of every captured packet.
    for base in &corpus {
        for len in 0..=base.len() {
            run_all_parsers(&base[..len]);
        }
    }
}

fn valid_key_materials() -> Vec<Vec<u8>> {
    let mut entropy = Seeded(5);
    [KeyLength::Aes128, KeyLength::Aes192, KeyLength::Aes256]
        .into_iter()
        .map(|len| {
            let km = RxKeys::new(b"fuzz passphrase")
                .generate(len, &mut entropy)
                .unwrap();
            let mut bytes = Vec::new();
            km.write(&mut bytes);
            assert_eq!(bytes.len(), km.len());
            bytes
        })
        .collect()
}

#[test]
fn key_material_parse_never_panics_and_refuses_wrong_sizes() {
    let valid = valid_key_materials();
    for seed in 0..500 {
        let mut rng = Rng::new(seed);
        for base in &valid {
            let _ = KeyMaterial::parse(&mutate(&mut rng, base));
        }
    }
    for base in &valid {
        assert!(KeyMaterial::parse(base).is_ok());
        for len in 0..base.len() {
            assert!(KeyMaterial::parse(&base[..len]).is_err());
        }
        let mut longer = base.clone();
        longer.push(0);
        assert!(KeyMaterial::parse(&longer).is_err());
    }
}

/// Mutated key material that still parses goes through the unwrap (PBKDF2 in an
/// unoptimised build is the slow part).
#[test]
#[ignore = "slow: PBKDF2 key derivation in a debug build"]
fn slow_key_material_accept_never_panics() {
    let valid = valid_key_materials();
    let mut keys: Vec<RxKeys> = (0..3).map(|_| RxKeys::new(b"fuzz passphrase")).collect();
    for seed in 0..300 {
        let mut rng = Rng::new(seed);
        for (which, base) in valid.iter().enumerate() {
            let mut msg = base.clone();
            for _ in 0..1 + rng.below(3) {
                let at = rng.below(msg.len());
                msg[at] = rng.next() as u8;
            }
            if let Ok(km) = KeyMaterial::parse(&msg) {
                // Few distinct salts: the derived key-encrypting key is cached.
                if seed < 2 || msg[..24] == base[..24] {
                    let _ = keys[which].accept(&km);
                    let mut p = [0_u8; 32];
                    for bits in [0, kk::EVEN, kk::ODD, kk::BOTH] {
                        let _ = keys[which].decrypt(bits, rng.next() as u32, &mut p);
                    }
                }
            }
        }
    }
    for (which, base) in valid.iter().enumerate() {
        keys[which]
            .accept(&KeyMaterial::parse(base).unwrap())
            .unwrap();
    }
}

const CALLER: SocketAddr =
    SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), 40000);

fn set_word(b: &mut [u8], i: usize, w: u32) {
    b[i * 4..i * 4 + 4].copy_from_slice(&w.to_be_bytes());
}

fn receiver(mode: Mode) -> Receiver {
    Receiver::new(
        Config {
            mode,
            latency_ms: 120,
            passphrase: Some(fx::PASSPHRASE.into()),
            key_length: KeyLength::Aes128,
            stream_id: Some(fx::STREAM_ID.into()),
        },
        Box::new(Seeded(9)),
        Duration::from_secs(1000),
    )
}

/// Drains what the receiver wants to send; the count per input must stay small.
fn drain(rx: &mut Receiver, now: Duration, most: usize) {
    let mut n = 0;
    while let Some(t) = rx.poll_transmit() {
        n += 1;
        assert!(t.data.len() <= 2048);
        rx.recycle(t.data);
    }
    assert!(n <= most, "{n} datagrams queued by one input");
    while rx.poll_event().is_some() {}
    rx.release(now, |_, _, _| {});
}

/// Completes the libsrt caller handshake against a listener; returns our socket id.
fn connect_listener(rx: &mut Receiver, now: Duration) -> u32 {
    rx.handle(now, CALLER, &fx::one("caller_induction"));
    let answer = rx.poll_transmit().unwrap().data;
    let h = Handshake::parse(packet::parse_control(&answer).unwrap().cif).unwrap();
    let mut conclusion = fx::one("caller_conclusion");
    set_word(&mut conclusion, 4 + 7, h.cookie);
    rx.handle(now, CALLER, &conclusion);
    let answer = rx.poll_transmit().unwrap().data;
    let h = Handshake::parse(packet::parse_control(&answer).unwrap().cif).unwrap();
    assert!(rx.is_connected());
    h.socket_id
}

#[test]
fn receiver_survives_mutated_datagrams_before_and_after_connecting() {
    let mut corpus = corpus();
    corpus.retain(|p| p.len() >= 16);
    for seed in 0..16 {
        let mut rng = Rng::new(seed);
        for mode in [Mode::Listener, Mode::Caller(CALLER)] {
            let mut rx = receiver(mode);
            let mut now = Duration::from_secs(1000);
            if matches!(mode, Mode::Caller(_)) {
                rx.connect(now);
                drain(&mut rx, now, 4);
            }
            let mut connected_id = None;
            for step in 0..120 {
                now += Duration::from_millis(1 + rng.below(30) as u64);
                // Mid-run, a listener gets a genuine handshake so that the data and
                // control paths see the fuzz as an established connection.
                if step == 30 && mode == Mode::Listener && connected_id.is_none() {
                    rx.reset_listener();
                    connected_id = Some(connect_listener(&mut rx, now));
                    drain(&mut rx, now, 8);
                }
                let mut pkt = if rng.below(6) == 0 {
                    let n = rng.below(1400);
                    rng.bytes(n)
                } else {
                    let base = &corpus[rng.below(corpus.len())];
                    mutate(&mut rng, base)
                };
                if let Some(id) = connected_id
                    && pkt.len() >= 16
                    && rng.below(4) != 0
                {
                    set_word(&mut pkt, 3, id);
                }
                // Mostly the genuine peer, sometimes another source.
                let from = if rng.below(8) == 0 {
                    SocketAddr::new(
                        std::net::IpAddr::V4(std::net::Ipv4Addr::new(10, 1, 1, 1)),
                        1,
                    )
                } else {
                    CALLER
                };
                rx.handle(now, from, &pkt);
                rx.handle_timeout(now);
                drain(&mut rx, now, 16);
                let _ = rx.poll_timeout();
                let _ = rx.stats();
            }
            assert!(
                rx.window() * buffer::SLOT_BYTES <= buffer::MAX_BYTES,
                "the receive buffer stays within its cap"
            );
            rx.close(now);
            drain(&mut rx, now, 4);
        }
    }
}

#[test]
fn handshake_flood_queues_nothing_unbounded() {
    // Inductions from many addresses, and conclusions with forged cookies, must
    // not make the listener keep per-source state or queue more than one answer each.
    let mut rx = receiver(Mode::Listener);
    let mut now = Duration::from_secs(1000);
    let mut rng = Rng::new(77);
    for i in 0..5000_u32 {
        now += Duration::from_micros(200);
        let from = SocketAddr::new(
            std::net::IpAddr::V4(std::net::Ipv4Addr::from(rng.next() as u32)),
            1024 + (i % 60000) as u16,
        );
        let mut pkt = if i % 2 == 0 {
            fx::one("caller_induction")
        } else {
            fx::one("caller_conclusion")
        };
        set_word(&mut pkt, 4 + 7, rng.next() as u32);
        rx.handle(now, from, &pkt);
        let mut n = 0;
        while let Some(t) = rx.poll_transmit() {
            n += 1;
            rx.recycle(t.data);
        }
        assert!(n <= 1, "one answer at most per datagram");
    }
    assert!(!rx.is_connected());
}
