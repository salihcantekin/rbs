//! Conformance tests for [`NdiWorker`] using a fake [`NdiFeed`] and an injected clock
//! (ADR-0229 Consequences; spec `ndi-source.md`).

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use rbs_core::media::{ColorSpace, PixelFormat, VideoFrame};
use rbs_core::time::Timestamp;

use super::feed::{NdiFeed, NdiLinkStatus, NdiPictureFrame, NdiSoundBlock};
use super::timing::{MAX_CONSECUTIVE_OUTLIERS, UNDEFINED_TIMESTAMP};
use super::worker::{NdiSink, NdiWorker, NdiWorkerFlags, PICTURE_REST_AFTER};

const MS: u64 = 1_000_000;

fn t(ms: u64) -> Timestamp {
    Timestamp::from_nanos(ms * MS)
}

#[derive(Default)]
struct FakeFeed {
    pictures: VecDeque<NdiPictureFrame>,
    sound: VecDeque<NdiSoundBlock>,
    video_enabled_calls: Vec<bool>,
    restarts: u32,
    lost: bool,
}

impl NdiFeed for FakeFeed {
    fn poll_picture(&mut self) -> Option<NdiPictureFrame> {
        self.pictures.pop_front()
    }
    fn poll_sound(&mut self) -> Option<NdiSoundBlock> {
        self.sound.pop_front()
    }
    fn set_video_enabled(&mut self, video: bool) {
        self.video_enabled_calls.push(video);
    }
    fn request_restart(&mut self) {
        self.restarts += 1;
    }
    fn is_lost(&self) -> bool {
        self.lost
    }
    fn link_status(&self) -> NdiLinkStatus {
        NdiLinkStatus {
            connected: !self.lost,
            hx: true,
            fps: 60.0,
            bit_rate: 8_000_000,
            dropped: 0,
            reason: self.lost.then(|| "ndi_helper_stopped".into()),
        }
    }
}

#[derive(Default)]
struct FakeSink {
    pictures: Vec<Timestamp>,
    sound_blocks: Vec<(Timestamp, u32, u16)>,
    blanks: u32,
    sound_restarts: u32,
}

impl NdiSink for FakeSink {
    fn picture(&mut self, frame: VideoFrame) {
        self.pictures.push(frame.timestamp());
    }
    fn blank(&mut self) {
        self.blanks += 1;
    }
    fn sound(&mut self, at: Timestamp, _samples: &[f32], sample_rate: u32, channels: u16) {
        self.sound_blocks.push((at, sample_rate, channels));
    }
    fn sound_restart(&mut self) {
        self.sound_restarts += 1;
    }
}

fn make_pic(seq: u64, ts_ms: i64, w: u32, h: u32) -> NdiPictureFrame {
    NdiPictureFrame {
        seq,
        timestamp_ns: if ts_ms == UNDEFINED_TIMESTAMP {
            UNDEFINED_TIMESTAMP
        } else {
            ts_ms * (MS as i64)
        },
        width: w,
        height: h,
        stride: w,
        format: PixelFormat::Nv12,
        color_space: ColorSpace::BT709_LIMITED,
        aspect_num: 16,
        aspect_den: 9,
        data: vec![0x80; (w * h * 3 / 2) as usize],
    }
}

fn make_sound(seq: u64, ts_ms: i64, rate: u32, ch: u16) -> NdiSoundBlock {
    NdiSoundBlock {
        seq,
        timestamp_ns: ts_ms * (MS as i64),
        sample_rate: rate,
        channels: ch,
        frames: 480,
        samples: vec![0.1; 480 * usize::from(ch)],
    }
}

#[test]
fn hidden_source_switches_to_audio_only_after_two_seconds_while_sound_stays_continuous() {
    let flags = Arc::new(NdiWorkerFlags::new(true, 100, true));
    let mut w = NdiWorker::new(FakeFeed::default(), FakeSink::default(), Arc::clone(&flags));

    // Shown at t=0: feed one picture and one sound block.
    w.feed_mut().pictures.push_back(make_pic(1, 0, 16, 16));
    w.feed_mut().sound.push_back(make_sound(1, 0, 48_000, 2));
    w.turn(t(0));
    w.turn(t(100));
    assert_eq!(w.sink_mut().pictures.len(), 1);
    assert_eq!(w.sink_mut().sound_blocks.len(), 1);

    // Hide the source at t=200 ms, while sound keeps arriving continuously every 500 ms.
    flags.shown.store(false, Ordering::Release);
    w.turn(t(200));
    assert!(w.feed_mut().video_enabled_calls.is_empty());

    let mut seq = 2_u64;
    for ms in [500_u64, 1000, 1500, 2000] {
        w.feed_mut()
            .sound
            .push_back(make_sound(seq, ms as i64, 48_000, 2));
        seq += 1;
        w.turn(t(ms));
    }
    // Still under 2 s hysteresis at t=2100 ms.
    w.turn(t(2100));
    assert!(w.feed_mut().video_enabled_calls.is_empty());

    // At 200 ms + PICTURE_REST_AFTER (2200 ms): switches to audio-only.
    let rest_ms = 200 + PICTURE_REST_AFTER.as_millis() as u64;
    w.turn(t(rest_ms));
    assert_eq!(w.feed_mut().video_enabled_calls, vec![false]);
    assert!(w.status().video_resting);

    // Sound continues uninterrupted across the switch (no sound_restart).
    let before_sound = w.sink_mut().sound_blocks.len();
    w.feed_mut()
        .sound
        .push_back(make_sound(seq, (rest_ms + 10) as i64, 48_000, 2));
    w.turn(t(rest_ms + 10));
    w.turn(t(rest_ms + 120));
    assert_eq!(w.sink_mut().sound_blocks.len(), before_sound + 1);
    assert_eq!(w.sink_mut().sound_restarts, 0);

    // Showing again restores video immediately.
    flags.shown.store(true, Ordering::Release);
    w.turn(t(rest_ms + 130));
    assert_eq!(w.feed_mut().video_enabled_calls, vec![false, true]);
    assert!(!w.status().video_resting);
}

#[test]
fn helper_loss_blanks_picture_and_silences_sound_once() {
    let flags = Arc::new(NdiWorkerFlags::new(true, 100, true));
    let mut w = NdiWorker::new(FakeFeed::default(), FakeSink::default(), flags);
    w.feed_mut().lost = true;
    w.turn(t(100));
    w.turn(t(110));
    assert_eq!(w.sink_mut().blanks, 1);
    assert_eq!(w.sink_mut().sound_restarts, 1);
}

#[test]
fn fifty_outliers_restart_receiver_and_sample_rate_change_resets_sound() {
    let flags = Arc::new(NdiWorkerFlags::new(true, 100, true));
    let mut w = NdiWorker::new(FakeFeed::default(), FakeSink::default(), flags);
    // Establish initial sender timestamp at 1000 ms.
    w.feed_mut().pictures.push_back(make_pic(1, 1000, 16, 16));
    w.turn(t(1000));
    // Push 50 far-forward outliers (>1 s jump).
    for i in 0..MAX_CONSECUTIVE_OUTLIERS {
        w.feed_mut()
            .pictures
            .push_back(make_pic(u64::from(i) + 2, 10_000 + i64::from(i), 16, 16));
    }
    w.turn(t(1010));
    assert_eq!(w.feed_mut().restarts, 1);
    assert_eq!(w.status().counts.restarts, 1);

    // Mid-stream audio sample-rate change resets sound and counts it.
    w.feed_mut().sound.push_back(make_sound(1, 1020, 48_000, 2));
    w.turn(t(1020));
    w.feed_mut().sound.push_back(make_sound(2, 1030, 44_100, 2));
    w.turn(t(1030));
    assert_eq!(w.sink_mut().sound_restarts, 1);
    assert_eq!(w.status().counts.sound_format_changes, 1);
}

#[test]
fn undefined_timestamp_falls_back_to_arrival_and_flags_status() {
    let flags = Arc::new(NdiWorkerFlags::new(true, 100, true));
    let mut w = NdiWorker::new(FakeFeed::default(), FakeSink::default(), flags);
    w.feed_mut()
        .pictures
        .push_back(make_pic(1, UNDEFINED_TIMESTAMP, 16, 16));
    w.turn(t(500));
    assert!(w.status().arrival_fallback);
    w.turn(t(600));
    assert_eq!(w.sink_mut().pictures, vec![t(600)]);
}
