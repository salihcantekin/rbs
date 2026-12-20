//! The SRT receiver (ADR-0275): a sans-IO state machine driven by
//! `(now, from, datagram)` calls and timer calls on an injected monotonic clock,
//! run by the ingest adapter's I/O thread (`crate::ingest`) and by the tests
//! without any socket or real time.
//!
//! - **Caller**: handshake version 5 (induction, then the conclusion with HSREQ,
//!   KMREQ when a passphrase is set, and the stream id), repeated every 250 ms for
//!   at most 3 s. The caller makes the key material (the initiator does in version
//!   5); the listener sends with it.
//! - **Listener**: answers inductions with a cookie and keeps no state for a
//!   caller before its conclusion. Handshakes are rate limited (10 per second per
//!   address, 50 in total) before anything else; a conclusion is checked for its
//!   cookie, for "busy" (one caller at a time, a second one is rejected with 1407)
//!   and for its stream id before the PBKDF2 key derivation runs.
//! - **Connected**: TSBPD release at the peer's timestamp plus the latency (the
//!   larger of both peers' values) with drift tracking, full ACKs every 10 ms,
//!   ACKACK round trips, NAKs at once for a new gap and periodically for what is
//!   still missing (bounded), too-late packet drop (counted), the sender's drop
//!   requests, key refresh (KMREQ) and keep-alives. Five silent seconds lose the
//!   connection. Datagrams from another address or for another socket id are
//!   ignored (peer pinning).
//!
//! No datagram can make it panic: every read is length-checked (a test feeds
//! random datagrams). Nothing here logs; the adapter counts and reports.

mod buffer;
mod listen;
mod tsbpd;

#[cfg(test)]
pub(crate) mod tests;

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::time::Duration;

use crate::crypto::{CryptoError, Entropy, KeyLength, KeyMaterial, RxKeys};
use crate::packet::{self, Handshake, ctrl, hs};
use buffer::{Insert, RecvBuffer};
use listen::{Cookies, RateLimit};
use tsbpd::{Tsbpd, micros};

pub(crate) use buffer::{TYPICAL_PAYLOAD, slots_for};

/// Full ACK period.
pub(crate) const ACK_INTERVAL: Duration = Duration::from_millis(10);
/// Shortest period of the periodic loss report.
pub(crate) const NAK_MIN: Duration = Duration::from_millis(20);
/// A keep-alive after this long without sending anything.
pub(crate) const KEEPALIVE: Duration = Duration::from_secs(1);
/// The connection is lost after this long without hearing from the peer.
pub(crate) const PEER_IDLE: Duration = Duration::from_secs(5);
/// The caller repeats its handshake this often.
pub(crate) const HANDSHAKE_RESEND: Duration = Duration::from_millis(250);
/// The caller gives up a connection attempt after this long without an answer.
pub(crate) const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(3);
/// Loss ranges in one NAK.
const MAX_NAK_RANGES: usize = 128;
/// ACKs remembered for the ACKACK round trip.
const ACK_HISTORY: usize = 64;
/// Datagrams waiting to be sent; the I/O thread drains them after every call.
const OUT_QUEUE: usize = 64;
const MTU: u32 = 1500;
/// The shortest time between two key derivations (PBKDF2, about a millisecond) on
/// a connection: a KMREQ with a new salt sooner than this after the last derivation
/// is dropped unanswered, the old keys stay, and the sender repeats its request.
pub(crate) const KEY_DERIVATION_INTERVAL: Duration = Duration::from_secs(1);
const INITIAL_RTT: Duration = Duration::from_millis(100);
const INITIAL_RTT_VAR: Duration = Duration::from_millis(50);

/// libsrt's rejection reasons (`SRT_REJ_*`) and access-control codes.
pub(crate) mod reject {
    pub(crate) const ROGUE: u32 = 4;
    pub(crate) const VERSION: u32 = 8;
    pub(crate) const BADSECRET: u32 = 10;
    pub(crate) const UNSECURE: u32 = 11;
    pub(crate) const CRYPTO: u32 = 17;
    pub(crate) const BAD_REQUEST: u32 = 1400;
    pub(crate) const FORBIDDEN: u32 = 1403;
    pub(crate) const CONFLICT: u32 = 1407;
}

/// KMRSP states when no key material is echoed (`SRT_KM_S_*`).
mod km_state {
    pub(super) const NOSECRET: u32 = 3;
    pub(super) const BADSECRET: u32 = 4;
}

/// How the receiver connects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// Connect to a listener (usually the sender) at this address.
    Caller(SocketAddr),
    /// Wait for one caller at a time.
    Listener,
}

/// What the receiver is set up with. Secrets are never in `Debug`.
pub(crate) struct Config {
    pub mode: Mode,
    /// Our latency (TSBPD delay); the effective one is the larger of both peers'.
    pub latency_ms: u16,
    pub passphrase: Option<Box<[u8]>>,
    /// The key length a caller asks for (a listener takes the caller's).
    pub key_length: KeyLength,
    /// Caller: sent in the handshake. Listener: when set, a caller's must match
    /// exactly; when not set, any caller is accepted.
    pub stream_id: Option<Box<[u8]>>,
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field(
                "mode",
                &match self.mode {
                    Mode::Caller(_) => "caller",
                    Mode::Listener => "listener",
                },
            )
            .field("latency_ms", &self.latency_ms)
            .field("passphrase", &self.passphrase.is_some())
            .field("key_length", &self.key_length)
            .field("stream_id", &self.stream_id.is_some())
            .finish()
    }
}

/// Why a connection was refused, from either side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// Wrong passphrase (`REJ_BADSECRET`).
    BadSecret,
    /// A passphrase on one side only (`REJ_UNSECURE`).
    Unsecure,
    /// The stream id was refused (1401, 1403, 1404).
    StreamId,
    /// The listener already has a caller (1407).
    Busy,
    /// The listener is overloaded or its backlog is full (1402, `REJ_BACKLOG`,
    /// `REJ_RESOURCE`).
    Overloaded,
    /// No handshake answer in time.
    NoAnswer,
    /// The peer does not speak handshake version 5 or sent a malformed handshake.
    Version,
    /// Any other reason code.
    Other(u32),
}

impl Refusal {
    /// The refusal for a rejection reason (the handshake type minus 1000).
    pub(crate) fn from_reason(reason: u32) -> Self {
        match reason {
            reject::BADSECRET => Self::BadSecret,
            reject::UNSECURE => Self::Unsecure,
            1401 | reject::FORBIDDEN | 1404 => Self::StreamId,
            reject::CONFLICT => Self::Busy,
            3 | 5 | 1402 | 1503 => Self::Overloaded,
            reject::VERSION | reject::ROGUE => Self::Version,
            other => Self::Other(other),
        }
    }
}

/// Why a connection ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LostReason {
    /// The peer sent a shutdown.
    PeerClosed,
    /// Nothing heard for five seconds.
    Silence,
}

/// A state change for the adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Event {
    Connected {
        /// The effective latency.
        latency_ms: u16,
        encrypted: bool,
    },
    /// Caller: the attempt failed. Listener: never (it refuses callers and goes
    /// on listening; see [`Stats::refused`]).
    Refused(Refusal),
    /// Listener: a caller was refused (wrong secret or stream id, or a protocol
    /// error) while no caller was connected. The listener keeps listening.
    CallerRefused(Refusal),
    Lost(LostReason),
}

/// A datagram to send.
#[derive(Debug)]
pub(crate) struct Transmit {
    pub to: SocketAddr,
    pub data: Vec<u8>,
}

/// Counters of the receiver (cold-thread statistics).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Stats {
    /// Data packets stored (first arrivals).
    pub packets: u64,
    /// Payload bytes stored.
    pub bytes: u64,
    /// Retransmitted packets that filled a gap.
    pub retransmitted: u64,
    /// Sequence numbers reported lost when first missed.
    pub lost: u64,
    /// Packets never received, skipped at their release time (too-late drop).
    pub dropped: u64,
    /// Packets the sender said it dropped (DROPREQ).
    pub sender_dropped: u64,
    /// Duplicates and packets that came after their release.
    pub duplicates: u64,
    /// Packets beyond the receive window or longer than a slot: dropped.
    pub beyond_window: u64,
    /// Packets that could not be decrypted (no key, or plain on an encrypted
    /// connection).
    pub undecryptable: u64,
    /// Datagrams ignored: another address, another socket id, or malformed.
    pub ignored: u64,
    /// Handshake packets dropped by the rate limits, and key refreshes with a new salt
    /// dropped for coming sooner than `KEY_DERIVATION_INTERVAL` after the last
    /// derivation.
    pub rate_limited: u64,
    /// Conclusions the listener rejected.
    pub refused: u64,
    /// Key derivations run (PBKDF2, the expensive step): the listener's handshake
    /// ones and each key refresh with a new salt.
    pub key_derivations: u64,
    /// Key material messages accepted after the handshake (key refreshes).
    pub key_refreshes: u64,
    /// Datagrams not queued because the send queue was full.
    pub send_dropped: u64,
    /// Smoothed round-trip time in microseconds (0 before the first ACKACK).
    pub rtt_us: u32,
    /// Effective latency in milliseconds (0 when not connected).
    pub latency_ms: u16,
}

struct CallerHs {
    peer: SocketAddr,
    own_id: u32,
    isn: u32,
    deadline: Duration,
    resend_at: Duration,
    /// The listener's cookie, once the induction answered.
    cookie: Option<u32>,
    keys: Option<(RxKeys, KeyMaterial)>,
}

struct Conn {
    peer: SocketAddr,
    peer_id: u32,
    own_id: u32,
    tsbpd: Tsbpd,
    keys: Option<RxKeys>,
    latency_ms: u16,
    ack_no: u32,
    acks: [(u32, Duration); ACK_HISTORY],
    last_ack_seq: Option<u32>,
    last_ack_available: usize,
    next_ack: Duration,
    next_nak: Duration,
    rtt: Duration,
    rtt_var: Duration,
    rtt_measured: bool,
    last_heard: Duration,
    last_sent: Duration,
    /// Listener: the conclusion answer, sent again for a repeated conclusion.
    answer: Vec<u8>,
    /// When the keys were last derived (the handshake's, then each refresh with a
    /// new salt), for [`KEY_DERIVATION_INTERVAL`].
    last_derivation: Duration,
    /// Packets and bytes since `rate_since`, for the ACK's rate fields.
    rate_packets: u32,
    rate_bytes: u64,
    rate_since: Duration,
    packets_per_s: u32,
    bytes_per_s: u32,
}

enum State {
    /// Caller: no attempt running (after a refusal or a loss, until `connect`).
    Idle,
    Calling(Box<CallerHs>),
    Listening,
    Connected(Box<Conn>),
}

/// The receiver state machine.
pub(crate) struct Receiver {
    config: Config,
    entropy: Box<dyn Entropy>,
    state: State,
    buffer: RecvBuffer,
    out: VecDeque<Transmit>,
    pool: Vec<Vec<u8>>,
    events: VecDeque<Event>,
    stats: Stats,
    cookies: Cookies,
    rate: RateLimit,
    scratch: Vec<u8>,
    losses: Vec<(u32, u32)>,
    /// Packets were dropped after the last released one.
    gap_pending: bool,
}

impl Receiver {
    /// A receiver; a caller starts its first attempt at `now`, a listener starts
    /// listening. The receive buffer is allocated here, sized from the latency.
    pub(crate) fn new(config: Config, mut entropy: Box<dyn Entropy>, now: Duration) -> Self {
        let mut secret = [0; 20];
        if !entropy.fill(&mut secret) {
            // Without OS randomness cookies are predictable; the time keeps them
            // from being constant. The rate limits still apply.
            secret[..16].copy_from_slice(&now.as_nanos().to_be_bytes());
        }
        let mut r = Self {
            buffer: RecvBuffer::new(slots_for(config.latency_ms)),
            entropy,
            state: State::Idle,
            out: VecDeque::with_capacity(OUT_QUEUE),
            pool: Vec::with_capacity(OUT_QUEUE),
            events: VecDeque::with_capacity(8),
            stats: Stats::default(),
            cookies: Cookies::new(secret),
            rate: RateLimit::new(),
            scratch: Vec::with_capacity(packet::MAX_STREAM_ID),
            losses: Vec::with_capacity(MAX_NAK_RANGES),
            gap_pending: false,
            config,
        };
        match r.config.mode {
            Mode::Caller(_) => r.connect(now),
            Mode::Listener => r.state = State::Listening,
        }
        r
    }

    /// Caller: starts a new connection attempt (after a refusal or a loss).
    /// Does nothing for a listener or while connected or calling.
    pub(crate) fn connect(&mut self, now: Duration) {
        let Mode::Caller(peer) = self.config.mode else {
            return;
        };
        if !matches!(self.state, State::Idle) {
            return;
        }
        let own_id = (self.random_u32() & 0x3FFF_FFFF).max(1);
        let isn = self.random_u32() & packet::SEQ_MASK;
        let keys = match &self.config.passphrase {
            Some(p) => {
                let mut keys = RxKeys::new(p);
                match keys.generate(self.config.key_length, self.entropy.as_mut()) {
                    Ok(km) => Some((keys, km)),
                    Err(_) => {
                        self.events.push_back(Event::Refused(Refusal::Other(0)));
                        return;
                    }
                }
            }
            None => None,
        };
        self.state = State::Calling(Box::new(CallerHs {
            peer,
            own_id,
            isn,
            deadline: now + HANDSHAKE_TIMEOUT,
            resend_at: now,
            cookie: None,
            keys,
        }));
        self.handle_timeout(now);
    }

    /// Caller: starts a new attempt to `peer` (resolved again for each attempt).
    pub(crate) fn connect_to(&mut self, now: Duration, peer: SocketAddr) {
        if let Mode::Caller(_) = self.config.mode {
            self.config.mode = Mode::Caller(peer);
            self.connect(now);
        }
    }

    /// Caller: abandons a running attempt (the socket failed, or the adapter
    /// starts idle and connects after resolving), with what it queued.
    pub(crate) fn reset_caller(&mut self) {
        if matches!(self.state, State::Calling(_)) {
            self.state = State::Idle;
        }
        while let Some(t) = self.out.pop_front() {
            self.recycle(t.data);
        }
        self.events.clear();
    }

    /// After a fault (a caught panic on the I/O thread): forgets any connection or
    /// attempt, queued datagrams and events, as if just created. The next attempt
    /// or the new socket starts clean.
    pub(crate) fn reset_after_fault(&mut self) {
        self.after_loss();
        while let Some(t) = self.out.pop_front() {
            self.recycle(t.data);
        }
        self.events.clear();
    }

    /// Listener: forgets any connection and listens again (a new socket).
    pub(crate) fn reset_listener(&mut self) {
        if self.config.mode == Mode::Listener {
            self.state = State::Listening;
        }
    }

    fn random_u32(&mut self) -> u32 {
        let mut b = [0; 4];
        if !self.entropy.fill(&mut b) {
            // Socket ids and sequence numbers only tell connections apart.
            return 0x2F6D_1E35;
        }
        u32::from_be_bytes(b)
    }

    /// Whether a caller is connected.
    pub(crate) fn is_connected(&self) -> bool {
        matches!(self.state, State::Connected(_))
    }

    /// Whether a caller has no attempt running (it waits for `connect`).
    #[cfg(test)]
    pub(crate) fn is_idle(&self) -> bool {
        matches!(self.state, State::Idle)
    }

    pub(crate) fn stats(&self) -> Stats {
        let mut s = self.stats;
        if let State::Connected(c) = &self.state {
            s.latency_ms = c.latency_ms;
            if c.rtt_measured {
                s.rtt_us = u32::try_from(c.rtt.as_micros()).unwrap_or(u32::MAX).max(1);
            }
        }
        s
    }

    /// The receive buffer's capacity in packets (the flow window we announce).
    #[cfg(test)]
    pub(crate) fn window(&self) -> usize {
        self.buffer.capacity()
    }

    /// The next datagram to send.
    pub(crate) fn poll_transmit(&mut self) -> Option<Transmit> {
        self.out.pop_front()
    }

    /// Gives a sent datagram's buffer back for reuse.
    pub(crate) fn recycle(&mut self, mut data: Vec<u8>) {
        if self.pool.len() < OUT_QUEUE {
            data.clear();
            self.pool.push(data);
        }
    }

    /// The next state change.
    pub(crate) fn poll_event(&mut self) -> Option<Event> {
        self.events.pop_front()
    }

    /// When [`handle_timeout`](Self::handle_timeout) or
    /// [`release`](Self::release) next has work; `None` when only a datagram can
    /// change anything (a listener with no caller).
    pub(crate) fn poll_timeout(&self) -> Option<Duration> {
        match &self.state {
            State::Idle | State::Listening => None,
            State::Calling(c) => Some(c.resend_at.min(c.deadline)),
            State::Connected(c) => {
                let mut t = c
                    .next_ack
                    .min(c.next_nak)
                    .min(c.last_sent + KEEPALIVE)
                    .min(c.last_heard + PEER_IDLE);
                if let Some((_, ts)) = self.buffer.next_stored() {
                    t = t.min(to_duration(c.tsbpd.release_us(ts)));
                }
                Some(t)
            }
        }
    }

    /// Releases every packet whose TSBPD time has come, in sequence order, to
    /// `sink(payload, release_time, gap)`. Missing packets before a due one are
    /// dropped and counted (too-late packet drop); `gap` marks the first packet
    /// after packets that were dropped (too late, or by the sender).
    pub(crate) fn release(&mut self, now: Duration, mut sink: impl FnMut(&[u8], Duration, bool)) {
        let State::Connected(c) = &self.state else {
            return;
        };
        let now_us = micros(now);
        let mut gap = self.gap_pending || self.buffer.skip_dropped() > 0;
        while let Some((skip, ts)) = self.buffer.next_stored() {
            let at = c.tsbpd.release_us(ts);
            if at > now_us {
                break;
            }
            self.stats.dropped += self
                .buffer
                .release(skip, |p, skipped| sink(p, to_duration(at), gap || skipped));
            gap = self.buffer.skip_dropped() > 0;
        }
        self.gap_pending = gap;
    }

    /// Ends the connection: a shutdown to the peer. A caller then stays idle, a
    /// listener listens again.
    pub(crate) fn close(&mut self, now: Duration) {
        if self.is_connected() {
            self.send_peer(now, |out, ts, dest| {
                packet::write_short_control(out, ctrl::SHUTDOWN, 0, ts, dest);
            });
            self.after_loss();
        }
    }

    fn after_loss(&mut self) {
        self.state = match self.config.mode {
            Mode::Caller(_) => State::Idle,
            Mode::Listener => State::Listening,
        };
    }

    /// Queues a datagram written by `write` into a pooled buffer.
    fn send(&mut self, to: SocketAddr, write: impl FnOnce(&mut Vec<u8>)) {
        let mut data = self.pool.pop().unwrap_or_default();
        write(&mut data);
        self.queue(to, data);
    }

    fn queue(&mut self, to: SocketAddr, data: Vec<u8>) {
        if self.out.len() >= OUT_QUEUE {
            self.stats.send_dropped += 1;
            self.recycle(data);
            return;
        }
        self.out.push_back(Transmit { to, data });
    }

    /// Queues a control packet to the connected peer; `write(out, ts, dest)`.
    fn send_peer(&mut self, now: Duration, write: impl FnOnce(&mut Vec<u8>, u32, u32)) {
        let State::Connected(c) = &mut self.state else {
            return;
        };
        c.last_sent = now;
        let (peer, ts, dest) = (c.peer, now.as_micros() as u32, c.peer_id);
        self.send(peer, |out| write(out, ts, dest));
    }

    /// Runs the timers: handshake repeats and timeout, ACK, periodic NAK,
    /// keep-alive and the silence limit.
    pub(crate) fn handle_timeout(&mut self, now: Duration) {
        match &mut self.state {
            State::Idle | State::Listening => {}
            State::Calling(c) => {
                if now >= c.deadline {
                    self.refuse_caller(Refusal::NoAnswer);
                } else if now >= c.resend_at {
                    c.resend_at = now + HANDSHAKE_RESEND;
                    self.send_caller_handshake(now);
                }
            }
            State::Connected(c) => {
                if now >= c.last_heard + PEER_IDLE {
                    self.after_loss();
                    self.events.push_back(Event::Lost(LostReason::Silence));
                    return;
                }
                if now >= c.next_ack {
                    c.next_ack = (c.next_ack + ACK_INTERVAL).max(now);
                    self.send_ack(now);
                }
                self.periodic_nak(now);
                self.keepalive(now);
            }
        }
    }

    fn send_caller_handshake(&mut self, now: Duration) {
        let State::Calling(c) = &self.state else {
            return;
        };
        let window = self.buffer.capacity() as u32;
        let mut h = Handshake {
            version: 4,
            encryption: 0,
            extension: hs::UDT_DGRAM,
            isn: c.isn,
            mtu: MTU,
            flow_window: window,
            kind: hs::INDUCTION,
            socket_id: c.own_id,
            cookie: 0,
            peer_ip: packet::peer_ip(c.peer.ip()),
        };
        let peer = c.peer;
        let mut km = None;
        if let Some(cookie) = c.cookie {
            h.version = 5;
            h.kind = hs::CONCLUSION;
            h.cookie = cookie;
            h.extension = hs::EXT_HSREQ;
            if let Some((_, k)) = &c.keys {
                h.extension |= hs::EXT_KMREQ;
                h.encryption = k.key_length.code();
                km = Some(k.clone());
            }
            if self.config.stream_id.is_some() {
                h.extension |= hs::EXT_CONFIG;
            }
        }
        let latency = self.config.latency_ms;
        let sid = self.config.stream_id.as_deref();
        let ts = now.as_micros() as u32;
        let mut out = self.pool.pop().unwrap_or_default();
        packet::write_control(&mut out, ctrl::HANDSHAKE, 0, ts, 0);
        h.write(&mut out);
        if h.kind == hs::CONCLUSION {
            packet::write_hs_srt(
                &mut out,
                hs::CMD_HSREQ,
                packet::HSREQ_FLAGS,
                latency,
                latency,
            );
            // libsrt's order: HSREQ, the stream id, then the key material.
            if let Some(sid) = sid {
                packet::write_stream_id(&mut out, sid);
            }
            if let Some(km) = &km {
                packet::write_ext_head(&mut out, hs::CMD_KMREQ, km.len() / 4);
                km.write(&mut out);
            }
        }
        self.queue(peer, out);
    }

    /// Handles one received datagram.
    pub(crate) fn handle(&mut self, now: Duration, from: SocketAddr, datagram: &[u8]) {
        if let Some(control) = packet::parse_control(datagram) {
            self.handle_control(now, from, &control);
        } else if let Some(data) = packet::parse_data(datagram) {
            self.handle_data(now, from, &data);
        } else {
            self.stats.ignored += 1;
        }
    }

    fn handle_control(&mut self, now: Duration, from: SocketAddr, control: &packet::Control<'_>) {
        enum Route {
            Connection,
            Caller,
            Listener,
            Ignore,
        }
        let handshake = control.kind == ctrl::HANDSHAKE;
        let route = match &self.state {
            State::Connected(c) if c.peer == from && control.dest == c.own_id => Route::Connection,
            State::Calling(c) if c.peer == from && handshake => {
                if control.dest == c.own_id || control.dest == 0 {
                    Route::Caller
                } else {
                    Route::Ignore
                }
            }
            _ if handshake && control.dest == 0 && self.config.mode == Mode::Listener => {
                Route::Listener
            }
            _ => Route::Ignore,
        };
        match route {
            Route::Connection => self.connected_control(now, control),
            Route::Caller => self.caller_answer(now, control),
            Route::Listener => self.listener_handshake(now, from, control),
            Route::Ignore => self.stats.ignored += 1,
        }
    }

    fn connected_control(&mut self, now: Duration, control: &packet::Control<'_>) {
        let State::Connected(c) = &mut self.state else {
            return;
        };
        c.last_heard = now;
        match control.kind {
            ctrl::ACKACK => {
                let slot = c.acks[control.info as usize % ACK_HISTORY];
                if slot.0 != control.info || control.info == 0 {
                    return;
                }
                c.acks[control.info as usize % ACK_HISTORY].0 = 0;
                let sample = now.saturating_sub(slot.1);
                if c.rtt_measured {
                    let diff = c.rtt.abs_diff(sample);
                    c.rtt_var = (c.rtt_var * 3 + diff) / 4;
                    c.rtt = (c.rtt * 7 + sample) / 8;
                } else {
                    c.rtt = sample;
                    c.rtt_var = sample / 2;
                    c.rtt_measured = true;
                }
                c.tsbpd.drift_sample(now, control.ts, sample);
            }
            ctrl::SHUTDOWN => {
                self.after_loss();
                self.events.push_back(Event::Lost(LostReason::PeerClosed));
            }
            ctrl::DROPREQ => {
                let mut w = control
                    .cif
                    .chunks_exact(4)
                    .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) & packet::SEQ_MASK);
                if let (Some(first), Some(last)) = (w.next(), w.next()) {
                    if packet::seq_diff(last, first) >= 0 {
                        self.stats.sender_dropped += self.buffer.drop_range(first, last);
                    }
                }
            }
            ctrl::EXT if control.subtype == ctrl::EXT_KMREQ => self.key_refresh(now, control),
            // A repeated conclusion whose answer was lost.
            ctrl::HANDSHAKE if !c.answer.is_empty() => {
                let answer = c.answer.clone();
                self.send_peer(now, |o, _, _| o.extend_from_slice(&answer));
            }
            // Keep-alives need nothing; ACKs and NAKs concern a sender.
            _ => {}
        }
    }

    fn key_refresh(&mut self, now: Duration, control: &packet::Control<'_>) {
        let State::Connected(c) = &mut self.state else {
            return;
        };
        let parsed = KeyMaterial::parse(control.cif);
        if let (Some(keys), Ok(km)) = (&c.keys, &parsed) {
            if keys.needs_derivation(km) {
                if now < c.last_derivation + KEY_DERIVATION_INTERVAL {
                    // Too soon after the last derivation: keep the old keys.
                    self.stats.rate_limited += 1;
                    return;
                }
                c.last_derivation = now;
                self.stats.key_derivations += 1;
            }
        }
        let result = match (&mut c.keys, parsed) {
            (Some(keys), Ok(km)) => keys.accept(&km).map(|()| km),
            (None, _) => Err(CryptoError::BadSecret),
            (_, Err(e)) => Err(e),
        };
        let no_secret = c.keys.is_none();
        match result {
            Ok(km) => {
                self.stats.key_refreshes += 1;
                self.send_peer(now, |out, ts, dest| {
                    packet::write_ext(out, ctrl::EXT_KMRSP, ts, dest);
                    km.write(out);
                });
            }
            Err(_) => {
                self.stats.undecryptable += 1;
                let state = if no_secret {
                    km_state::NOSECRET
                } else {
                    km_state::BADSECRET
                };
                self.send_peer(now, |out, ts, dest| {
                    packet::write_ext(out, ctrl::EXT_KMRSP, ts, dest);
                    packet::put_word(out, state);
                });
            }
        }
    }

    fn handle_data(&mut self, now: Duration, from: SocketAddr, data: &packet::Data<'_>) {
        let State::Connected(c) = &mut self.state else {
            self.stats.ignored += 1;
            return;
        };
        if c.peer != from || data.dest != c.own_id {
            self.stats.ignored += 1;
            return;
        }
        c.last_heard = now;
        let encrypted = c.keys.is_some();
        if (data.kk != 0) != encrypted {
            self.stats.undecryptable += 1;
            return;
        }
        let ts = c.tsbpd.peek(data.ts);
        match self.buffer.insert(data.seq, ts, data.payload) {
            Insert::Stored { gap } => {
                if let Some(keys) = &c.keys {
                    let ok = self
                        .buffer
                        .payload_mut(data.seq)
                        .is_some_and(|p| keys.decrypt(data.kk, data.seq, p));
                    if !ok {
                        self.buffer.forget(data.seq);
                        self.stats.undecryptable += 1;
                        return;
                    }
                }
                c.tsbpd.unwrap(data.ts);
                c.rate_packets += 1;
                c.rate_bytes += data.payload.len() as u64;
                self.stats.packets += 1;
                self.stats.bytes += data.payload.len() as u64;
                if data.rexmit {
                    self.stats.retransmitted += 1;
                }
                if let Some((first, last)) = gap {
                    self.stats.lost += (packet::seq_diff(last, first) + 1) as u64;
                    self.send_peer(now, |out, ts, dest| {
                        write_nak(out, ts, dest, &[(first, last)]);
                    });
                }
            }
            Insert::Duplicate => self.stats.duplicates += 1,
            Insert::BeyondWindow | Insert::TooLong => self.stats.beyond_window += 1,
        }
    }

    fn send_ack(&mut self, now: Duration) {
        let State::Connected(c) = &mut self.state else {
            return;
        };
        let seq = self.buffer.ack_seq();
        let available = self.buffer.available();
        let window = self.buffer.capacity();
        let since = now.saturating_sub(c.rate_since);
        if since >= Duration::from_secs(1) {
            let secs = since.as_secs_f64();
            c.packets_per_s = (f64::from(c.rate_packets) / secs) as u32;
            c.bytes_per_s = (c.rate_bytes as f64 / secs) as u32;
            c.rate_packets = 0;
            c.rate_bytes = 0;
            c.rate_since = now;
        }
        let advanced = c.last_ack_seq != Some(seq);
        // A sender blocked by a full buffer needs to hear that room came free.
        let room = available != c.last_ack_available && c.last_ack_available < window / 4;
        if !advanced && !room {
            return;
        }
        c.last_ack_seq = Some(seq);
        c.last_ack_available = available;
        c.ack_no = c.ack_no.wrapping_add(1).max(1);
        c.acks[c.ack_no as usize % ACK_HISTORY] = (c.ack_no, now);
        let no = c.ack_no;
        let rtt = u32::try_from(c.rtt.as_micros()).unwrap_or(u32::MAX);
        let var = u32::try_from(c.rtt_var.as_micros()).unwrap_or(u32::MAX);
        let (pps, bps) = (c.packets_per_s, c.bytes_per_s);
        self.send_peer(now, |out, ts, dest| {
            packet::write_control(out, ctrl::ACK, no, ts, dest);
            for w in [seq, rtt, var, available as u32, pps, pps, bps] {
                packet::put_word(out, w);
            }
        });
    }

    fn periodic_nak(&mut self, now: Duration) {
        let State::Connected(c) = &mut self.state else {
            return;
        };
        if now < c.next_nak {
            return;
        }
        c.next_nak = now + ((c.rtt + 4 * c.rtt_var) / 2).max(NAK_MIN);
        self.losses.clear();
        self.buffer.losses(&mut self.losses, MAX_NAK_RANGES);
        if self.losses.is_empty() {
            return;
        }
        let losses = std::mem::take(&mut self.losses);
        self.send_peer(now, |out, ts, dest| write_nak(out, ts, dest, &losses));
        self.losses = losses;
    }

    fn keepalive(&mut self, now: Duration) {
        let State::Connected(c) = &mut self.state else {
            return;
        };
        if now < c.last_sent + KEEPALIVE {
            return;
        }
        self.send_peer(now, |out, ts, dest| {
            packet::write_short_control(out, ctrl::KEEPALIVE, 0, ts, dest);
        });
    }

    /// Caller: an answer to our induction or conclusion.
    fn caller_answer(&mut self, now: Duration, control: &packet::Control<'_>) {
        let State::Calling(c) = &mut self.state else {
            return;
        };
        let Some(h) = Handshake::parse(control.cif) else {
            self.stats.ignored += 1;
            return;
        };
        if packet::is_rejection(h.kind) {
            self.refuse_caller(Refusal::from_reason(h.kind - hs::REJECT_FIRST));
            return;
        }
        match (c.cookie, h.kind) {
            (None, hs::INDUCTION) => {
                if h.version < 5 || h.extension != hs::SRT_MAGIC {
                    self.refuse_caller(Refusal::Version);
                    return;
                }
                c.cookie = Some(h.cookie);
                c.resend_at = now + HANDSHAKE_RESEND;
                self.send_caller_handshake(now);
            }
            (Some(_), hs::CONCLUSION) => self.caller_concluded(now, control, &h),
            _ => self.stats.ignored += 1,
        }
    }

    fn caller_concluded(&mut self, now: Duration, control: &packet::Control<'_>, h: &Handshake) {
        let State::Calling(c) = &mut self.state else {
            return;
        };
        if h.version != 5 {
            self.refuse_caller(Refusal::Version);
            return;
        }
        let mut hsrsp = None;
        let mut kmrsp = None;
        for (kind, content) in packet::extensions(control.cif) {
            match kind {
                hs::CMD_HSRSP => hsrsp = packet::parse_hs_srt(content),
                hs::CMD_KMRSP => kmrsp = Some(content),
                _ => {}
            }
        }
        let Some((_, _, _, snd_delay)) = hsrsp else {
            self.refuse_caller(Refusal::Version);
            return;
        };
        let keys = match (c.keys.take(), kmrsp) {
            (None, None) => None,
            (Some((keys, km)), Some(content)) => {
                if content.len() == 4 {
                    let state =
                        u32::from_be_bytes([content[0], content[1], content[2], content[3]]);
                    let refusal = match state {
                        km_state::BADSECRET => Refusal::BadSecret,
                        _ => Refusal::Unsecure,
                    };
                    self.refuse_caller(refusal);
                    return;
                }
                if KeyMaterial::parse(content).ok() != Some(km) {
                    self.refuse_caller(Refusal::BadSecret);
                    return;
                }
                Some(keys)
            }
            _ => {
                self.refuse_caller(Refusal::Unsecure);
                return;
            }
        };
        let (peer, own_id, isn) = (c.peer, c.own_id, c.isn);
        let latency = self.config.latency_ms.max(snd_delay);
        self.establish(
            now,
            peer,
            h.socket_id,
            own_id,
            isn,
            control.ts,
            latency,
            keys,
        );
    }

    fn refuse_caller(&mut self, refusal: Refusal) {
        self.state = State::Idle;
        self.events.push_back(Event::Refused(refusal));
    }

    #[allow(clippy::too_many_arguments)]
    fn establish(
        &mut self,
        now: Duration,
        peer: SocketAddr,
        peer_id: u32,
        own_id: u32,
        isn: u32,
        peer_ts: u32,
        latency_ms: u16,
        keys: Option<RxKeys>,
    ) {
        let slots = slots_for(latency_ms);
        if slots > self.buffer.capacity() {
            // A peer asking for more latency than ours: grow once, before data.
            self.buffer = RecvBuffer::new(slots);
        }
        self.buffer.reset(isn);
        self.gap_pending = false;
        let encrypted = keys.is_some();
        self.state = State::Connected(Box::new(Conn {
            peer,
            peer_id,
            own_id,
            tsbpd: Tsbpd::new(now, peer_ts, Duration::from_millis(u64::from(latency_ms))),
            keys,
            latency_ms,
            ack_no: 0,
            acks: [(0, Duration::ZERO); ACK_HISTORY],
            last_ack_seq: None,
            last_ack_available: self.buffer.capacity(),
            next_ack: now + ACK_INTERVAL,
            next_nak: now + NAK_MIN,
            rtt: INITIAL_RTT,
            rtt_var: INITIAL_RTT_VAR,
            rtt_measured: false,
            last_heard: now,
            last_sent: now,
            answer: Vec::new(),
            last_derivation: now,
            rate_packets: 0,
            rate_bytes: 0,
            rate_since: now,
            packets_per_s: 0,
            bytes_per_s: 0,
        }));
        self.events.push_back(Event::Connected {
            latency_ms,
            encrypted,
        });
    }

    /// Listener: a handshake from `from` (a new caller, or another one while
    /// connected).
    fn listener_handshake(
        &mut self,
        now: Duration,
        from: SocketAddr,
        control: &packet::Control<'_>,
    ) {
        if !self.rate.allow(from.ip(), now) {
            self.stats.rate_limited += 1;
            return;
        }
        let Some(h) = Handshake::parse(control.cif) else {
            self.stats.ignored += 1;
            return;
        };
        let ts = now.as_micros() as u32;
        match h.kind {
            hs::INDUCTION => {
                let answer = Handshake {
                    version: 5,
                    encryption: 0,
                    extension: hs::SRT_MAGIC,
                    mtu: h.mtu.min(MTU),
                    flow_window: self.buffer.capacity() as u32,
                    cookie: self.cookies.issue(from, now),
                    peer_ip: packet::peer_ip(from.ip()),
                    ..h
                };
                self.send(from, |out| {
                    packet::write_control(out, ctrl::HANDSHAKE, 0, ts, h.socket_id);
                    answer.write(out);
                });
            }
            hs::CONCLUSION => self.listener_conclusion(now, from, control, &h),
            _ => self.stats.ignored += 1,
        }
    }

    fn listener_conclusion(
        &mut self,
        now: Duration,
        from: SocketAddr,
        control: &packet::Control<'_>,
        h: &Handshake,
    ) {
        if !self.cookies.check(from, now, h.cookie) {
            self.stats.ignored += 1;
            return;
        }
        // The total limit guards the conclusion's work (up to one PBKDF2 derivation);
        // a spoofed source never gets a valid cookie, so it cannot use up the total.
        if !self.rate.allow_conclusion(now) {
            self.stats.rate_limited += 1;
            return;
        }
        if let State::Connected(c) = &self.state {
            if c.peer == from && c.peer_id == h.socket_id {
                let answer = c.answer.clone();
                self.send(from, |o| o.extend_from_slice(&answer));
            } else {
                self.reject(now, from, h, reject::CONFLICT);
            }
            return;
        }
        if h.version != 5 {
            self.reject(now, from, h, reject::VERSION);
            return;
        }
        let mut hsreq = None;
        let mut kmreq = None;
        let mut sid_ok = self.config.stream_id.is_none();
        let mut malformed = false;
        for (kind, content) in packet::extensions(control.cif) {
            match kind {
                hs::CMD_HSREQ => hsreq = packet::parse_hs_srt(content),
                hs::CMD_KMREQ => kmreq = Some(content),
                hs::CMD_SID => {
                    if !packet::read_stream_id(content, &mut self.scratch) {
                        malformed = true;
                    } else if let Some(want) = &self.config.stream_id {
                        sid_ok = self.scratch[..] == want[..];
                    }
                }
                _ => {}
            }
        }
        let Some((_, _, rcv_delay, snd_delay)) = hsreq else {
            self.reject(now, from, h, reject::ROGUE);
            return;
        };
        if malformed {
            self.reject(now, from, h, reject::BAD_REQUEST);
            return;
        }
        if !sid_ok {
            self.reject(now, from, h, reject::FORBIDDEN);
            return;
        }
        // Checked last: the key derivation is the expensive step.
        let (keys, km) = match (&self.config.passphrase, kmreq) {
            (None, None) => (None, None),
            (Some(p), Some(content)) => {
                let km = match KeyMaterial::parse(content) {
                    Ok(km) => km,
                    Err(CryptoError::Unsupported) => {
                        self.reject(now, from, h, reject::CRYPTO);
                        return;
                    }
                    Err(_) => {
                        self.reject(now, from, h, reject::BAD_REQUEST);
                        return;
                    }
                };
                let mut keys = RxKeys::new(p);
                self.stats.key_derivations += 1;
                if keys.accept(&km).is_err() {
                    self.reject(now, from, h, reject::BADSECRET);
                    return;
                }
                (Some(keys), Some(km))
            }
            _ => {
                self.reject(now, from, h, reject::UNSECURE);
                return;
            }
        };
        let latency = self.config.latency_ms.max(snd_delay);
        let own_id = (self.random_u32() & 0x3FFF_FFFF).max(1);
        self.establish(
            now,
            from,
            h.socket_id,
            own_id,
            h.isn,
            control.ts,
            latency,
            keys,
        );
        let answer = Handshake {
            version: 5,
            encryption: 0,
            extension: hs::EXT_HSREQ | if km.is_some() { hs::EXT_KMREQ } else { 0 },
            mtu: h.mtu.min(MTU),
            flow_window: self.buffer.capacity() as u32,
            socket_id: own_id,
            peer_ip: packet::peer_ip(from.ip()),
            ..*h
        };
        let mut out = self.pool.pop().unwrap_or_default();
        packet::write_control(
            &mut out,
            ctrl::HANDSHAKE,
            0,
            now.as_micros() as u32,
            h.socket_id,
        );
        answer.write(&mut out);
        let snd = self.config.latency_ms.max(rcv_delay);
        packet::write_hs_srt(&mut out, hs::CMD_HSRSP, packet::HSREQ_FLAGS, latency, snd);
        if let Some(km) = &km {
            packet::write_ext_head(&mut out, hs::CMD_KMRSP, km.len() / 4);
            km.write(&mut out);
        }
        if let State::Connected(c) = &mut self.state {
            c.answer.clone_from(&out);
        }
        self.queue(from, out);
    }

    fn reject(&mut self, now: Duration, to: SocketAddr, h: &Handshake, reason: u32) {
        self.stats.refused += 1;
        // Bounded: the rate limits already cap refusals at 50 a second.
        if reason != reject::CONFLICT && self.events.len() < 32 {
            self.events
                .push_back(Event::CallerRefused(Refusal::from_reason(reason)));
        }
        let answer = Handshake {
            kind: hs::REJECT_FIRST + reason,
            ..*h
        };
        let ts = now.as_micros() as u32;
        self.send(to, |out| {
            packet::write_control(out, ctrl::HANDSHAKE, 0, ts, h.socket_id);
            answer.write(out);
        });
    }
}

/// Appends a NAK with the loss list `ranges` (a single packet as one word, a
/// range as its first with the top bit set, then its last).
fn write_nak(out: &mut Vec<u8>, ts: u32, dest: u32, ranges: &[(u32, u32)]) {
    packet::write_control(out, ctrl::NAK, 0, ts, dest);
    for &(first, last) in ranges {
        if first == last {
            packet::put_word(out, first);
        } else {
            packet::put_word(out, first | 0x8000_0000);
            packet::put_word(out, last);
        }
    }
}

fn to_duration(us: i64) -> Duration {
    Duration::from_micros(u64::try_from(us).unwrap_or(0))
}
