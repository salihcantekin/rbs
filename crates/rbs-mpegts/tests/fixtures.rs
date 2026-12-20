//! The demuxer on FFmpeg and x264 output (see `fixtures/README.md`): unit counts,
//! decode order, PTS minus DTS, reorder depth and keyframes.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use rbs_mpegts::{AccessUnit, Counters, Demuxer, Event, Program, StreamKind};

struct Demuxed {
    program: Program,
    video: Vec<AccessUnit>,
    audio: Vec<AccessUnit>,
    pcrs: Vec<i64>,
    counters: Counters,
}

fn demux(bytes: &[u8], chunk: usize) -> Demuxed {
    let mut demuxer = Demuxer::new();
    let mut events = Vec::new();
    for part in bytes.chunks(chunk) {
        demuxer.feed(part);
        events.extend(std::iter::from_fn(|| demuxer.poll()));
    }
    demuxer.flush();
    events.extend(std::iter::from_fn(|| demuxer.poll()));
    let mut program = None;
    let (mut video, mut audio, mut pcrs) = (Vec::new(), Vec::new(), Vec::new());
    for event in events {
        match event {
            Event::Program(p) => {
                assert!(program.is_none(), "one program");
                program = Some(p);
            }
            Event::AccessUnit(u) if u.kind == StreamKind::H264 => video.push(u),
            Event::AccessUnit(u) => audio.push(u),
            Event::Pcr { value, .. } => pcrs.push(value),
            Event::Discontinuity { .. } => panic!("no discontinuity in a clean file"),
        }
    }
    Demuxed {
        program: program.unwrap(),
        video,
        audio,
        pcrs,
        counters: demuxer.counters(),
    }
}

/// The most decoded pictures waiting at once for a picture shown before them: for
/// each picture, those decoded earlier but shown later.
fn reorder_depth(video: &[AccessUnit]) -> usize {
    video
        .iter()
        .enumerate()
        .map(|(i, unit)| {
            video[..i]
                .iter()
                .filter(|earlier| earlier.pts > unit.pts)
                .count()
        })
        .max()
        .unwrap_or(0)
}

/// Checks what every fixture shares and returns the PTS minus DTS of each picture.
fn check_common(d: &Demuxed) -> Vec<i64> {
    assert_eq!(d.program.video.unwrap().stream_type, 0x1b);
    assert_eq!(d.program.audio.unwrap().stream_type, 0x0f);
    assert!(d.program.dropped.is_empty());
    assert_eq!(d.video.len(), 30);
    assert_eq!(d.audio.len(), 48);
    let c = d.counters;
    assert_eq!(
        (
            c.sync_losses,
            c.continuity_errors,
            c.pes_errors,
            c.section_errors,
            c.adts_errors,
            c.malformed_packets
        ),
        (0, 0, 0, 0, 0, 0)
    );
    // Decode order: DTS rises by one frame (3000 ticks at 30 fps).
    let dts: Vec<i64> = d.video.iter().map(|u| u.dts.unwrap()).collect();
    assert!(dts.windows(2).all(|w| w[1] - w[0] == 3000), "{dts:?}");
    // Presentation times are every frame once.
    let mut pts: Vec<i64> = d.video.iter().map(|u| u.pts.unwrap()).collect();
    pts.sort_unstable();
    assert!(pts.windows(2).all(|w| w[1] - w[0] == 3000), "{pts:?}");
    // IDR pictures at 0 and 15 (GOP 15), and only there.
    let keyframes: Vec<usize> = (0..30).filter(|&i| d.video[i].keyframe).collect();
    assert_eq!(keyframes, vec![0, 15]);
    assert!(
        d.video
            .iter()
            .all(|u| !u.loss && u.data.starts_with(&[0, 0, 0, 1]))
    );
    // Audio: 1024 samples at 48 kHz apart (1920 ticks), each a whole ADTS frame.
    let apts: Vec<i64> = d.audio.iter().map(|u| u.pts.unwrap()).collect();
    assert!(apts.windows(2).all(|w| w[1] - w[0] == 1920), "{apts:?}");
    for unit in &d.audio {
        let header = unit.adts.unwrap();
        assert_eq!(
            (
                header.object_type,
                header.sample_rate,
                header.channel_config
            ),
            (2, 48_000, 2)
        );
        assert_eq!(header.frame_length, unit.data.len());
    }
    // The PCR leads the stamps and only rises.
    assert!(!d.pcrs.is_empty());
    assert!(d.pcrs.windows(2).all(|w| w[1] >= w[0]));
    assert!(d.pcrs[0] / 300 <= dts[0]);
    d.video
        .iter()
        .map(|u| u.pts.unwrap() - u.dts.unwrap())
        .collect()
}

#[test]
fn x264_defaults_with_b_pyramid() {
    let d = demux(include_bytes!("fixtures/x264-default.ts"), 1316);
    let offsets = check_common(&d);
    assert!(offsets.iter().all(|&o| o >= 0));
    assert_eq!(offsets.iter().max(), Some(&15_000));
    assert_eq!(reorder_depth(&d.video), 2);
}

#[test]
fn x264_b_frames_without_pyramid() {
    let d = demux(include_bytes!("fixtures/x264-bframes-no-pyramid.ts"), 1316);
    let offsets = check_common(&d);
    assert!(offsets.iter().all(|&o| o >= 0));
    assert_eq!(offsets.iter().max(), Some(&12_000));
    assert_eq!(reorder_depth(&d.video), 1);
}

#[test]
fn x264_baseline_has_no_reordering() {
    let d = demux(include_bytes!("fixtures/x264-baseline.ts"), 1316);
    let offsets = check_common(&d);
    assert!(offsets.iter().all(|&o| o == 0));
    assert_eq!(reorder_depth(&d.video), 0);
}

#[test]
fn chunking_does_not_change_the_result() {
    let bytes = include_bytes!("fixtures/x264-default.ts");
    let whole = demux(bytes, bytes.len());
    for chunk in [1, 7, 188, 1000, 1316] {
        let d = demux(bytes, chunk);
        assert_eq!(d.video, whole.video, "chunk {chunk}");
        assert_eq!(d.audio, whole.audio, "chunk {chunk}");
        assert_eq!(d.pcrs, whole.pcrs, "chunk {chunk}");
    }
}
