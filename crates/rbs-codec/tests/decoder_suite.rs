//! Checks the live decoder suite: a correct fake decoder passes, and one that breaks an
//! invariant fails with the right case.
#![allow(clippy::expect_used)]

use std::collections::VecDeque;

use rbs_codec::conformance::{self, DecodeClip};
use rbs_codec::{
    AfterDecodeError, CreateError, DecoderStats, VideoDecodeError, VideoDecoder,
    VideoDecoderConfig, VideoDecoderFactory,
};
use rbs_codec::{caps, h264};
use rbs_core::capability::{CapabilitySet, CapabilityValue};
use rbs_core::media::{
    BitstreamFormat, Bytes, CodecId, ColorSpace, EncodedPacket, PixelFormat, PlaneLayout, Size,
    SystemFrame, VideoFormat, VideoFrame,
};
use rbs_core::registry::{AdapterFactory, AdapterId, ProbeError};
use rbs_core::time::Timestamp;

const SIZE: Size = Size::new(64, 48);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Fault {
    None,
    DecodesBeforeKeyframe,
    WrongPts,
    IgnoresMaxSize,
    RoundsPtsTo100ns,
    FlushKeepsSession,
    ResetDoesNotGate,
    AcceptsForeignCodec,
    /// Holds every picture until `flush` and hands them out in presentation order.
    PresentationOrder,
    /// Drops the picture of the fourth packet after each keyframe.
    DropsAPicture,
    /// Gates after a decode error although the session asked to keep decoding.
    GatesAfterError,
    /// Never reports an error on a damaged unit (conceals, as some platforms do).
    Conceals,
}

/// The fake's stand-in for a platform decode error: a slice the suite damaged ends in
/// `0xFF` bytes (`conformance::damaged`).
fn is_damaged(data: &[u8]) -> bool {
    data.len() > 8 && data[data.len() - 8..].iter().all(|&b| b == 0xFF)
}

struct FakeFactory(Fault);

impl AdapterFactory for FakeFactory {
    fn id(&self) -> AdapterId {
        AdapterId::new("test.codec.fake-decoder")
    }
    fn display_name(&self) -> &str {
        "fake video decoder"
    }
    fn probe(&self) -> Result<CapabilitySet, ProbeError> {
        Ok(CapabilitySet::new().with(
            caps::VIDEO_DECODE,
            CapabilityValue::Set(vec!["h264".into()]),
        ))
    }
}

impl VideoDecoderFactory for FakeFactory {
    fn create(&self, config: &VideoDecoderConfig) -> Result<Box<dyn VideoDecoder>, CreateError> {
        Ok(Box::new(Fake {
            fault: self.0,
            keep_decoding: config.after_error == AfterDecodeError::KeepDecoding,
            max: config.max_size,
            have_key: false,
            size: None,
            since_key: 0,
            pictures: 0,
            queue: VecDeque::new(),
        }))
    }
}

struct Fake {
    fault: Fault,
    keep_decoding: bool,
    max: Size,
    have_key: bool,
    /// The stream's picture size, once a keyframe gave one.
    size: Option<Size>,
    since_key: u32,
    pictures: u64,
    queue: VecDeque<VideoFrame>,
}

impl VideoDecoder for Fake {
    fn output_format(&self) -> Option<VideoFormat> {
        self.size
            .map(|size| VideoFormat::new(size, PixelFormat::Nv12, ColorSpace::BT709_LIMITED))
    }
    fn submit(&mut self, p: &EncodedPacket) -> Result<(), VideoDecodeError> {
        if p.codec() != CodecId::H264 && self.fault != Fault::AcceptsForeignCodec {
            return Err(VideoDecodeError::InvalidInput("codec".into()));
        }
        if p.keyframe() {
            // A real H.264 keyframe (the suite's B-frame clip) gives its size in the
            // SPS; the fake bitstream gives width and height as two big-endian u16.
            let d = p.data();
            let sps = h264::nal_units(d)
                .find(|n| h264::nal_type(n) == Some(h264::NAL_SPS))
                .and_then(|n| h264::parse_sps(n).ok());
            let (w, h) = match sps {
                Some(sps) => (sps.size.width, sps.size.height),
                None if d.len() < 4 => {
                    return Err(VideoDecodeError::InvalidInput("short".into()));
                }
                None => (
                    u32::from(d[0]) << 8 | u32::from(d[1]),
                    u32::from(d[2]) << 8 | u32::from(d[3]),
                ),
            };
            if self.fault != Fault::IgnoresMaxSize && (w > self.max.width || h > self.max.height) {
                return Err(VideoDecodeError::InvalidInput("too large".into()));
            }
            self.have_key = true;
            self.since_key = 0;
            self.size = Some(if sps.is_some() { Size::new(w, h) } else { SIZE });
        } else if !self.have_key && self.fault != Fault::DecodesBeforeKeyframe {
            return Err(VideoDecodeError::NeedKeyframe);
        } else if is_damaged(p.data()) && self.fault != Fault::Conceals {
            if !self.keep_decoding || self.fault == Fault::GatesAfterError {
                self.have_key = false;
            }
            return Err(VideoDecodeError::Failed {
                reason: "damaged slice".into(),
                recoverable: true,
            });
        }
        self.since_key += 1;
        if self.fault == Fault::DropsAPicture && self.since_key == 4 {
            return Ok(());
        }
        let size = self.size.unwrap_or(SIZE);
        let (w, h) = (size.width as usize, size.height as usize);
        let format = VideoFormat::new(size, PixelFormat::Nv12, ColorSpace::BT709_LIMITED);
        let data = Bytes::from(vec![0u8; w * h * 3 / 2]);
        let frame = SystemFrame::new(
            format,
            data,
            &[
                PlaneLayout {
                    offset: 0,
                    stride: w,
                },
                PlaneLayout {
                    offset: w * h,
                    stride: w,
                },
            ],
        )
        .expect("valid fake frame");
        let pts = match self.fault {
            Fault::WrongPts => Timestamp::from_nanos(p.pts().as_nanos() + 1),
            Fault::RoundsPtsTo100ns => Timestamp::from_nanos(p.pts().as_nanos() / 100 * 100),
            _ => p.pts(),
        };
        self.pictures += 1;
        self.queue.push_back(VideoFrame::system(pts, frame, None));
        Ok(())
    }
    fn drain(&mut self, out: &mut Vec<VideoFrame>) -> Result<(), VideoDecodeError> {
        if self.fault != Fault::PresentationOrder {
            out.extend(self.queue.drain(..));
        }
        Ok(())
    }
    fn stats(&self) -> DecoderStats {
        let mut s = DecoderStats::default();
        s.pictures = self.pictures;
        s.need_keyframe = !self.have_key;
        s
    }
    fn reset(&mut self) -> Result<(), VideoDecodeError> {
        self.queue.clear();
        self.have_key = self.fault == Fault::ResetDoesNotGate && self.have_key;
        Ok(())
    }
    fn flush(&mut self, out: &mut Vec<VideoFrame>) -> Result<(), VideoDecodeError> {
        if self.fault == Fault::PresentationOrder {
            self.queue
                .make_contiguous()
                .sort_by_key(VideoFrame::timestamp);
        }
        out.extend(self.queue.drain(..));
        if self.fault != Fault::FlushKeepsSession {
            self.have_key = false;
        }
        Ok(())
    }
}

fn clip() -> DecodeClip {
    let packets = (0..5u64)
        .map(|i| {
            let data = if i == 0 {
                Bytes::from_static(&[0, 64, 0, 48])
            } else {
                Bytes::from_static(&[9, 9, 9, 9])
            };
            let t = Timestamp::from_nanos(11_111_111 * (i + 1) + 7);
            EncodedPacket::new(CodecId::H264, BitstreamFormat::AnnexB, t, t, i == 0, data)
                .expect("packet")
        })
        .collect();
    DecodeClip {
        codec: CodecId::H264,
        packets,
        size: SIZE,
        lookahead: 0,
    }
}

fn failed(report: &rbs_core::conformance::Report) -> Vec<String> {
    report.failures().map(|c| c.name.clone()).collect()
}

#[test]
fn a_correct_decoder_passes() {
    let report = conformance::video_decoder(&FakeFactory(Fault::None), &clip());
    report.assert_passed();
    report.assert_ran(&[
        "delta-before-keyframe",
        "decode-clip",
        "stats",
        "output-format",
        "max-surfaces",
        "hostile-input",
        "decode-after-hostile-input",
        "no-lookahead",
        "flush-gates-and-second-flush-empty",
        "reset-then-keyframe",
        "foreign-codec",
        "max-size",
        "decode-order-stamps",
        "keeps-decoding-after-damage",
    ]);
}

#[test]
fn a_decoder_that_gates_after_an_error_fails_keeps_decoding() {
    assert_fails(Fault::GatesAfterError, "keeps-decoding-after-damage");
}

#[test]
fn a_decoder_that_conceals_skips_keeps_decoding() {
    let r = conformance::video_decoder(&FakeFactory(Fault::Conceals), &clip());
    r.assert_passed();
    assert!(
        r.skipped().any(|c| c.name == "keeps-decoding-after-damage"),
        "{r:?}"
    );
}

#[test]
fn the_damaged_unit_keeps_its_slice_header() {
    let clip = conformance::b_frame_clip();
    let unit = &clip.packets[conformance::DAMAGED_UNIT];
    let bad = conformance::damaged(unit).expect("the unit is long enough to damage");
    assert_eq!(bad.data().len(), unit.data().len());
    assert!(is_damaged(bad.data()));
    let nals = h264::nal_units(bad.data()).count();
    assert_eq!(nals, h264::nal_units(unit.data()).count());
    let last = h264::nal_units(bad.data()).last().expect("a NAL unit");
    let kept = h264::nal_units(unit.data()).last().expect("a NAL unit");
    assert_eq!(
        last[..conformance::DAMAGE_FROM],
        kept[..conformance::DAMAGE_FROM]
    );
}

#[test]
fn the_b_frame_clip_is_in_decode_order_with_every_stamp() {
    let clip = conformance::b_frame_clip();
    assert_eq!(clip.packets.len(), 12);
    assert!(clip.packets[0].keyframe());
    assert!(clip.packets[1..].iter().all(|p| !p.keyframe()));
    assert!(clip.packets.iter().all(|p| p.dts() <= p.pts()));
    assert!(clip.packets.windows(2).all(|w| w[0].dts() < w[1].dts()));
    // Not in presentation order, and every stamp once.
    let mut pts: Vec<Timestamp> = clip.packets.iter().map(EncodedPacket::pts).collect();
    assert!(pts.windows(2).any(|w| w[0] > w[1]));
    pts.sort();
    pts.dedup();
    assert_eq!(pts.len(), 12);
    let sps = h264::nal_units(clip.packets[0].data())
        .find(|n| h264::nal_type(n) == Some(h264::NAL_SPS))
        .and_then(|n| h264::parse_sps(n).ok())
        .expect("the keyframe carries an SPS");
    assert_eq!(sps.size, clip.size);
    let r = sps.restriction.expect("x264 states its reordering");
    assert_eq!(r.max_num_reorder_frames, 2);
}

#[test]
fn a_decoder_that_reorders_fails_decode_order_stamps() {
    assert_fails(Fault::PresentationOrder, "decode-order-stamps");
}

#[test]
fn a_decoder_that_drops_a_picture_fails_decode_order_stamps() {
    assert_fails(Fault::DropsAPicture, "decode-order-stamps");
}

#[test]
fn decoding_before_a_keyframe_fails() {
    let r = conformance::video_decoder(&FakeFactory(Fault::DecodesBeforeKeyframe), &clip());
    assert!(failed(&r).contains(&"delta-before-keyframe".to_string()));
}

#[test]
fn a_changed_timestamp_fails() {
    let r = conformance::video_decoder(&FakeFactory(Fault::WrongPts), &clip());
    assert!(failed(&r).contains(&"decode-clip".to_string()));
}

#[test]
fn ignoring_max_size_fails() {
    let r = conformance::video_decoder(&FakeFactory(Fault::IgnoresMaxSize), &clip());
    assert!(failed(&r).contains(&"max-size".to_string()));
}

fn assert_fails(fault: Fault, case: &str) {
    let r = conformance::video_decoder(&FakeFactory(fault), &clip());
    assert!(
        failed(&r).contains(&case.to_string()),
        "{case}: {:?}",
        failed(&r)
    );
}

#[test]
fn rounding_the_timestamp_to_100ns_fails() {
    assert_fails(Fault::RoundsPtsTo100ns, "decode-clip");
}

#[test]
fn a_flush_that_keeps_the_session_open_fails() {
    assert_fails(
        Fault::FlushKeepsSession,
        "flush-gates-and-second-flush-empty",
    );
}

#[test]
fn a_reset_that_does_not_gate_fails() {
    assert_fails(Fault::ResetDoesNotGate, "reset-then-keyframe");
}

#[test]
fn accepting_a_foreign_codec_fails() {
    assert_fails(Fault::AcceptsForeignCodec, "foreign-codec");
}
