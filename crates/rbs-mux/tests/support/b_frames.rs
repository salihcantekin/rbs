//! Shared by the B-frame tests of the muxers (ADR-0211), included with `#[path]`:
//! real H.264 with 3 B-frames and AAC from the `ffmpeg` command-line tool, labelled as
//! a hardware encoder session labels reordered pictures, muxed, and checked with
//! `ffmpeg` and `ffprobe`. The tools only make and check test data.

use std::path::{Path, PathBuf};
use std::process::Command;

use rbs_core::media::{
    AudioFormat, BitstreamFormat, Bytes, ChunkKind, CodecId, ColorSpace, ContainerId,
    EncodedPacket, MuxChunk, PixelFormat, Size, StreamDescriptor, StreamIndex, StreamParams,
    VideoFormat,
};
use rbs_core::time::Timestamp;
use rbs_core::timing::{Cadence, FrameRate, SampleRate};
use rbs_media_format::avc::AvcConfig;
use rbs_media_format::nal::{self, h264};
use rbs_mux::{MuxerConfig, MuxerFactory};

/// B-frames between reference frames, and so the session's reorder depth.
const DEPTH: u64 = 3;
const SECONDS: u64 = 4;
const FRAMES: usize = (SECONDS * 30) as usize;

fn tool(name: &str, args: &[&str]) -> String {
    let out = Command::new(name)
        .args(["-hide_banner", "-v", "error"])
        .args(args)
        .output()
        .unwrap_or_else(|e| panic!("{name} is installed: {e}"));
    assert!(
        out.status.success() && out.stderr.is_empty(),
        "{name} {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn path(p: &Path) -> &str {
    p.to_str().unwrap()
}

/// An access unit: whether it is an IDR, and its Annex B bytes.
type AccessUnit = (bool, Vec<u8>);

/// Splits an Annex B stream with access unit delimiters into access units.
fn access_units(stream: &[u8]) -> Vec<AccessUnit> {
    let mut units: Vec<AccessUnit> = Vec::new();
    for nal in nal::annexb_units(stream) {
        let kind = nal::h264_type(nal);
        if kind == Some(h264::AUD) || units.is_empty() {
            units.push((false, Vec::new()));
        }
        let au = units.last_mut().unwrap();
        au.0 |= kind == Some(h264::IDR);
        au.1.extend_from_slice(&[0, 0, 0, 1]);
        au.1.extend_from_slice(nal);
    }
    units
}

/// Splits an ADTS stream into raw AAC frames.
fn adts_frames(mut stream: &[u8]) -> Vec<Vec<u8>> {
    let mut frames = Vec::new();
    while stream.len() >= 7 {
        let len = (usize::from(stream[3] & 0x3) << 11)
            | (usize::from(stream[4]) << 3)
            | usize::from(stream[5] >> 5);
        let header = if stream[1] & 1 == 0 { 9 } else { 7 };
        frames.push(stream[header..len].to_vec());
        stream = &stream[len..];
    }
    frames
}

/// The file a seekable output writes: the byte stream with the patches applied.
fn file_bytes(chunks: &[MuxChunk]) -> Vec<u8> {
    let mut bytes: Vec<u8> = chunks
        .iter()
        .filter(|c| c.is_sequential())
        .flat_map(|c| c.data.iter().copied())
        .collect();
    for c in chunks {
        if let ChunkKind::Patch { offset } = c.kind {
            let at = usize::try_from(offset).unwrap();
            bytes[at..at + c.data.len()].copy_from_slice(&c.data);
        }
    }
    bytes
}

/// Makes the inputs: `in.h264` (Annex B with delimiters, coding order), the display
/// index of each of its access units, and `in.aac`.
fn inputs(dir: &Path) -> (Vec<AccessUnit>, Vec<u64>, PathBuf) {
    let reference = dir.join("ref.mkv");
    tool(
        "ffmpeg",
        &[
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x240:rate=30:duration=4",
            "-c:v",
            "libx264",
            "-bf",
            "3",
            "-g",
            "30",
            "-keyint_min",
            "30",
            "-sc_threshold",
            "0",
            "-threads",
            "1",
            path(&reference),
        ],
    );
    let video = dir.join("in.h264");
    tool(
        "ffmpeg",
        &[
            "-y",
            "-i",
            path(&reference),
            "-c",
            "copy",
            "-bsf:v",
            "h264_mp4toannexb,h264_metadata=aud=insert",
            "-f",
            "h264",
            path(&video),
        ],
    );
    let times = tool(
        "ffprobe",
        &[
            "-select_streams",
            "v:0",
            "-show_entries",
            "packet=pts_time",
            "-of",
            "csv=p=0",
            path(&reference),
        ],
    );
    let display: Vec<u64> = times
        .lines()
        .map(|t| (t.trim().parse::<f64>().unwrap() * 30.0).round() as u64)
        .collect();
    let audio = dir.join("in.aac");
    tool(
        "ffmpeg",
        &[
            "-y",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=4",
            "-ac",
            "2",
            "-c:a",
            "aac",
            path(&audio),
        ],
    );
    let units = access_units(&std::fs::read(&video).unwrap());
    assert_eq!(units.len(), FRAMES);
    assert_eq!(display.len(), FRAMES);
    assert!(
        display.windows(2).any(|w| w[1] < w[0]),
        "the clip has reordered pictures"
    );
    (units, display, audio)
}

/// The labels of ADR-0211 decision 3 for packet `n` (coding order) showing frame
/// `shown`: pts = that frame's time; dts = the time of frame `n - DEPTH`, or before
/// the first frame by whole intervals.
fn label(frames: &Cadence, n: u64, shown: u64) -> (Timestamp, Timestamp) {
    let pts = frames.time_of(shown);
    let dts = if n >= DEPTH {
        frames.time_of(n - DEPTH)
    } else {
        frames.time_of(0) - FrameRate::FPS_30.frame_duration() * u32::try_from(DEPTH - n).unwrap()
    };
    (pts, dts)
}

/// The first CSV field of an `ffprobe` line (side data may follow it) in seconds.
fn seconds(line: &str) -> f64 {
    line.split(',').next().unwrap().trim().parse().unwrap()
}

/// Muxes the clip with `factory` into `<dir>/out.<ext>` and checks it with FFmpeg.
pub fn check(factory: &dyn MuxerFactory, container: ContainerId, ext: &str) {
    let dir = std::env::temp_dir().join(format!("rbs-b-frames-{ext}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (units, display, audio) = inputs(&dir);

    let mut avcc = Vec::new();
    AvcConfig::from_annexb(&units[0].1, &mut avcc)
        .unwrap()
        .unwrap();
    let video_stream = StreamDescriptor::new(
        CodecId::H264,
        BitstreamFormat::AnnexB,
        Bytes::from(avcc),
        StreamParams::video(
            VideoFormat::new(
                Size::new(320, 240),
                PixelFormat::Nv12,
                ColorSpace::BT709_LIMITED,
            ),
            FrameRate::FPS_30,
        ),
    );
    let audio_stream = StreamDescriptor::new(
        CodecId::Aac,
        BitstreamFormat::Raw,
        Bytes::from_static(&[0x11, 0x90]),
        StreamParams::audio(AudioFormat::STEREO_48K, 1024),
    );
    let config = MuxerConfig::new(container, vec![video_stream, audio_stream]);
    let mut muxer = factory.create(&config).unwrap();

    // Video and audio start at the same master-clock time.
    let origin = Timestamp::from_nanos(5_000_000_000);
    let frames = Cadence::frames(origin, FrameRate::FPS_30);
    let mut packets: Vec<(StreamIndex, EncodedPacket)> = Vec::new();
    for (n, ((key, au), shown)) in units.into_iter().zip(&display).enumerate() {
        let (pts, dts) = label(&frames, n as u64, *shown);
        assert!(dts <= pts, "packet {n}: the depth covers x264's order");
        let p = EncodedPacket::new(
            CodecId::H264,
            BitstreamFormat::AnnexB,
            pts,
            dts,
            key,
            au.into(),
        );
        packets.push((StreamIndex(0), p.unwrap()));
    }
    for (i, frame) in adts_frames(&std::fs::read(&audio).unwrap())
        .into_iter()
        .enumerate()
    {
        let t = origin + SampleRate::HZ_48000.duration_of(i as u64 * 1024);
        let p = EncodedPacket::new(CodecId::Aac, BitstreamFormat::Raw, t, t, true, frame.into());
        packets.push((StreamIndex(1), p.unwrap()));
    }
    // The order an output worker hands them over: by dts.
    packets.sort_by_key(|(s, p)| (p.dts(), *s));
    let mut chunks = Vec::new();
    muxer.begin(&mut chunks).unwrap();
    for (stream, packet) in &packets {
        muxer.write(*stream, packet, &mut chunks).unwrap();
    }
    muxer.finish(&mut chunks).unwrap();
    let out = dir.join(format!("out.{ext}"));
    std::fs::write(&out, file_bytes(&chunks)).unwrap();

    // Every frame decodes without an error message.
    tool("ffmpeg", &["-i", path(&out), "-f", "null", "-"]);
    // In display order, one frame interval apart.
    let shown = tool(
        "ffprobe",
        &[
            "-select_streams",
            "v:0",
            "-show_entries",
            "frame=best_effort_timestamp_time",
            "-of",
            "csv=p=0",
            path(&out),
        ],
    );
    let shown: Vec<f64> = shown.lines().map(seconds).collect();
    assert_eq!(shown.len(), FRAMES);
    for (i, w) in shown.windows(2).enumerate() {
        let step = w[1] - w[0];
        assert!((step - 1.0 / 30.0).abs() < 0.0015, "frame {i}: step {step}");
    }
    // Audio and video start together.
    let first = |stream: &str| -> f64 {
        let t = tool(
            "ffprobe",
            &[
                "-select_streams",
                stream,
                "-read_intervals",
                "%+#1",
                "-show_entries",
                "frame=best_effort_timestamp_time",
                "-of",
                "csv=p=0",
                path(&out),
            ],
        );
        seconds(t.lines().next().unwrap())
    };
    let (video_start, audio_start) = (first("v:0"), first("a:0"));
    assert!(
        (video_start - audio_start).abs() < 0.0015,
        "video starts at {video_start}, audio at {audio_start}"
    );
    // A seek to the keyframe at 2 s gives the picture a full decode shows there.
    let md5 = |args: &[&str]| -> Vec<String> {
        let mut all = args.to_vec();
        all.extend(["-i", path(&out), "-map", "0:v", "-f", "framemd5", "-"]);
        tool("ffmpeg", &all)
            .lines()
            .filter(|l| !l.starts_with('#'))
            .map(|l| l.rsplit(',').next().unwrap().trim().to_owned())
            .collect()
    };
    let full = md5(&[]);
    assert_eq!(full.len(), FRAMES);
    // `-ss` counts from the file's start time, which a fragmented MP4 without an edit
    // list puts at its media time 0 (the earliest dts).
    let start = seconds(&tool(
        "ffprobe",
        &[
            "-show_entries",
            "format=start_time",
            "-of",
            "csv=p=0",
            path(&out),
        ],
    ));
    let seek = format!("{:.3}", video_start - start + 2.0);
    let sought = md5(&["-ss", &seek]);
    assert_eq!(sought.len(), FRAMES - 60, "the seek lands on frame 60");
    assert_eq!(sought[0], full[60], "the seek shows frame 60");
    let _ = std::fs::remove_dir_all(&dir);
}
