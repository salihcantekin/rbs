//! Tests of the stream delay queue (ADR-0250 decisions 4 and 8). Pure logic: times
//! are passed in, no clock and no sleep.

use super::*;
use bytes::Bytes;
use rbs_core::media::{BitstreamFormat, CodecId};

const V: StreamIndex = StreamIndex(0);
const A: StreamIndex = StreamIndex(1);
const FRAME_MS: u64 = 20;

fn ms(n: u64) -> Timestamp {
    Timestamp::from_nanos(n * 1_000_000)
}

fn video_at(pts: u64, dts: u64, key: bool) -> RingEntry {
    RingEntry {
        stream: V,
        packet: EncodedPacket::new(
            CodecId::H264,
            BitstreamFormat::AnnexB,
            ms(pts),
            ms(dts),
            key,
            Bytes::from(vec![0_u8; 100]),
        )
        .unwrap(),
    }
}

fn video(t: u64, key: bool) -> RingEntry {
    video_at(t, t, key)
}

fn audio(t: u64) -> RingEntry {
    RingEntry {
        stream: A,
        packet: EncodedPacket::new(
            CodecId::Aac,
            BitstreamFormat::Raw,
            ms(t),
            ms(t),
            true,
            Bytes::from(vec![0_u8; 10]),
        )
        .unwrap()
        .with_duration(Duration::from_millis(FRAME_MS)),
    }
}

fn queue(delay_ms: u64, capacity: usize, memory: usize) -> DelayQueue {
    DelayQueue::new(
        DelayLimits {
            delay: Duration::from_millis(delay_ms),
            memory_limit: memory,
            capacity,
            frame: Duration::from_millis(FRAME_MS),
        },
        V,
        2,
    )
}

/// Pushes and releases one tick; returns what left.
fn tick(
    q: &mut DelayQueue,
    now: u64,
    input: Vec<RingEntry>,
    dropped: &mut Vec<RingEntry>,
) -> Vec<RingEntry> {
    let mut out = Vec::new();
    for e in input {
        q.push(e, dropped, &mut |r| out.push(r));
    }
    q.release(ms(now), &mut |r| out.push(r));
    out
}

fn times(out: &[RingEntry], stream: StreamIndex) -> Vec<(u64, u64)> {
    out.iter()
        .filter(|e| e.stream == stream)
        .map(|e| {
            (
                e.packet.pts().as_nanos() / 1_000_000,
                e.packet.dts().as_nanos() / 1_000_000,
            )
        })
        .collect()
}

#[test]
fn a_packet_leaves_when_its_time_plus_the_delay_is_reached() {
    let mut q = queue(1_000, 64, 1 << 20);
    let mut dropped = Vec::with_capacity(64);
    assert!(tick(&mut q, 0, vec![video(0, true)], &mut dropped).is_empty());
    assert!(tick(&mut q, 999, vec![], &mut dropped).is_empty());
    let out = tick(&mut q, 1_000, vec![], &mut dropped);
    assert_eq!(times(&out, V), vec![(0, 0)]);
    assert_eq!(q.status().packets, 0);
}

#[test]
fn packets_leave_in_arrival_order_unchanged_while_no_cut_happened() {
    let mut q = queue(100, 64, 1 << 20);
    let mut dropped = Vec::with_capacity(64);
    tick(
        &mut q,
        0,
        vec![video(0, true), audio(0), video(20, false), audio(20)],
        &mut dropped,
    );
    let out = tick(&mut q, 200, vec![], &mut dropped);
    let order: Vec<_> = out.iter().map(|e| e.stream).collect();
    assert_eq!(order, vec![V, A, V, A]);
    assert_eq!(times(&out, V), vec![(0, 0), (20, 20)]);
}

#[test]
fn a_full_queue_releases_its_oldest_packet_early_and_counts_it() {
    let mut q = queue(10_000, 2, 1 << 20);
    let mut dropped = Vec::with_capacity(8);
    let out = tick(
        &mut q,
        0,
        vec![video(0, true), video(20, false), video(40, false)],
        &mut dropped,
    );
    assert_eq!(times(&out, V), vec![(0, 0)]);
    assert_eq!(q.status().shrunk, 1);
    assert_eq!(q.status().dropped, 0);
}

#[test]
fn the_memory_limit_also_releases_early() {
    let mut q = queue(10_000, 64, 250);
    let mut dropped = Vec::with_capacity(8);
    let out = tick(
        &mut q,
        0,
        vec![video(0, true), video(20, false), video(40, false)],
        &mut dropped,
    );
    assert_eq!(out.len(), 1);
    assert!(q.status().bytes <= 250);
}

#[test]
fn the_queue_never_grows_its_reserved_storage() {
    let mut q = queue(10_000, 4, 1 << 20);
    let before = q.entries.capacity();
    let mut dropped = Vec::with_capacity(8);
    for i in 0..100 {
        tick(
            &mut q,
            i * 20,
            vec![video(i * 20, i % 10 == 0)],
            &mut dropped,
        );
    }
    assert_eq!(q.entries.capacity(), before);
}

#[test]
fn a_safe_cut_drops_everything_viewers_have_not_seen() {
    let mut q = queue(1_000, 64, 1 << 20);
    let mut dropped = Vec::with_capacity(64);
    let mut sent = Vec::new();
    for i in 0..60 {
        sent.extend(tick(
            &mut q,
            i * 20,
            vec![video(i * 20, i % 25 == 0), audio(i * 20)],
            &mut dropped,
        ));
    }
    let before = q.status().packets;
    assert!(before > 0);
    q.safe_cut(ms(1_240), Duration::ZERO, &mut dropped);
    assert_eq!(q.status().packets, 0);
    assert_eq!(dropped.len(), before);
    assert_eq!(q.status().mode, DelayMode::Cutting);
}

#[test]
fn after_a_cut_nothing_leaves_before_the_join_keyframe() {
    let mut q = queue(1_000, 64, 1 << 20);
    let mut dropped = Vec::with_capacity(64);
    tick(&mut q, 0, vec![video(0, true)], &mut dropped);
    q.safe_cut(ms(100), Duration::ZERO, &mut dropped);
    // Program packets still in the encoder arrive after the request.
    let out = tick(
        &mut q,
        120,
        vec![video(60, false), video(80, false), video(100, false)],
        &mut dropped,
    );
    assert!(out.is_empty(), "a P-frame at J references program pictures");
    // A natural keyframe before J is still program.
    assert!(tick(&mut q, 140, vec![video(90, true)], &mut dropped).is_empty());
    let out = tick(&mut q, 160, vec![video(100, true)], &mut dropped);
    assert_eq!(out.len(), 1);
    assert!(out[0].packet.keyframe());
    assert_eq!(q.status().mode, DelayMode::Safe);
}

#[test]
fn leading_pictures_after_the_join_keyframe_are_dropped() {
    let mut q = queue(1_000, 64, 1 << 20);
    let mut dropped = Vec::with_capacity(64);
    q.safe_cut(ms(100), Duration::ZERO, &mut dropped);
    // Decode order: keyframe (pts 100), a leading picture shown before it (pts 80), then
    // a picture after it (pts 120).
    let out = tick(
        &mut q,
        200,
        vec![
            video_at(100, 60, true),
            video_at(80, 70, false),
            video_at(120, 80, false),
        ],
        &mut dropped,
    );
    let shown: Vec<_> = out.iter().map(|e| e.packet.keyframe()).collect();
    assert_eq!(shown, vec![true, false]);
}

#[test]
fn audio_joins_at_the_cut_plus_the_codec_delay() {
    let mut q = queue(1_000, 64, 1 << 20);
    let mut dropped = Vec::with_capacity(64);
    q.safe_cut(ms(100), Duration::from_millis(40), &mut dropped);
    let out = tick(
        &mut q,
        300,
        vec![
            video(100, true),
            audio(100),
            audio(120),
            audio(140),
            audio(160),
        ],
        &mut dropped,
    );
    assert_eq!(
        times(&out, A).len(),
        2,
        "audio before J + 40 ms carries program sound"
    );
}

#[test]
fn the_join_continues_the_timeline_with_no_gap() {
    let mut q = queue(1_000, 256, 1 << 20);
    let mut dropped = Vec::with_capacity(256);
    let mut sent = Vec::new();
    for i in 0..100 {
        sent.extend(tick(
            &mut q,
            i * 20,
            vec![video(i * 20, i % 25 == 0), audio(i * 20)],
            &mut dropped,
        ));
    }
    let last_v = times(&sent, V).last().copied().unwrap();
    let last_a = times(&sent, A).last().copied().unwrap();
    q.safe_cut(ms(2_040), Duration::ZERO, &mut dropped);
    let out = tick(
        &mut q,
        2_060,
        vec![
            video(2_040, true),
            audio(2_040),
            video(2_060, false),
            audio(2_060),
        ],
        &mut dropped,
    );
    let v = times(&out, V);
    let a = times(&out, A);
    // Video: one frame after the last dts sent; audio starts where the last ended.
    assert_eq!(v[0], (last_v.0 + FRAME_MS, last_v.1 + FRAME_MS));
    assert_eq!(v[1].1, v[0].1 + FRAME_MS);
    assert_eq!(a[0].0, last_a.0 + FRAME_MS);
    assert_eq!(a[1].0, a[0].0 + FRAME_MS);
    assert_eq!(q.status().unstamped, 0);
}

#[test]
fn the_join_keeps_pts_above_every_pts_already_sent_with_b_frames() {
    let mut q = queue(0, 64, 1 << 20);
    let mut dropped = Vec::with_capacity(64);
    // Decode order with one B-frame: I(pts 20, dts 0), P(pts 60, dts 20), B(pts 40, dts 40).
    let sent = tick(
        &mut q,
        100,
        vec![
            video_at(20, 0, true),
            video_at(60, 20, false),
            video_at(40, 40, false),
        ],
        &mut dropped,
    );
    assert_eq!(sent.len(), 3);
    q.safe_cut(ms(500), Duration::ZERO, &mut dropped);
    let out = tick(
        &mut q,
        600,
        vec![video_at(500, 500, true), video_at(540, 510, false)],
        &mut dropped,
    );
    // In nanoseconds: the join may sit only 1 ns above the highest pts sent.
    let v: Vec<(u64, u64)> = out
        .iter()
        .filter(|e| e.stream == V)
        .map(|e| (e.packet.pts().as_nanos(), e.packet.dts().as_nanos()))
        .collect();
    assert!(
        v[0].0 > ms(60).as_nanos(),
        "pts {} must stay above the highest pts sent",
        v[0].0
    );
    assert!(
        v[0].1 > ms(40).as_nanos(),
        "dts {} must stay above the last dts sent",
        v[0].1
    );
    assert!(v[1].1 > v[0].1);
    assert!(v.iter().all(|(p, d)| d <= p));
}

#[test]
fn while_safe_packets_leave_at_once() {
    let mut q = queue(10_000, 64, 1 << 20);
    let mut dropped = Vec::with_capacity(64);
    q.safe_cut(ms(100), Duration::ZERO, &mut dropped);
    let out = tick(
        &mut q,
        100,
        vec![video(100, true), audio(100)],
        &mut dropped,
    );
    assert_eq!(out.len(), 2);
}

#[test]
fn end_now_drops_the_queue_into_the_reaper_vector() {
    let mut q = queue(10_000, 64, 1 << 20);
    let mut dropped = Vec::with_capacity(64);
    tick(&mut q, 0, vec![video(0, true), audio(0)], &mut dropped);
    q.clear(&mut dropped);
    assert_eq!(dropped.len(), 2);
    assert_eq!(q.status().packets, 0);
    assert_eq!(q.status().bytes, 0);
    assert_eq!(q.status().inline_frees, 0);
}

#[test]
fn a_full_reaper_vector_frees_in_place_and_counts_it() {
    let mut q = queue(10_000, 64, 1 << 20);
    let mut dropped = Vec::with_capacity(1);
    tick(&mut q, 0, vec![video(0, true), audio(0)], &mut dropped);
    q.clear(&mut dropped);
    assert_eq!(dropped.len(), 1);
    assert_eq!(q.status().inline_frees, 1);
}

/// A safe queue whose safe run is the keyframe at 100 ms and three pictures after it,
/// with audio; one tick per 20 ms. Returns what left during the safe part.
fn safe_with_run(q: &mut DelayQueue, dropped: &mut Vec<RingEntry>) -> Vec<RingEntry> {
    q.safe_cut(ms(100), Duration::ZERO, dropped);
    let mut out = Vec::new();
    for i in 0..6 {
        let t = 100 + i * FRAME_MS;
        // A keyframe at 180 ms ends the run (one keyframe interval: 100..=160).
        out.extend(tick(
            q,
            t,
            vec![video(t, i == 0 || i == 4), audio(t)],
            dropped,
        ));
    }
    out
}

#[test]
fn back_to_program_waits_until_the_safe_run_has_two_pictures() {
    let mut q = queue(1_000, 256, 1 << 20);
    let mut dropped = Vec::with_capacity(256);
    q.safe_cut(ms(100), Duration::ZERO, &mut dropped);
    tick(&mut q, 100, vec![video(100, true)], &mut dropped);
    assert!(!q.back_to_program(ms(200), Duration::ZERO));
    tick(&mut q, 120, vec![video(120, false)], &mut dropped);
    assert!(q.back_to_program(ms(200), Duration::ZERO));
    assert_eq!(q.status().mode, DelayMode::Rebuilding);
}

#[test]
fn the_rebuild_loops_the_safe_run_until_the_program_is_due() {
    let mut q = queue(1_000, 512, 1 << 20);
    let mut dropped = Vec::with_capacity(512);
    let safe = safe_with_run(&mut q, &mut dropped);
    assert_eq!(
        q.run_v.len(),
        4,
        "100, 120, 140, 160: up to the next keyframe"
    );
    assert!(q.back_to_program(ms(220), Duration::ZERO));
    let mut looped = Vec::new();
    // Program from 220 ms (keyframe at 220) is due at 1220 ms; the last tick here is
    // at 1200 ms.
    for i in 0..50 {
        let t = 220 + i * FRAME_MS;
        let out = tick(&mut q, t, vec![video(t, i == 0), audio(t)], &mut dropped);
        looped.extend(out);
    }
    assert_eq!(
        q.status().mode,
        DelayMode::Rebuilding,
        "1 s has not passed yet"
    );
    let keys = looped
        .iter()
        .filter(|e| e.stream == V && e.packet.keyframe())
        .count();
    assert!(
        keys >= 10,
        "about one pass per 80 ms, each starting with the run's keyframe"
    );
    // The whole output so far keeps dts strictly increasing with no gap over a frame.
    let all: Vec<_> = safe.iter().chain(looped.iter()).cloned().collect();
    let v = times(&all, V);
    for w in v.windows(2) {
        assert!(w[1].1 > w[0].1, "dts must increase: {w:?}");
        assert!(w[1].1 - w[0].1 <= FRAME_MS, "no gap: {w:?}");
    }
    let a = times(&all, A);
    for w in a.windows(2) {
        assert_eq!(w[1].0, w[0].0 + FRAME_MS, "audio back to back: {w:?}");
    }
    // The program arrives and goes out with the full delay, joined.
    let out = tick(&mut q, 1_240, vec![], &mut dropped);
    assert_eq!(q.status().mode, DelayMode::Delayed);
    let first = out.iter().find(|e| e.stream == V).unwrap();
    assert!(first.packet.keyframe());
    assert!(first.packet.dts().as_nanos() / 1_000_000 > v.last().unwrap().1);
    assert_eq!(q.status().unstamped, 0);
}

#[test]
fn program_before_the_return_keyframe_is_dropped() {
    let mut q = queue(1_000, 512, 1 << 20);
    let mut dropped = Vec::with_capacity(512);
    safe_with_run(&mut q, &mut dropped);
    assert!(q.back_to_program(ms(260), Duration::ZERO));
    let before = q.status().dropped;
    // 220 and 240 are safe pictures still in the encoder, 260 is not a keyframe.
    tick(
        &mut q,
        260,
        vec![video(220, false), video(240, false), video(260, false)],
        &mut dropped,
    );
    assert_eq!(q.status().dropped, before + 3);
    assert_eq!(q.status().packets, 0);
}

#[test]
fn after_the_end_time_nothing_new_is_taken_and_the_queue_drains() {
    let mut q = queue(100, 64, 1 << 20);
    let mut dropped = Vec::with_capacity(64);
    tick(
        &mut q,
        0,
        vec![video(0, true), video(20, false)],
        &mut dropped,
    );
    q.end_at(ms(20));
    tick(&mut q, 40, vec![video(40, false), audio(40)], &mut dropped);
    assert_eq!(q.status().packets, 2);
    let out = tick(&mut q, 200, vec![], &mut dropped);
    assert_eq!(times(&out, V), vec![(0, 0), (20, 20)]);
    assert!(q.is_empty());
}
