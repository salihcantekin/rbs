//! A sans-IO SRT sender for the receiver's loopback tests: caller or listener,
//! plain or encrypted (it makes or accepts the key material and refreshes keys),
//! retransmitting what NAKs report and answering ACKs with ACKACKs. It reuses the
//! packet writers of `crate::packet` and the crypto of `crate::crypto` (both have
//! their own known-answer tests against libsrt captures), but its handshake logic
//! is written separately from the receiver's. Test support only.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::time::Duration;

use crate::crypto::{KeyLength, KeyMaterial, RxKeys, kk};
use crate::packet::{self, Handshake, ctrl, hs};

use super::Seeded;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PeerState {
    Calling { cookie: Option<u32> },
    Listening,
    Connected,
    Rejected(u32),
    Closed,
}

pub(crate) struct Peer {
    pub addr: SocketAddr,
    pub remote: SocketAddr,
    pub state: PeerState,
    pub own_id: u32,
    pub remote_id: u32,
    pub isn: u32,
    pub next_seq: u32,
    pub latency_ms: u16,
    pub stream_id: Option<Vec<u8>>,
    pub passphrase: Option<Vec<u8>>,
    pub key_length: KeyLength,
    keys: Option<RxKeys>,
    km: Option<KeyMaterial>,
    /// Which key encrypts new packets.
    pub key: u8,
    /// Our clock: timestamps are `now - start + ts_offset`, wrapping.
    start: Duration,
    pub ts_offset: u32,
    sent: BTreeMap<u32, Vec<u8>>,
    pub out: Vec<(SocketAddr, Vec<u8>)>,
    pub acks: Vec<(u32, u32)>,
    pub naks: Vec<(u32, u32)>,
    pub retransmitted: u64,
    pub kmrsp: Vec<Vec<u8>>,
    pub rejection: Option<u32>,
    pub hsrsp_delays: Option<(u16, u16)>,
    entropy: Seeded,
    /// Never answer NAKs for these sequence numbers (they are "too old").
    pub refuse_rexmit: Vec<u32>,
}

impl Peer {
    pub(crate) fn new(addr: SocketAddr, remote: SocketAddr, listen: bool, seed: u64) -> Self {
        Self {
            addr,
            remote,
            state: if listen {
                PeerState::Listening
            } else {
                PeerState::Calling { cookie: None }
            },
            own_id: 0x0101_0000 + seed as u32,
            remote_id: 0,
            isn: 0x1000 + seed as u32,
            next_seq: 0x1000 + seed as u32,
            latency_ms: 120,
            stream_id: None,
            passphrase: None,
            key_length: KeyLength::Aes128,
            keys: None,
            km: None,
            key: 0,
            start: Duration::ZERO,
            ts_offset: 0,
            sent: BTreeMap::new(),
            out: Vec::new(),
            acks: Vec::new(),
            naks: Vec::new(),
            retransmitted: 0,
            kmrsp: Vec::new(),
            rejection: None,
            hsrsp_delays: None,
            entropy: Seeded(seed | 1),
            refuse_rexmit: Vec::new(),
        }
    }

    pub(crate) fn ts(&self, now: Duration) -> u32 {
        ((now - self.start).as_micros() as u32).wrapping_add(self.ts_offset)
    }

    fn push(&mut self, data: Vec<u8>) {
        self.out.push((self.remote, data));
    }

    /// Caller: sends the induction, or the conclusion once a cookie came.
    pub(crate) fn call(&mut self, now: Duration) {
        let PeerState::Calling { cookie } = self.state else {
            return;
        };
        let mut h = Handshake {
            version: 4,
            encryption: 0,
            extension: hs::UDT_DGRAM,
            isn: self.isn,
            mtu: 1500,
            flow_window: 8192,
            kind: hs::INDUCTION,
            socket_id: self.own_id,
            cookie: 0,
            peer_ip: packet::peer_ip(self.remote.ip()),
        };
        let mut out = Vec::new();
        let ts = self.ts(now);
        if let Some(cookie) = cookie {
            h.version = 5;
            h.kind = hs::CONCLUSION;
            h.cookie = cookie;
            h.extension = hs::EXT_HSREQ;
            if self.passphrase.is_some() {
                h.extension |= hs::EXT_KMREQ;
                h.encryption = self.key_length.code();
                if self.km.is_none() {
                    let mut keys = RxKeys::new(self.passphrase.as_deref().unwrap());
                    self.km = Some(keys.generate(self.key_length, &mut self.entropy).unwrap());
                    self.keys = Some(keys);
                    self.key = kk::EVEN;
                }
            }
            if self.stream_id.is_some() {
                h.extension |= hs::EXT_CONFIG;
            }
            packet::write_control(&mut out, ctrl::HANDSHAKE, 0, ts, 0);
            h.write(&mut out);
            packet::write_hsreq(&mut out, self.latency_ms);
            if let Some(km) = &self.km {
                packet::write_ext_head(&mut out, hs::CMD_KMREQ, km.len() / 4);
                km.write(&mut out);
            }
            if let Some(sid) = &self.stream_id {
                packet::write_stream_id(&mut out, sid);
            }
        } else {
            packet::write_control(&mut out, ctrl::HANDSHAKE, 0, ts, 0);
            h.write(&mut out);
        }
        self.push(out);
    }

    /// Sends one data packet with `payload`; returns its sequence number.
    pub(crate) fn send(&mut self, now: Duration, payload: &[u8]) -> u32 {
        let seq = self.next_seq;
        self.next_seq = packet::seq_add(seq, 1);
        let pkt = self.data_packet(seq, false, self.ts(now), payload);
        self.sent.insert(seq, pkt.clone());
        self.push(pkt);
        seq
    }

    fn data_packet(&self, seq: u32, rexmit: bool, ts: u32, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        packet::write_data(&mut out, seq, 1, rexmit, ts, self.remote_id, payload);
        if let Some(keys) = &self.keys {
            out[4] |= self.key << 3;
            assert!(keys.decrypt(self.key, seq, &mut out[16..]));
        }
        out
    }

    /// Pre-announces a fresh odd (or even) key with a KMREQ carrying both.
    pub(crate) fn announce_key(&mut self, now: Duration) {
        let mut new_key = [0_u8; 32];
        let len = self.key_length.bytes();
        use crate::crypto::Entropy;
        self.entropy.fill(&mut new_key[..len]);
        let old = self.current_key_bytes();
        let km_now = self.km.clone().unwrap();
        let (even, odd) = if self.key == kk::EVEN {
            (old, new_key[..len].to_vec())
        } else {
            (new_key[..len].to_vec(), old)
        };
        let both = [even, odd].concat();
        let km = KeyMaterial::seal(
            self.passphrase.as_deref().unwrap(),
            km_now.salt,
            self.key_length,
            kk::BOTH,
            &both,
        );
        self.keys.as_mut().unwrap().accept(&km).unwrap();
        self.km = Some(km.clone());
        let mut out = Vec::new();
        packet::write_ext(&mut out, ctrl::EXT_KMREQ, self.ts(now), self.remote_id);
        km.write(&mut out);
        self.push(out);
    }

    fn current_key_bytes(&self) -> Vec<u8> {
        // The test sender keeps the plain keys by re-deriving them from its own
        // last message.
        let km = self.km.as_ref().unwrap();
        let len = self.key_length.bytes();
        let kek = crate::crypto::Kek::derive(
            self.passphrase.as_deref().unwrap(),
            &km.salt,
            km.key_length,
        );
        let mut wire = Vec::new();
        km.write(&mut wire);
        let wrapped = &wire[32..];
        let mut plain = [0_u8; 64];
        let n = kek.unwrap(wrapped, &mut plain).unwrap();
        let keys = &plain[..n];
        match km.kk {
            kk::BOTH if self.key == kk::ODD => keys[len..].to_vec(),
            _ => keys[..len].to_vec(),
        }
    }

    pub(crate) fn switch_key(&mut self) {
        self.key = if self.key == kk::EVEN {
            kk::ODD
        } else {
            kk::EVEN
        };
    }

    pub(crate) fn shutdown(&mut self, now: Duration) {
        let mut out = Vec::new();
        packet::write_short_control(&mut out, ctrl::SHUTDOWN, 0, self.ts(now), self.remote_id);
        self.push(out);
        self.state = PeerState::Closed;
    }

    pub(crate) fn handle(&mut self, now: Duration, from: SocketAddr, buf: &[u8]) {
        let Some(c) = packet::parse_control(buf) else {
            return;
        };
        if c.kind == ctrl::HANDSHAKE {
            self.handshake(now, from, &c);
            return;
        }
        if self.state != PeerState::Connected || c.dest != self.own_id {
            return;
        }
        match c.kind {
            ctrl::ACK => {
                let ack = packet::parse_ack(c.cif).unwrap();
                self.acks.push((ack.seq, ack.available.unwrap_or(0)));
                let gone: Vec<u32> = self
                    .sent
                    .keys()
                    .copied()
                    .filter(|s| packet::seq_diff(*s, ack.seq) < 0)
                    .collect();
                for s in gone {
                    self.sent.remove(&s);
                }
                let mut out = Vec::new();
                packet::write_short_control(
                    &mut out,
                    ctrl::ACKACK,
                    c.info,
                    self.ts(now),
                    self.remote_id,
                );
                self.push(out);
            }
            ctrl::NAK => {
                let ranges: Vec<_> = packet::nak_ranges(c.cif).collect();
                for (first, last) in ranges {
                    self.naks.push((first, last));
                    let mut s = first;
                    loop {
                        if self.refuse_rexmit.contains(&s) {
                        } else if let Some(p) = self.sent.get(&s) {
                            let mut p = p.clone();
                            p[4] |= 0x04; // the R flag (bit 26)
                            self.retransmitted += 1;
                            self.push(p);
                        }
                        if s == last {
                            break;
                        }
                        s = packet::seq_add(s, 1);
                    }
                }
            }
            ctrl::EXT if c.subtype == ctrl::EXT_KMRSP => self.kmrsp.push(c.cif.to_vec()),
            _ => {}
        }
    }

    fn handshake(&mut self, now: Duration, from: SocketAddr, c: &packet::Control<'_>) {
        let h = Handshake::parse(c.cif).unwrap();
        match self.state {
            PeerState::Calling { cookie } => {
                if packet::is_rejection(h.kind) {
                    self.rejection = Some(h.kind - hs::REJECT_FIRST);
                    self.state = PeerState::Rejected(h.kind - hs::REJECT_FIRST);
                } else if cookie.is_none() && h.kind == hs::INDUCTION {
                    assert_eq!((h.version, h.extension), (5, hs::SRT_MAGIC));
                    self.state = PeerState::Calling {
                        cookie: Some(h.cookie),
                    };
                    self.call(now);
                } else if cookie.is_some() && h.kind == hs::CONCLUSION {
                    self.remote_id = h.socket_id;
                    for (kind, content) in packet::extensions(c.cif) {
                        if kind == hs::CMD_HSRSP {
                            let (_, _, rcv, snd) = packet::parse_hs_srt(content).unwrap();
                            self.hsrsp_delays = Some((rcv, snd));
                        }
                        if kind == hs::CMD_KMRSP {
                            self.kmrsp.push(content.to_vec());
                        }
                    }
                    self.state = PeerState::Connected;
                }
            }
            PeerState::Listening => {
                if from != self.remote {
                    return;
                }
                let ts = self.ts(now);
                if h.kind == hs::INDUCTION {
                    let answer = Handshake {
                        version: 5,
                        extension: hs::SRT_MAGIC,
                        cookie: 0x5EED_C0DE,
                        ..h
                    };
                    let mut out = Vec::new();
                    packet::write_control(&mut out, ctrl::HANDSHAKE, 0, ts, h.socket_id);
                    answer.write(&mut out);
                    self.push(out);
                } else if h.kind == hs::CONCLUSION {
                    assert_eq!(h.cookie, 0x5EED_C0DE);
                    let mut km = None;
                    let mut sid = None;
                    for (kind, content) in packet::extensions(c.cif) {
                        if kind == hs::CMD_KMREQ {
                            km = Some(KeyMaterial::parse(content).unwrap());
                        }
                        if kind == hs::CMD_SID {
                            let mut v = Vec::new();
                            packet::read_stream_id(content, &mut v);
                            sid = Some(v);
                        }
                    }
                    let reason = match (&self.passphrase, &km) {
                        (Some(p), Some(km)) => {
                            let mut keys = RxKeys::new(p);
                            match keys.accept(km) {
                                Ok(()) => {
                                    self.keys = Some(keys);
                                    self.km = Some(km.clone());
                                    self.key = kk::EVEN;
                                    None
                                }
                                Err(_) => Some(10),
                            }
                        }
                        (None, None) => None,
                        _ => Some(11),
                    };
                    let reason = reason.or_else(|| {
                        (self.stream_id.is_some() && self.stream_id != sid).then_some(1403)
                    });
                    let mut out = Vec::new();
                    packet::write_control(&mut out, ctrl::HANDSHAKE, 0, ts, h.socket_id);
                    if let Some(reason) = reason {
                        Handshake {
                            kind: hs::REJECT_FIRST + reason,
                            ..h
                        }
                        .write(&mut out);
                        self.push(out);
                        return;
                    }
                    self.remote_id = h.socket_id;
                    self.isn = h.isn;
                    self.next_seq = h.isn;
                    Handshake {
                        socket_id: self.own_id,
                        extension: hs::EXT_HSREQ | if km.is_some() { hs::EXT_KMREQ } else { 0 },
                        ..h
                    }
                    .write(&mut out);
                    packet::write_hs_srt(
                        &mut out,
                        hs::CMD_HSRSP,
                        packet::HSREQ_FLAGS,
                        self.latency_ms,
                        self.latency_ms,
                    );
                    if let Some(km) = &km {
                        packet::write_ext_head(&mut out, hs::CMD_KMRSP, km.len() / 4);
                        km.write(&mut out);
                    }
                    self.push(out);
                    self.state = PeerState::Connected;
                }
            }
            _ => {}
        }
    }
}
