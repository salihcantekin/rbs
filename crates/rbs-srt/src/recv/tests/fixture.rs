//! The receiver against handshakes and packets captured from libsrt (ffmpeg),
//! with no network: `tests/fixtures/libsrt-capture.txt`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;

const CALLER: SocketAddr =
    SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), 40000);

fn word(b: &[u8], i: usize) -> u32 {
    u32::from_be_bytes([b[i * 4], b[i * 4 + 1], b[i * 4 + 2], b[i * 4 + 3]])
}

fn set_word(b: &mut [u8], i: usize, w: u32) {
    b[i * 4..i * 4 + 4].copy_from_slice(&w.to_be_bytes());
}

/// Word index of a handshake field in a whole packet (16-byte header first).
const HS_SOCKET_ID: usize = 4 + 6;
const HS_COOKIE: usize = 4 + 7;

fn listener(passphrase: &[u8], sid: &[u8]) -> Receiver {
    Receiver::new(
        Config {
            mode: Mode::Listener,
            latency_ms: 120,
            passphrase: Some(passphrase.into()),
            key_length: KeyLength::Aes128,
            stream_id: Some(sid.into()),
        },
        Box::new(Seeded(9)),
        Duration::from_secs(1000),
    )
}

/// Runs libsrt's caller handshake against `rx`; returns the conclusion answer.
fn libsrt_calls(rx: &mut Receiver, now: Duration) -> Vec<u8> {
    let induction = fx::one("caller_induction");
    rx.handle(now, CALLER, &induction);
    let answer = rx.poll_transmit().unwrap().data;
    let c = packet::parse_control(&answer).unwrap();
    let h = Handshake::parse(c.cif).unwrap();
    assert_eq!(
        (h.version, h.extension, h.kind),
        (5, hs::SRT_MAGIC, hs::INDUCTION)
    );
    assert_eq!(c.dest, word(&induction, HS_SOCKET_ID), "to libsrt's socket");
    // libsrt echoes the cookie it was given; the capture's listener gave another.
    let mut conclusion = fx::one("caller_conclusion");
    set_word(&mut conclusion, HS_COOKIE, h.cookie);
    rx.handle(now, CALLER, &conclusion);
    rx.poll_transmit().unwrap().data
}

#[test]
fn accepts_the_encrypted_libsrt_caller_and_decrypts_its_packets() {
    let now = Duration::from_secs(1000);
    let mut rx = listener(fx::PASSPHRASE, fx::STREAM_ID);
    let answer = libsrt_calls(&mut rx, now);
    let c = packet::parse_control(&answer).unwrap();
    let h = Handshake::parse(c.cif).unwrap();
    assert_eq!(h.kind, hs::CONCLUSION);
    assert_eq!(h.extension, hs::EXT_HSREQ | hs::EXT_KMREQ);
    let exts: Vec<_> = packet::extensions(c.cif).collect();
    assert_eq!(exts[0].0, hs::CMD_HSRSP);
    let (version, flags, rcv, snd) = packet::parse_hs_srt(exts[0].1).unwrap();
    assert_eq!((version, flags), (packet::SRT_VERSION, packet::HSREQ_FLAGS));
    assert_eq!(
        (rcv, snd),
        (200, 200),
        "libsrt asked for 200 ms: the larger"
    );
    // KMRSP echoes libsrt's KMREQ byte for byte, as libsrt's own listener does.
    let conclusion = fx::one("caller_conclusion");
    let kmreq = packet::extensions(packet::parse_control(&conclusion).unwrap().cif)
        .find(|(k, _)| *k == hs::CMD_KMREQ)
        .unwrap()
        .1
        .to_vec();
    assert_eq!(exts[1], (hs::CMD_KMRSP, &kmreq[..]));
    assert_eq!(
        rx.poll_event(),
        Some(Event::Connected {
            latency_ms: 200,
            encrypted: true
        })
    );
    // The captured data, sent to the capture listener's socket id, now to ours.
    for mut pkt in fx::all("caller_data") {
        set_word(&mut pkt, 3, h.socket_id);
        rx.handle(now, CALLER, &pkt);
    }
    let mut out = Vec::new();
    rx.release(now + Duration::from_secs(10), |p, _, _| {
        out.push(p.to_vec())
    });
    assert_eq!(out.len(), 4);
    assert!(out.iter().all(|p| fx::is_ts(p)));
    assert_eq!(rx.stats().undecryptable, 0);
}

#[test]
fn refuses_libsrt_with_a_wrong_passphrase_or_stream_id() {
    let now = Duration::from_secs(1000);
    let mut rx = listener(b"another passphrase", fx::STREAM_ID);
    let answer = libsrt_calls(&mut rx, now);
    let h = Handshake::parse(packet::parse_control(&answer).unwrap().cif).unwrap();
    assert_eq!(h.kind, hs::REJECT_FIRST + reject::BADSECRET);
    let mut rx = listener(fx::PASSPHRASE, b"another-stream");
    let answer = libsrt_calls(&mut rx, now);
    let h = Handshake::parse(packet::parse_control(&answer).unwrap().cif).unwrap();
    assert_eq!(h.kind, hs::REJECT_FIRST + reject::FORBIDDEN);
    assert_eq!(
        rx.stats().key_derivations,
        0,
        "the stream id is checked first"
    );
}

#[test]
fn caller_handshake_is_laid_out_like_libsrt() {
    let now = Duration::from_secs(1000);
    let mut rx = Receiver::new(
        Config {
            mode: Mode::Caller(CALLER),
            latency_ms: 200,
            passphrase: Some(fx::PASSPHRASE.into()),
            key_length: KeyLength::Aes128,
            stream_id: Some(fx::STREAM_ID.into()),
        },
        Box::new(Seeded(9)),
        now,
    );
    let ours = rx.poll_transmit().unwrap().data;
    let theirs = fx::one("caller_induction");
    assert_eq!(ours.len(), theirs.len());
    // Header (but its timestamp), version, extension field, MTU, type, cookie
    // and peer address: all but the ISN, flow window and socket id.
    for i in [0, 1, 3, 4, 5, 7, 9, 11, 12, 13, 14, 15] {
        assert_eq!(word(&ours, i), word(&theirs, i), "word {i}");
    }
    // The libsrt listener's induction answer, to our socket id.
    let mut answer = fx::one("listener_induction");
    let own_id = word(&ours, HS_SOCKET_ID);
    set_word(&mut answer, 3, own_id);
    rx.handle(now, CALLER, &answer);
    let ours = rx.poll_transmit().unwrap().data;
    let theirs = fx::one("caller_conclusion");
    assert_eq!(ours.len(), theirs.len(), "same extensions, same sizes");
    assert_eq!(word(&ours, 4), 5, "version");
    assert_eq!(
        word(&ours, 5),
        word(&theirs, 5),
        "AES-128, HSREQ | KMREQ | CONFIG"
    );
    assert_eq!(
        word(&ours, HS_COOKIE),
        word(&answer, HS_COOKIE),
        "cookie echoed"
    );
    let kinds = |b: &[u8]| -> Vec<(u16, usize)> {
        packet::extensions(packet::parse_control(b).unwrap().cif)
            .map(|(k, c)| (k, c.len()))
            .collect()
    };
    assert_eq!(kinds(&ours), kinds(&theirs));
    let sid = |b: &[u8]| {
        packet::extensions(packet::parse_control(b).unwrap().cif)
            .find(|(k, _)| *k == hs::CMD_SID)
            .unwrap()
            .1
            .to_vec()
    };
    assert_eq!(
        sid(&ours),
        sid(&theirs),
        "stream id bytes as libsrt writes them"
    );
    // The libsrt listener's conclusion answer, with our key material echoed (it
    // echoes what the caller sent).
    let our_km = packet::extensions(packet::parse_control(&ours).unwrap().cif)
        .find(|(k, _)| *k == hs::CMD_KMREQ)
        .unwrap()
        .1
        .to_vec();
    let mut answer = fx::one("listener_conclusion");
    set_word(&mut answer, 3, own_id);
    let at = answer.len() - our_km.len();
    answer[at..].copy_from_slice(&our_km);
    rx.handle(now, CALLER, &answer);
    assert_eq!(
        rx.poll_event(),
        Some(Event::Connected {
            latency_ms: 200,
            encrypted: true
        })
    );
}
