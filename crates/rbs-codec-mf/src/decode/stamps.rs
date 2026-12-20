//! The stamps of submitted packets whose pictures have not come out of the MFT yet.
//!
//! Media Foundation counts 100 ns, so each input sample's time carries only its
//! submission index, and the bit-exact stamps wait here (backend-ports.md, live video
//! decode, invariant 4). A picture takes the entry of exactly its own index, whatever
//! order the MFT outputs in (ADR-0275 decision 7): an MFT that reordered or dropped a
//! picture can no longer hand a later picture the stamp of another packet. Earlier
//! entries stay, since the MFT may still hold their pictures, until they are more than
//! the bound behind the picture that came out, or the bound of entries is passed; then
//! they are dropped as stale and counted.
//!
//! Platform-neutral so the lookup is unit-tested everywhere; only the Windows session
//! uses it. No call allocates: the queue's capacity is fixed at creation and never
//! grows past it, since the session refuses a packet (`Busy`) when the queue is full.

use std::collections::VecDeque;

/// Pending stamps in submission order (ascending index).
#[derive(Debug)]
pub(crate) struct PendingStamps<T> {
    entries: VecDeque<(u64, T)>,
    /// An entry this many submissions behind the picture that came out is stale.
    bound: u64,
    /// Entries dropped as stale since creation.
    stale: u64,
}

impl<T: Copy> PendingStamps<T> {
    /// An empty queue for `capacity` entries, where an entry more than `bound`
    /// submissions behind an output picture is stale.
    pub(crate) fn new(capacity: usize, bound: usize) -> Self {
        Self {
            entries: VecDeque::with_capacity(capacity),
            bound: bound as u64,
            stale: 0,
        }
    }

    /// Entries waiting for their picture.
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    /// Forgets every entry (reset, flush or a platform error), without counting them:
    /// their pictures are gone by the caller's choice, not lost by the MFT.
    pub(crate) fn clear(&mut self) {
        self.entries.clear();
    }

    /// Adds the entry of a submitted packet. Indices only grow.
    pub(crate) fn push(&mut self, index: u64, value: T) {
        debug_assert!(self.entries.back().is_none_or(|(last, _)| *last < index));
        self.entries.push_back((index, value));
    }

    /// The entry of the picture whose sample time gave `index`, or `None` when no
    /// entry has that index (a picture of a packet dropped by reset or an error).
    /// Entries more than the bound behind `index` are dropped as stale. With no
    /// index (the MFT gave no sample time) the oldest entry is taken.
    pub(crate) fn take(&mut self, index: Option<u64>) -> Option<T> {
        let Some(index) = index else {
            return self.entries.pop_front().map(|(_, value)| value);
        };
        let found = self
            .entries
            .binary_search_by_key(&index, |(i, _)| *i)
            .ok()
            .and_then(|at| self.entries.remove(at))
            .map(|(_, value)| value);
        while self
            .entries
            .front()
            .is_some_and(|(i, _)| i.saturating_add(self.bound) < index)
        {
            self.entries.pop_front();
            self.stale += 1;
        }
        found
    }

    /// Drops the oldest entries beyond `keep` as stale (the MFT asked for more input
    /// while holding that many entries' pictures: the oldest were dropped by it).
    pub(crate) fn trim(&mut self, keep: usize) {
        while self.entries.len() > keep {
            self.entries.pop_front();
            self.stale += 1;
        }
    }

    /// Entries dropped as stale since creation.
    pub(crate) fn stale(&self) -> u64 {
        self.stale
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn queue(indices: std::ops::Range<u64>) -> PendingStamps<u64> {
        let mut q = PendingStamps::new(16, 15);
        for i in indices {
            q.push(i, 1000 + i);
        }
        q
    }

    #[test]
    fn decode_order_output_takes_each_entry_in_turn() {
        let mut q = queue(0..5);
        for i in 0..5 {
            assert_eq!(q.take(Some(i)), Some(1000 + i));
        }
        assert_eq!((q.len(), q.stale()), (0, 0));
    }

    #[test]
    fn an_output_out_of_order_keeps_the_earlier_entries() {
        // A decoder that outputs the B-pictures of I0 P4 B2 B1 B3 in presentation
        // order (submitted 0 1 2 3 4, out 0 3 2 4 1).
        let mut q = queue(0..5);
        for i in [0, 3, 2, 4, 1] {
            assert_eq!(q.take(Some(i)), Some(1000 + i), "picture {i}");
        }
        assert_eq!((q.len(), q.stale()), (0, 0));
    }

    #[test]
    fn a_dropped_picture_never_lends_its_stamp_and_goes_stale() {
        let mut q = queue(0..20);
        // Picture 1 never comes out; 2 still gets its own stamp, not 1's.
        assert_eq!(q.take(Some(0)), Some(1000));
        assert_eq!(q.take(Some(2)), Some(1002));
        assert_eq!(q.len(), 18);
        // Entry 1 stays while it is within the bound of 15 behind the output...
        assert_eq!(q.take(Some(16)), Some(1016));
        assert_eq!(q.stale(), 0);
        // ...and is dropped once it is further behind.
        assert_eq!(q.take(Some(17)), Some(1017));
        assert_eq!(q.stale(), 1);
        assert_eq!(q.take(Some(1)), None);
    }

    #[test]
    fn an_unknown_index_takes_nothing_and_no_index_takes_the_oldest() {
        let mut q = queue(5..8);
        assert_eq!(q.take(Some(4)), None);
        assert_eq!(q.take(Some(99)), None);
        assert_eq!(q.len(), 0, "every entry is far behind 99");
        assert_eq!(q.stale(), 3);
        let mut q = queue(5..8);
        assert_eq!(q.take(None), Some(1005));
        assert_eq!(q.len(), 2);
    }

    #[test]
    fn trim_keeps_the_newest_and_counts_the_rest() {
        let mut q = queue(0..16);
        q.trim(15);
        assert_eq!((q.len(), q.stale()), (15, 1));
        assert_eq!(q.take(Some(0)), None);
        q.clear();
        assert_eq!((q.len(), q.stale()), (0, 1));
    }

    #[test]
    fn indices_near_the_top_do_not_overflow() {
        let mut q = PendingStamps::new(4, 15);
        q.push(u64::MAX - 1, 1);
        q.push(u64::MAX, 2);
        assert_eq!(q.take(Some(u64::MAX)), Some(2));
        assert_eq!(q.take(Some(u64::MAX - 1)), Some(1));
    }
}
