//! Picture reordering (spec `srt-source.md`, worker step 8): decoded pictures come out
//! of the decoder in decode order; the worker keeps them sorted by stamp and hands the
//! lowest on at its show time, or earlier when `depth` later pictures were decoded. The
//! depth comes from the SPS or is measured over the first GOP. Fixed memory.

use rbs_core::media::VideoFrame;
use rbs_core::time::Timestamp;

/// The deepest reordering an SRT source takes (ADR-0275 decision 7).
pub const MAX_DEPTH: u8 = 3;
/// Pictures the queue holds at most: the depth, the one just decoded and the one
/// being handed on.
const CAPACITY: usize = MAX_DEPTH as usize + 2;

/// Decoded pictures waiting for their show time, lowest stamp first.
#[derive(Default)]
pub struct Reorder {
    waiting: Vec<VideoFrame>,
}

impl Reorder {
    /// An empty queue with room for every picture it may hold.
    pub fn new() -> Self {
        Self {
            waiting: Vec::with_capacity(CAPACITY),
        }
    }

    /// Adds a decoded picture. Returns the lowest picture when more than `depth + 1`
    /// wait (its `depth` successors were decoded, so nothing can come before it). The
    /// worker does not decode while [`Self::full`], so this is a safety net only.
    pub fn push(&mut self, frame: VideoFrame, depth: u8) -> Option<VideoFrame> {
        let stamp = frame.timestamp();
        let at = self.waiting.partition_point(|f| f.timestamp() <= stamp);
        self.waiting.insert(at, frame);
        (self.waiting.len() > usize::from(depth) + 1).then(|| self.waiting.remove(0))
    }

    /// True when `depth + 1` pictures wait: the next access unit stays encoded until
    /// the lowest is shown (spec step 9's surface budget: decoder output 1 + reorder
    /// depth). That is never late: a picture stamped before the lowest would follow
    /// `depth + 1` pictures in decode order and precede them in presentation order,
    /// which a stream of this depth never has, so the next picture shows after the
    /// lowest.
    pub fn full(&self, depth: u8) -> bool {
        self.waiting.len() > usize::from(depth)
    }

    /// The lowest picture when its stamp is not after `now`.
    pub fn pop_due(&mut self, now: Timestamp) -> Option<VideoFrame> {
        if self.waiting.first()?.timestamp() <= now {
            Some(self.waiting.remove(0))
        } else {
            None
        }
    }

    /// The stamp of the lowest picture.
    pub fn next_due(&self) -> Option<Timestamp> {
        self.waiting.first().map(VideoFrame::timestamp)
    }

    /// How many wait.
    pub fn len(&self) -> usize {
        self.waiting.len()
    }

    /// Whether none waits.
    pub fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }

    /// Drops every waiting picture (their surfaces go back to the decoder).
    pub fn clear(&mut self) {
        self.waiting.clear();
    }
}

/// Access units the measurement looks at when no second IDR comes.
const MEASURE_UNITS: usize = 128;
/// Presentation stamps remembered for the measurement: enough to see any depth above
/// [`MAX_DEPTH`].
const WINDOW: usize = 8;

/// The reorder depth of a stream: from the SPS when it states one, otherwise measured
/// over the first GOP as the most pictures that precede a picture in decode order and
/// follow it in presentation order (`max_num_reorder_frames` as H.264 E.2.1 defines
/// it). A muxer's constant DTS shift does not change it, since only PTS order counts.
#[derive(Debug, Clone, Default)]
pub struct DepthMeter {
    from_sps: Option<u8>,
    measured: u8,
    recent: [i64; WINDOW],
    seen: usize,
    idrs: u32,
    done: bool,
}

impl DepthMeter {
    /// The SPS states `frames` (its VUI `max_num_reorder_frames`).
    pub fn set_from_sps(&mut self, frames: u8) {
        self.from_sps = Some(frames);
    }

    /// One access unit in decode order: its presentation stamp (90 kHz) and whether it
    /// is an IDR. Measures until the second IDR or [`MEASURE_UNITS`] units.
    pub fn observe(&mut self, pts: i64, idr: bool) {
        if self.done {
            return;
        }
        if idr {
            self.idrs += 1;
            if self.idrs >= 2 {
                self.done = true;
                return;
            }
        }
        if self.idrs == 0 {
            return;
        }
        let n = self.seen.min(WINDOW);
        let later = self.recent[..n].iter().filter(|p| **p > pts).count();
        self.measured = self.measured.max(u8::try_from(later).unwrap_or(u8::MAX));
        self.recent[self.seen % WINDOW] = pts;
        self.seen += 1;
        if self.seen >= MEASURE_UNITS {
            self.done = true;
        }
    }

    /// Whether the depth is known: stated by the SPS or measured over a whole GOP.
    pub fn is_known(&self) -> bool {
        self.from_sps.is_some() || self.done
    }

    /// The depth to use: the SPS's, else the measured one once known, else
    /// [`MAX_DEPTH`] (pictures still leave at their show time).
    pub fn depth(&self) -> u8 {
        match self.from_sps {
            Some(d) => d,
            None if self.done => self.measured,
            None => self.measured.max(MAX_DEPTH),
        }
    }

    /// The depth seen so far (the SPS's or measured), to refuse a stream deeper than
    /// [`MAX_DEPTH`] as soon as it shows.
    pub fn seen_depth(&self) -> u8 {
        self.from_sps.unwrap_or(self.measured)
    }

    /// Starts over (a new connection or format).
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Presentation order indexes of x264's `bframes=3` GOPs in decode order.
    const NO_PYRAMID: [i64; 8] = [0, 4, 1, 2, 3, 8, 5, 6];
    const PYRAMID: [i64; 8] = [0, 4, 2, 1, 3, 8, 6, 5];

    fn measure(order: &[i64]) -> u8 {
        let mut m = DepthMeter::default();
        for (i, p) in order.iter().enumerate() {
            m.observe(*p * 3000, i == 0);
        }
        m.observe(10_000_000, true);
        assert!(m.is_known());
        m.depth()
    }

    #[test]
    fn depth_is_measured_over_the_first_gop() {
        assert_eq!(measure(&[0, 1, 2, 3, 4, 5]), 0);
        assert_eq!(measure(&NO_PYRAMID), 1);
        assert_eq!(measure(&PYRAMID), 2);
        assert_eq!(measure(&[0, 5, 1, 2, 3, 4, 10, 6, 7, 8, 9]), 1);
        assert_eq!(measure(&[0, 8, 4, 2, 1, 3, 6, 5, 7]), 3);
        assert_eq!(measure(&[0, 16, 8, 4, 2, 1, 3, 6, 5, 7]), 4);
    }

    #[test]
    fn the_sps_depth_wins_and_an_unknown_depth_uses_the_most() {
        let mut m = DepthMeter::default();
        m.set_from_sps(2);
        assert!(m.is_known());
        assert_eq!(m.depth(), 2);
        let unknown = DepthMeter::default();
        assert!(!unknown.is_known());
        assert_eq!(unknown.depth(), MAX_DEPTH);
    }
}
