//! Muxes H.264 with B-frames and AAC, demuxes the bytes back with `rbs-mpegts`
//! (ADR-0275), and checks access unit bytes, PTS, DTS and PCR.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use rbs_core::media::{
    BitstreamFormat, Bytes, CodecId, ColorSpace, ContainerId, EncodedPacket, PixelFormat, Size,
    StreamDescriptor, StreamIndex, StreamParams, VideoFormat,
};
use rbs_core::time::Timestamp;
use rbs_core::timing::FrameRate;
use rbs_mpegts::{AccessUnit, Demuxer, Event, StreamKind};
use rbs_mux::conformance::aac_stream;
use rbs_mux::{MuxerConfig, MuxerFactory};
use rbs_mux_mpegts::MpegTsMuxerFactory;

/// The muxer's PTS and DTS lead over its PCR, 0.7 s on the 90 kHz clock.
const MUX_DELAY_90K: i64 = 63_000;
const FRAME_NS: u64 = 33_333_333;
const AAC_NS: u64 = 1024 * 1_000_000_000 / 48_000;
const START_NS: u64 = 10_000_000_000;

/// Master-clock nanoseconds on the 90 kHz clock, as the muxer converts them.
fn ticks(ns: u64) -> i64 {
    (u128::from(ns) * 9 / 100_000) as i64
}

fn annexb_stream() -> StreamDescriptor {
    StreamDescriptor::new(
        CodecId::H264,
        BitstreamFormat::AnnexB,
        Bytes::new(),
        StreamParams::video(
            VideoFormat::new(
                Size::new(320, 240),
                PixelFormat::Nv12,
                ColorSpace::BT709_LIMITED,
            ),
            FrameRate::FPS_30,
        ),
    )
}

/// AUD, then SPS and PPS on keyframes, then one slice that never forms a start code.
fn picture(index: u64, keyframe: bool, size: usize) -> Vec<u8> {
    let mut out = vec![0, 0, 0, 1, 0x09, 0xf0];
    if keyframe {
        out.extend_from_slice(&[
            0, 0, 0, 1, 0x67, 0x64, 0x00, 0x1f, 0xac, 0xd9, 0x40, 0x50, 0x05,
        ]);
        out.extend_from_slice(&[0, 0, 0, 1, 0x68, 0xeb, 0xe3, 0xcb]);
    }
    out.extend_from_slice(&[0, 0, 0, 1, if keyframe { 0x65 } else { 0x41 }]);
    out.extend((0..size).map(|i| ((i as u64 + index) as u8) | 0x80));
    out
}

/// Presentation index of the picture decoded at `n`: I P B B P B B ... with a GOP of
/// 30, as x264 without b-pyramid and two B-frames orders them.
fn presentation_index(n: u64) -> u64 {
    let gop = n / 30 * 30;
    let i = n % 30;
    let pos = match i {
        0 => 0,
        i if i % 3 == 1 => (i + 2).min(29),
        i => i - 1,
    };
    gop + pos
}

struct Sent {
    video: Vec<(i64, i64, bool, Vec<u8>)>,
    audio: Vec<(i64, Vec<u8>)>,
    bytes: Vec<Vec<u8>>,
}

fn mux() -> Sent {
    let config = MuxerConfig::new(ContainerId::MpegTs, vec![annexb_stream(), aac_stream()]);
    let mut muxer = MpegTsMuxerFactory.create(&config).unwrap();
    let mut chunks = Vec::new();
    muxer.begin(&mut chunks).unwrap();
    let mut sent = Sent {
        video: Vec::new(),
        audio: Vec::new(),
        bytes: Vec::new(),
    };
    let mut audio_index = 0u64;
    for n in 0..90u64 {
        // DTS runs two frames behind so PTS >= DTS with reordering.
        let dts_ns = START_NS + n * FRAME_NS;
        let pts_ns = START_NS + (presentation_index(n) + 2) * FRAME_NS;
        let keyframe = n % 30 == 0;
        // The first keyframe is larger than a bounded PES can be.
        let size = if n == 0 {
            70_000
        } else {
            200 + (n as usize * 131) % 3000
        };
        let data = picture(n, keyframe, size);
        let packet = EncodedPacket::new(
            CodecId::H264,
            BitstreamFormat::AnnexB,
            Timestamp::from_nanos(pts_ns),
            Timestamp::from_nanos(dts_ns),
            keyframe,
            Bytes::from(data.clone()),
        )
        .unwrap();
        muxer.write(StreamIndex(0), &packet, &mut chunks).unwrap();
        sent.video.push((
            ticks(pts_ns) + MUX_DELAY_90K,
            ticks(dts_ns) + MUX_DELAY_90K,
            keyframe,
            data,
        ));
        while START_NS + audio_index * AAC_NS <= dts_ns {
            let ns = START_NS + audio_index * AAC_NS;
            let frame: Vec<u8> = (0..150 + audio_index as usize % 50)
                .map(|i| (i as u64 ^ audio_index) as u8)
                .collect();
            let packet = EncodedPacket::new(
                CodecId::Aac,
                BitstreamFormat::Raw,
                Timestamp::from_nanos(ns),
                Timestamp::from_nanos(ns),
                true,
                Bytes::from(frame.clone()),
            )
            .unwrap();
            muxer.write(StreamIndex(1), &packet, &mut chunks).unwrap();
            sent.audio.push((ticks(ns) + MUX_DELAY_90K, frame));
            audio_index += 1;
        }
    }
    muxer.finish(&mut chunks).unwrap();
    sent.bytes = chunks.iter().map(|c| c.data.to_vec()).collect();
    sent
}

#[test]
fn muxed_h264_and_aac_demux_back_unchanged() {
    let sent = mux();
    let mut demuxer = Demuxer::new();
    let mut events = Vec::new();
    for chunk in &sent.bytes {
        demuxer.feed(chunk);
        events.extend(std::iter::from_fn(|| demuxer.poll()));
    }
    demuxer.flush();
    events.extend(std::iter::from_fn(|| demuxer.poll()));

    let mut video: Vec<AccessUnit> = Vec::new();
    let mut audio: Vec<AccessUnit> = Vec::new();
    let mut pcrs = Vec::new();
    let mut programs = 0;
    for event in events {
        match event {
            Event::Program(program) => {
                programs += 1;
                assert_eq!(program.pcr_pid, program.video.unwrap().pid);
            }
            Event::AccessUnit(unit) if unit.kind == StreamKind::H264 => video.push(unit),
            Event::AccessUnit(unit) => audio.push(unit),
            Event::Pcr {
                value,
                discontinuity,
                ..
            } => {
                assert!(!discontinuity);
                pcrs.push(value);
            }
            Event::Discontinuity { .. } => panic!("no discontinuity"),
        }
    }
    assert_eq!(programs, 1);

    assert_eq!(video.len(), sent.video.len());
    for (unit, (pts, dts, keyframe, data)) in video.iter().zip(&sent.video) {
        assert_eq!(unit.pts, Some(*pts));
        assert_eq!(unit.dts, Some(*dts));
        assert_eq!(unit.keyframe, *keyframe);
        assert_eq!(&unit.data, data);
        assert!(!unit.loss);
    }
    assert_eq!(audio.len(), sent.audio.len());
    for (unit, (pts, frame)) in audio.iter().zip(&sent.audio) {
        assert_eq!(unit.pts, Some(*pts));
        assert_eq!(unit.dts, Some(*pts));
        assert_eq!(unit.payload(), &frame[..]);
        let header = unit.adts.unwrap();
        assert_eq!((header.sample_rate, header.channel_config), (48_000, 2));
    }

    // The PCR rides on video at each picture's DTS, 0.7 s behind it, and only rises.
    assert!(pcrs.windows(2).all(|w| w[1] >= w[0]));
    for (_, dts, _, _) in &sent.video {
        assert!(
            pcrs.contains(&((dts - MUX_DELAY_90K) * 300)),
            "PCR for {dts}"
        );
    }
    let c = demuxer.counters();
    assert_eq!(
        (
            c.continuity_errors,
            c.pes_errors,
            c.section_errors,
            c.adts_errors,
            c.sync_losses
        ),
        (0, 0, 0, 0, 0)
    );
}
