//! Behaviour on real NVENC hardware beyond the conformance suite: the bitstream is
//! Annex B with parameter sets in the extradata and on every IDR, a 10-bit HEVC
//! session takes P010, and dropping a session with frames in flight is clean.
//!
//! Skips without NVENC; `RBS_REQUIRE_NVENC=1` makes skipping the H.264 tests fail.

#![cfg(all(
    any(target_os = "windows", target_os = "linux"),
    target_pointer_width = "64"
))]
#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use rbs_codec::conformance::{FrameSource, SystemFrameSource};
use rbs_codec::{
    EncodeError, EncoderTuning, KeyframeInterval, RateControl, VideoEncoder, VideoEncoderConfig,
};
use rbs_codec_nvenc::{FRAMES_IN_FLIGHT, NvencFactory};
use rbs_core::capability::CapabilityValue;
use rbs_core::media::{
    BitstreamFormat, Bytes, CodecId, ColorSpace, EncodedPacket, MemoryKind, PixelFormat,
    PlaneLayout, Size, SystemFrame, VideoFormat, VideoFrame,
};
use rbs_core::registry::AdapterFactory;
use rbs_core::time::Timestamp;
use rbs_core::timing::{Cadence, FrameRate};
use rbs_media_format::nal;

fn encodes(codec: &str) -> bool {
    let caps = NvencFactory::new().probe().unwrap();
    let found = matches!(
        caps.get(&rbs_codec::caps::VIDEO_ENCODE),
        Some(CapabilityValue::Set(s)) if s.iter().any(|c| c == codec)
    );
    // `RBS_REQUIRE_NVENC=1` makes only H.264 mandatory (as in the conformance suite's core
    // cases): boards without an HEVC encoder skip the HEVC tests.
    if !found {
        assert!(
            codec != "h264" || !std::env::var("RBS_REQUIRE_NVENC").is_ok_and(|v| v == "1"),
            "RBS_REQUIRE_NVENC=1 but NVENC does not encode {codec}"
        );
        eprintln!("no NVENC {codec} encoder; skipped");
    }
    found
}

fn config(codec: CodecId, pixel_format: PixelFormat) -> VideoEncoderConfig {
    VideoEncoderConfig::new(
        codec,
        VideoFormat::new(
            Size::new(1280, 720),
            pixel_format,
            ColorSpace::BT709_LIMITED,
        ),
        FrameRate::FPS_60,
        MemoryKind::System,
        RateControl::Cbr {
            bitrate_bps: 4_000_000,
        },
    )
    .with_keyframe_interval(KeyframeInterval::Frames(30))
}

fn encode(session: &mut dyn VideoEncoder, format: &VideoFormat, frames: u64) -> Vec<EncodedPacket> {
    let mut source = SystemFrameSource::new();
    let cadence = Cadence::frames(Timestamp::from_nanos(1_000_000_000), FrameRate::FPS_60);
    let mut packets = Vec::new();
    for i in 0..frames {
        let frame = source.frame(format, i, cadence.time_of(i)).unwrap();
        match session.submit(&frame) {
            Err(EncodeError::Busy) => {
                session.drain(&mut packets).unwrap();
                session.submit(&frame).unwrap();
            }
            other => other.unwrap(),
        }
        session.drain(&mut packets).unwrap();
    }
    session.flush(&mut packets).unwrap();
    packets
}

#[test]
fn h264_is_annex_b_with_parameter_sets() {
    if !encodes("h264") {
        return;
    }
    let config = config(CodecId::H264, PixelFormat::Nv12);
    let mut session = NvencFactory::new().create_session(&config).unwrap();
    let stream = session.stream().clone();
    assert_eq!(stream.bitstream, BitstreamFormat::AnnexB);
    let types: Vec<u8> = nal::annexb_unit_headers(&stream.extradata)
        .map(|h| h & 0x1f)
        .collect();
    assert!(
        types.contains(&7) && types.contains(&8),
        "extradata NAL types {types:?}"
    );

    let packets = encode(&mut session, &config.format, 90);
    assert_eq!(packets.len(), 90);
    for (i, p) in packets.iter().enumerate() {
        let types: Vec<u8> = nal::annexb_unit_headers(p.data())
            .map(|h| h & 0x1f)
            .collect();
        assert_eq!(p.keyframe(), i % 30 == 0, "packet {i}: {types:?}");
        if p.keyframe() {
            assert!(
                types.contains(&7) && types.contains(&5),
                "IDR {i}: {types:?}"
            );
        } else {
            assert!(types.contains(&1), "P frame {i}: {types:?}");
        }
    }
    let stats = session.stats();
    assert_eq!((stats.submitted, stats.packets, stats.copied), (90, 90, 90));
}

#[test]
fn hevc_main10_from_p010() {
    if !encodes("hevc") {
        return;
    }
    let caps = NvencFactory::new().probe().unwrap();
    if !matches!(
        caps.get(&rbs_codec::caps::INPUT_PIXEL_FORMAT),
        Some(CapabilityValue::Set(s)) if s.iter().any(|c| c == "p010")
    ) {
        eprintln!("no 10-bit HEVC; skipped");
        return;
    }
    let config = config(CodecId::Hevc, PixelFormat::P010);
    let mut session = NvencFactory::new().create_session(&config).unwrap();
    let types: Vec<u8> = nal::annexb_unit_headers(&session.stream().extradata)
        .map(|h| (h >> 1) & 0x3f)
        .collect();
    assert!(
        types.contains(&32) && types.contains(&33) && types.contains(&34),
        "VPS/SPS/PPS missing: {types:?}"
    );
    let packets = encode(&mut session, &config.format, 40);
    assert_eq!(packets.len(), 40);
    assert!(packets[0].keyframe() && packets[30].keyframe());
}

#[test]
fn drop_with_frames_in_flight() {
    if !encodes("h264") {
        return;
    }
    let config = config(CodecId::H264, PixelFormat::Nv12);
    let mut source = SystemFrameSource::new();
    let cadence = Cadence::frames(Timestamp::from_nanos(1_000_000_000), FrameRate::FPS_60);
    for _ in 0..3 {
        let mut session = NvencFactory::new().create_session(&config).unwrap();
        for i in 0..FRAMES_IN_FLIGHT as u64 {
            let frame = source.frame(&config.format, i, cadence.time_of(i)).unwrap();
            session.submit(&frame).unwrap();
        }
        drop(session);
    }
}

/// Bits per second of `frames` copies of one still picture (the case where CBR without
/// padding falls far below its target), and whether a filler NAL unit was seen.
fn still_rate(config: &VideoEncoderConfig, frames: u64) -> (f64, bool) {
    let mut session = NvencFactory::new().create_session(config).unwrap();
    let mut source = SystemFrameSource::new();
    let cadence = Cadence::frames(Timestamp::from_nanos(1_000_000_000), FrameRate::FPS_60);
    let mut packets = Vec::new();
    for i in 0..frames {
        let frame = source.frame(&config.format, 0, cadence.time_of(i)).unwrap();
        match session.submit(&frame) {
            Err(EncodeError::Busy) => {
                session.drain(&mut packets).unwrap();
                session.submit(&frame).unwrap();
            }
            other => other.unwrap(),
        }
        session.drain(&mut packets).unwrap();
    }
    session.flush(&mut packets).unwrap();
    let bytes: usize = packets.iter().map(|p| p.data().len()).sum();
    let filler = packets.iter().any(|p| {
        nal::annexb_unit_headers(p.data()).any(|h| match config.codec {
            CodecId::Hevc => (h >> 1) & 0x3f == 38,
            _ => h & 0x1f == 12,
        })
    });
    let seconds = frames as f64 / 60.0;
    (bytes as f64 * 8.0 / seconds, filler)
}

/// AV1 is low-overhead OBUs. The extradata is a sequence header, and every keyframe
/// repeats it. Skips when this GPU has no AV1 encoder.
#[test]
fn av1_is_obu_with_a_sequence_header() {
    if !encodes("av1") {
        return;
    }
    let config = config(CodecId::Av1, PixelFormat::Nv12);
    let mut session = NvencFactory::new().create_session(&config).unwrap();
    let stream = session.stream().clone();
    assert_eq!(stream.bitstream, BitstreamFormat::Obu);
    let parsed = rbs_media_format::av1::Av1Config::from_extradata(&stream.extradata).unwrap();
    assert_eq!(
        parsed.profile,
        0,
        "extradata {:02x?}",
        stream.extradata.as_ref()
    );
    assert!(parsed.subsampling_x && parsed.subsampling_y);

    let packets = encode(&mut session, &config.format, 30);
    assert_eq!(packets.len(), 30);
    for (i, p) in packets.iter().enumerate() {
        assert_eq!(p.codec(), CodecId::Av1);
        assert_eq!(p.bitstream(), BitstreamFormat::Obu);
        assert_eq!(p.keyframe(), i % 30 == 0);
        assert_eq!(p.data()[0] & 0x80, 0, "OBU forbidden bit");
    }
    // A keyframe may open with a temporal delimiter; the sequence header follows.
    assert!(
        obu_types(packets[0].data()).contains(&1),
        "keyframe OBUs {:?}",
        obu_types(packets[0].data())
    );
    assert!(!parsed.high_bitdepth && !parsed.twelve_bit && !parsed.monochrome);
}

fn obu_types(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < data.len() && out.len() < 6 {
        let header = data[at];
        out.push((header >> 3) & 0x0f);
        let has_size = header & 0x02 != 0;
        let mut pos = at + 1 + usize::from(header & 0x04 != 0);
        if !has_size || pos >= data.len() {
            break;
        }
        let mut size = 0usize;
        for i in 0..4 {
            let byte = data[pos + i];
            size |= usize::from(byte & 0x7f) << (i * 7);
            pos += 1;
            if byte & 0x80 == 0 {
                break;
            }
        }
        at = pos + size;
    }
    out
}

/// `cbr_padded` fills a still picture up to the target with filler data; plain CBR
/// does not (so the padding is real, not just accepted).
#[test]
fn cbr_padded_reaches_the_target_on_a_still_picture() {
    for (codec, name) in [(CodecId::H264, "h264"), (CodecId::Hevc, "hevc")] {
        if !encodes(name) {
            continue;
        }
        let target = 4_000_000u64;
        let plain = config(codec, PixelFormat::Nv12);
        let mut padded = plain.clone();
        padded.rate_control = RateControl::CbrPadded {
            bitrate_bps: target,
        };
        // 4 s at 60 fps: long enough for the rate controller to settle.
        let (plain_bps, plain_filler) = still_rate(&plain, 240);
        let (padded_bps, padded_filler) = still_rate(&padded, 240);
        eprintln!(
            "{name}: plain CBR {:.0} kbit/s, padded {:.0} kbit/s (target {} kbit/s)",
            plain_bps / 1000.0,
            padded_bps / 1000.0,
            target / 1000
        );
        assert!(
            padded_filler,
            "{name}: no filler NAL unit in the padded stream"
        );
        assert!(!plain_filler, "{name}: filler data without padding");
        assert!(
            padded_bps >= 0.9 * target as f64,
            "{name}: padded {padded_bps:.0} bit/s is below 90 % of {target}"
        );
    }
}

/// ADR-0146 decision 4: the input sequence (a static picture, a change, static again,
/// a new picture id with old content, frames without an id) encoded with picture ids
/// (slots reused) must give the same bitstream as without them (every frame copied).
/// The copied run goes twice first: an encoder that is not deterministic cannot be
/// tested this way, and says so instead of failing.
#[test]
#[ignore = "slow: hardware, about 200 encoded 720p frames per run"]
fn slow_reused_input_encodes_bit_exact() {
    use rbs_core::media::{Bytes, PictureId};
    if !encodes("h264") {
        return;
    }
    let config = config(CodecId::H264, PixelFormat::Nv12);
    let (a, b, c) = (PictureId::next(), PictureId::next(), PictureId::next());
    let mut plan = Vec::new();
    plan.extend(std::iter::repeat_n((1, a), 40));
    plan.extend(std::iter::repeat_n((2, b), 3));
    plan.extend(std::iter::repeat_n((1, a), 21));
    plan.extend(std::iter::repeat_n((1, c), 19));
    plan.extend((0..5).map(|i| (10 + i, PictureId::NONE)));
    plan.extend(std::iter::repeat_n((2, b), 37));
    let run = |with_ids: bool| -> Vec<Bytes> {
        let mut session = NvencFactory::new().create_session(&config).unwrap();
        let mut source = SystemFrameSource::new();
        let cadence = Cadence::frames(Timestamp::from_nanos(1_000_000_000), FrameRate::FPS_60);
        let mut packets = Vec::new();
        for (i, &(content, id)) in plan.iter().enumerate() {
            let frame = source
                .frame(&config.format, content, cadence.time_of(i as u64))
                .unwrap()
                .with_picture(if with_ids { id } else { PictureId::NONE });
            match session.submit(&frame) {
                Err(EncodeError::Busy) => {
                    session.drain(&mut packets).unwrap();
                    session.submit(&frame).unwrap();
                }
                other => other.unwrap(),
            }
            session.drain(&mut packets).unwrap();
        }
        session.flush(&mut packets).unwrap();
        assert_eq!(packets.len(), plan.len());
        packets.iter().map(|p| p.data().clone()).collect()
    };
    let copied = run(false);
    if run(false) != copied {
        eprintln!("NVENC output is not deterministic here; reuse not testable, skipped");
        return;
    }
    let reused = run(true);
    let first_diff = copied.iter().zip(&reused).position(|(x, y)| x != y);
    assert_eq!(first_diff, None, "reused input changed the bitstream");
}

/// A 1080p NV12 picture of a page of text from `seed` (black 2x-scaled 5 x 9 glyphs
/// on white, a detailed screen) with a 384 x 216 camera box at `box_x` (a moving
/// gradient with sensor noise that changes every frame `n`); `mix` 0..=255 fades the
/// page towards the page of `seed + 1`.
fn detailed(
    format: &VideoFormat,
    seed: u64,
    mix: u32,
    box_x: usize,
    n: u64,
    pts: Timestamp,
) -> VideoFrame {
    let (w, h) = (format.size.width as usize, format.size.height as usize);
    let hash = |a: u64, b: u64| -> u64 {
        (a.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ b.wrapping_mul(0xBF58_476D_1CE4_E5B9))
            .wrapping_mul(0x94D0_49BB_1331_11EB)
    };
    let page = |s: u64, row: usize, col: usize| -> u32 {
        let (cell_r, cell_c) = (row / 22, col / 12);
        let (y, x) = ((row % 22) / 2, (col % 12) / 2);
        let glyph = hash(s, (cell_r * 1000 + cell_c) as u64);
        // Blank lines between paragraphs, spaces between words, a margin in the cell.
        if cell_r % 7 == 6 || glyph % 6 == 0 || y >= 9 || x >= 5 {
            return 235;
        }
        if (glyph >> 8 >> (y * 5 + x)) & 1 == 1 {
            16
        } else {
            235
        }
    };
    let mut data = vec![128u8; w * h * 3 / 2];
    for row in 0..h {
        for col in 0..w {
            let in_box = (h - 260..h - 44).contains(&row) && (box_x..box_x + 384).contains(&col);
            let v = if in_box {
                let base = ((row + col + n as usize * 3) % 160 + 48) as u32;
                let grain = (hash(n, (row * w + col) as u64) >> 60) as u32;
                base + grain
            } else {
                let a = page(seed, row, col);
                let b = page(seed + 1, row, col);
                (a * (255 - mix) + b * mix) / 255
            };
            data[row * w + col] = v as u8;
        }
    }
    let planes = [
        PlaneLayout {
            offset: 0,
            stride: w,
        },
        PlaneLayout {
            offset: w * h,
            stride: w,
        },
    ];
    let frame = SystemFrame::new(*format, Bytes::from(data), &planes).unwrap();
    VideoFrame::system(pts, frame, None)
}

/// A low-latency CBR stream (the guest share's tuning, ADR-0139 decision 9) of a
/// detailed screen with a small moving camera, a one-second fade and keyframes every
/// 2 s: no frame may keep the frames behind it waiting long at the target bitrate, or
/// they reach the peer late (guest video from Windows froze
/// on a Mac every few seconds and fades hung, 2026-11-29). Prints every frame larger
/// than one interval's worth of bits and the longest send queue.
#[test]
#[ignore = "slow: hardware, 180 encoded 1080p frames of a generated page of text"]
fn slow_low_latency_frames_fit_the_send_rate() {
    if !encodes("h264") {
        return;
    }
    let bitrate = 6_000_000u64;
    let format = VideoFormat::new(
        Size::new(1920, 1080),
        PixelFormat::Nv12,
        ColorSpace::BT709_LIMITED,
    );
    let mut tuning = EncoderTuning::default();
    tuning.low_latency = true;
    let config = VideoEncoderConfig::new(
        CodecId::H264,
        format,
        FrameRate::FPS_30,
        MemoryKind::System,
        RateControl::Cbr {
            bitrate_bps: bitrate,
        },
    )
    .with_keyframe_interval(KeyframeInterval::Frames(60))
    .with_tuning(tuning);
    let mut session = NvencFactory::new().create_session(&config).unwrap();
    let cadence = Cadence::frames(Timestamp::from_nanos(1_000_000_000), FrameRate::FPS_30);
    let mut packets = Vec::new();
    for i in 0..180u64 {
        // 0..60 still screen, 60..90 a fade to another screen, then still again; the
        // camera box moves and changes every frame.
        let (seed, mix) = match i {
            0..60 => (1, 0),
            60..90 => (1, ((i - 60) * 255 / 30) as u32),
            _ => (2, 0),
        };
        let frame = detailed(
            &format,
            seed,
            mix,
            (i as usize * 8) % 1500,
            i,
            cadence.time_of(i),
        );
        match session.submit(&frame) {
            Err(EncodeError::Busy) => {
                session.drain(&mut packets).unwrap();
                session.submit(&frame).unwrap();
            }
            other => other.unwrap(),
        }
        session.drain(&mut packets).unwrap();
    }
    session.flush(&mut packets).unwrap();
    let interval_bits = bitrate as f64 / 30.0;
    let mut backlog_bits = 0.0f64;
    let mut worst_queue_ms = 0.0f64;
    let mut worst_frame_ms = 0.0f64;
    for (i, p) in packets.iter().enumerate() {
        let bits = p.data().len() as f64 * 8.0;
        backlog_bits = (backlog_bits - interval_bits).max(0.0) + bits;
        let queue_ms = backlog_bits / bitrate as f64 * 1000.0;
        let frame_ms = bits / bitrate as f64 * 1000.0;
        worst_queue_ms = worst_queue_ms.max(queue_ms);
        worst_frame_ms = worst_frame_ms.max(frame_ms);
        if bits > 2.0 * interval_bits {
            eprintln!(
                "frame {i}{}: {} bytes, {frame_ms:.0} ms at the target, queue {queue_ms:.0} ms",
                if p.keyframe() { " (keyframe)" } else { "" },
                p.data().len()
            );
        }
    }
    let total: usize = packets.iter().map(|p| p.data().len()).sum();
    eprintln!(
        "{} frames, {:.0} kbit/s, largest frame {worst_frame_ms:.0} ms, longest queue {worst_queue_ms:.0} ms",
        packets.len(),
        total as f64 * 8.0 / 6.0 / 1000.0
    );
    // Measured on an RTX 4090 (2026-11-29): 986 ms with a one-second VBV, 241 ms
    // with two frame intervals. The pacer sends faster than the target, so the real
    // wait is shorter; the bound keeps the one-second VBV from coming back.
    assert!(
        worst_queue_ms <= 300.0,
        "a frame waits {worst_queue_ms:.0} ms to be sent at the target bitrate"
    );
}

// ADR-0211: B-frames.

/// Most B-frames NVENC declares here for any codec, or `None` (with a note) when it
/// has none.
fn b_frames_max() -> Option<u32> {
    let most = ["h264", "hevc", "av1"]
        .into_iter()
        .map(b_frames_for)
        .max()
        .unwrap_or(0);
    if most == 0 {
        eprintln!("NVENC declares no B-frames here; skipped");
        return None;
    }
    Some(most)
}

/// Most B-frames NVENC declares here for `codec` (ADR-0219: its own key first).
fn b_frames_for(codec: &str) -> u32 {
    let caps = NvencFactory::new().probe().unwrap();
    rbs_codec::caps::b_frames_max(&caps, codec)
}

/// Frames shown by one AV1 temporal unit: frame and frame-header OBUs with
/// `show_existing_frame` or `show_frame` set (NVENC writes no reduced still-picture
/// header, so both are the first bits of the uncompressed header).
fn av1_shown_frames(data: &[u8]) -> (usize, usize) {
    let (mut frames, mut shown, mut at) = (0, 0, 0);
    while at < data.len() {
        let header = data[at];
        let kind = (header >> 3) & 0x0f;
        let mut pos = at + 1 + usize::from(header & 0x04 != 0);
        assert!(header & 0x02 != 0, "OBU without a size");
        let mut size = 0usize;
        for i in 0..8 {
            let byte = data[pos];
            size |= usize::from(byte & 0x7f) << (i * 7);
            pos += 1;
            if byte & 0x80 == 0 {
                break;
            }
        }
        // OBU_FRAME_HEADER (3) and OBU_FRAME (6).
        if (kind == 3 || kind == 6) && size > 0 {
            frames += 1;
            let first = data[pos];
            let show_existing = first & 0x80 != 0;
            let show_frame = first & 0x10 != 0;
            if show_existing || show_frame {
                shown += 1;
            }
        }
        at = pos + size;
    }
    (frames, shown)
}

/// Every frame comes out once, dts never decreases and never passes pts, and
/// reordering really happens: H.264 and HEVC pictures come out of display order;
/// AV1 temporal units stay in display order, each showing exactly one frame, with
/// hidden frames inside (the assumption behind its reorder depth of 0).
#[test]
fn b_frames_come_out_once_each_with_dts_before_pts() {
    if b_frames_max().is_none() {
        return;
    }
    for (codec, name) in [
        (CodecId::H264, "h264"),
        (CodecId::Hevc, "hevc"),
        (CodecId::Av1, "av1"),
    ] {
        // A codec without B-frames here (Pascal HEVC) has nothing to check.
        let b = b_frames_for(name).min(3);
        if !encodes(name) || b == 0 {
            continue;
        }
        let config = config(codec, PixelFormat::Nv12)
            .with_max_b_frames(b)
            .with_keyframe_interval(KeyframeInterval::Frames(60));
        let mut session = NvencFactory::new().create_session(&config).unwrap();
        let frames = 150;
        let cadence = Cadence::frames(Timestamp::from_nanos(1_000_000_000), FrameRate::FPS_60);
        let packets = encode(&mut session, &config.format, frames);
        assert_eq!(packets.len() as u64, frames, "{name}: one packet per frame");
        let mut pts: Vec<Timestamp> = packets.iter().map(EncodedPacket::pts).collect();
        let out_of_order = pts.windows(2).filter(|w| w[1] < w[0]).count();
        pts.sort();
        let expected: Vec<Timestamp> = (0..frames).map(|i| cadence.time_of(i)).collect();
        assert_eq!(pts, expected, "{name}: every frame once");
        for (i, w) in packets.windows(2).enumerate() {
            assert!(
                w[1].dts() >= w[0].dts(),
                "{name}: packet {i}: dts goes back"
            );
        }
        assert!(
            packets.iter().all(|p| p.dts() <= p.pts()),
            "{name}: dts after pts"
        );
        let keys: Vec<Timestamp> = packets
            .iter()
            .filter(|p| p.keyframe())
            .map(EncodedPacket::pts)
            .collect();
        assert_eq!(
            keys,
            [0, 60, 120].map(|i| cadence.time_of(i)),
            "{name}: keyframes"
        );
        if codec == CodecId::Av1 {
            assert_eq!(out_of_order, 0, "av1 temporal units in display order");
            assert!(packets.iter().all(|p| p.dts() == p.pts()));
            let mut hidden = 0;
            for (i, p) in packets.iter().enumerate() {
                let (coded, shown) = av1_shown_frames(p.data());
                assert_eq!(shown, 1, "av1 packet {i}: shown frames ({coded} coded)");
                hidden += coded.saturating_sub(1);
            }
            eprintln!("av1: {hidden} hidden frames in {frames} temporal units");
            assert!(hidden > 0, "av1: NVENC made no hidden (B-frame) references");
        } else {
            eprintln!("{name}: {out_of_order} pictures out of display order");
            assert!(out_of_order > 0, "{name}: NVENC made no B-frames");
        }
    }
}

/// Dropping a session while NVENC holds frames back is clean (no hang, no leak).
#[test]
fn drop_with_frames_held_back() {
    let most = b_frames_for("h264");
    if most == 0 || !encodes("h264") {
        return;
    }
    let config = config(CodecId::H264, PixelFormat::Nv12).with_max_b_frames(most.min(3));
    for _ in 0..3 {
        let mut session = NvencFactory::new().create_session(&config).unwrap();
        let mut source = SystemFrameSource::new();
        let cadence = Cadence::frames(Timestamp::from_nanos(1_000_000_000), FrameRate::FPS_60);
        for i in 0..2 {
            let frame = source.frame(&config.format, i, cadence.time_of(i)).unwrap();
            session.submit(&frame).unwrap();
        }
        drop(session);
    }
}

/// Time of `drain` per frame at 1080p60 with and without B-frames (ADR-0211, rule 12):
/// a drain may lock several ready pictures. Prints p50, p99 and the maximum, once with
/// frames submitted as fast as possible (the GPU falls behind a burst of a reference
/// and its B-frames) and once paced at 60 fps as the studio's encoder worker is. A
/// measurement, not a check: pacing sleeps until each frame's deadline.
#[test]
#[ignore = "slow: measurement for ADR-0211, run on the RTX 4090"]
fn slow_drain_time_with_b_frames() {
    if b_frames_max().is_none() {
        return;
    }
    for (codec, name) in [(CodecId::H264, "h264"), (CodecId::Av1, "av1")] {
        let most = b_frames_for(name);
        if !encodes(name) || most == 0 {
            continue;
        }
        for (b, paced) in [0, most.min(3)]
            .into_iter()
            .flat_map(|b| [(b, false), (b, true)])
        {
            let config = VideoEncoderConfig::new(
                codec,
                VideoFormat::new(
                    Size::new(1920, 1080),
                    PixelFormat::Nv12,
                    ColorSpace::BT709_LIMITED,
                ),
                FrameRate::FPS_60,
                MemoryKind::System,
                RateControl::ConstantQuality { level: 23 },
            )
            .with_max_b_frames(b);
            let mut session = NvencFactory::new().create_session(&config).unwrap();
            let cadence = Cadence::frames(Timestamp::from_nanos(1_000_000_000), FrameRate::FPS_60);
            let mut packets = Vec::with_capacity(1024);
            let begin = std::time::Instant::now();
            let mut times = Vec::with_capacity(600);
            for i in 0..600_u64 {
                if paced {
                    let due =
                        begin + FrameRate::FPS_60.frame_duration() * u32::try_from(i).unwrap();
                    if let Some(left) = due.checked_duration_since(std::time::Instant::now()) {
                        std::thread::sleep(left);
                    }
                }
                let k = i % 60;
                let frame = detailed(
                    &config.format,
                    7,
                    (k * 4) as u32,
                    (k as usize * 13) % 1400,
                    k,
                    cadence.time_of(i),
                );
                session.submit(&frame).unwrap();
                let start = std::time::Instant::now();
                session.drain(&mut packets).unwrap();
                times.push(start.elapsed());
                packets.clear();
            }
            session.flush(&mut packets).unwrap();
            // Which frames' drains waited (keyframe every 120 frames, 2 s at 60 fps).
            let slow: Vec<usize> = times
                .iter()
                .enumerate()
                .filter(|(_, t)| **t > std::time::Duration::from_millis(1))
                .map(|(i, _)| i)
                .collect();
            eprintln!("{name} b={b} paced={paced}: drains over 1 ms after frames {slow:?}");
            times.sort();
            let at = |q: f64| times[((times.len() - 1) as f64 * q) as usize];
            eprintln!(
                "{name} b={b} {}: drain p50 {:?}, p99 {:?}, max {:?}",
                if paced { "paced 60 fps" } else { "unpaced" },
                at(0.5),
                at(0.99),
                times[times.len() - 1]
            );
        }
    }
}
