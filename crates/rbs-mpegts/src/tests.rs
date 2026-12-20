//! Unit and property tests of the demuxer (spec "Conformance tests").

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use crate::test_stream::{
    Adaptation, Rng, TsWriter, adts_frame, h264_unit, long_section, pes_bytes, pmt_section,
};
use crate::{
    AccessUnit, Counters, Demuxer, DiscontinuityKind, Event, MAX_ACCESS_UNIT, PACKET_SIZE,
    StreamInfo, StreamKind,
};

const PMT: u16 = 0x1000;
const VIDEO: u16 = 0x100;
const AUDIO: u16 = 0x101;

fn drain(demuxer: &mut Demuxer) -> Vec<Event> {
    std::iter::from_fn(|| demuxer.poll()).collect()
}

fn demux(bytes: &[u8]) -> (Vec<Event>, Counters) {
    let mut demuxer = Demuxer::new();
    demuxer.feed(bytes);
    demuxer.flush();
    (drain(&mut demuxer), demuxer.counters())
}

fn units(events: &[Event]) -> Vec<&AccessUnit> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::AccessUnit(u) => Some(u),
            _ => None,
        })
        .collect()
}

fn video_units(events: &[Event]) -> Vec<&AccessUnit> {
    units(events)
        .into_iter()
        .filter(|u| u.kind == StreamKind::H264)
        .collect()
}

fn audio_units(events: &[Event]) -> Vec<&AccessUnit> {
    units(events)
        .into_iter()
        .filter(|u| u.kind == StreamKind::AacAdts)
        .collect()
}

fn with_program() -> TsWriter {
    let mut w = TsWriter::default();
    w.pat(1, PMT);
    w.pmt(PMT, 1, 0, VIDEO, &[(0x1b, VIDEO), (0x0f, AUDIO)]);
    w
}

/// A stream of `frames` video units (IDR every 30) and two ADTS frames per audio PES.
fn sample_stream(frames: u64, seed: u8) -> (Vec<u8>, Vec<Vec<u8>>) {
    let mut w = with_program();
    let mut sent = Vec::new();
    for i in 0..frames {
        let kind = if i % 30 == 0 { 5 } else { 1 };
        let unit = h264_unit(
            kind,
            300 + (i as usize * 97) % 2000,
            seed.wrapping_add(i as u8),
        );
        let dts = 90_000 + i * 3000;
        let pcr = Some((dts - 6000, 0));
        w.pes(VIDEO, 0xe0, Some(dts + 6000), Some(dts), &unit, false, pcr);
        sent.push(unit);
        if i % 2 == 0 {
            let mut es = adts_frame(3, 2, &[i as u8; 200]);
            es.extend(adts_frame(3, 2, &[i as u8 ^ 0x55; 180]));
            w.pes(AUDIO, 0xc0, Some(dts), None, &es, true, None);
        }
    }
    (w.out, sent)
}

#[test]
fn finds_the_program_and_its_streams() {
    let (events, counters) = demux(&with_program().out);
    assert_eq!(
        events,
        vec![Event::Program(crate::Program {
            program_number: 1,
            pmt_pid: PMT,
            pcr_pid: VIDEO,
            video: Some(StreamInfo {
                pid: VIDEO,
                stream_type: 0x1b
            }),
            audio: Some(StreamInfo {
                pid: AUDIO,
                stream_type: 0x0f
            }),
            dropped: vec![],
        })]
    );
    assert_eq!(counters.section_errors, 0);
}

#[test]
fn video_and_audio_units_come_back_with_their_stamps() {
    let (bytes, sent) = sample_stream(40, 7);
    let (events, counters) = demux(&bytes);
    let video = video_units(&events);
    assert_eq!(video.len(), 40);
    for (i, (unit, sent)) in video.iter().zip(&sent).enumerate() {
        let dts = 90_000 + i as i64 * 3000;
        assert_eq!(unit.data, *sent);
        assert_eq!(unit.dts, Some(dts));
        assert_eq!(unit.pts, Some(dts + 6000));
        assert_eq!(unit.keyframe, i % 30 == 0);
        assert!(!unit.loss);
        assert_eq!(unit.end_offset % PACKET_SIZE as u64, 0);
    }
    let audio = audio_units(&events);
    assert_eq!(audio.len(), 40);
    for (i, unit) in audio.iter().enumerate() {
        let pes_pts = 90_000 + (i as i64 / 2) * 6000;
        // The second frame of each PES is 1024 samples at 48 kHz (1920 ticks) later.
        let expected = pes_pts + if i % 2 == 1 { 1920 } else { 0 };
        assert_eq!(unit.pts, Some(expected), "frame {i}");
        assert_eq!(unit.dts, unit.pts);
        let header = unit.adts.unwrap();
        assert_eq!(header.sample_rate, 48_000);
        assert_eq!(unit.payload().len(), if i % 2 == 0 { 200 } else { 180 });
    }
    let pcrs: Vec<i64> = events
        .iter()
        .filter_map(|e| match e {
            Event::Pcr { value, .. } => Some(*value),
            _ => None,
        })
        .collect();
    assert_eq!(pcrs.len(), 40);
    assert_eq!(pcrs[0], 84_000 * 300);
    assert_eq!(counters.access_units, 80);
    assert_eq!(
        Counters {
            packets: 0,
            access_units: 0,
            ..counters
        },
        Counters::default()
    );
}

#[test]
fn any_chunking_gives_the_same_events() {
    let (bytes, _) = sample_stream(12, 3);
    let (expected, _) = demux(&bytes);
    for size in 1..=400 {
        let mut demuxer = Demuxer::new();
        for chunk in bytes.chunks(size) {
            demuxer.feed(chunk);
        }
        demuxer.flush();
        assert_eq!(drain(&mut demuxer), expected, "chunk size {size}");
        assert_eq!(demuxer.counters().sync_losses, 0);
    }
}

#[test]
fn garbage_between_packets_is_skipped_and_resynced() {
    let (bytes, sent) = sample_stream(10, 1);
    let mut damaged = vec![0x12, 0x47, 0x00, 0x99];
    for (i, packet) in bytes.chunks(PACKET_SIZE).enumerate() {
        damaged.extend_from_slice(packet);
        if i == 20 {
            damaged.extend_from_slice(&[0x47, 0x47, 0x01, 0x02, 0x47]);
        }
    }
    let (events, counters) = demux(&damaged);
    let video = video_units(&events);
    assert_eq!(video.len(), 10);
    assert!(video.iter().zip(&sent).all(|(u, s)| u.data == *s));
    assert_eq!(counters.sync_losses, 1);
    assert_eq!(counters.skipped_bytes, 4 + 5);
}

#[test]
fn stamps_unwrap_across_2_pow_33_both_ways() {
    let wrap = 1u64 << 33;
    let mut w = with_program();
    for (i, dts) in [wrap - 6000, wrap - 3000, 0, 3000].into_iter().enumerate() {
        w.pes(
            VIDEO,
            0xe0,
            Some((dts + 3000) % wrap),
            Some(dts),
            &h264_unit(1, 10, i as u8),
            false,
            None,
        );
    }
    let (events, _) = demux(&w.out);
    let dts: Vec<i64> = video_units(&events)
        .iter()
        .map(|u| u.dts.unwrap())
        .collect();
    let base = (wrap - 6000) as i64;
    assert_eq!(dts, vec![base, base + 3000, base + 6000, base + 9000]);
    let pts: Vec<i64> = video_units(&events)
        .iter()
        .map(|u| u.pts.unwrap())
        .collect();
    assert_eq!(pts[1], base + 6000); // PTS 0 after the wrap lands past 2^33.

    // A stream stepping back across 0 at its start goes negative.
    let mut w = with_program();
    w.pes(
        VIDEO,
        0xe0,
        Some(100),
        None,
        &h264_unit(5, 10, 0),
        false,
        None,
    );
    w.pes(
        VIDEO,
        0xe0,
        Some(wrap - 200),
        None,
        &h264_unit(1, 10, 1),
        false,
        None,
    );
    let (events, _) = demux(&w.out);
    let pts: Vec<Option<i64>> = video_units(&events).iter().map(|u| u.pts).collect();
    assert_eq!(pts, vec![Some(100), Some(-200)]);
    // DTS equals PTS when the PES carries none.
    assert!(video_units(&events).iter().all(|u| u.dts == u.pts));
}

#[test]
fn pcr_carries_extension_epoch_and_discontinuity() {
    let mut w = with_program();
    w.pes(
        VIDEO,
        0xe0,
        Some(10_000),
        None,
        &h264_unit(5, 10, 0),
        false,
        Some((9_000, 299)),
    );
    w.packet(
        VIDEO,
        false,
        Adaptation {
            pcr: Some(((1u64 << 33) - 10, 0)),
            discontinuity: true,
        },
        &[],
    );
    w.packet(
        VIDEO,
        false,
        Adaptation {
            pcr: Some((5, 300)),
            discontinuity: false,
        },
        &[],
    );
    let (events, counters) = demux(&w.out);
    let pcrs: Vec<(i64, bool)> = events
        .iter()
        .filter_map(|e| match e {
            Event::Pcr {
                value,
                discontinuity,
                ..
            } => Some((*value, *discontinuity)),
            _ => None,
        })
        .collect();
    // The second PCR unwraps to the nearest value: before 0 in this epoch.
    assert_eq!(pcrs, vec![(9_000 * 300 + 299, false), (-10 * 300, true)]);
    assert_eq!(counters.malformed_packets, 1); // extension 300
}

#[test]
fn continuity_gap_marks_loss_and_duplicates_are_dropped() {
    let mut w = with_program();
    let first = w.out.len();
    w.pes(
        VIDEO,
        0xe0,
        Some(1000),
        None,
        &h264_unit(5, 800, 0),
        false,
        None,
    );
    let after_first = w.out.len();
    w.pes(
        VIDEO,
        0xe0,
        Some(4000),
        None,
        &h264_unit(1, 800, 1),
        false,
        None,
    );
    w.pes(
        VIDEO,
        0xe0,
        Some(7000),
        None,
        &h264_unit(1, 100, 2),
        false,
        None,
    );
    let packets: Vec<&[u8]> = w.out.chunks(PACKET_SIZE).collect();
    let mut stream = Vec::new();
    for (i, p) in packets.iter().enumerate() {
        let at = i * PACKET_SIZE;
        // Drop the second packet of the second unit; repeat the first packet of the first.
        if at == after_first + PACKET_SIZE {
            continue;
        }
        stream.extend_from_slice(p);
        if at == first {
            stream.extend_from_slice(p);
        }
    }
    let (events, counters) = demux(&stream);
    let video = video_units(&events);
    assert_eq!(video.len(), 3);
    assert_eq!(
        video.iter().map(|u| u.loss).collect::<Vec<_>>(),
        vec![false, true, false]
    );
    assert_eq!(video[0].data, h264_unit(5, 800, 0));
    assert_eq!(counters.continuity_errors, 1);
    assert_eq!(counters.duplicate_packets, 1);
    assert!(events.contains(&Event::Discontinuity {
        pid: VIDEO,
        kind: DiscontinuityKind::Continuity
    }));
}

#[test]
fn discontinuity_indicator_allows_a_counter_jump() {
    let mut w = with_program();
    w.pes(
        VIDEO,
        0xe0,
        Some(1000),
        None,
        &h264_unit(5, 100, 0),
        false,
        None,
    );
    let mut stream = w.out.clone();
    let mut w2 = TsWriter::default();
    w2.packet(
        VIDEO,
        true,
        Adaptation {
            pcr: None,
            discontinuity: true,
        },
        &pes_bytes(0xe0, Some(5000), None, &h264_unit(1, 50, 1), false),
    );
    // w2 starts at counter 0, a jump from the first writer's counter.
    let mut packet = w2.out;
    packet[3] = (packet[3] & 0xf0) | 0x9;
    stream.extend_from_slice(&packet);
    let (events, counters) = demux(&stream);
    assert_eq!(counters.continuity_errors, 0);
    assert!(events.contains(&Event::Discontinuity {
        pid: VIDEO,
        kind: DiscontinuityKind::Indicator
    }));
    assert_eq!(video_units(&events).len(), 2);
}

#[test]
fn transport_error_marks_loss() {
    let mut w = with_program();
    w.pes(
        VIDEO,
        0xe0,
        Some(1000),
        None,
        &h264_unit(5, 500, 0),
        false,
        None,
    );
    w.pes(
        VIDEO,
        0xe0,
        Some(4000),
        None,
        &h264_unit(1, 10, 1),
        false,
        None,
    );
    let mut stream = w.out;
    // Second packet of the first unit: after PAT and PMT, the unit's first packet.
    stream[3 * PACKET_SIZE + 1] |= 0x80;
    let (events, counters) = demux(&stream);
    assert_eq!(counters.transport_errors, 1);
    let video = video_units(&events);
    assert!(video[0].loss);
    assert!(!video[1].loss);
}

#[test]
fn unsupported_and_extra_streams_are_dropped_and_named() {
    let mut w = TsWriter::default();
    w.pat(1, PMT);
    w.pmt(
        PMT,
        1,
        0,
        0x200,
        &[
            (0x24, 0x200),
            (0x1b, 0x201),
            (0x1b, 0x202),
            (0x81, 0x203),
            (0x0f, 0x204),
        ],
    );
    w.pes(0x200, 0xe0, Some(1000), None, &[1, 2, 3], false, None);
    w.pes(
        0x202,
        0xe0,
        Some(1000),
        None,
        &h264_unit(5, 10, 0),
        false,
        None,
    );
    let (events, counters) = demux(&w.out);
    let Event::Program(program) = &events[0] else {
        panic!("{events:?}");
    };
    assert_eq!(program.video.unwrap().pid, 0x201);
    assert_eq!(program.audio.unwrap().pid, 0x204);
    let names: Vec<&str> = program.dropped.iter().map(StreamInfo::name).collect();
    assert_eq!(names, vec!["HEVC", "H.264", "AC-3"]);
    assert_eq!(counters.dropped_packets, 2);
    assert!(units(&events).is_empty());
}

#[test]
fn repeated_pmt_is_quiet_and_a_change_is_reported() {
    let mut w = with_program();
    w.pes(
        VIDEO,
        0xe0,
        Some(1000),
        None,
        &h264_unit(5, 10, 0),
        false,
        None,
    );
    w.pat(1, PMT);
    w.pmt(PMT, 1, 0, VIDEO, &[(0x1b, VIDEO), (0x0f, AUDIO)]);
    w.pes(
        VIDEO,
        0xe0,
        Some(4000),
        None,
        &h264_unit(1, 10, 1),
        false,
        None,
    );
    w.pmt(PMT, 1, 1, 0x300, &[(0x1b, 0x300)]);
    w.pes(
        0x300,
        0xe0,
        Some(7000),
        None,
        &h264_unit(5, 10, 2),
        false,
        None,
    );
    let (events, _) = demux(&w.out);
    let programs: Vec<&Event> = events
        .iter()
        .filter(|e| matches!(e, Event::Program(_)))
        .collect();
    assert_eq!(programs.len(), 2);
    // The second unit was pending when the program changed: it is dropped.
    let video = video_units(&events);
    assert_eq!(video.len(), 2);
    assert_eq!(video[1].pid, 0x300);
}

#[test]
fn bad_sections_are_counted() {
    let mut w = TsWriter::default();
    w.pat(1, PMT);
    let mut section = pmt_section(1, 0, VIDEO, &[(0x1b, VIDEO)]);
    let last = section.len() - 1;
    section[last] ^= 1;
    w.section(PMT, &section);
    // A not-yet-current PMT is ignored.
    let mut next = long_section(0x02, 1, 2, &[0xe1, 0x00, 0xf0, 0x00]);
    next[5] &= 0xfe;
    let crc = crate::psi::crc32(&next[..next.len() - 4]);
    let n = next.len();
    next[n - 4..].copy_from_slice(&crc.to_be_bytes());
    w.section(PMT, &next);
    let (events, counters) = demux(&w.out);
    assert!(events.is_empty());
    assert_eq!(counters.section_errors, 1);
}

#[test]
fn long_pmt_spans_packets() {
    let streams: Vec<(u8, u16)> = (0..60)
        .map(|i| (0x06, 0x400 + i))
        .chain([(0x1b, VIDEO)])
        .collect();
    let mut w = TsWriter::default();
    w.pat(1, PMT);
    w.pmt(PMT, 1, 0, VIDEO, &streams);
    let (events, counters) = demux(&w.out);
    let Event::Program(program) = &events[0] else {
        panic!("{events:?}");
    };
    assert_eq!(program.dropped.len(), 60);
    assert_eq!(program.video.unwrap().pid, VIDEO);
    assert_eq!(counters.section_errors, 0);
}

#[test]
fn bad_pes_headers_and_cut_short_units() {
    let mut w = with_program();
    // No start code prefix.
    let mut bad = pes_bytes(0xe0, Some(1000), None, &h264_unit(5, 10, 0), false);
    bad[2] = 2;
    w.packet(VIDEO, true, Adaptation::default(), &bad);
    // PTS_DTS_flags 01 is forbidden.
    let mut bad = pes_bytes(0xe0, Some(1000), None, &h264_unit(5, 10, 0), false);
    bad[7] = 0x40;
    w.packet(VIDEO, true, Adaptation::default(), &bad);
    // A bounded PES that says it is longer than what comes before the next start.
    let mut short = pes_bytes(0xe0, Some(2000), None, &h264_unit(5, 10, 1), true);
    short[4..6].copy_from_slice(&500u16.to_be_bytes());
    w.packet(VIDEO, true, Adaptation::default(), &short);
    w.pes(
        VIDEO,
        0xe0,
        Some(5000),
        None,
        &h264_unit(1, 10, 2),
        true,
        None,
    );
    let (events, counters) = demux(&w.out);
    let video = video_units(&events);
    assert_eq!(video.len(), 2);
    assert!(video[0].loss);
    assert_eq!(video[0].data, h264_unit(5, 10, 1));
    assert!(!video[1].loss);
    assert_eq!(counters.pes_errors, 3);
}

#[test]
fn bounded_pes_completes_without_waiting_for_the_next_start() {
    let mut w = with_program();
    w.pes(
        VIDEO,
        0xe0,
        Some(1000),
        None,
        &h264_unit(5, 400, 0),
        true,
        None,
    );
    let mut demuxer = Demuxer::new();
    demuxer.feed(&w.out);
    let events = drain(&mut demuxer);
    assert_eq!(video_units(&events).len(), 1);
    assert_eq!(video_units(&events)[0].end_offset, w.out.len() as u64);

    // An unbounded one waits for the next start, or `flush`.
    let mut w = with_program();
    w.pes(
        VIDEO,
        0xe0,
        Some(1000),
        None,
        &h264_unit(5, 400, 0),
        false,
        None,
    );
    let mut demuxer = Demuxer::new();
    demuxer.feed(&w.out);
    assert!(video_units(&drain(&mut demuxer)).is_empty());
    demuxer.flush();
    assert_eq!(video_units(&drain(&mut demuxer)).len(), 1);
}

#[test]
fn oversize_unit_is_dropped() {
    let mut w = with_program();
    let mut big = h264_unit(5, MAX_ACCESS_UNIT, 0);
    big.truncate(MAX_ACCESS_UNIT + 10);
    w.pes(VIDEO, 0xe0, Some(1000), None, &big, false, None);
    w.pes(
        VIDEO,
        0xe0,
        Some(4000),
        None,
        &h264_unit(1, 10, 1),
        false,
        None,
    );
    let (events, counters) = demux(&w.out);
    let video = video_units(&events);
    assert_eq!(video.len(), 1);
    assert_eq!(video[0].pts, Some(4000));
    assert_eq!(counters.oversize_units, 1);
}

#[test]
fn adts_frames_split_across_pes_keep_their_stamps() {
    // 44.1 kHz: 1024 samples are 2089.79 ticks; stamps are computed from the PES stamp.
    let frames: Vec<Vec<u8>> = (0..6)
        .map(|i| adts_frame(4, 2, &vec![i as u8; 100 + i]))
        .collect();
    let all: Vec<u8> = frames.concat();
    // PES 1: frames 0, 1 and half of 2. PES 2: the rest of 2, frames 3 to 5.
    let cut = frames[0].len() + frames[1].len() + 50;
    let mut w = with_program();
    w.pes(AUDIO, 0xc0, Some(10_000), None, &all[..cut], true, None);
    // The second PES stamp is that of frame 3, the first frame starting in it.
    let pes2 = 10_000 + 3 * 1024 * 90_000 / 44_100;
    w.pes(AUDIO, 0xc0, Some(pes2 + 1), None, &all[cut..], true, None);
    let (events, counters) = demux(&w.out);
    let audio = audio_units(&events);
    assert_eq!(audio.len(), 6);
    let pts: Vec<i64> = audio.iter().map(|u| u.pts.unwrap()).collect();
    assert_eq!(
        pts,
        vec![
            10_000,
            10_000 + 2089,
            10_000 + 4179,
            pes2 as i64 + 1,
            pes2 as i64 + 1 + 2089,
            pes2 as i64 + 1 + 4179
        ]
    );
    for (unit, frame) in audio.iter().zip(&frames) {
        assert_eq!(&unit.data, frame);
        assert!(!unit.loss);
    }
    assert_eq!(counters.adts_errors, 0);
}

#[test]
fn adts_with_crc_and_resync_after_garbage() {
    let mut crc_frame = adts_frame(3, 1, &[9; 50]);
    crc_frame[1] = 0xf0; // protection_absent 0: a 9-byte header
    let mut es = crc_frame.clone();
    es.extend_from_slice(&[0x00, 0xff, 0x13, 0x77]); // garbage, with a false sync byte
    es.extend(adts_frame(3, 1, &[7; 40]));
    es.extend(adts_frame(3, 1, &[8; 40]));
    let mut w = with_program();
    w.pes(AUDIO, 0xc0, Some(0), None, &es, true, None);
    let (events, counters) = demux(&w.out);
    let audio = audio_units(&events);
    assert_eq!(audio.len(), 3);
    assert_eq!(audio[0].adts.unwrap().header_len, 9);
    assert_eq!(audio[0].payload(), &[9; 48][..]);
    assert_eq!(
        audio.iter().map(|u| u.loss).collect::<Vec<_>>(),
        vec![false, true, false]
    );
    assert_eq!(counters.adts_errors, 1);
    assert_eq!(audio[2].pts, Some(2 * 1920));
}

#[test]
fn reset_forgets_the_program_and_keeps_counters() {
    let (bytes, _) = sample_stream(4, 0);
    let mut demuxer = Demuxer::new();
    demuxer.feed(&bytes);
    demuxer.reset();
    assert!(demuxer.poll().is_none());
    let packets = demuxer.counters().packets;
    // Without PAT and PMT, elementary stream packets mean nothing.
    let skip = 3 * PACKET_SIZE;
    demuxer.feed(&bytes[skip..]);
    assert!(units(&drain(&mut demuxer)).is_empty());
    assert!(demuxer.counters().packets > packets);
    assert_eq!(demuxer.bytes_fed(), (2 * bytes.len() - skip) as u64);
}

#[test]
fn recycled_buffers_are_reused() {
    let (bytes, _) = sample_stream(30, 0);
    let mut demuxer = Demuxer::new();
    demuxer.feed(&bytes[..bytes.len() / 2]);
    let mut seen = Vec::new();
    while let Some(event) = demuxer.poll() {
        if let Event::AccessUnit(unit) = event {
            seen.push(unit.data.as_ptr() as usize);
            demuxer.recycle(unit.data);
        }
    }
    demuxer.feed(&bytes[bytes.len() / 2..]);
    let mut reused = 0;
    while let Some(event) = demuxer.poll() {
        if let Event::AccessUnit(unit) = event {
            reused += usize::from(seen.contains(&(unit.data.as_ptr() as usize)));
            demuxer.recycle(unit.data);
        }
    }
    assert!(reused > 10, "{reused}");
}

#[test]
fn keyframe_is_the_first_slice_type() {
    use crate::es::first_slice_is_idr;
    assert!(first_slice_is_idr(&h264_unit(5, 5, 0)));
    assert!(!first_slice_is_idr(&h264_unit(1, 5, 0)));
    // SPS, PPS, SEI, then IDR.
    let unit = [
        0, 0, 0, 1, 0x67, 1, 0, 0, 1, 0x68, 2, 0, 0, 1, 0x06, 3, 0, 0, 1, 0x65, 4,
    ];
    assert!(first_slice_is_idr(&unit));
    assert!(!first_slice_is_idr(&[0, 0, 1]));
    assert!(!first_slice_is_idr(&[]));
}

/// Applies random damage to a valid stream.
fn damage(rng: &mut Rng, bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    for packet in bytes.chunks(PACKET_SIZE) {
        match rng.below(40) {
            0 => continue, // lost
            1 => out.extend_from_slice(packet),
            2 => {
                let n = rng.below(PACKET_SIZE as u64) as usize;
                out.extend_from_slice(&packet[..n]); // truncated
                continue;
            }
            3 => out.extend((0..rng.below(300)).map(|_| rng.next() as u8)),
            _ => {}
        }
        let start = out.len();
        out.extend_from_slice(packet);
        for _ in 0..rng.below(3) {
            if rng.below(4) == 0 {
                let at = start + rng.below(PACKET_SIZE as u64) as usize;
                out[at] ^= 1 << rng.below(8);
            }
        }
    }
    out
}

fn check_invariants(events: &[Event]) {
    for unit in units(events) {
        assert!(unit.data.len() <= MAX_ACCESS_UNIT);
        assert_eq!(unit.pts.is_some(), unit.dts.is_some());
        if let Some(h) = unit.adts {
            assert_eq!(h.frame_length, unit.data.len());
        }
    }
}

#[test]
fn property_damaged_streams_never_panic() {
    let (bytes, _) = sample_stream(40, 5);
    for seed in 0..200 {
        let mut rng = Rng::new(seed);
        let damaged = damage(&mut rng, &bytes);
        let mut demuxer = Demuxer::new();
        let mut at = 0;
        let mut events = Vec::new();
        while at < damaged.len() {
            let size = 1 + rng.below(1500) as usize;
            let end = (at + size).min(damaged.len());
            demuxer.feed(&damaged[at..end]);
            events.extend(drain(&mut demuxer));
            at = end;
        }
        demuxer.flush();
        events.extend(drain(&mut demuxer));
        check_invariants(&events);
    }
}

#[test]
fn property_random_bytes_never_panic() {
    for seed in 0..100 {
        let mut rng = Rng::new(seed);
        let mut bytes: Vec<u8> = (0..20_000).map(|_| rng.next() as u8).collect();
        // Many sync bytes on the grid so the packet parser sees random headers.
        for i in (0..bytes.len()).step_by(PACKET_SIZE) {
            if rng.below(4) != 0 {
                bytes[i] = 0x47;
            }
        }
        // Pin PAT and PMT PIDs on some packets.
        for i in (0..bytes.len().saturating_sub(4)).step_by(PACKET_SIZE) {
            match rng.below(6) {
                0 => {
                    bytes[i + 1] &= 0xe0;
                    bytes[i + 2] = 0;
                }
                1 => {
                    bytes[i + 1] = (bytes[i + 1] & 0xe0) | 0x10;
                    bytes[i + 2] = 0;
                }
                _ => {}
            }
        }
        let (events, _) = demux(&bytes);
        check_invariants(&events);
    }
}

#[test]
fn property_mutated_sections_and_pes_never_panic() {
    // A valid program, then sections and PES headers with random fields.
    for seed in 0..300 {
        let mut rng = Rng::new(seed);
        let mut w = with_program();
        let mut section = pmt_section(1, 1, VIDEO, &[(0x1b, VIDEO), (0x0f, AUDIO)]);
        for _ in 0..4 {
            let at = rng.below(section.len() as u64) as usize;
            section[at] = rng.next() as u8;
        }
        // Fix the CRC so the mutated body reaches the parser.
        let n = section.len();
        let crc = crate::psi::crc32(&section[..n - 4]);
        section[n - 4..].copy_from_slice(&crc.to_be_bytes());
        w.section(PMT, &section);
        let mut pes = pes_bytes(
            0xe0,
            Some(rng.next()),
            Some(rng.next()),
            &h264_unit(5, 300, 0),
            rng.below(2) == 0,
        );
        for _ in 0..3 {
            let at = rng.below(20) as usize;
            pes[at] = rng.next() as u8;
        }
        w.packet(VIDEO, true, Adaptation::default(), &pes);
        let mut es = adts_frame(3, 2, &[1; 30]);
        for _ in 0..3 {
            let at = rng.below(es.len() as u64) as usize;
            es[at] = rng.next() as u8;
        }
        w.pes(AUDIO, 0xc0, Some(1), None, &es, rng.below(2) == 0, None);
        let (events, _) = demux(&w.out);
        check_invariants(&events);
    }
}

/// Feeds `w`'s bytes and empties the writer, polling after each call as the contract
/// asks, so a long run holds one chunk at a time.
fn feed_and_poll(demuxer: &mut Demuxer, w: &mut TsWriter, events: &mut Vec<Event>) {
    demuxer.feed(&w.out);
    w.out.clear();
    events.extend(drain(demuxer));
}

#[test]
fn endless_unbounded_pes_is_capped_and_counted() {
    // A video PES that never ends: three times the cap in continuation packets.
    let mut w = with_program();
    let mut demuxer = Demuxer::new();
    let mut events = Vec::new();
    feed_and_poll(&mut demuxer, &mut w, &mut events);
    let start = pes_bytes(0xe0, Some(90_000), None, &h264_unit(5, 100, 0), false);
    w.packet(VIDEO, true, Adaptation::default(), &start);
    let filler = [0x55_u8; 184];
    for _ in 0..(3 * MAX_ACCESS_UNIT / 184) {
        w.packet(VIDEO, false, Adaptation::default(), &filler);
        if w.out.len() > 64 * PACKET_SIZE {
            feed_and_poll(&mut demuxer, &mut w, &mut events);
        }
    }
    feed_and_poll(&mut demuxer, &mut w, &mut events);
    demuxer.flush();
    events.extend(drain(&mut demuxer));
    check_invariants(&events);
    assert!(demuxer.counters().oversize_units >= 1);
    // The stream recovers at the next start.
    let ok = pes_bytes(0xe0, Some(180_000), None, &h264_unit(1, 50, 2), false);
    w.packet(VIDEO, true, Adaptation::default(), &ok);
    feed_and_poll(&mut demuxer, &mut w, &mut events);
    demuxer.flush();
    events.extend(drain(&mut demuxer));
    assert!(
        video_units(&events)
            .iter()
            .any(|u| u.pts == Some(180_000) && u.data.len() <= 1000)
    );
}

#[test]
fn giant_declared_lengths_never_reserve_or_wait() {
    // PES_packet_length 65535 and a PSI section_length of 4095 that never complete,
    // restarted over and over: nothing grows, nothing waits for the claimed size.
    let mut w = with_program();
    let mut demuxer = Demuxer::new();
    let mut events = Vec::new();
    for i in 0..2000_u64 {
        let mut pes = vec![0, 0, 1, 0xe0, 0xff, 0xff, 0x80, 0x80, 5];
        pes.extend_from_slice(&[0x21, 0, 1, 0, 1 | (i as u8 & 0xfe)]);
        pes.extend_from_slice(&h264_unit(1, 100, i as u8));
        w.packet(VIDEO, true, Adaptation::default(), &pes);
        let mut pat = vec![0, 0x00, 0xbf, 0xff, 0, 1, 0xc1, 0, 0];
        pat.extend_from_slice(&[0x55; 100]);
        w.packet(0, true, Adaptation::default(), &pat);
        let mut pmt = vec![0, 0x02, 0xbf, 0xff, 0, 1, 0xc1, 0, 0];
        pmt.extend_from_slice(&[0x55; 100]);
        w.packet(PMT, true, Adaptation::default(), &pmt);
        if i % 50 == 0 {
            feed_and_poll(&mut demuxer, &mut w, &mut events);
        }
    }
    feed_and_poll(&mut demuxer, &mut w, &mut events);
    demuxer.flush();
    events.extend(drain(&mut demuxer));
    check_invariants(&events);
}

#[test]
fn property_random_continuity_counters_and_flags_never_panic() {
    let (bytes, _) = sample_stream(40, 9);
    for seed in 0..100 {
        let mut rng = Rng::new(seed);
        let mut mutated = bytes.clone();
        for packet in mutated.chunks_exact_mut(PACKET_SIZE) {
            match rng.below(5) {
                0 => packet[3] = (packet[3] & 0xf0) | (rng.next() as u8 & 0x0f),
                1 => packet[3] = rng.next() as u8, // control bits and counter
                2 => packet[1] ^= 0x80,            // transport error
                3 => {
                    // An adaptation field length that runs off the packet.
                    packet[3] |= 0x20;
                    packet[4] = rng.next() as u8;
                }
                _ => {}
            }
        }
        let mut demuxer = Demuxer::new();
        let mut events = Vec::new();
        for chunk in mutated.chunks(1 + rng.below(2000) as usize) {
            demuxer.feed(chunk);
            events.extend(drain(&mut demuxer));
        }
        demuxer.flush();
        events.extend(drain(&mut demuxer));
        check_invariants(&events);
    }
}

/// Events per fed byte: at most one per 6 bytes plus a few per call (a frame carried
/// from the previous call, a completed unit, `Program`). Each ADTS frame is at least 8
/// bytes and a 188-byte packet yields at most 23 frames, a discontinuity, a PCR and one
/// completed video unit (spec invariant 1).
const EVENTS_PER_BYTE_DIVISOR: usize = 6;
const EVENTS_PER_CALL: usize = 8;

/// Feeds `bytes` in chunks of `chunk` bytes and checks the event bound after every call.
fn feed_checking_event_bound(bytes: &[u8], chunk: usize) -> (Vec<Event>, Counters) {
    let mut demuxer = Demuxer::new();
    let mut events = Vec::new();
    for part in bytes.chunks(chunk) {
        demuxer.feed(part);
        let new = drain(&mut demuxer);
        assert!(
            new.len() <= part.len() / EVENTS_PER_BYTE_DIVISOR + EVENTS_PER_CALL,
            "{} events from {} bytes",
            new.len(),
            part.len()
        );
        events.extend(new);
    }
    demuxer.flush();
    let new = drain(&mut demuxer);
    assert!(new.len() <= EVENTS_PER_CALL);
    events.extend(new);
    (events, demuxer.counters())
}

/// An unbounded audio PES holding `es`, in continuation packets.
fn unbounded_audio_pes(w: &mut TsWriter, pts: u64, es: &[u8]) {
    let start = pes_bytes(0xc0, Some(pts), None, &[], false);
    let mut first = start;
    let take = 184 - first.len();
    first.extend_from_slice(&es[..take.min(es.len())]);
    w.packet(AUDIO, true, Adaptation::default(), &first);
    let mut rest = &es[take.min(es.len())..];
    while !rest.is_empty() {
        let n = w.packet(AUDIO, false, Adaptation::default(), rest);
        rest = &rest[n..];
    }
}

#[test]
fn header_only_adts_frames_in_an_endless_audio_pes_make_no_events() {
    // The review case: 2 MiB of 7-byte header-only ADTS frames in one unbounded PES.
    let frame = crate::adts::tests_header(3, 2, 7);
    let es: Vec<u8> = frame.iter().copied().cycle().take(2 << 20).collect();
    let mut w = with_program();
    unbounded_audio_pes(&mut w, 0, &es);
    for chunk in [PACKET_SIZE, 7 * PACKET_SIZE, 1500, 1 << 20] {
        let (events, counters) = feed_checking_event_bound(&w.out, chunk);
        assert!(audio_units(&events).is_empty());
        assert!(counters.adts_errors >= 1);
        // The PES is cut at its size cap and nothing more is held.
        assert!(counters.oversize_units >= 1);
    }
}

#[test]
fn smallest_adts_frames_are_capped_per_pes() {
    // 8-byte frames (one raw byte), the smallest valid ones, in an endless audio PES.
    let es: Vec<u8> = adts_frame(3, 2, &[0x21])
        .into_iter()
        .cycle()
        .take(2 << 20)
        .collect();
    let mut w = with_program();
    unbounded_audio_pes(&mut w, 0, &es);
    // The stream recovers at the next PES.
    w.pes(
        AUDIO,
        0xc0,
        Some(900_000),
        None,
        &adts_frame(3, 2, &[5; 300]),
        true,
        None,
    );
    for chunk in [PACKET_SIZE, 1500, 1 << 20] {
        let (events, counters) = feed_checking_event_bound(&w.out, chunk);
        let audio = audio_units(&events);
        assert_eq!(audio.len(), crate::es::MAX_FRAMES_PER_PES as usize + 1);
        assert_eq!(audio.last().unwrap().pts, Some(900_000));
        assert_eq!(counters.oversize_units, 1);
    }
}

#[test]
fn endless_audio_pes_of_real_frames_is_cut_at_its_size_cap() {
    let es: Vec<u8> = adts_frame(3, 2, &[0x33; 593])
        .into_iter()
        .cycle()
        .take(3 * crate::es::MAX_AUDIO_PES)
        .collect();
    let mut w = with_program();
    unbounded_audio_pes(&mut w, 0, &es);
    let (events, counters) = feed_checking_event_bound(&w.out, 1500);
    let audio = audio_units(&events);
    // Frames leave as they complete, up to the cap; then the PES is refused.
    assert_eq!(audio.len(), crate::es::MAX_AUDIO_PES / 600);
    assert!(audio.iter().all(|u| u.data.len() == 600 && !u.loss));
    assert_eq!(counters.oversize_units, 1);
}

#[test]
fn property_events_stay_proportional_to_fed_bytes() {
    let (bytes, _) = sample_stream(40, 3);
    for seed in 0..100 {
        let mut rng = Rng::new(seed);
        let damaged = damage(&mut rng, &bytes);
        let chunk = 1 + rng.below(3000) as usize;
        let (events, _) = feed_checking_event_bound(&damaged, chunk);
        check_invariants(&events);
    }
}
