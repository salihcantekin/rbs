//! Generic hold-until-release jitter queue for independent frames (ADR-0229 decision 7).
//!
//! Each item waits until `mapped + target`. Items are ordered by `capture_ns`, late or
//! behind-watermark items are dropped and counted, and overflow drops the oldest item to
//! stay within the caller's time, frame-count and byte bounds.
//!
//! Sources with inter-frame dependencies (such as the guest source's H.264 video track,
//! which gates on keyframes and preserves decode order) keep that logic in their own
//! module (`guest/jitter.rs`).

use std::collections::VecDeque;
use std::time::Duration;

use rbs_core::time::Timestamp;

/// Bounds of a [`HoldQueue`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HoldLimits {
    /// Smallest and largest target delay allowed.
    pub target_range: (Duration, Duration),
    /// Most sender time held between oldest and newest queued items.
    pub max_hold: Duration,
    /// Most items held at once.
    pub max_frames: usize,
    /// Most payload bytes held at once.
    pub max_bytes: usize,
}

/// An item waiting in a [`HoldQueue`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held<T> {
    /// The sender's capture time in nanoseconds.
    pub capture_ns: u64,
    /// When it leaves: mapped master time plus target delay.
    pub release: Timestamp,
    /// Size in bytes counted toward [`HoldLimits::max_bytes`].
    pub bytes: usize,
    /// The item payload.
    pub payload: T,
}

/// Outcome of [`HoldQueue::push`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldResult {
    /// Waiting for its release time.
    Held,
    /// Behind an already-released item or more than one target past its release.
    TooLate,
}

/// Items dropped by a [`HoldQueue`], by cause.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HoldCounts {
    /// Dropped as late or behind the release watermark.
    pub late: u64,
    /// Dropped from the front to stay within [`HoldLimits`].
    pub overflow: u64,
}

/// A hold-until-release queue for independent frames (NDI video/audio, guest audio).
#[derive(Debug)]
pub struct HoldQueue<T> {
    target: Duration,
    limits: HoldLimits,
    queue: VecDeque<Held<T>>,
    released_through: Option<u64>,
    bytes: usize,
    counts: HoldCounts,
}

impl<T> HoldQueue<T> {
    /// Creates an empty queue with `target` clamped to `limits.target_range`.
    pub fn new(target: Duration, limits: HoldLimits) -> Self {
        Self {
            target: target.clamp(limits.target_range.0, limits.target_range.1),
            limits,
            queue: VecDeque::new(),
            released_through: None,
            bytes: 0,
            counts: HoldCounts::default(),
        }
    }

    /// Updates the target delay in place (clamped to [`HoldLimits::target_range`]).
    /// Already-queued items keep their scheduled release; new arrivals use the new target.
    pub fn set_target(&mut self, target: Duration) {
        self.target = target.clamp(self.limits.target_range.0, self.limits.target_range.1);
    }

    /// Current target delay.
    pub fn target(&self) -> Duration {
        self.target
    }

    /// Drop counts so far.
    pub fn counts(&self) -> HoldCounts {
        self.counts
    }

    /// Items waiting.
    pub fn len(&self) -> usize {
        self.queue.len()
    }

    /// True when empty.
    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    /// Total bytes currently held.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Adds an item of `bytes` whose capture time maps to `mapped` on the master clock.
    pub fn push(
        &mut self,
        capture_ns: u64,
        mapped: Timestamp,
        bytes: usize,
        payload: T,
        now: Timestamp,
    ) -> HoldResult {
        let release = mapped + self.target;
        let behind = self.released_through.is_some_and(|r| capture_ns <= r);
        if behind || now > release + self.target {
            self.counts.late += 1;
            return HoldResult::TooLate;
        }
        let at = self
            .queue
            .iter()
            .rposition(|q| q.capture_ns <= capture_ns)
            .map_or(0, |i| i + 1);
        self.queue.insert(
            at,
            Held {
                capture_ns,
                release,
                bytes,
                payload,
            },
        );
        self.bytes += bytes;
        self.bound();
        HoldResult::Held
    }

    /// Pops the oldest item whose release time is at or before `now`.
    pub fn pop_due(&mut self, now: Timestamp) -> Option<Held<T>> {
        if self.queue.front().is_none_or(|q| q.release > now) {
            return None;
        }
        let q = self.queue.pop_front()?;
        self.bytes -= q.bytes;
        self.released_through = Some(q.capture_ns);
        Some(q)
    }

    /// Release time of the next waiting item.
    pub fn next_release(&self) -> Option<Timestamp> {
        self.queue.front().map(|q| q.release)
    }

    /// Drops all waiting items and resets the release watermark.
    pub fn clear(&mut self) {
        self.counts.overflow += self.queue.len() as u64;
        self.queue.clear();
        self.bytes = 0;
        self.released_through = None;
    }

    fn bound(&mut self) {
        let hold = u64::try_from(self.limits.max_hold.as_nanos()).unwrap_or(u64::MAX);
        loop {
            let (Some(old), Some(new)) = (self.queue.front(), self.queue.back()) else {
                return;
            };
            let span = new.capture_ns.saturating_sub(old.capture_ns);
            if span <= hold
                && self.queue.len() <= self.limits.max_frames
                && self.bytes <= self.limits.max_bytes
            {
                return;
            }
            if let Some(q) = self.queue.pop_front() {
                self.bytes -= q.bytes;
                self.counts.overflow += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: u64 = 1_000_000;

    fn t(ms: u64) -> Timestamp {
        Timestamp::from_nanos(ms * MS)
    }

    fn ndi_limits() -> HoldLimits {
        HoldLimits {
            target_range: (Duration::from_millis(40), Duration::from_millis(2000)),
            max_hold: Duration::from_secs(2),
            max_frames: 240,
            max_bytes: 128 * 1024 * 1024,
        }
    }

    #[test]
    fn items_leave_in_capture_order_at_target_and_live_target_applies() {
        let mut q = HoldQueue::new(Duration::from_millis(250), ndi_limits());
        assert_eq!(q.push(20 * MS, t(20), 100, 20_u32, t(25)), HoldResult::Held);
        assert_eq!(q.push(0, t(0), 100, 0_u32, t(25)), HoldResult::Held);
        assert!(q.pop_due(t(249)).is_none());
        assert_eq!(q.pop_due(t(250)).map(|h| h.payload), Some(0));
        assert_eq!(q.pop_due(t(270)).map(|h| h.payload), Some(20));

        q.set_target(Duration::from_millis(100));
        assert_eq!(q.target(), Duration::from_millis(100));
        assert_eq!(
            q.push(100 * MS, t(100), 100, 100_u32, t(105)),
            HoldResult::Held
        );
        assert_eq!(q.next_release(), Some(t(200)));
    }

    #[test]
    fn byte_cap_drops_oldest_and_counts_overflow() {
        let limits = HoldLimits {
            target_range: (Duration::from_millis(40), Duration::from_millis(2000)),
            max_hold: Duration::from_secs(2),
            max_frames: 240,
            max_bytes: 1_000,
        };
        let mut q = HoldQueue::new(Duration::from_millis(250), limits);
        for i in 0..5_u64 {
            assert_eq!(q.push(i * MS, t(i), 300, i, t(i)), HoldResult::Held);
        }
        assert_eq!(q.len(), 3);
        assert_eq!(q.bytes(), 900);
        assert_eq!(q.counts().overflow, 2);
        assert_eq!(q.pop_due(t(500)).map(|h| h.payload), Some(2));
    }
}
