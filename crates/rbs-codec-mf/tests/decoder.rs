//! The Media Foundation live H.264 decoder: the port's decoder suite for system-memory
//! and native output, the native pool (exhaustion, release, dropping the decoder while
//! holding pictures), an in-band size change, and hostile bytes. Clips are encoded at
//! test time with Microsoft's H.264 encoder. A machine without the decoder or encoder
//! skips with a reason, unless `RBS_REQUIRE_MF_H264=1`.
#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use rbs_codec::conformance::{self, DecodeClip};
use rbs_codec::h264 as bits;
use rbs_codec::{
    CreateError, DecodeOutput, VideoDecodeError, VideoDecoder, VideoDecoderConfig,
    VideoDecoderFactory, caps,
};
use rbs_codec_mf::MfH264DecoderFactory;
use rbs_codec_mf::decode::MfH264Decoder;
use rbs_codec_mf::testing::h264;
use rbs_core::capability::CapabilitySet;
use rbs_core::media::{
    BitstreamFormat, Bytes, CodecId, EncodedPacket, FramePayload, MemoryKind, Size, SurfaceSync,
    VideoFrame,
};
use rbs_core::registry::{AdapterFactory, AdapterId, ProbeError};
use rbs_core::time::Timestamp;

const W: u32 = 320;
const H: u32 = 240;
/// Not a multiple of 100 ns, so rounding to Media Foundation time would show.
const STEP_NS: u64 = 33_333_337;

fn required() -> bool {
    std::env::var("RBS_REQUIRE_MF_H264").is_ok_and(|v| v == "1")
}

/// The clip, or `None` (skip) on a machine without the encoder or decoder.
fn clip(frames: usize) -> Option<DecodeClip> {
    let probe = MfH264DecoderFactory::new().probe().unwrap();
    if probe.is_empty() {
        assert!(
            !required(),
            "RBS_REQUIRE_MF_H264=1 but no H.264 decoder MFT"
        );
        eprintln!("no Media Foundation H.264 decoder here: skipped");
        return None;
    }
    match h264::clip(W, H, frames, Timestamp::from_nanos(1_000_000_007), STEP_NS) {
        Ok(packets) => Some(DecodeClip {
            codec: CodecId::H264,
            packets,
            size: Size::new(W, H),
            lookahead: 0,
        }),
        Err(e) => {
            assert!(!required(), "RBS_REQUIRE_MF_H264=1 but no encoder: {e}");
            eprintln!("no H.264 encoder MFT to make a clip ({e}): skipped");
            None
        }
    }
}

fn native_target() -> Option<DecodeOutput> {
    h264::default_adapter_luid().map(|luid| {
        DecodeOutput::system()
            .accepting(MemoryKind::D3d11)
            .on_adapter(luid)
    })
}

/// The real factory, with every session forced to `target` (the suite always asks
/// for system memory).
struct WithTarget(MfH264DecoderFactory, DecodeOutput);

impl AdapterFactory for WithTarget {
    fn id(&self) -> AdapterId {
        self.0.id()
    }
    fn display_name(&self) -> &str {
        self.0.display_name()
    }
    fn probe(&self) -> Result<CapabilitySet, ProbeError> {
        self.0.probe()
    }
}

impl VideoDecoderFactory for WithTarget {
    fn create(&self, config: &VideoDecoderConfig) -> Result<Box<dyn VideoDecoder>, CreateError> {
        self.0.create(&config.clone().with_target(self.1))
    }
}

fn session(target: DecodeOutput, min_surfaces: usize) -> MfH264Decoder {
    let config = VideoDecoderConfig::h264_annex_b(Size::new(1920, 1088))
        .with_target(target)
        .with_min_surfaces(min_surfaces);
    MfH264DecoderFactory::new().create_session(&config).unwrap()
}

#[test]
fn probe_declares_h264_and_memory_kinds() {
    let caps = MfH264DecoderFactory::new().probe().unwrap();
    if caps.is_empty() {
        assert!(!required());
        return;
    }
    let set = |k: rbs_core::capability::CapabilityKey| rbs_core::conformance::set_values(&caps, &k);
    assert_eq!(set(caps::VIDEO_DECODE), ["h264"]);
    assert_eq!(set(caps::DECODE_OUTPUT_MEMORY), ["system", "d3d11"]);
}

#[test]
fn passes_the_decoder_suite_in_system_memory() {
    let Some(clip) = clip(10) else { return };
    let report = conformance::video_decoder(&MfH264DecoderFactory::new(), &clip);
    eprintln!("{report}");
    report.assert_passed();
}

#[test]
fn passes_the_decoder_suite_with_native_output() {
    let Some(clip) = clip(10) else { return };
    let Some(target) = native_target() else {
        eprintln!("no DXGI adapter: skipped");
        return;
    };
    let factory = WithTarget(MfH264DecoderFactory::new(), target);
    let report = conformance::video_decoder(&factory, &clip);
    eprintln!("{report}");
    report.assert_passed();
}

fn decode(d: &mut MfH264Decoder, packets: &[EncodedPacket], out: &mut Vec<VideoFrame>) {
    for p in packets {
        d.submit(p).unwrap();
        d.drain(out).unwrap();
    }
}

#[test]
fn native_pictures_are_shared_nv12_on_the_target_adapter() {
    let (Some(clip), Some(target)) = (clip(4), native_target()) else {
        return;
    };
    let mut d = session(target, 3);
    if !d.is_native() {
        eprintln!("the decoder MFT refused DXVA here: native checks skipped");
        return;
    }
    let mut out = Vec::new();
    decode(&mut d, &clip.packets[..1], &mut out);
    assert_eq!(out.len(), 1);
    let FramePayload::Native { surface, sync, .. } = out[0].payload() else {
        panic!("not native: {:?}", out[0].memory_kind());
    };
    assert_eq!(*sync, SurfaceSync::Ready);
    assert_eq!(surface.memory_kind(), MemoryKind::D3d11);
    assert_eq!(out[0].format().size, Size::new(W, H));
    assert_eq!(out[0].timestamp(), clip.packets[0].pts());
    assert_eq!(d.stats().cpu_copies, 0);
}

#[test]
fn a_full_pool_drops_pictures_and_recovers_after_release() {
    let (Some(clip), Some(target)) = (clip(8), native_target()) else {
        return;
    };
    let mut d = session(target, 3);
    if !d.is_native() {
        eprintln!("the decoder MFT refused DXVA here: pool checks skipped");
        return;
    }
    assert_eq!(d.max_surfaces(), 3);
    let mut held = Vec::new();
    decode(&mut d, &clip.packets[..6], &mut held);
    assert_eq!(held.len(), 3, "never more pictures than max_surfaces");
    assert_eq!(d.stats().dropped_no_surface, 3);
    held.clear(); // releases every lease
    let mut more = Vec::new();
    decode(&mut d, &clip.packets[6..], &mut more);
    assert_eq!(more.len(), 2, "decoding continues after release");
    assert_eq!(more[0].timestamp(), clip.packets[6].pts());
}

#[test]
fn dropping_the_decoder_while_holding_pictures_keeps_them_valid() {
    let (Some(clip), Some(target)) = (clip(3), native_target()) else {
        return;
    };
    let mut d = session(target, 3);
    let mut held = Vec::new();
    decode(&mut d, &clip.packets, &mut held);
    drop(d);
    assert_eq!(held.len(), 3);
    for f in &held {
        assert_eq!(f.format().size, Size::new(W, H));
    }
    drop(held); // the last leases release the buried pool on this thread, freeing nothing
}

#[test]
fn an_in_band_size_change_is_followed() {
    if clip(1).is_none() {
        return;
    }
    let packets = h264::two_size_clip((W, H), (256, 144), 3, STEP_NS).unwrap();
    for target in [Some(DecodeOutput::system()), native_target()]
        .into_iter()
        .flatten()
    {
        let mut d = session(target, 3);
        let mut out = Vec::new();
        let mut seen = Vec::new(); // (size, stamp); pictures are released at once
        for p in &packets {
            d.submit(p).unwrap();
            d.drain(&mut out).unwrap();
            seen.extend(out.drain(..).map(|f| (f.format().size, f.timestamp())));
        }
        d.flush(&mut out).unwrap();
        seen.extend(out.drain(..).map(|f| (f.format().size, f.timestamp())));
        let expected: Vec<(Size, Timestamp)> = packets
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let size = if i < 3 {
                    Size::new(W, H)
                } else {
                    Size::new(256, 144)
                };
                (size, p.pts())
            })
            .collect();
        assert_eq!(seen, expected);
        assert_eq!(d.output_format().map(|f| f.size), Some(Size::new(256, 144)));
    }
}

/// xorshift64*: deterministic bytes.
fn noise(seed: &mut u64, len: usize) -> Vec<u8> {
    (0..len)
        .map(|_| {
            *seed ^= *seed >> 12;
            *seed ^= *seed << 25;
            *seed ^= *seed >> 27;
            (seed.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 56) as u8
        })
        .collect()
}

#[test]
fn hostile_bytes_give_typed_errors_and_decoding_continues() {
    let Some(clip) = clip(4) else { return };
    let mut d = session(DecodeOutput::system(), 3);
    let key = &clip.packets[0];
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut cases: Vec<Vec<u8>> = Vec::new();
    for len in [1usize, 3, 4, 5, 17, 300, 5000] {
        cases.push(noise(&mut seed, len));
        let mut framed = vec![0, 0, 0, 1];
        framed.extend(noise(&mut seed, len));
        cases.push(framed);
    }
    for cut in [
        5usize,
        9,
        12,
        20,
        40,
        key.data().len() / 2,
        key.data().len() - 1,
    ] {
        cases.push(key.data()[..cut.min(key.data().len())].to_vec());
    }
    let mut corrupted = key.data().to_vec();
    for b in corrupted.iter_mut().skip(40).step_by(7) {
        *b ^= 0x5a;
    }
    for t in [0u8, 13, 14, 15, 20] {
        cases.push(vec![0, 0, 0, 1, t, 0x42, 0, 0x1e]);
    }
    // Only bytes that pass every check (a valid SPS, a corrupted slice) reach the MFT,
    // which may refuse them: the one case where a platform `Failed` is allowed.
    let platform_case = cases.len();
    cases.push(corrupted);
    let mut out = Vec::new();
    for (round, bytes) in cases.iter().enumerate() {
        // Alternate between a gated session and one mid-stream.
        if round % 2 == 0 {
            let _ = d.submit(key);
        }
        for keyframe in [true, false] {
            let p = EncodedPacket::new(
                CodecId::H264,
                BitstreamFormat::AnnexB,
                key.pts(),
                key.pts(),
                keyframe,
                Bytes::from(bytes.clone()),
            )
            .unwrap();
            match d.submit(&p) {
                Ok(())
                | Err(
                    VideoDecodeError::InvalidInput(_)
                    | VideoDecodeError::Unsupported(_)
                    | VideoDecodeError::NeedKeyframe,
                ) => {}
                Err(VideoDecodeError::Failed { .. }) if round == platform_case => {}
                Err(e) => panic!("case {round}: unexpected {e:?}"),
            }
            let _ = d.drain(&mut out);
            out.clear();
        }
    }
    d.reset().unwrap();
    let mut frames = Vec::new();
    decode(&mut d, &clip.packets, &mut frames);
    d.flush(&mut frames).unwrap();
    assert_eq!(frames.len(), clip.packets.len());
    for (f, p) in frames.iter().zip(&clip.packets) {
        assert_eq!(f.timestamp(), p.pts());
    }
}

fn packet(bytes: &[u8], pts: Timestamp) -> EncodedPacket {
    EncodedPacket::new(
        CodecId::H264,
        BitstreamFormat::AnnexB,
        pts,
        pts,
        false,
        Bytes::from(bytes.to_vec()),
    )
    .unwrap()
}

#[test]
fn packets_without_a_slice_wait_for_no_picture() {
    let Some(clip) = clip(6) else { return };
    let mut d = session(DecodeOutput::system(), 3);
    let mut frames = Vec::new();
    decode(&mut d, &clip.packets[..2], &mut frames);
    let aud = [0, 0, 0, 1, 0x09, 0xf0];
    let sei = [0, 0, 0, 1, 0x06, 0x05, 0x01, 0x00, 0x80];
    for i in 0..20u64 {
        let bytes: &[u8] = if i % 2 == 0 { &aud } else { &sei };
        d.submit(&packet(bytes, Timestamp::from_nanos(5 + i)))
            .unwrap();
        d.drain(&mut frames).unwrap();
    }
    decode(&mut d, &clip.packets[2..], &mut frames);
    d.flush(&mut frames).unwrap();
    let stamps: Vec<_> = frames.iter().map(VideoFrame::timestamp).collect();
    let expected: Vec<_> = clip.packets.iter().map(EncodedPacket::pts).collect();
    assert_eq!(
        stamps, expected,
        "no stamp of an SEI or AUD packet, none shifted"
    );
}

#[test]
fn a_mid_stream_sps_above_max_size_is_refused_and_gates() {
    let Some(clip) = clip(4) else { return };
    let big = h264::clip(640, 480, 1, Timestamp::from_nanos(3), STEP_NS).unwrap();
    let config = VideoDecoderConfig::h264_annex_b(Size::new(W, H));
    let mut d = MfH264DecoderFactory::new().create_session(&config).unwrap();
    let mut frames = Vec::new();
    decode(&mut d, &clip.packets[..2], &mut frames);
    assert!(matches!(
        d.submit(&big[0]),
        Err(VideoDecodeError::InvalidInput(_))
    ));
    assert!(d.stats().need_keyframe);
    assert_eq!(
        d.submit(&clip.packets[2]),
        Err(VideoDecodeError::NeedKeyframe)
    );
    // The refused packet left the format alone, and a keyframe resumes decoding.
    assert_eq!(d.output_format().map(|f| f.size), Some(Size::new(W, H)));
    d.drain(&mut frames).unwrap();
    let before = frames.len();
    decode(&mut d, &clip.packets[..1], &mut frames);
    d.flush(&mut frames).unwrap();
    assert_eq!(frames.len(), before + 1);
}

#[test]
fn length_prefixed_input_is_refused_at_create() {
    let config = VideoDecoderConfig::h264_annex_b(Size::new(640, 480))
        .length_prefixed(4, Bytes::from_static(&[1, 66, 0, 30]));
    assert!(matches!(
        MfH264DecoderFactory::new().create(&config),
        Err(CreateError::Unsupported { .. })
    ));
}

#[test]
fn a_cropped_1080p_stream_has_its_display_size() {
    if clip(1).is_none() {
        return;
    }
    // Coded at 1088 lines, cropped to 1080 by the SPS.
    let packets = h264::clip(1920, 1080, 2, Timestamp::from_nanos(11), STEP_NS).unwrap();
    for target in [Some(DecodeOutput::system()), native_target()]
        .into_iter()
        .flatten()
    {
        let mut d = session(target, 3);
        let mut frames = Vec::new();
        decode(&mut d, &packets, &mut frames);
        d.flush(&mut frames).unwrap();
        assert_eq!(frames.len(), 2);
        assert!(
            frames
                .iter()
                .all(|f| f.format().size == Size::new(1920, 1080))
        );
        if let Some(FramePayload::System(s)) = frames.first().map(VideoFrame::payload) {
            // The moving gradient's first luma row survives the copy (no row shift).
            let row = &s.data()[..16];
            assert!(
                row.windows(2).filter(|w| w[1] > w[0]).count() >= 8,
                "{row:?}"
            );
        }
    }
}

/// Reads and writes RBSP bits for [`as_poc_type_0`].
struct Rbsp {
    bits: Vec<bool>,
    pos: usize,
    out: Vec<bool>,
}

impl Rbsp {
    fn of(nal: &[u8]) -> Self {
        let mut rbsp = Vec::new();
        let mut zeros = 0;
        for &b in &nal[1..] {
            if zeros >= 2 && b == 3 {
                zeros = 0;
                continue;
            }
            zeros = if b == 0 { zeros + 1 } else { 0 };
            rbsp.push(b);
        }
        let mut bits: Vec<bool> = rbsp
            .iter()
            .flat_map(|b| (0..8).rev().map(move |i| (b >> i) & 1 == 1))
            .collect();
        // Up to the stop bit.
        while bits.pop() == Some(false) {}
        Self {
            bits,
            pos: 0,
            out: Vec::new(),
        }
    }
    fn u(&mut self, n: u32) -> u32 {
        let mut v = 0;
        for _ in 0..n {
            v = (v << 1) | u32::from(self.bits[self.pos]);
            self.pos += 1;
        }
        v
    }
    fn ue(&mut self) -> u32 {
        let mut zeros = 0;
        while self.u(1) == 0 {
            zeros += 1;
        }
        (1 << zeros) - 1 + self.u(zeros)
    }
    fn put(&mut self, v: u32, n: u32) {
        for i in (0..n).rev() {
            self.out.push((v >> i) & 1 == 1);
        }
    }
    fn put_ue(&mut self, v: u32) {
        let x = v + 1;
        let len = 32 - x.leading_zeros();
        self.put(0, len - 1);
        self.put(x, len);
    }
    fn copy(&mut self, n: u32) -> u32 {
        let v = self.u(n);
        self.put(v, n);
        v
    }
    fn copy_ue(&mut self) -> u32 {
        let v = self.ue();
        self.put_ue(v);
        v
    }
    /// The NAL with `header`: the rest copied, stop bit, padding, escaping.
    fn finish(mut self, header: u8) -> Vec<u8> {
        let rest = self.bits[self.pos..].to_vec();
        self.out.extend(rest);
        self.out.push(true);
        while !self.out.len().is_multiple_of(8) {
            self.out.push(false);
        }
        let mut nal = vec![header];
        let mut zeros = 0;
        for c in self.out.chunks(8) {
            let b = c.iter().fold(0u8, |a, &x| (a << 1) | u8::from(x));
            if zeros >= 2 && b <= 3 {
                nal.push(3);
                zeros = 0;
            }
            zeros = if b == 0 { zeros + 1 } else { 0 };
            nal.push(b);
        }
        nal
    }
}

/// The Baseline clip as an encoder that orders pictures by `pic_order_cnt_lsb` writes it
/// (POC type 0, as VideoToolbox does) instead of Microsoft's POC type 2, with each SPS
/// then stating `reordering` reordered frames (`None`: no `bitstream_restriction`
/// change). With POC type 2 the decoder knows output order is decode order; with type
/// 0 only the VUI tells it.
fn as_poc_type_0(packets: &[EncodedPacket], reordering: Option<u32>) -> Vec<EncodedPacket> {
    let mut log2_frame_num = 0;
    let mut since_idr = 0u32;
    packets
        .iter()
        .map(|p| {
            let mut data = Vec::new();
            for nal in bits::nal_units(p.data()) {
                data.extend_from_slice(&[0, 0, 0, 1]);
                let kind = bits::nal_type(nal);
                let mut r = Rbsp::of(nal);
                let nal = match kind {
                    Some(bits::NAL_SPS) => {
                        assert_eq!(r.copy(8), 66, "a Baseline clip");
                        r.copy(16); // constraint flags, level
                        r.copy_ue(); // sps id
                        log2_frame_num = r.copy_ue() + 4;
                        assert_eq!(r.ue(), 2, "Microsoft's encoder writes POC type 2");
                        r.put_ue(0);
                        r.put_ue(4); // 8-bit pic_order_cnt_lsb
                        let sps = r.finish(nal[0]);
                        match reordering {
                            Some(n) => bits::sps_with_reordering(&sps, n).unwrap().unwrap_or(sps),
                            None => sps,
                        }
                    }
                    Some(bits::NAL_PPS) => {
                        r.copy_ue();
                        r.copy_ue();
                        assert_eq!(r.copy(1), 0, "CAVLC");
                        assert_eq!(r.copy(1), 0, "no bottom field POC");
                        r.finish(nal[0])
                    }
                    Some(t @ (1 | bits::NAL_IDR)) => {
                        r.copy_ue(); // first_mb_in_slice
                        r.copy_ue(); // slice_type
                        r.copy_ue(); // pps id
                        r.copy(log2_frame_num);
                        if t == bits::NAL_IDR {
                            r.copy_ue(); // idr_pic_id
                            since_idr = 0;
                        }
                        r.put((2 * since_idr) % 256, 8);
                        since_idr += 1;
                        r.finish(nal[0])
                    }
                    _ => nal.to_vec(),
                };
                data.extend_from_slice(&nal);
            }
            EncodedPacket::new(
                CodecId::H264,
                BitstreamFormat::AnnexB,
                p.pts(),
                p.dts(),
                p.keyframe(),
                Bytes::from(data),
            )
            .unwrap()
        })
        .collect()
}

/// Each picture of `packets`, the packet index after whose drain it came out, and its
/// stamp; pictures are let go at once, as the guest source does.
fn outputs(packets: &[EncodedPacket], target: DecodeOutput) -> (Vec<usize>, Vec<Timestamp>) {
    let mut d = session(target, 3);
    let mut late = Vec::new();
    let mut stamps = Vec::new();
    let mut frames = Vec::new();
    for (i, p) in packets.iter().enumerate() {
        d.submit(p).unwrap();
        d.drain(&mut frames).unwrap();
        if frames.is_empty() {
            late.push(i);
        }
        stamps.extend(frames.drain(..).map(|f| f.timestamp()));
    }
    d.flush(&mut frames).unwrap();
    stamps.extend(frames.drain(..).map(|f| f.timestamp()));
    (late, stamps)
}

/// A stream that orders pictures by POC (type 0) and does not state that none is
/// reordered, as a Mac's VideoToolbox sends, is still the live case: each picture comes
/// out at the drain after its own packet, with its own stamp (backend-ports.md, video
/// decoder invariant 5). Guest video from a Mac was about 200 ms behind its sound on
/// Windows (2026-11-28).
#[test]
fn a_stream_that_allows_reordering_is_decoded_without_delay() {
    let Some(clip) = clip(30) else { return };
    let expected: Vec<_> = clip.packets.iter().map(EncodedPacket::pts).collect();
    let mut wrong = Vec::new();
    for reordering in [None, Some(4), Some(16)] {
        let packets = as_poc_type_0(&clip.packets, reordering);
        for target in [Some(DecodeOutput::system()), native_target()]
            .into_iter()
            .flatten()
        {
            let (late, stamps) = outputs(&packets, target);
            let right = stamps == expected;
            eprintln!(
                "POC type 0, reordering {reordering:?}, {:?}: {} of {} packets without their picture at once, {} pictures, stamps right: {right}",
                target.accept,
                late.len(),
                packets.len(),
                stamps.len()
            );
            if !late.is_empty() || !right {
                wrong.push((reordering, target.accept, late, stamps));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// Packets of a clip a Mac's VideoToolbox wrote (`rbs-codec-videotoolbox` test
/// `live_clip`, `RBS_VT_CLIP_OUT`): `[pts ns u64 LE][keyframe u8][len u32 LE][filler u32
/// LE][Annex B]`. With `filler`, each packet gets back a filler data NAL unit of the size
/// the encoder's CBR padding took.
fn read_clip(bytes: &[u8], filler: bool) -> Vec<EncodedPacket> {
    let mut packets = Vec::new();
    let mut at = 0;
    while at + 17 <= bytes.len() {
        let pts = u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
        let keyframe = bytes[at + 8] == 1;
        let len = u32::from_le_bytes(bytes[at + 9..at + 13].try_into().unwrap()) as usize;
        let pad = u32::from_le_bytes(bytes[at + 13..at + 17].try_into().unwrap()) as usize;
        let mut data = bytes[at + 17..at + 17 + len].to_vec();
        if filler && pad > 6 {
            data.extend_from_slice(&[0, 0, 0, 1, 0x0c]);
            data.extend(std::iter::repeat_n(0xff, pad - 6));
            data.push(0x80);
        }
        let pts = Timestamp::from_nanos(pts);
        packets.push(
            EncodedPacket::new(
                CodecId::H264,
                BitstreamFormat::AnnexB,
                pts,
                pts,
                keyframe,
                Bytes::from(data),
            )
            .unwrap(),
        );
        at += 17 + len;
    }
    packets
}

/// A real Mac stream (`RBS_VT_CLIP_IN=<file>`, frame `i` the flat grey
/// `40 + 6 * (i % 30)`): each picture comes out at the drain after its own packet and
/// shows its own stamp's grey, as the guest source decodes it. Guest video from a Mac
/// was about 300 ms behind its sound on Windows while the Mac's own recording was in
/// sync (2026-11-29). Skipped without the variable.
#[test]
fn a_mac_clip_shows_each_stamps_own_picture_at_once() {
    let Some(path) = std::env::var_os("RBS_VT_CLIP_IN") else {
        eprintln!("RBS_VT_CLIP_IN not set: skipped");
        return;
    };
    let bytes = std::fs::read(path).unwrap();
    let mut failed = Vec::new();
    for filler in [false, true] {
        for target in [Some(DecodeOutput::system()), native_target()]
            .into_iter()
            .flatten()
        {
            if let Some(problem) = mac_clip_problem(&read_clip(&bytes, filler), target) {
                failed.push((filler, target.accept, problem));
            }
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}

/// What is wrong when `packets` go through the guest's session to `target`, or `None`.
/// A system-memory picture's grey is checked; a native one only for its timing.
fn mac_clip_problem(packets: &[EncodedPacket], target: DecodeOutput) -> Option<String> {
    let grey = |i: usize| 40 + 6 * (i % 30) as u8;
    let mut d = session(target, 3);
    let mut frames = Vec::new();
    let mut late = Vec::new();
    let mut wrong = Vec::new();
    let mut shown = 0;
    for (i, p) in packets.iter().enumerate() {
        d.submit(p).unwrap();
        d.drain(&mut frames).unwrap();
        if frames.is_empty() {
            late.push(i);
        }
        for f in frames.drain(..) {
            let index = packets
                .iter()
                .position(|q| q.pts() == f.timestamp())
                .unwrap();
            if let FramePayload::System(system) = f.payload() {
                let (luma, stride) = system.plane(0).unwrap();
                let size = f.format().size;
                let got = luma[(size.height as usize / 2) * stride + size.width as usize / 2];
                if got.abs_diff(grey(index)) > 2 {
                    wrong.push((i, index, grey(index), got));
                }
            }
            shown += 1;
        }
    }
    let line = format!(
        "{:?}: {} packets, {shown} pictures; packets without their picture at once {late:?}; wrong (packet, stamp index, want, got) {wrong:?}",
        target.accept,
        packets.len()
    );
    eprintln!("{line}");
    (!late.is_empty() || !wrong.is_empty() || shown != packets.len()).then_some(line)
}
