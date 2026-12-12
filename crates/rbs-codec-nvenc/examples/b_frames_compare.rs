//! Encodes the same video through this adapter with 0 and with 3 B-frames at constant
//! quality and prints the sizes, so the saving of ADR-0211 is measured on identical
//! pictures. The input is decoded by the `ffmpeg` command-line tool (piped NV12); each
//! result is written as an IVF (AV1) or Annex B (H.264, HEVC) file next to the input
//! directory's temp folder for an SSIM check with `ffmpeg`.
//!
//! `cargo run --release -p rbs-codec-nvenc --example b_frames_compare -- <input> [seconds] [av1|h264|hevc] [quality]`

#![allow(clippy::unwrap_used, clippy::expect_used)] // A measurement tool.

#[cfg(all(
    any(target_os = "windows", target_os = "linux"),
    target_pointer_width = "64"
))]
fn main() {
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};

    use rbs_codec::{RateControl, VideoEncoder, VideoEncoderConfig};
    use rbs_codec_nvenc::NvencFactory;
    use rbs_core::media::{
        Bytes, CodecId, ColorSpace, MemoryKind, PixelFormat, PlaneLayout, Size, SystemFrame,
        VideoFormat, VideoFrame,
    };
    use rbs_core::time::Timestamp;
    use rbs_core::timing::{Cadence, FrameRate};

    let args: Vec<String> = std::env::args().collect();
    let input = args.get(1).expect("input file");
    let seconds: u32 = args.get(2).map_or(30, |s| s.parse().unwrap());
    let (codec, ext) = match args.get(3).map_or("av1", String::as_str) {
        "h264" => (CodecId::H264, "h264"),
        "hevc" => (CodecId::Hevc, "hevc"),
        _ => (CodecId::Av1, "ivf"),
    };
    let quality: u8 = args.get(4).map_or(23, |s| s.parse().unwrap());
    let (w, h) = (1920_usize, 1080_usize);
    let format = VideoFormat::new(
        Size::new(w as u32, h as u32),
        PixelFormat::Nv12,
        ColorSpace::BT709_LIMITED,
    );
    let rate = FrameRate::FPS_30;
    let dir = std::env::temp_dir();

    for b in [0_u32, 3] {
        let mut decoder = Command::new("ffmpeg")
            .args(["-v", "error", "-i", input, "-t", &seconds.to_string()])
            .args(["-vf", "scale=1920:1080,fps=30", "-pix_fmt", "nv12"])
            .args(["-f", "rawvideo", "-"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("ffmpeg is installed");
        let mut pipe = decoder.stdout.take().unwrap();
        let config = VideoEncoderConfig::new(
            codec,
            format,
            rate,
            MemoryKind::System,
            RateControl::ConstantQuality { level: quality },
        )
        .with_max_b_frames(b);
        let mut session = NvencFactory::new().create_session(&config).unwrap();
        let cadence = Cadence::frames(Timestamp::from_nanos(1_000_000_000), rate);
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
        let mut packets = Vec::new();
        let mut buf = vec![0_u8; w * h * 3 / 2];
        let mut n = 0_u64;
        while pipe.read_exact(&mut buf).is_ok() {
            let frame = SystemFrame::new(format, Bytes::from(buf.clone()), &planes).unwrap();
            let frame = VideoFrame::system(cadence.time_of(n), frame, None);
            session.submit(&frame).unwrap();
            session.drain(&mut packets).unwrap();
            n += 1;
        }
        session.flush(&mut packets).unwrap();
        decoder.wait().unwrap();
        let bytes: usize = packets.iter().map(|p| p.data().len()).sum();
        let out = dir.join(format!("rbs-b{b}.{ext}"));
        let mut file = std::fs::File::create(&out).unwrap();
        if codec == CodecId::Av1 {
            // IVF: 32-byte file header, then a 12-byte header per temporal unit.
            let mut header = Vec::with_capacity(32);
            header.extend_from_slice(b"DKIF");
            header.extend_from_slice(&0_u16.to_le_bytes());
            header.extend_from_slice(&32_u16.to_le_bytes());
            header.extend_from_slice(b"AV01");
            header.extend_from_slice(&(w as u16).to_le_bytes());
            header.extend_from_slice(&(h as u16).to_le_bytes());
            header.extend_from_slice(&30_u32.to_le_bytes());
            header.extend_from_slice(&1_u32.to_le_bytes());
            header.extend_from_slice(&(packets.len() as u32).to_le_bytes());
            header.extend_from_slice(&0_u32.to_le_bytes());
            file.write_all(&header).unwrap();
            for (i, p) in packets.iter().enumerate() {
                file.write_all(&(p.data().len() as u32).to_le_bytes())
                    .unwrap();
                file.write_all(&(i as u64).to_le_bytes()).unwrap();
                file.write_all(p.data()).unwrap();
            }
        } else {
            for p in &packets {
                file.write_all(p.data()).unwrap();
            }
        }
        let mbps = bytes as f64 * 8.0 / (n as f64 / 30.0) / 1e6;
        println!(
            "b={b}: {n} frames, {} packets, {bytes} bytes, {mbps:.2} Mbit/s -> {}",
            packets.len(),
            out.display()
        );
    }
}

#[cfg(not(all(
    any(target_os = "windows", target_os = "linux"),
    target_pointer_width = "64"
)))]
fn main() {}
