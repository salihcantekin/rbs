//! Support for the receive benchmark (`benches/recv.rs`) and the receive path's
//! allocation test (`tests/alloc_per_recv.rs`): a listener receiver connected to a
//! synthetic caller, fed pre-built data packets, alone or behind the ingest
//! driver. Not part of the adapter's API.

use std::net::SocketAddr;
use std::time::Duration;

use std::sync::Arc;

use rbs_ingest::{IngestItem, IngestMode};

use crate::crypto::{Entropy, KeyLength, RxKeys, kk};
use crate::ingest::driver::{Driver, Shared, lock};
use crate::packet::{self, Handshake, ctrl, hs};
use crate::recv::{Config, Mode, Receiver};

const PASSPHRASE: &[u8] = b"benchmark passphrase";
const PEER: SocketAddr = SocketAddr::new(
    std::net::IpAddr::V4(std::net::Ipv4Addr::new(10, 0, 0, 2)),
    5000,
);

struct Counter(u64);

impl Entropy for Counter {
    fn fill(&mut self, buf: &mut [u8]) -> bool {
        for b in buf {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            *b = (self.0 >> 33) as u8;
        }
        true
    }
}

/// A connected receiver and the data packets to feed it.
pub struct RecvBench {
    rx: Receiver,
    packets: Vec<Vec<u8>>,
    next: usize,
    now: Duration,
}

impl std::fmt::Debug for RecvBench {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RecvBench").finish_non_exhaustive()
    }
}

impl RecvBench {
    /// A receiver with `count` 1316-byte packets ready, AES-128 encrypted when
    /// `encrypted`. `None` if the handshake did not complete (a bug).
    pub fn new(encrypted: bool, count: usize) -> Option<Self> {
        let now = Duration::from_secs(10);
        let config = Config {
            mode: Mode::Listener,
            latency_ms: 120,
            passphrase: encrypted.then(|| PASSPHRASE.into()),
            key_length: KeyLength::Aes128,
            stream_id: None,
        };
        let mut rx = Receiver::new(config, Box::new(Counter(1)), now);
        let caller_id = 0x0102_0304;
        let isn = 1000;
        let mut h = Handshake {
            version: 4,
            encryption: 0,
            extension: hs::UDT_DGRAM,
            isn,
            mtu: 1500,
            flow_window: 8192,
            kind: hs::INDUCTION,
            socket_id: caller_id,
            cookie: 0,
            peer_ip: [0; 4],
        };
        let mut out = Vec::new();
        packet::write_control(&mut out, ctrl::HANDSHAKE, 0, 0, 0);
        h.write(&mut out);
        rx.handle(now, PEER, &out);
        let answer = rx.poll_transmit()?.data;
        let cookie = Handshake::parse(packet::parse_control(&answer)?.cif)?.cookie;
        let mut keys = None;
        h.version = 5;
        h.kind = hs::CONCLUSION;
        h.cookie = cookie;
        h.extension = hs::EXT_HSREQ;
        out.clear();
        packet::write_control(&mut out, ctrl::HANDSHAKE, 0, 0, 0);
        let km = if encrypted {
            let mut k = RxKeys::new(PASSPHRASE);
            let km = k.generate(KeyLength::Aes128, &mut Counter(7)).ok()?;
            keys = Some(k);
            h.extension |= hs::EXT_KMREQ;
            Some(km)
        } else {
            None
        };
        h.write(&mut out);
        packet::write_hsreq(&mut out, 120);
        if let Some(km) = &km {
            packet::write_ext_head(&mut out, hs::CMD_KMREQ, km.len() / 4);
            km.write(&mut out);
        }
        rx.handle(now, PEER, &out);
        let answer = rx.poll_transmit()?.data;
        let own_id = Handshake::parse(packet::parse_control(&answer)?.cif)?.socket_id;
        if !rx.is_connected() {
            return None;
        }
        let payload = vec![0x47_u8; 1316];
        let packets = (0..count as u32)
            .map(|i| {
                let seq = packet::seq_add(isn, i);
                let mut p = Vec::with_capacity(16 + payload.len());
                packet::write_data(&mut p, seq, 1, false, i * 1000, own_id, &payload);
                if let Some(k) = &keys {
                    p[4] |= kk::EVEN << 3;
                    k.decrypt(kk::EVEN, seq, &mut p[16..]);
                }
                p
            })
            .collect();
        Some(Self {
            rx,
            packets,
            next: 0,
            // Every packet is due at once: the release path runs per packet.
            now: now + Duration::from_secs(3600),
        })
    }

    /// Packets not fed yet.
    pub fn remaining(&self) -> usize {
        self.packets.len() - self.next
    }

    /// Feeds the next packet, runs the timers, releases what is due and drops the
    /// queued control packets; returns the bytes released.
    pub fn step(&mut self) -> usize {
        let Some(p) = self.packets.get(self.next) else {
            return 0;
        };
        self.next += 1;
        self.now += Duration::from_micros(10);
        self.rx.handle(self.now, PEER, p);
        self.rx.handle_timeout(self.now);
        let mut n = 0;
        self.rx
            .release(self.now, |payload, _, _| n += payload.len());
        while let Some(t) = self.rx.poll_transmit() {
            self.rx.recycle(t.data);
        }
        n
    }
}

/// The ingest receive path: [`RecvBench`]'s receiver behind the ingest driver
/// (release, batching, publish to the owner's queue), with an owner that takes and
/// drops the chunks after every publish.
pub struct IngestBench {
    driver: Driver,
    shared: Arc<Shared>,
    packets: Vec<Vec<u8>>,
    next: usize,
    now: Duration,
    taken: Vec<IngestItem>,
    /// Chunks the owner still holds, oldest first (a slow consumer).
    held: std::collections::VecDeque<IngestItem>,
    hold: usize,
}

impl std::fmt::Debug for IngestBench {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IngestBench").finish_non_exhaustive()
    }
}

impl IngestBench {
    /// As [`RecvBench::new`], behind the driver. The owner keeps the last `hold`
    /// items it took alive before dropping them (0: dropped at once).
    pub fn new(encrypted: bool, count: usize, hold: usize) -> Option<Self> {
        let RecvBench {
            rx, packets, now, ..
        } = RecvBench::new(encrypted, count)?;
        let shared = Shared::new(16 << 20);
        let driver = Driver::new(
            rx,
            IngestMode::Listener,
            Arc::clone(&shared),
            Arc::new(|| {}),
        );
        Some(Self {
            driver,
            shared,
            packets,
            next: 0,
            now,
            taken: Vec::with_capacity(4096),
            held: std::collections::VecDeque::with_capacity(hold + 4096),
            hold,
        })
    }

    /// Packets not fed yet.
    pub fn remaining(&self) -> usize {
        self.packets.len() - self.next
    }

    /// Feeds the next packet `spacing` after the last, runs the timers, drops the
    /// queued control packets, and takes and drops what the owner was given;
    /// returns the bytes the owner took.
    pub fn step(&mut self, spacing: Duration) -> usize {
        let Some(p) = self.packets.get(self.next) else {
            return 0;
        };
        self.next += 1;
        self.now += spacing;
        self.driver.datagram(self.now, PEER, p);
        self.driver.timer(self.now);
        while let Some(t) = self.driver.rx.poll_transmit() {
            self.driver.rx.recycle(t.data);
        }
        lock(&self.shared.outbox).take(&mut self.taken);
        let n = self
            .taken
            .iter()
            .map(|i| match i {
                IngestItem::Chunk(c) => c.data.len(),
                _ => 0,
            })
            .sum();
        self.held.extend(self.taken.drain(..));
        while self.held.len() > self.hold {
            self.held.pop_front();
        }
        n
    }
}
