//! The return picture's way from the playback thread to the guest's Host view (ADR-0206
//! decision 9). The playback thread owns the pairing's return receiver; while a Host
//! view is open it hands each picture frame to a [`PictureTee`], and the Host view's
//! guest picture worker reads them through a [`TeeReceiver`] as from any receiver.
//! Closed, the playback thread drops picture frames after one atomic load (P13).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use rbs_peer::{Dropped, PeerReceiver, ReceivedFrame};

/// Frames kept for the reader at most (about two seconds at 30 fps); the oldest goes
/// first when the reader falls behind.
const KEEP: usize = 60;

/// Picture frames between the playback thread and a Host view.
#[derive(Debug, Default)]
pub struct PictureTee {
    /// A reader is attached.
    open: AtomicBool,
    frames: Mutex<VecDeque<ReceivedFrame>>,
    /// The reader asked for a keyframe; the playback thread passes it on.
    want_key: AtomicBool,
    confirmed: AtomicBool,
    ended: AtomicBool,
    /// Frames dropped because the reader fell behind, and their bytes.
    dropped: AtomicU64,
    dropped_bytes: AtomicU64,
}

impl PictureTee {
    /// A tee with no reader.
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Playback thread: keeps `frame` for the reader, if one is attached.
    pub fn offer(&self, frame: ReceivedFrame) {
        if !self.open.load(Ordering::Acquire) {
            return;
        }
        let Ok(mut q) = self.frames.lock() else {
            return;
        };
        if q.len() >= KEEP
            && let Some(old) = q.pop_front()
        {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            self.dropped_bytes
                .fetch_add(old.data.len() as u64, Ordering::Relaxed);
        }
        q.push_back(frame);
    }

    /// Playback thread, once a turn: the receiver's state, and whether the reader
    /// wants a keyframe (taken).
    pub fn sync(&self, confirmed: bool, ended: bool) -> bool {
        self.confirmed.store(confirmed, Ordering::Release);
        self.ended.store(ended, Ordering::Release);
        self.want_key.swap(false, Ordering::AcqRel)
    }

    /// True while a reader is attached.
    pub fn is_open(&self) -> bool {
        self.open.load(Ordering::Acquire)
    }

    /// Attaches a reader: it gets the frames from now on, starting at a keyframe the
    /// host is asked for. One reader at a time; a second one replaces the first.
    pub fn reader(self: &Arc<Self>) -> TeeReceiver {
        if let Ok(mut q) = self.frames.lock() {
            q.clear();
        }
        self.want_key.store(true, Ordering::Release);
        self.open.store(true, Ordering::Release);
        TeeReceiver {
            tee: Arc::clone(self),
        }
    }

    fn close(&self) {
        self.open.store(false, Ordering::Release);
        if let Ok(mut q) = self.frames.lock() {
            q.clear();
        }
    }
}

/// The Host view's side of a [`PictureTee`]: a receiver of the return's picture frames.
/// Dropping it detaches the reader.
#[derive(Debug)]
pub struct TeeReceiver {
    tee: Arc<PictureTee>,
}

impl PeerReceiver for TeeReceiver {
    fn poll(&mut self) -> Option<ReceivedFrame> {
        self.tee.frames.lock().ok()?.pop_front()
    }

    fn request_keyframe(&self) {
        self.tee.want_key.store(true, Ordering::Release);
    }

    fn confirmed(&self) -> bool {
        self.tee.confirmed.load(Ordering::Acquire)
    }

    fn ended(&self) -> bool {
        self.tee.ended.load(Ordering::Acquire)
    }

    fn dropped(&self) -> Dropped {
        Dropped::new(
            self.tee.dropped.load(Ordering::Relaxed),
            self.tee.dropped_bytes.load(Ordering::Relaxed),
        )
    }
}

impl Drop for TeeReceiver {
    fn drop(&mut self) {
        self.tee.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbs_peer::FrameTrack;

    fn frame(n: u8) -> ReceivedFrame {
        ReceivedFrame::new(
            FrameTrack::Video,
            Arc::from(vec![n; 4]),
            u64::from(n),
            None,
            n == 0,
            true,
        )
    }

    #[test]
    fn nothing_is_kept_until_a_reader_attaches_and_it_starts_at_a_keyframe() {
        let tee = PictureTee::new();
        tee.offer(frame(1));
        assert!(!tee.sync(true, false), "no reader, no keyframe asked");
        let mut r = tee.reader();
        assert!(r.poll().is_none(), "frames before the reader are gone");
        assert!(
            tee.sync(true, false),
            "the host is asked for a keyframe once"
        );
        assert!(!tee.sync(true, false));
        assert!(r.confirmed() && !r.ended());
        tee.offer(frame(0));
        tee.offer(frame(2));
        assert_eq!(r.poll().map(|f| f.rtp_time), Some(0));
        assert_eq!(r.poll().map(|f| f.rtp_time), Some(2));
        r.request_keyframe();
        assert!(tee.sync(false, true));
        assert!(!r.confirmed() && r.ended());
    }

    #[test]
    fn a_slow_reader_loses_the_oldest_frames_and_counts_them() {
        let tee = PictureTee::new();
        let mut r = tee.reader();
        for n in 0..(KEEP as u8 + 3) {
            tee.offer(frame(n));
        }
        assert_eq!(r.dropped(), Dropped::new(3, 12));
        assert_eq!(r.poll().map(|f| f.rtp_time), Some(3));
    }

    #[test]
    fn dropping_the_reader_closes_the_tee_and_empties_it() {
        let tee = PictureTee::new();
        let r = tee.reader();
        tee.offer(frame(0));
        drop(r);
        assert!(!tee.is_open());
        tee.offer(frame(1));
        let mut again = tee.reader();
        assert!(again.poll().is_none());
    }
}
