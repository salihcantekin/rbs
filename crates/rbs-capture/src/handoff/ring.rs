//! The lock-free latest-frame ring.
//!
//! The ring holds a fixed number of slots; each slot names one surface by a `u64`
//! value (an NT handle, an `IOSurfaceRef`, a DMA-BUF index). The producer may replace a
//! slot's surface (after a resize) only while it has the slot claimed, so consumers
//! never see a value change under them. A slot's reference count says who uses it:
//!
//! - `0`: free; the producer may claim it and write into its surface.
//! - `1` while claimed by the producer, then owned by `latest` once published.
//! - `n`: owned by consumers through leases (the importer releases the lease after its
//!   GPU read completes).
//!
//! `latest` holds the newest published slot (index + 1, or 0 for none). Publishing a
//! slot over an unconsumed one releases the older slot and counts it as dropped.
//! Taking the latest slot moves its reference to the consumer. No call except
//! [`Ring::new`] allocates, frees, locks or blocks.
//!
//! # Calling protocol
//!
//! Every method is safe Rust and never causes undefined behaviour in the ring itself.
//! But an adapter's `unsafe impl LeaseOwner` that delegates to the ring is only sound
//! when the adapter follows this protocol; breaking it voids those promises (a surface
//! could be written while a consumer reads it):
//!
//! - [`Ring::set_handle`], [`Ring::publish`] and [`Ring::abandon`] only on a slot
//!   returned by [`Ring::claim`] and not yet published or abandoned, each slot once.
//! - [`Ring::release`] exactly once per reference obtained from [`Ring::take`] or
//!   [`Ring::retain`]. An unmatched release is refused (the count never goes below
//!   zero) and counted in [`Ring::misuses`], so it shows up in tests.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

/// Metadata of one published frame, written by the producer before publishing.
/// Built with [`FrameMeta::new`], so fields can be added in a minor version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct FrameMeta {
    /// Master-clock timestamp in nanoseconds.
    pub timestamp: u64,
    /// Sequence number: frames received from the OS.
    pub sequence: u64,
    /// The OS timestamp in nanoseconds, for diagnostics.
    pub source_time: u64,
    /// Value of the producer's timeline fence to wait for before reading, or 0 when the
    /// surface is ready on delivery.
    pub sync_value: u64,
    /// Picture width in pixels.
    pub width: u32,
    /// Picture height in pixels.
    pub height: u32,
}

impl FrameMeta {
    /// Metadata of a frame that is ready on delivery (`sync_value` 0).
    pub const fn new(
        timestamp: u64,
        sequence: u64,
        source_time: u64,
        width: u32,
        height: u32,
    ) -> Self {
        Self {
            timestamp,
            sequence,
            source_time,
            sync_value: 0,
            width,
            height,
        }
    }

    /// The same metadata with the fence value a reader waits for.
    pub const fn with_sync_value(mut self, sync_value: u64) -> Self {
        self.sync_value = sync_value;
        self
    }
}

#[derive(Default)]
struct Slot {
    refs: AtomicU32,
    handle: AtomicU64,
    /// Whether a consumer took a frame of the current handle (it may be cached by
    /// value somewhere).
    handed_out: AtomicBool,
    timestamp: AtomicU64,
    sequence: AtomicU64,
    source_time: AtomicU64,
    sync_value: AtomicU64,
    size: AtomicU64,
}

/// The ring of slots shared by the producer, the session and every lease.
pub struct Ring {
    slots: Box<[Slot]>,
    latest: AtomicU64,
    dropped: AtomicU64,
    misuses: AtomicU64,
    /// Most slots referenced at once, seen at a claim (audit C-11/C-12).
    peak_busy: AtomicU32,
}

impl Ring {
    /// A ring over the given surface handles, one slot per handle. Allocates; call it
    /// when a session starts, not per frame.
    pub fn new(handles: &[u64]) -> Self {
        Self {
            slots: handles
                .iter()
                .map(|h| Slot {
                    handle: AtomicU64::new(*h),
                    ..Slot::default()
                })
                .collect(),
            latest: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
            misuses: AtomicU64::new(0),
            peak_busy: AtomicU32::new(0),
        }
    }

    /// Number of slots.
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    /// True for a ring without slots.
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// The surface handle of `slot`.
    pub fn handle(&self, slot: usize) -> Option<u64> {
        self.slots
            .get(slot)
            .map(|s| s.handle.load(Ordering::Acquire))
    }

    /// Producer: replaces the surface of a slot it has claimed (after a resize) and
    /// resets [`Ring::handed_out`]. Only on a claimed, unpublished slot (see the
    /// calling protocol).
    pub fn set_handle(&self, slot: usize, handle: u64) {
        if let Some(s) = self.slots.get(slot) {
            s.handed_out.store(false, Ordering::Relaxed);
            s.handle.store(handle, Ordering::Release);
        }
    }

    /// Frames replaced before delivery or not delivered because every slot was held.
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// Producer: counts a frame that could not be written because no slot was free.
    pub fn count_drop(&self) {
        self.dropped.fetch_add(1, Ordering::Relaxed);
    }

    /// Producer: claims a free slot for writing, or `None` when consumers hold all.
    /// Records how many slots are referenced once it holds the claim (see
    /// [`Ring::peak_busy`]); a failed claim records every slot.
    pub fn claim(&self) -> Option<usize> {
        let claimed = self.slots.iter().position(|s| {
            s.refs
                .compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed)
                .is_ok()
        });
        // A handful of relaxed loads on the producer thread; no lock, no allocation.
        let busy = self
            .slots
            .iter()
            .filter(|s| s.refs.load(Ordering::Relaxed) != 0)
            .count() as u32;
        let busy = if claimed.is_some() {
            busy
        } else {
            self.slots.len() as u32
        };
        if busy > self.peak_busy.load(Ordering::Relaxed) {
            self.peak_busy.fetch_max(busy, Ordering::Relaxed);
        }
        claimed
    }

    /// The most slots referenced at once (by the producer's claim, `latest` and
    /// consumer leases), sampled at each [`Ring::claim`]. Equal to [`Ring::len`] when a
    /// claim found no free slot. Adapters report it when a session stops, so a device
    /// run can size `RING_SLOTS` from need (perf audit C-11, C-12).
    pub fn peak_busy(&self) -> u32 {
        self.peak_busy.load(Ordering::Relaxed)
    }

    /// Producer: gives up a claimed, unpublished slot without publishing it.
    pub fn abandon(&self, slot: usize) {
        self.release(slot as u64);
    }

    /// Producer: publishes a claimed slot as the newest frame. Its reference moves to
    /// `latest`. An older slot still waiting in `latest` is released and counted as
    /// dropped. Only on a claimed, unpublished slot (see the calling protocol).
    pub fn publish(&self, slot: usize, meta: FrameMeta) {
        let Some(s) = self.slots.get(slot) else {
            return;
        };
        s.timestamp.store(meta.timestamp, Ordering::Relaxed);
        s.sequence.store(meta.sequence, Ordering::Relaxed);
        s.source_time.store(meta.source_time, Ordering::Relaxed);
        s.sync_value.store(meta.sync_value, Ordering::Relaxed);
        s.size.store(
            (u64::from(meta.width) << 32) | u64::from(meta.height),
            Ordering::Relaxed,
        );
        // Release: the metadata stores above happen before a consumer's Acquire swap.
        let previous = self.latest.swap(slot as u64 + 1, Ordering::AcqRel);
        if previous != 0 {
            self.release(previous - 1);
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Consumer: takes the newest published slot and its metadata. The caller now owns
    /// one reference to the slot and must release it (through a lease).
    pub fn take(&self) -> Option<(usize, FrameMeta)> {
        let taken = self.latest.swap(0, Ordering::AcqRel);
        if taken == 0 {
            return None;
        }
        let slot = (taken - 1) as usize;
        let s = self.slots.get(slot)?;
        // Ordered before the producer's next claim of this slot by the lease's Release
        // decrement and the claim's Acquire.
        s.handed_out.store(true, Ordering::Relaxed);
        let size = s.size.load(Ordering::Relaxed);
        Some((
            slot,
            FrameMeta {
                timestamp: s.timestamp.load(Ordering::Relaxed),
                sequence: s.sequence.load(Ordering::Relaxed),
                source_time: s.source_time.load(Ordering::Relaxed),
                sync_value: s.sync_value.load(Ordering::Relaxed),
                width: (size >> 32) as u32,
                height: size as u32,
            },
        ))
    }

    /// Drops a frame still waiting in `latest` (used when stopping). Returns whether
    /// one was waiting; it is not counted in [`Ring::dropped`].
    pub fn clear(&self) -> bool {
        let previous = self.latest.swap(0, Ordering::AcqRel);
        if previous != 0 {
            self.release(previous - 1);
        }
        previous != 0
    }

    /// Adds a reference to `slot` (a lease was cloned). Unknown slots are ignored.
    pub fn retain(&self, slot: u64) {
        if let Some(s) = self.slots.get(slot as usize) {
            s.refs.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Removes a reference from `slot`. Unknown slots are ignored. A release of a slot
    /// with no reference is refused and counted in [`Ring::misuses`]; it never panics,
    /// because it runs inside `Lease::drop`.
    ///
    /// The ring only counts; it owns no surfaces. The adapter's lease owner wraps it
    /// together with the surfaces and is the one that makes the `LeaseOwner` promises.
    pub fn release(&self, slot: u64) {
        if let Some(s) = self.slots.get(slot as usize) {
            // Release pairs with the Acquire in `claim`: the consumer's GPU-side reads
            // are ordered by the importer before it drops the lease. Every decrement is
            // a read-modify-write, so it stays in the release sequence.
            let mut refs = s.refs.load(Ordering::Relaxed);
            loop {
                let Some(next) = refs.checked_sub(1) else {
                    self.misuses.fetch_add(1, Ordering::Relaxed);
                    return;
                };
                match s
                    .refs
                    .compare_exchange_weak(refs, next, Ordering::Release, Ordering::Relaxed)
                {
                    Ok(_) => return,
                    Err(current) => refs = current,
                }
            }
        }
    }

    /// Releases refused because the slot had no reference: a protocol violation by the
    /// adapter. Always 0 in a correct adapter; conformance and unit tests check it.
    pub fn misuses(&self) -> u64 {
        self.misuses.load(Ordering::Relaxed)
    }

    /// Whether a frame of the slot's current handle was ever taken by a consumer. A
    /// surface never handed out can be closed at once; its handle value never left the
    /// adapter.
    pub fn handed_out(&self, slot: usize) -> bool {
        self.slots
            .get(slot)
            .is_some_and(|s| s.handed_out.load(Ordering::Relaxed))
    }

    /// Whether nobody references `slot`.
    pub fn is_free(&self, slot: usize) -> bool {
        self.slots
            .get(slot)
            .is_some_and(|s| s.refs.load(Ordering::Acquire) == 0)
    }

    /// True when no slot is referenced by anyone.
    pub fn is_idle(&self) -> bool {
        self.slots
            .iter()
            .all(|s| s.refs.load(Ordering::Acquire) == 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::thread;

    fn some<T>(value: Option<T>) -> T {
        match value {
            Some(v) => v,
            None => panic!("expected a value"),
        }
    }

    fn meta(sequence: u64) -> FrameMeta {
        FrameMeta::new(sequence * 10, sequence, sequence * 7, 1920, 1080)
            .with_sync_value(sequence + 1)
    }

    #[test]
    fn unmatched_release_is_refused_and_counted() {
        let ring = Ring::new(&[1, 2]);
        ring.release(0);
        assert_eq!(ring.misuses(), 1);
        assert!(ring.is_idle(), "the count did not wrap");
        let slot = some(ring.claim());
        ring.publish(slot, meta(0));
        let (taken, _) = some(ring.take());
        ring.release(taken as u64);
        assert!(ring.is_idle());
        assert_eq!(ring.misuses(), 1);
    }

    #[test]
    fn peak_busy_counts_the_most_slots_held_at_a_claim() {
        let ring = Ring::new(&[1, 2, 3, 4]);
        assert_eq!(ring.peak_busy(), 0);
        // The consumer keeps two frames; the third claim sees three slots in use.
        let mut held = Vec::new();
        for seq in 0..2 {
            let slot = some(ring.claim());
            ring.publish(slot, meta(seq));
            held.push(some(ring.take()).0);
        }
        let slot = some(ring.claim());
        assert_eq!(ring.peak_busy(), 3);
        ring.abandon(slot);
        for slot in held.drain(..) {
            ring.release(slot as u64);
        }
        // A quieter claim later does not lower the peak.
        let slot = some(ring.claim());
        ring.abandon(slot);
        assert_eq!(ring.peak_busy(), 3);
        // Every slot held: the failed claim records the whole ring.
        for seq in 0..4 {
            let slot = some(ring.claim());
            ring.publish(slot, meta(seq));
            held.push(some(ring.take()).0);
        }
        assert!(ring.claim().is_none());
        assert_eq!(ring.peak_busy(), 4);
        for slot in held {
            ring.release(slot as u64);
        }
        assert_eq!(ring.misuses(), 0);
    }

    #[test]
    fn newest_wins_and_replaced_frames_are_dropped() {
        let ring = Ring::new(&[11, 12, 13]);
        for seq in 0..3 {
            let slot = some(ring.claim());
            ring.publish(slot, meta(seq));
        }
        assert_eq!(ring.dropped(), 2);
        let (slot, m) = some(ring.take());
        assert_eq!(m, meta(2));
        assert!(ring.handle(slot).is_some());
        assert!(ring.take().is_none());
        assert!(ring.handed_out(slot));
        ring.release(slot as u64);
        assert!(ring.is_idle());
        assert!(ring.is_free(slot));
        // Replaced frames were never handed out.
        assert_eq!((0..3).filter(|s| ring.handed_out(*s)).count(), 1);
        ring.set_handle(slot, 99);
        assert!(!ring.handed_out(slot));
    }

    #[test]
    fn held_slots_are_not_reused() {
        let ring = Ring::new(&[1, 2]);
        let a = some(ring.claim());
        ring.publish(a, meta(0));
        let (held, _) = some(ring.take());
        let b = some(ring.claim());
        assert_ne!(b, held);
        ring.publish(b, meta(1));
        // Both slots are referenced now: one by the consumer, one by `latest`.
        assert!(ring.claim().is_none());
        ring.release(held as u64);
        assert!(ring.claim().is_some());
    }

    #[test]
    fn clear_releases_the_waiting_frame() {
        let ring = Ring::new(&[1]);
        let a = some(ring.claim());
        ring.publish(a, meta(0));
        assert!(ring.clear());
        assert!(!ring.clear());
        assert!(ring.is_idle());
    }

    #[test]
    fn concurrent_producer_and_consumer_keep_counts_exact() {
        let ring = Arc::new(Ring::new(&[1, 2, 3, 4]));
        let producer = {
            let ring = Arc::clone(&ring);
            thread::spawn(move || {
                let mut produced = 0u64;
                let mut skipped = 0u64;
                for seq in 0..20_000 {
                    match ring.claim() {
                        Some(slot) => {
                            ring.publish(slot, meta(seq));
                            produced += 1;
                        }
                        None => {
                            ring.count_drop();
                            skipped += 1;
                        }
                    }
                }
                (produced, skipped)
            })
        };
        let mut taken = 0u64;
        let mut last = None;
        let mut held = Vec::with_capacity(4);
        while !producer.is_finished() || taken == 0 {
            if let Some((slot, m)) = ring.take() {
                assert!(
                    last.is_none_or(|l| m.sequence > l),
                    "sequence must increase"
                );
                assert_eq!(m.timestamp, m.sequence * 10, "metadata is consistent");
                last = Some(m.sequence);
                taken += 1;
                held.push(slot);
                if held.len() > 2 {
                    ring.release(held.remove(0) as u64);
                }
            }
        }
        let Ok((produced, skipped)) = producer.join() else {
            panic!("producer panicked")
        };
        if let Some((slot, _)) = ring.take() {
            taken += 1;
            held.push(slot);
        }
        for slot in held {
            ring.release(slot as u64);
        }
        assert!(ring.is_idle());
        assert_eq!(ring.misuses(), 0);
        assert_eq!(produced + skipped, 20_000);
        assert_eq!(
            taken + ring.dropped(),
            20_000,
            "every frame delivered or dropped"
        );
    }
}
