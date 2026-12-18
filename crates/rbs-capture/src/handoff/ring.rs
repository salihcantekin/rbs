//! The lock-free frame ring: a short queue of published frames (ADR-0265).
//!
//! The ring holds a fixed number of slots; each slot names one surface by a `u64`
//! value (an NT handle, an `IOSurfaceRef`, a DMA-BUF index). The producer may replace a
//! slot's surface (after a resize) only while it has the slot claimed, so consumers
//! never see a value change under them. A slot's reference count says who uses it:
//!
//! - `0`: free; the producer may claim it and write into its surface.
//! - `1` while claimed by the producer, then owned by the waiting queue once published.
//! - `n`: owned by consumers through leases (the importer releases the lease after its
//!   GPU read completes).
//!
//! A published slot *waits*: it carries its publish order (a ring-wide counter, 0 for
//! none). At most `pending_limit` slots wait (1 by default: the newest replaces the
//! one waiting, as before ADR-0265). Publishing past the limit releases the oldest
//! waiting slot and counts it as dropped; a claim that finds no free slot takes back
//! the oldest waiting one (also dropped) instead of losing the new frame. A consumer
//! takes a waiting slot by compare-and-swap of its order, so a slot the producer took
//! back and published again is never taken under its old metadata. [`Ring::take`]
//! takes the newest waiting slot, [`Ring::take_due`] the one a [`FramePacing`] says
//! is due at a render tick; both release the waiting slots older than the one they
//! take. No call except [`Ring::new`] allocates, frees, locks or blocks, and every call
//! scans the fixed slots a bounded number of times.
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

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering, fence};

use rbs_core::time::Timestamp;

use super::pacing::{FramePacing, MAX_WAITING};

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
    /// Publish order while the slot waits for a consumer, 0 otherwise.
    waiting: AtomicU64,
    timestamp: AtomicU64,
    sequence: AtomicU64,
    source_time: AtomicU64,
    sync_value: AtomicU64,
    size: AtomicU64,
}

/// A waiting slot seen by a scan.
#[derive(Clone, Copy, Default)]
struct Waiting {
    order: u64,
    slot: usize,
    timestamp: u64,
}

/// The ring of slots shared by the producer, the session and every lease.
pub struct Ring {
    slots: Box<[Slot]>,
    /// The next publish order; starts at 1.
    order: AtomicU64,
    pending_limit: usize,
    dropped: AtomicU64,
    misuses: AtomicU64,
    /// Most slots referenced at once, seen at a claim (audit C-11/C-12).
    peak_busy: AtomicU32,
}

impl Ring {
    /// A ring over the given surface handles, one slot per handle. Allocates; call it
    /// when a session starts, not per frame. One frame waits at a time.
    pub fn new(handles: &[u64]) -> Self {
        Self {
            slots: handles
                .iter()
                .map(|h| Slot {
                    handle: AtomicU64::new(*h),
                    ..Slot::default()
                })
                .collect(),
            order: AtomicU64::new(1),
            pending_limit: 1,
            dropped: AtomicU64::new(0),
            misuses: AtomicU64::new(0),
            peak_busy: AtomicU32::new(0),
        }
    }

    /// The same ring letting up to `limit` published frames wait for a paced consumer
    /// (ADR-0265 decision 3). Clamped to `1..=len - 1` and to [`MAX_WAITING`].
    #[must_use]
    pub fn with_pending_limit(mut self, limit: usize) -> Self {
        let most = self.slots.len().saturating_sub(1).clamp(1, MAX_WAITING);
        self.pending_limit = limit.clamp(1, most);
        self
    }

    /// How many published frames may wait at once.
    pub fn pending_limit(&self) -> usize {
        self.pending_limit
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

    /// Frames replaced or released before delivery, or not delivered because every
    /// slot was held.
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// Producer: counts a frame that could not be written because no slot was free.
    pub fn count_drop(&self) {
        self.dropped.fetch_add(1, Ordering::Relaxed);
    }

    /// Producer: claims a free slot for writing. When consumers and waiting frames
    /// hold every slot, takes back the oldest waiting frame (counted as dropped);
    /// `None` only when consumers hold all. Records how many slots are referenced once
    /// it holds the claim (see [`Ring::peak_busy`]); a claim that found no free slot
    /// records every slot.
    pub fn claim(&self) -> Option<usize> {
        let free = self.slots.iter().position(|s| {
            s.refs
                .compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed)
                .is_ok()
        });
        let claimed = free.or_else(|| {
            // The waiting slot's reference becomes the producer's claim.
            let taken = self.take_back_oldest(u64::MAX);
            if taken.is_some() {
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
            taken
        });
        // A handful of relaxed loads on the producer thread; no lock, no allocation.
        let busy = if free.is_some() {
            self.slots
                .iter()
                .filter(|s| s.refs.load(Ordering::Relaxed) != 0)
                .count() as u32
        } else {
            self.slots.len() as u32
        };
        if busy > self.peak_busy.load(Ordering::Relaxed) {
            self.peak_busy.fetch_max(busy, Ordering::Relaxed);
        }
        claimed
    }

    /// The most slots referenced at once (by the producer's claim, waiting frames and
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

    /// Producer: publishes a claimed slot as the newest waiting frame; its reference
    /// moves to the waiting queue. Past the pending limit the oldest waiting frames are
    /// released and counted as dropped. Only on a claimed, unpublished slot (see the
    /// calling protocol).
    pub fn publish(&self, slot: usize, meta: FrameMeta) {
        let Some(s) = self.slots.get(slot) else {
            return;
        };
        // Orders a take-back of this slot (its order set to 0) before the metadata
        // stores, so a consumer scan that read the old order never pairs it with new
        // metadata (seqlock writer side; a compiler barrier on x86).
        fence(Ordering::Release);
        s.timestamp.store(meta.timestamp, Ordering::Relaxed);
        s.sequence.store(meta.sequence, Ordering::Relaxed);
        s.source_time.store(meta.source_time, Ordering::Relaxed);
        s.sync_value.store(meta.sync_value, Ordering::Relaxed);
        s.size.store(
            (u64::from(meta.width) << 32) | u64::from(meta.height),
            Ordering::Relaxed,
        );
        let order = self.order.fetch_add(1, Ordering::Relaxed);
        // Release: the metadata stores above happen before a consumer's Acquire load.
        s.waiting.store(order, Ordering::Release);
        // Bounded: each round releases one slot or finds nothing to release.
        for _ in 0..self.slots.len() {
            if self.waiting_count() <= self.pending_limit {
                break;
            }
            // Never this frame: a consumer may have taken the older ones meanwhile.
            if let Some(old) = self.take_back_oldest(order) {
                self.release(old as u64);
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    /// Consumer: takes the newest waiting slot and its metadata, and releases the
    /// older waiting ones (counted as dropped). The caller now owns one reference to
    /// the slot and must release it (through a lease).
    pub fn take(&self) -> Option<(usize, FrameMeta)> {
        // A failed swap means the producer took that slot back meanwhile; the next scan
        // sees the new state. Bounded by the slot count.
        for _ in 0..=self.slots.len() {
            let mut newest: Option<Waiting> = None;
            for (slot, s) in self.slots.iter().enumerate() {
                let order = s.waiting.load(Ordering::Acquire);
                if order != 0 && newest.is_none_or(|n| order > n.order) {
                    newest = Some(Waiting {
                        order,
                        slot,
                        timestamp: 0,
                    });
                }
            }
            let newest = newest?;
            if self.take_waiting(newest) {
                self.release_older(newest.order);
                return Some((newest.slot, self.handed(newest.slot)));
            }
        }
        None
    }

    /// Consumer: takes the frame `pacing` says is due at render time `tick` (ADR-0265
    /// decision 2): the newest waiting frame whose paced time is at or before
    /// `tick - pacing.delay()`. Older waiting frames are released and counted as
    /// dropped; newer ones keep waiting. When none is due and the pending limit is
    /// reached or no slot is free, the oldest is taken, so the picture never freezes. Frames seen for the
    /// first time are observed by `pacing` first. The caller owns one reference to the
    /// returned slot, as with [`Ring::take`].
    pub fn take_due(
        &self,
        pacing: &mut FramePacing,
        tick: Timestamp,
    ) -> Option<(usize, FrameMeta)> {
        let tick = tick.as_nanos();
        let mut taken = None;
        let mut taken_paced = None;
        // A second round only when the producer took the chosen slot back meanwhile.
        for _ in 0..2 {
            let mut seen = [Waiting::default(); MAX_WAITING];
            let count = self.scan_waiting(&mut seen);
            let seen = &mut seen[..count];
            seen.sort_unstable_by_key(|w| w.order);
            for w in seen.iter() {
                if w.order > pacing.last_order() {
                    pacing.observe(w.order, w.timestamp, self.pending_limit);
                }
            }
            let deadline = pacing.deadline(tick);
            let due = seen
                .iter()
                .rev()
                .find(|w| pacing.paced(w.order).unwrap_or(w.timestamp) <= deadline)
                .or_else(|| {
                    // Nothing due, but the oldest would be taken back by the next claim
                    // (the limit is reached, or consumers hold every other slot): show
                    // it now, so the picture never stalls.
                    let full = count >= self.pending_limit || !self.has_free_slot();
                    full.then(|| seen.first()).flatten()
                })
                .copied();
            let Some(due) = due else {
                break;
            };
            if self.take_waiting(due) {
                self.release_older(due.order);
                taken = Some((due.slot, self.handed(due.slot)));
                taken_paced = Some(pacing.paced(due.order).unwrap_or(due.timestamp));
                break;
            }
        }
        pacing.end_tick(tick, taken_paced);
        taken
    }

    /// Drops every frame still waiting (used when stopping). Returns whether one was
    /// waiting; they are not counted in [`Ring::dropped`].
    pub fn clear(&self) -> bool {
        let mut any = false;
        for (slot, s) in self.slots.iter().enumerate() {
            let order = s.waiting.load(Ordering::Acquire);
            if order != 0
                && s.waiting
                    .compare_exchange(order, 0, Ordering::AcqRel, Ordering::Relaxed)
                    .is_ok()
            {
                self.release(slot as u64);
                any = true;
            }
        }
        any
    }

    /// Whether `w` still waits under the same order; if so the caller now owns its
    /// reference.
    fn take_waiting(&self, w: Waiting) -> bool {
        self.slots.get(w.slot).is_some_and(|s| {
            s.waiting
                .compare_exchange(w.order, 0, Ordering::AcqRel, Ordering::Relaxed)
                .is_ok()
        })
    }

    /// Releases every waiting slot published before `order`, counting each as dropped.
    fn release_older(&self, order: u64) {
        for (slot, s) in self.slots.iter().enumerate() {
            let o = s.waiting.load(Ordering::Acquire);
            if o != 0
                && o < order
                && s.waiting
                    .compare_exchange(o, 0, Ordering::AcqRel, Ordering::Relaxed)
                    .is_ok()
            {
                self.release(slot as u64);
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    /// Takes back the oldest waiting slot published before order `below`; the caller
    /// owns its reference.
    fn take_back_oldest(&self, below: u64) -> Option<usize> {
        for _ in 0..=self.slots.len() {
            let mut oldest: Option<Waiting> = None;
            for (slot, s) in self.slots.iter().enumerate() {
                let order = s.waiting.load(Ordering::Acquire);
                if order != 0 && order < below && oldest.is_none_or(|o| order < o.order) {
                    oldest = Some(Waiting {
                        order,
                        slot,
                        timestamp: 0,
                    });
                }
            }
            let oldest = oldest?;
            if self.take_waiting(oldest) {
                return Some(oldest.slot);
            }
        }
        None
    }

    fn has_free_slot(&self) -> bool {
        self.slots
            .iter()
            .any(|s| s.refs.load(Ordering::Relaxed) == 0)
    }

    fn waiting_count(&self) -> usize {
        self.slots
            .iter()
            .filter(|s| s.waiting.load(Ordering::Relaxed) != 0)
            .count()
    }

    /// Fills `out` with the waiting slots and their timestamps; returns how many. A
    /// slot whose order changed while its timestamp was read is left out (seqlock
    /// reader side).
    fn scan_waiting(&self, out: &mut [Waiting; MAX_WAITING]) -> usize {
        let mut count = 0;
        for (slot, s) in self.slots.iter().enumerate() {
            if count == MAX_WAITING {
                break;
            }
            let order = s.waiting.load(Ordering::Acquire);
            if order == 0 {
                continue;
            }
            let timestamp = s.timestamp.load(Ordering::Relaxed);
            fence(Ordering::Acquire);
            if s.waiting.load(Ordering::Relaxed) != order {
                continue;
            }
            out[count] = Waiting {
                order,
                slot,
                timestamp,
            };
            count += 1;
        }
        count
    }

    /// Marks a slot the caller just took as handed out and reads its metadata, which
    /// stays put while the caller holds the reference.
    fn handed(&self, slot: usize) -> FrameMeta {
        let Some(s) = self.slots.get(slot) else {
            return FrameMeta::default();
        };
        // Ordered before the producer's next claim of this slot by the lease's Release
        // decrement and the claim's Acquire.
        s.handed_out.store(true, Ordering::Relaxed);
        let size = s.size.load(Ordering::Relaxed);
        FrameMeta {
            timestamp: s.timestamp.load(Ordering::Relaxed),
            sequence: s.sequence.load(Ordering::Relaxed),
            source_time: s.source_time.load(Ordering::Relaxed),
            sync_value: s.sync_value.load(Ordering::Relaxed),
            width: (size >> 32) as u32,
            height: size as u32,
        }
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
    fn held_slots_are_not_reused_and_a_full_ring_takes_back_the_waiting_frame() {
        let ring = Ring::new(&[1, 2]);
        let a = some(ring.claim());
        ring.publish(a, meta(0));
        let (held, _) = some(ring.take());
        let b = some(ring.claim());
        assert_ne!(b, held);
        ring.publish(b, meta(1));
        // Both slots are referenced now: one by the consumer, one waiting. The claim
        // takes the waiting frame back (dropped) instead of losing the new one.
        let again = some(ring.claim());
        assert_eq!(again, b);
        assert_eq!(ring.dropped(), 1);
        assert!(
            ring.take().is_none(),
            "the taken-back frame no longer waits"
        );
        // Consumer and producer hold everything: nothing to claim.
        assert!(ring.claim().is_none());
        ring.abandon(again);
        ring.release(held as u64);
        assert!(ring.is_idle());
        assert_eq!(ring.misuses(), 0);
    }

    #[test]
    fn a_pending_limit_keeps_a_queue_and_take_still_returns_the_newest() {
        let ring = Ring::new(&[1, 2, 3, 4, 5]).with_pending_limit(3);
        assert_eq!(ring.pending_limit(), 3);
        for seq in 0..4 {
            let slot = some(ring.claim());
            ring.publish(slot, meta(seq));
        }
        // Four published, limit three: the oldest was released.
        assert_eq!(ring.dropped(), 1);
        let (slot, m) = some(ring.take());
        assert_eq!(m, meta(3));
        // The two older waiting frames are dropped by the take.
        assert_eq!(ring.dropped(), 3);
        assert!(ring.take().is_none());
        ring.release(slot as u64);
        assert!(ring.is_idle());
        assert_eq!(ring.misuses(), 0);
    }

    #[test]
    fn pending_limit_is_clamped_to_the_ring() {
        assert_eq!(
            Ring::new(&[1, 2, 3]).with_pending_limit(9).pending_limit(),
            2
        );
        assert_eq!(Ring::new(&[1]).with_pending_limit(4).pending_limit(), 1);
        assert_eq!(Ring::new(&[1, 2]).with_pending_limit(0).pending_limit(), 1);
    }

    #[test]
    fn take_due_takes_the_newest_due_frame_and_keeps_later_ones() {
        const MS: u64 = 1_000_000;
        let ring = Ring::new(&[1, 2, 3, 4, 5]).with_pending_limit(3);
        let mut pacing = FramePacing::new();
        let publish = |seq: u64, at_ms: u64| {
            let slot = some(ring.claim());
            ring.publish(slot, FrameMeta::new(at_ms * MS, seq, 0, 64, 32));
        };
        publish(0, 100);
        publish(1, 110);
        publish(2, 120);
        // Tick at 115 ms, no delay learned yet: frames at 100 and 110 are due; the
        // newest due one is taken, 100 dropped, 120 waits.
        let (slot, m) = some(ring.take_due(&mut pacing, Timestamp::from_nanos(115 * MS)));
        assert_eq!(m.sequence, 1);
        assert_eq!(ring.dropped(), 1);
        ring.release(slot as u64);
        // Next tick before 120 ms: nothing due, the queue is not full.
        assert!(
            ring.take_due(&mut pacing, Timestamp::from_nanos(118 * MS))
                .is_none()
        );
        let (slot, m) = some(ring.take_due(&mut pacing, Timestamp::from_nanos(125 * MS)));
        assert_eq!(m.sequence, 2);
        ring.release(slot as u64);
        assert!(ring.is_idle());
        assert_eq!(ring.misuses(), 0);
    }

    #[test]
    fn take_due_takes_the_oldest_when_full_and_nothing_is_due() {
        const MS: u64 = 1_000_000;
        let ring = Ring::new(&[1, 2, 3, 4]).with_pending_limit(2);
        let mut pacing = FramePacing::new();
        for seq in 0..2 {
            let slot = some(ring.claim());
            ring.publish(slot, FrameMeta::new((500 + seq * 10) * MS, seq, 0, 64, 32));
        }
        // Frames stamped after the tick (a clock error): still shown, oldest first.
        let (slot, m) = some(ring.take_due(&mut pacing, Timestamp::from_nanos(100 * MS)));
        assert_eq!(m.sequence, 0);
        ring.release(slot as u64);
        let rest = ring.take();
        assert!(rest.is_some_and(|(_, m)| m.sequence == 1));
        if let Some((slot, _)) = rest {
            ring.release(slot as u64);
        }
        assert!(ring.is_idle());
    }

    #[test]
    fn clear_releases_the_waiting_frames() {
        let ring = Ring::new(&[1]);
        let a = some(ring.claim());
        ring.publish(a, meta(0));
        assert!(ring.clear());
        assert!(!ring.clear());
        assert!(ring.is_idle());
        let ring = Ring::new(&[1, 2, 3, 4]).with_pending_limit(3);
        for seq in 0..3 {
            let slot = some(ring.claim());
            ring.publish(slot, meta(seq));
        }
        assert!(ring.clear());
        assert!(ring.is_idle());
        assert_eq!(ring.dropped(), 0);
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

    #[test]
    fn concurrent_paced_consumer_keeps_counts_exact() {
        let ring = Arc::new(Ring::new(&[1, 2, 3, 4, 5]).with_pending_limit(3));
        let producer = {
            let ring = Arc::clone(&ring);
            thread::spawn(move || {
                let mut skipped = 0u64;
                for seq in 0..20_000 {
                    match ring.claim() {
                        Some(slot) => ring.publish(slot, meta(seq)),
                        None => {
                            ring.count_drop();
                            skipped += 1;
                        }
                    }
                }
                skipped
            })
        };
        let mut pacing = FramePacing::new();
        let mut taken = 0u64;
        let mut last = None;
        let mut held = Vec::with_capacity(4);
        let mut tick = 0u64;
        while !producer.is_finished() || taken == 0 {
            // Ticks on the frames' own time line (sequence * 10 ns), running ahead.
            tick += 25;
            if let Some((slot, m)) = ring.take_due(&mut pacing, Timestamp::from_nanos(tick)) {
                assert!(
                    last.is_none_or(|l| m.sequence > l),
                    "sequence must increase"
                );
                assert_eq!(m.timestamp, m.sequence * 10, "metadata is consistent");
                last = Some(m.sequence);
                taken += 1;
                held.push(slot);
                if held.len() > 1 {
                    ring.release(held.remove(0) as u64);
                }
            }
        }
        let Ok(_skipped) = producer.join() else {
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
        assert_eq!(
            taken + ring.dropped(),
            20_000,
            "every frame delivered or dropped"
        );
    }
}
