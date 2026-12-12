//! A guest worker fed frames of any track, bytes, RTP times, capture times and
//! arrival times, shown and hidden at random (spec `guest-source.md`, Tests: "a
//! worker turn fed random frames and times"). The decoders are fakes, so this checks
//! the worker's own logic: the rate limit, the time checks, the clock map, the jitter
//! buffers and the decode scheduling. None may panic or hang; the time it moves is
//! bounded by the input.

#![no_main]

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use libfuzzer_sys::fuzz_target;
use rbs_codec::{
    AudioDecoder, DecodeError, DecoderStats, VideoDecodeError, VideoDecoder, VideoDecoderConfig,
};
use rbs_core::media::{
    AudioFormat, Bytes, ColorSpace, EncodedPacket, PixelFormat, PlaneLayout, Size, SystemFrame,
    VideoFormat, VideoFrame,
};
use rbs_core::time::{Clock, TestClock, Timestamp};
use rbs_peer::{Dropped, FrameTrack, PeerReceiver, ReceivedFrame};
use rbs_sources::guest::{GuestSink, GuestWorker, MakeVideoDecoder, WorkerSettings};

struct Rx(Arc<Mutex<VecDeque<ReceivedFrame>>>);

impl PeerReceiver for Rx {
    fn poll(&mut self) -> Option<ReceivedFrame> {
        self.0.lock().ok()?.pop_front()
    }
    fn request_keyframe(&self) {}
    fn confirmed(&self) -> bool {
        true
    }
    fn ended(&self) -> bool {
        false
    }
    fn dropped(&self) -> Dropped {
        Dropped::new(0, 0)
    }
}

struct Sink;

impl GuestSink for Sink {
    fn picture(&mut self, _: VideoFrame) {}
    fn sound(&mut self, _: Timestamp, _: &[f32], _: u16) {}
    fn sound_restart(&mut self) {}
}

/// Gives one small picture per packet it was handed.
struct Video {
    pending: Vec<Timestamp>,
    bytes: Bytes,
}

impl VideoDecoder for Video {
    fn output_format(&self) -> Option<VideoFormat> {
        None
    }
    fn submit(&mut self, packet: &EncodedPacket) -> Result<(), VideoDecodeError> {
        if self.pending.len() >= 8 {
            return Err(VideoDecodeError::Busy);
        }
        self.pending.push(packet.pts());
        Ok(())
    }
    fn drain(&mut self, out: &mut Vec<VideoFrame>) -> Result<(), VideoDecodeError> {
        let format = VideoFormat::new(
            Size::new(2, 2),
            PixelFormat::Nv12,
            ColorSpace::BT709_LIMITED,
        );
        let planes = [
            PlaneLayout {
                offset: 0,
                stride: 2,
            },
            PlaneLayout {
                offset: 4,
                stride: 2,
            },
        ];
        for pts in self.pending.drain(..) {
            if let Ok(frame) = SystemFrame::new(format, self.bytes.clone(), &planes) {
                out.push(VideoFrame::system(pts, frame, None));
            }
        }
        Ok(())
    }
    fn reset(&mut self) -> Result<(), VideoDecodeError> {
        self.pending.clear();
        Ok(())
    }
    fn flush(&mut self, out: &mut Vec<VideoFrame>) -> Result<(), VideoDecodeError> {
        self.drain(out)
    }
    fn stats(&self) -> DecoderStats {
        DecoderStats::default()
    }
}

struct Audio;

impl AudioDecoder for Audio {
    fn format(&self) -> AudioFormat {
        AudioFormat::STEREO_48K
    }
    fn max_frames(&self) -> usize {
        5760
    }
    fn decode(&mut self, _: &EncodedPacket, out: &mut Vec<f32>) -> Result<usize, DecodeError> {
        out.clear();
        out.resize(960 * 2, 0.0);
        Ok(960)
    }
    fn conceal(&mut self, frames: usize, out: &mut Vec<f32>) -> Result<usize, DecodeError> {
        let frames = frames.min(5760);
        out.clear();
        out.resize(frames * 2, 0.0);
        Ok(frames)
    }
    fn reset(&mut self) {}
}

/// Reads the input as frames: a flags byte, an arrival step (ms), an RTP step, a
/// capture step (ms) and a payload length, then the payload.
struct Input<'a>(&'a [u8]);

impl Input<'_> {
    fn byte(&mut self) -> Option<u8> {
        let (b, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(*b)
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes([self.byte()?, self.byte()?]))
    }
    fn bytes(&mut self, n: usize) -> &[u8] {
        let n = n.min(self.0.len());
        let (b, rest) = self.0.split_at(n);
        self.0 = rest;
        b
    }
}

fuzz_target!(|data: &[u8]| {
    let clock = Arc::new(TestClock::new());
    clock.set(Timestamp::from_nanos(5_000_000_000));
    let wire = Arc::new(Mutex::new(VecDeque::new()));
    let bytes = Bytes::from(vec![0u8; 6]);
    let make: MakeVideoDecoder = Box::new(move |_: &VideoDecoderConfig| {
        Ok(Box::new(Video {
            pending: Vec::new(),
            bytes: bytes.clone(),
        }) as Box<dyn VideoDecoder>)
    });
    let mut worker = GuestWorker::new(
        Box::new(Rx(Arc::clone(&wire))),
        Box::new(Sink),
        Arc::clone(&clock) as Arc<dyn Clock>,
        make,
        Box::new(Audio),
        WorkerSettings {
            target: Some(std::time::Duration::from_millis(150)),
        },
    );
    let mut input = Input(data);
    let (mut rtp, mut capture) = (0u64, 1_000_000_000_000u64);
    for _ in 0..4096 {
        let Some(flags) = input.byte() else { break };
        let (Some(step), Some(rtp_step), Some(capture_step), Some(len)) =
            (input.u16(), input.u16(), input.u16(), input.u16())
        else {
            break;
        };
        rtp = rtp.wrapping_add(u64::from(rtp_step));
        capture = if flags & 0x40 != 0 {
            capture.saturating_sub(u64::from(capture_step) * 1_000_000)
        } else {
            capture.saturating_add(u64::from(capture_step) * 1_000_000)
        };
        let track = if flags & 1 == 0 {
            FrameTrack::Video
        } else {
            FrameTrack::Audio
        };
        let payload: Arc<[u8]> = Arc::from(input.bytes(usize::from(len)));
        let frame = ReceivedFrame::new(
            track,
            payload,
            rtp,
            (flags & 8 != 0).then_some(capture),
            flags & 2 != 0,
            flags & 4 == 0,
        );
        if let Ok(mut w) = wire.lock() {
            w.push_back(frame);
        }
        let now = clock.now() + std::time::Duration::from_millis(u64::from(step));
        clock.set(now);
        worker.set_shown(flags & 0x10 == 0, now);
        if worker.turn(now).is_none() {
            break;
        }
    }
});
