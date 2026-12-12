//! A live clip from this Mac's hardware H.264 encoder with the guest share's settings
//! (CBR, keyframe every 60 frames, no B-frames, High profile), whose frame `i` is the
//! flat grey `40 + 6 * (i % 30)`. Each decoded picture must show its own stamp's grey,
//! here with VideoToolbox. Guest video from a Mac was about 300 ms behind its sound on
//! Windows while its own recording was in sync (2026-11-29); the clip lets the Windows
//! decoder be tested with what a Mac really sends.
//!
//! `RBS_VT_CLIP_OUT=<file>` also writes the clip (format in [`write`], without the CBR
//! filler) and prints it as hex lines with a running FNV-1a check, so it can be carried
//! to another machine.

#![cfg(target_os = "macos")]
#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

mod decode_support;

use decode_support::{Encoder, FIRST, STEP_NS, clip_on};
use rbs_codec::h264;
use rbs_codec::{RateControl, VideoDecoder, VideoDecoderConfig};
use rbs_codec_videotoolbox::{VideoToolboxDecoderFactory, VideoToolboxFactory};
use rbs_core::media::{EncodedPacket, FramePayload, Size, VideoFrame};

/// Size and frames; `RBS_VT_CLIP_SIZE=1080p` makes 60 frames at 1920x1080 at the
/// share's 6 Mbit/s instead (a hardware encoder may split a large frame into slices).
fn shape() -> (u32, u32, usize, u64) {
    if std::env::var("RBS_VT_CLIP_SIZE").is_ok_and(|v| v == "1080p") {
        (1920, 1080, 60, 6_000_000)
    } else {
        (320, 180, 90, 1_000_000)
    }
}

fn grey(i: usize) -> u8 {
    40 + 6 * (i % 30) as u8
}

/// Packets as `[pts ns u64 LE][keyframe u8][len u32 LE][filler u32 LE][Annex B bytes]`
/// each. Filler data NAL units (type 12: CBR padding, about 4 KB a frame) are left
/// out so the clip stays small; `filler` is the bytes they took, so the reader can put
/// one back.
fn write(packets: &[EncodedPacket]) -> Vec<u8> {
    let mut out = Vec::new();
    for p in packets {
        let mut data = Vec::new();
        let mut filler = 0u32;
        for nal in h264::nal_units(p.data()) {
            if nal.first().is_some_and(|b| b & 0x1f == 12) {
                filler += nal.len() as u32 + 4;
                continue;
            }
            data.extend_from_slice(&[0, 0, 0, 1]);
            data.extend_from_slice(nal);
        }
        out.extend_from_slice(&p.pts().as_nanos().to_le_bytes());
        out.push(u8::from(p.keyframe()));
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&filler.to_le_bytes());
        out.extend_from_slice(&data);
    }
    out
}

fn fnv(hash: u64, bytes: &[u8]) -> u64 {
    bytes.iter().fold(hash, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

fn centre_luma(frame: &VideoFrame) -> u8 {
    let FramePayload::System(system) = frame.payload() else {
        panic!("system memory output expected");
    };
    let (luma, stride) = system.plane(0).unwrap();
    let size = frame.format().size;
    luma[(size.height as usize / 2) * stride + size.width as usize / 2]
}

#[test]
fn a_hardware_live_clip_shows_each_stamps_own_picture() {
    let (w, h, frames, bitrate_bps) = shape();
    let encoder = Encoder {
        factory: VideoToolboxFactory::new(),
        rate_control: RateControl::Cbr { bitrate_bps },
        keyframe_frames: 60,
    };
    let mut paint = |nv12: &mut [u8], width: usize, height: usize, index: usize| {
        let (luma, chroma) = nv12.split_at_mut(width * height);
        luma.fill(grey(index));
        chroma.fill(128);
    };
    let packets = match clip_on(&encoder, w, h, frames, FIRST, STEP_NS, &mut paint) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("no hardware H.264 encoder ({e}): skipped");
            return;
        }
    };
    let config = VideoDecoderConfig::h264_annex_b(Size::new(1920, 1088));
    let mut d = VideoToolboxDecoderFactory::new()
        .create_session(&config)
        .unwrap();
    let mut out = Vec::new();
    let mut wrong = Vec::new();
    let mut held_after = Vec::new();
    for (i, p) in packets.iter().enumerate() {
        d.submit(p).unwrap();
        d.drain(&mut out).unwrap();
        if out.is_empty() {
            held_after.push(i);
        }
        for f in out.drain(..) {
            let index = packets
                .iter()
                .position(|q| q.pts() == f.timestamp())
                .unwrap();
            let got = centre_luma(&f);
            if got.abs_diff(grey(index)) > 2 {
                wrong.push((index, grey(index), got));
            }
        }
    }
    let sizes: Vec<usize> = packets.iter().map(|p| p.data().len()).collect();
    let kinds: Vec<Vec<u8>> = packets
        .iter()
        .map(|p| {
            h264::nal_units(p.data())
                .filter_map(|n| n.first().map(|b| b & 0x1f))
                .collect()
        })
        .collect();
    eprintln!("packet sizes {sizes:?}; packets without a picture at once {held_after:?}");
    eprintln!(
        "NAL types of packets 0, 1 and 30: {:?} {:?} {:?}",
        kinds[0],
        kinds[1],
        kinds.get(30)
    );
    if let Some(path) = std::env::var_os("RBS_VT_CLIP_OUT") {
        let bytes = write(&packets);
        std::fs::write(&path, &bytes).unwrap();
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        eprintln!("clip {} bytes", bytes.len());
        for (n, line) in bytes.chunks(48).enumerate() {
            hash = fnv(hash, line);
            let hex: String = line.iter().map(|b| format!("{b:02x}")).collect();
            eprintln!("L{n:04} {hex} {:016x}", hash);
        }
    }
    assert!(
        wrong.is_empty(),
        "pictures with another stamp's grey: {wrong:?}"
    );
}
