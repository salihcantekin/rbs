//! The receive buffer: a ring of pre-allocated packet slots, indexed by sequence
//! number from the first packet not yet released. Packets beyond the ring are
//! dropped, never allocated for (ADR-0275 decision 6, points 1 and 7). Pure data
//! structure: no clock, no I/O.

use crate::packet::{SEQ_MASK, seq_add, seq_diff};

/// Largest data payload: a 1500-byte MTU minus the IP, UDP and SRT headers.
pub(crate) const SLOT_BYTES: usize = 1456;
/// Typical payload (seven TS packets), used to size the ring from a byte budget.
pub(crate) const TYPICAL_PAYLOAD: usize = 1316;
/// Bitrate the buffer is sized for (ADR-0275 decision 6, point 7).
pub(crate) const MAX_BITRATE: u64 = 40_000_000;
/// The most memory the slots may take.
pub(crate) const MAX_BYTES: usize = 16 << 20;
/// The fewest slots, for very low latencies.
pub(crate) const MIN_SLOTS: usize = 64;

/// Slots for `latency_ms` at [`MAX_BITRATE`], within [`MAX_BYTES`].
pub(crate) fn slots_for(latency_ms: u16) -> usize {
    let bytes = MAX_BITRATE / 8 * u64::from(latency_ms) / 1000;
    let slots = (bytes as usize).div_ceil(TYPICAL_PAYLOAD);
    slots.clamp(MIN_SLOTS, MAX_BYTES / SLOT_BYTES)
}

#[derive(Debug, Clone, Copy, Default)]
struct Meta {
    present: bool,
    /// Dropped by the sender (DROPREQ): counts as arrived, released as nothing.
    dropped: bool,
    len: u16,
    /// Unwrapped timestamp.
    ts: i64,
}

/// What [`RecvBuffer::insert`] did with a packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Insert {
    /// Stored. `gap` is the run of sequence numbers it skipped over (a new loss).
    Stored { gap: Option<(u32, u32)> },
    /// Already there, or before the release point.
    Duplicate,
    /// Beyond the ring: dropped.
    BeyondWindow,
    /// Longer than a slot: dropped.
    TooLong,
}

/// The ring.
pub(crate) struct RecvBuffer {
    data: Box<[u8]>,
    meta: Box<[Meta]>,
    /// Ring index of `start`.
    head: usize,
    /// Sequence number of the first packet not yet released.
    start: u32,
    /// Offset (from `start`) of the first packet not yet arrived: the ACK point.
    contig: usize,
    /// Offset past the highest packet arrived.
    end: usize,
}

impl RecvBuffer {
    /// A ring of `slots` packets, all memory allocated now.
    pub(crate) fn new(slots: usize) -> Self {
        let slots = slots.max(1);
        Self {
            data: vec![0; slots * SLOT_BYTES].into_boxed_slice(),
            meta: vec![Meta::default(); slots].into_boxed_slice(),
            head: 0,
            start: 0,
            contig: 0,
            end: 0,
        }
    }

    pub(crate) fn capacity(&self) -> usize {
        self.meta.len()
    }

    /// Empties the ring for a new connection whose first packet is `isn`.
    pub(crate) fn reset(&mut self, isn: u32) {
        self.meta.fill(Meta::default());
        self.head = 0;
        self.start = isn & SEQ_MASK;
        self.contig = 0;
        self.end = 0;
    }

    fn index(&self, offset: usize) -> usize {
        (self.head + offset) % self.meta.len()
    }

    /// The next sequence number expected in order: everything before it arrived
    /// (the ACK sequence number).
    pub(crate) fn ack_seq(&self) -> u32 {
        seq_add(self.start, self.contig as u32)
    }

    /// Free slots, as announced in ACKs.
    pub(crate) fn available(&self) -> usize {
        self.meta.len() - self.end
    }

    /// Stores a packet's payload. `ts` is its unwrapped timestamp.
    pub(crate) fn insert(&mut self, seq: u32, ts: i64, payload: &[u8]) -> Insert {
        let offset = seq_diff(seq, self.start);
        if offset < 0 {
            return Insert::Duplicate;
        }
        let offset = offset as usize;
        if offset >= self.meta.len() {
            return Insert::BeyondWindow;
        }
        if payload.len() > SLOT_BYTES {
            return Insert::TooLong;
        }
        let i = self.index(offset);
        if self.meta[i].present {
            return Insert::Duplicate;
        }
        self.data[i * SLOT_BYTES..i * SLOT_BYTES + payload.len()].copy_from_slice(payload);
        self.meta[i] = Meta {
            present: true,
            dropped: false,
            len: payload.len() as u16,
            ts,
        };
        let gap = (offset > self.end).then(|| {
            (
                seq_add(self.start, self.end as u32),
                seq_add(self.start, offset as u32 - 1),
            )
        });
        self.end = self.end.max(offset + 1);
        self.advance_contig();
        Insert::Stored { gap }
    }

    /// The payload slot of `seq` after [`insert`](Self::insert) stored it, for
    /// decryption in place.
    pub(crate) fn payload_mut(&mut self, seq: u32) -> Option<&mut [u8]> {
        let offset = usize::try_from(seq_diff(seq, self.start)).ok()?;
        if offset >= self.meta.len() {
            return None;
        }
        let i = self.index(offset);
        let len = usize::from(self.meta[i].len);
        self.meta[i]
            .present
            .then(|| &mut self.data[i * SLOT_BYTES..i * SLOT_BYTES + len])
    }

    /// Forgets a stored packet (one that could not be decrypted): it becomes a
    /// loss again.
    pub(crate) fn forget(&mut self, seq: u32) {
        let Ok(offset) = usize::try_from(seq_diff(seq, self.start)) else {
            return;
        };
        if offset < self.meta.len() {
            let i = self.index(offset);
            self.meta[i] = Meta::default();
            self.contig = self.contig.min(offset);
        }
    }

    /// Marks `first..=last` as dropped by the sender (DROPREQ), within the ring.
    /// Returns how many were newly marked.
    pub(crate) fn drop_range(&mut self, first: u32, last: u32) -> u64 {
        let from = seq_diff(first, self.start).max(0) as usize;
        let to = seq_diff(last, self.start);
        if to < 0 {
            return 0;
        }
        let to = (to as usize).min(self.meta.len() - 1);
        let mut n = 0;
        for offset in from..=to {
            let i = self.index(offset);
            if !self.meta[i].present {
                self.meta[i] = Meta {
                    present: true,
                    dropped: true,
                    len: 0,
                    ts: i64::MIN,
                };
                n += 1;
            }
        }
        if from <= to {
            self.end = self.end.max(to + 1);
        }
        self.advance_contig();
        n
    }

    fn advance_contig(&mut self) {
        while self.contig < self.end && self.meta[self.index(self.contig)].present {
            self.contig += 1;
        }
    }

    /// Appends the missing ranges between the ACK point and the highest arrival to
    /// `out`, at most `max` ranges.
    pub(crate) fn losses(&self, out: &mut Vec<(u32, u32)>, max: usize) {
        let mut offset = self.contig;
        while offset < self.end && out.len() < max {
            if self.meta[self.index(offset)].present {
                offset += 1;
                continue;
            }
            let first = offset;
            while offset < self.end && !self.meta[self.index(offset)].present {
                offset += 1;
            }
            out.push((
                seq_add(self.start, first as u32),
                seq_add(self.start, offset as u32 - 1),
            ));
        }
    }

    /// The timestamp of the first stored packet at or after the release point,
    /// and its offset: what TSBPD waits for next. `None` when nothing waits.
    pub(crate) fn next_stored(&self) -> Option<(usize, i64)> {
        (0..self.end).find_map(|offset| {
            let m = self.meta[self.index(offset)];
            (m.present && !m.dropped).then_some((offset, m.ts))
        })
    }

    /// Releases the packet at the release point, skipping (dropping) the `skip`
    /// missing or sender-dropped slots before it; calls `sink(payload, gap)`, where
    /// `gap` says that slots were skipped. Returns the number of skipped slots that
    /// never arrived.
    pub(crate) fn release(&mut self, skip: usize, sink: impl FnOnce(&[u8], bool)) -> u64 {
        let mut lost = 0;
        for _ in 0..skip {
            let m = self.meta[self.head];
            if !m.present {
                lost += 1;
            }
            self.pop();
        }
        let i = self.head;
        let len = usize::from(self.meta[i].len);
        sink(&self.data[i * SLOT_BYTES..i * SLOT_BYTES + len], skip > 0);
        self.pop();
        lost
    }

    /// Releases sender-dropped slots at the release point (nothing to deliver);
    /// returns how many.
    pub(crate) fn skip_dropped(&mut self) -> usize {
        let mut n = 0;
        while self.end > 0 && self.meta[self.head].dropped {
            self.pop();
            n += 1;
        }
        n
    }

    fn pop(&mut self) {
        self.meta[self.head] = Meta::default();
        self.head = (self.head + 1) % self.meta.len();
        self.start = seq_add(self.start, 1);
        self.contig = self.contig.saturating_sub(1);
        self.end = self.end.saturating_sub(1);
        self.advance_contig();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_from_latency_within_16_mib() {
        // 200 ms at 40 Mbit/s is 1 MB: 760 packets of 1316 bytes.
        assert_eq!(slots_for(200), 760);
        assert_eq!(slots_for(1), MIN_SLOTS);
        assert_eq!(slots_for(8000), MAX_BYTES / SLOT_BYTES);
        assert!(slots_for(u16::MAX) * SLOT_BYTES <= MAX_BYTES);
    }

    #[test]
    fn acks_advance_over_contiguous_arrivals_and_gaps_are_losses() {
        let mut b = RecvBuffer::new(8);
        b.reset(SEQ_MASK - 1);
        assert_eq!(
            b.insert(SEQ_MASK - 1, 0, b"a"),
            Insert::Stored { gap: None }
        );
        assert_eq!(b.ack_seq(), SEQ_MASK);
        // Skips SEQ_MASK and 0 across the sequence wrap.
        assert_eq!(
            b.insert(1, 0, b"d"),
            Insert::Stored {
                gap: Some((SEQ_MASK, 0))
            }
        );
        let mut losses = Vec::new();
        b.losses(&mut losses, 16);
        assert_eq!(losses, vec![(SEQ_MASK, 0)]);
        assert_eq!(b.insert(0, 0, b"c"), Insert::Stored { gap: None });
        assert_eq!(b.ack_seq(), SEQ_MASK, "still missing SEQ_MASK");
        assert_eq!(b.insert(SEQ_MASK, 0, b"b"), Insert::Stored { gap: None });
        assert_eq!(b.ack_seq(), 2);
        assert_eq!(b.insert(0, 0, b"c"), Insert::Duplicate);
        assert_eq!(b.insert(SEQ_MASK - 2, 0, b"x"), Insert::Duplicate);
        assert_eq!(b.available(), 4);
    }

    #[test]
    fn beyond_the_ring_is_dropped_never_stored() {
        let mut b = RecvBuffer::new(4);
        b.reset(10);
        assert_eq!(b.insert(14, 0, b"x"), Insert::BeyondWindow);
        assert_eq!(b.insert(10 + (1 << 29), 0, b"x"), Insert::BeyondWindow);
        assert_eq!(
            b.insert(10 + (1 << 30), 0, b"x"),
            Insert::Duplicate,
            "behind"
        );
        assert_eq!(b.insert(13, 0, &[0; SLOT_BYTES + 1]), Insert::TooLong);
        assert_eq!(b.ack_seq(), 10);
        let mut losses = Vec::new();
        b.losses(&mut losses, 16);
        assert!(losses.is_empty());
    }

    #[test]
    fn release_skips_missing_packets_and_counts_them() {
        let mut b = RecvBuffer::new(8);
        b.reset(0);
        b.insert(0, 100, b"a");
        b.insert(3, 400, b"d");
        assert_eq!(b.next_stored(), Some((0, 100)));
        let mut got = Vec::new();
        assert_eq!(
            b.release(0, |p, gap| {
                assert!(!gap);
                got.extend_from_slice(p);
            }),
            0
        );
        assert_eq!(b.next_stored(), Some((2, 400)));
        assert_eq!(
            b.release(2, |p, gap| {
                assert!(gap);
                got.extend_from_slice(p);
            }),
            2
        );
        assert_eq!(got, b"ad");
        assert_eq!((b.ack_seq(), b.available()), (4, 8));
        assert_eq!(b.next_stored(), None);
    }

    #[test]
    fn sender_drops_fill_the_gap() {
        let mut b = RecvBuffer::new(8);
        b.reset(0);
        b.insert(3, 400, b"d");
        assert_eq!(b.drop_range(0, 2), 3);
        assert_eq!(b.ack_seq(), 4);
        assert_eq!(b.drop_range(5, 1 << 29), 3, "bounded by the ring");
        assert_eq!(b.skip_dropped(), 3);
        assert_eq!(b.next_stored(), Some((0, 400)));
    }
}
