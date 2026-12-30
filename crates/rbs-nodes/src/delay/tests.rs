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
    assert!(!q.back_to_program(ms(200), Duration::ZERO, &mut |_| {}));
    tick(&mut q, 120, vec![video(120, false)], &mut dropped);
    assert!(q.back_to_program(ms(200), Duration::ZERO, &mut |_| {}));
    assert_eq!(q.status().mode, DelayMode::Rebuilding);
}

/// Two keyframes in a row right after the cut (the requested one and the encoder's own
/// interval): the run still gets its second picture, so Back to program works and
/// program never goes out without its delay.
#[test]
fn a_keyframe_right_after_the_join_does_not_block_back_to_program() {
    let mut q = queue(1_000, 512, 1 << 20);
    let mut dropped = Vec::with_capacity(512);
    q.safe_cut(ms(100), Duration::ZERO, &mut dropped);
    let mut out = Vec::new();
    for i in 0..6 {
        let t = 100 + i * FRAME_MS;
        let key = i == 0 || i == 1 || i == 4;
        out.extend(tick(&mut q, t, vec![video(t, key), audio(t)], &mut dropped));
    }
    assert_eq!(q.run_v.len(), 4, "100 to 160: up to the keyframe at 180");
    assert!(q.back_to_program(ms(220), Duration::ZERO, &mut |_| {}));
    // Program from 220 ms: only the looped safe run leaves until it is 1 s old.
    let (safe, program) = (100, 90);
    for i in 0..100_u64 {
        let t = 220 + i * FRAME_MS;
        let mut p = video(t, i == 0);
        p.packet = EncodedPacket::new(
            CodecId::H264,
            BitstreamFormat::AnnexB,
            ms(t),
            ms(t),
            i == 0,
            Bytes::from(vec![0_u8; program]),
        )
        .unwrap();
        let sent = tick(&mut q, t, vec![p, audio(t)], &mut dropped);
        for e in sent.iter().filter(|e| e.stream == V) {
            let expected = if t < 1_220 { safe } else { program };
            assert_eq!(e.packet.data().len(), expected, "at {t} ms");
        }
        out.extend(sent);
    }
    assert_eq!(q.status().mode, DelayMode::Delayed);
    assert_eq!(q.status().unstamped, 0);
    let v = times(&out, V);
    assert!(v.windows(2).all(|w| w[0].1 < w[1].1), "dts only grows");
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
    assert!(q.back_to_program(ms(220), Duration::ZERO, &mut |_| {}));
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
    assert!(q.back_to_program(ms(260), Duration::ZERO, &mut |_| {}));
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

/// Device report (Mac, 2026-12-16): after Restore delay the destination dropped
/// frames. The rebuild started once the safe run held two pictures, before any sound
/// of the run had arrived (audio comes out of its encoder later than video), so the
/// loop sent no sound for the whole delay and the program's sound then continued back
/// to back from before it: seconds behind the picture for the rest of the stream,
/// which a transport's duration limit answers with drops. Both encoders here run at
/// the same time base, audio arriving 250 ms after its time and video 60 ms after.
#[test]
fn sound_stays_with_the_picture_through_a_rebuild_without_sound() {
    let mut q = queue(1_000, 10_000, 1 << 30);
    let mut dropped = Vec::with_capacity(10_000);
    let (mut v, mut a) = (0_u64, 0_u64);
    let mut key_at = None::<u64>;
    let mut back_at = None::<u64>;
    // The newest re-stamped time of each stream, per tick, from the rebuild's end on.
    let mut worst_after = 0_u64;
    let (mut last_v, mut last_a) = (None::<u64>, None::<u64>);
    for now in (10..6_000).step_by(10) {
        let mut input = Vec::new();
        while v * FRAME_MS + 60 <= now {
            let t = v * FRAME_MS;
            let key = v.is_multiple_of(100) || key_at.is_some_and(|k| t >= k);
            if key && key_at.is_some_and(|k| t >= k) {
                key_at = None;
            }
            input.push(video(t, key));
            v += 1;
        }
        while a * FRAME_MS + 250 <= now {
            input.push(audio(a * FRAME_MS));
            a += 1;
        }
        if now == 2_000 {
            q.safe_cut(ms(2_040), Duration::ZERO, &mut dropped);
            key_at = Some(2_040);
        }
        let out = tick(&mut q, now, input, &mut dropped);
        if back_at.is_none() && q.status().safe_run >= 2 {
            assert!(q.back_to_program(ms(now + 40), Duration::ZERO, &mut |_| {}));
            back_at = Some(now);
            key_at = Some(now + 40);
        }
        for e in &out {
            let t = e.packet.pts().as_nanos() / 1_000_000;
            if e.stream == V {
                last_v = Some(t);
            } else {
                last_a = Some(t);
            }
        }
        let rebuilt = back_at.is_some_and(|b| now > b + 1_500);
        if rebuilt && let (Some(lv), Some(la)) = (last_v, last_a) {
            worst_after = worst_after.max(lv.abs_diff(la));
        }
        dropped.clear();
    }
    assert!(back_at.is_some(), "the rebuild started");
    assert_eq!(q.status().mode, DelayMode::Delayed);
    // Before the fix about 1,200 ms (the delay plus the encoders' gap); now the
    // encoders' gap (190 ms) and a frame or two of tick rounding.
    assert!(
        worst_after < 300,
        "sound and picture {worst_after} ms apart"
    );
}

/// The safe run keeps the sound of its time that arrives after the next keyframe,
/// so a loop of a short run still has sound.
#[test]
fn the_safe_run_takes_late_sound_up_to_its_end() {
    let mut q = queue(1_000, 1_000, 1 << 30);
    let mut dropped = Vec::with_capacity(1_000);
    q.safe_cut(ms(100), Duration::ZERO, &mut dropped);
    tick(
        &mut q,
        110,
        vec![video(100, true), video(120, false)],
        &mut dropped,
    );
    // The next keyframe ends the video run at 140.
    tick(&mut q, 150, vec![video(140, true)], &mut dropped);
    // Sound of the run's time comes later; sound past its end is not taken.
    tick(
        &mut q,
        200,
        vec![audio(100), audio(120), audio(140)],
        &mut dropped,
    );
    assert!(q.back_to_program(ms(300), Duration::ZERO, &mut |_| {}));
    // The loop's sound pass: both packets of the run's time, 20 ms apart.
    let mut out = tick(&mut q, 210, Vec::new(), &mut dropped);
    out.extend(tick(&mut q, 230, Vec::new(), &mut dropped));
    assert_eq!(times(&out, A).len(), 2, "{out:?}");
}

/// What a simulated stream sent: per packet, the tick it left at (ms) and its new
/// times (ms).
#[derive(Debug, Default)]
struct Sent {
    v: Vec<(u64, u64, u64)>,
    a: Vec<(u64, u64, u64)>,
}

/// The encoders of a simulated stream, in nanoseconds.
#[derive(Debug, Clone, Copy)]
struct Encoders {
    frame: u64,
    /// Two B-frames between anchors (decode order differs from display order).
    b_frames: bool,
    audio: u64,
    video_latency: u64,
    audio_latency: u64,
    /// The video encoder makes a keyframe at a requested time (else only every 2 s).
    keys_on_request: bool,
}

const MS: u64 = 1_000_000;

impl Encoders {
    /// 50 fps, no B-frames, 20 ms sound; video 60 ms and sound 250 ms out of their
    /// encoders after their time.
    const PLAIN: Self = Self {
        frame: 20 * MS,
        b_frames: false,
        audio: 20 * MS,
        video_latency: 60 * MS,
        audio_latency: 250 * MS,
        keys_on_request: true,
    };

    /// The video packet `n` in decode order: (pts, dts, may be a keyframe).
    fn video(&self, n: u64) -> (u64, u64, bool) {
        if !self.b_frames {
            return (n * self.frame, n * self.frame, true);
        }
        // Anchors every third packet, shown after the two B-frames that follow them.
        let shown = if n.is_multiple_of(3) { n + 2 } else { n - 1 };
        (
            (shown + 2) * self.frame,
            n * self.frame,
            n.is_multiple_of(3),
        )
    }
}

fn packet(stream: StreamIndex, pts: u64, dts: u64, key: bool, dur: Option<u64>) -> RingEntry {
    let (codec, format) = if stream == V {
        (CodecId::H264, BitstreamFormat::AnnexB)
    } else {
        (CodecId::Aac, BitstreamFormat::Raw)
    };
    let mut p = EncodedPacket::new(
        codec,
        format,
        Timestamp::from_nanos(pts),
        Timestamp::from_nanos(dts),
        key,
        Bytes::from(vec![0_u8; 10]),
    )
    .unwrap();
    if let Some(d) = dur {
        p = p.with_duration(Duration::from_nanos(d));
    }
    RingEntry { stream, packet: p }
}

/// Device report (SC-PC, 2026-12-18, SRT, 10 s delay): after Restore delay no sound
/// reached the destination for the whole rebuild, and the picture's times jumped. The
/// flow of the studio: a scene cut leaves the stream undelayed; Restore delay cuts to a
/// still at `J` and, as soon as the safe run holds two pictures (as last published),
/// returns at `R` two frames later. Keyframes every 2 s and on request. One tick per
/// 10 ms, in the output node's order: the tick's packets, then the requests, then the
/// release.
fn simulate(enc: Encoders, delay_ms: u64) -> (DelayQueue, Sent, u64) {
    let mut q = DelayQueue::new(
        DelayLimits {
            delay: Duration::from_millis(delay_ms),
            memory_limit: 1 << 30,
            capacity: 100_000,
            frame: Duration::from_nanos(enc.frame),
        },
        V,
        2,
    );
    let mut dropped = Vec::with_capacity(100_000);
    let (mut v, mut a) = (0_u64, 0_u64);
    let mut key_at = None::<u64>;
    let mut back_at = None::<u64>;
    let mut restoring = false;
    let mut safe_run = 0;
    let mut sent = Sent::default();
    let end = (3_000 + delay_ms + 4_500) * MS;
    for now in (10 * MS..end).step_by(10 * MS as usize) {
        let mut out = Vec::new();
        loop {
            let (pts, dts, anchor) = enc.video(v);
            if dts + enc.video_latency > now {
                break;
            }
            let due = enc.keys_on_request && anchor && key_at.is_some_and(|k| pts >= k);
            if due {
                key_at = None;
            }
            let key = anchor && (pts.is_multiple_of(2_000 * MS) || due);
            q.push(packet(V, pts, dts, key, None), &mut dropped, &mut |r| {
                out.push(r)
            });
            v += 1;
        }
        while a * enc.audio + enc.audio_latency <= now {
            let e = packet(A, a * enc.audio, a * enc.audio, true, Some(enc.audio));
            q.push(e, &mut dropped, &mut |r| out.push(r));
            a += 1;
        }
        if now == 1_000 * MS {
            // Scene cut: undelayed from here.
            q.safe_cut(ms(1_040), Duration::from_millis(40), &mut dropped);
            key_at = Some(1_040 * MS);
        }
        if now == 3_000 * MS {
            // Restore delay: a still from `J`.
            q.safe_cut(ms(3_040), Duration::from_millis(40), &mut dropped);
            key_at = Some(3_040 * MS);
            restoring = true;
            // What the host last saw is from before the cut.
            safe_run = 0;
        }
        if restoring && back_at.is_none() && safe_run >= 2 {
            let r = now + 2 * enc.frame;
            let lead = Duration::from_millis(40);
            assert!(q.back_to_program(Timestamp::from_nanos(r), lead, &mut |e| out.push(e)));
            back_at = Some(now / MS);
            key_at = Some(r);
        }
        q.release(Timestamp::from_nanos(now), &mut |r| out.push(r));
        safe_run = q.status().safe_run;
        for e in &out {
            let p = &e.packet;
            let row = (now / MS, p.pts().as_nanos() / MS, p.dts().as_nanos() / MS);
            if e.stream == V {
                sent.v.push(row);
            } else {
                sent.a.push(row);
            }
        }
        dropped.clear();
    }
    (q, sent, back_at.expect("the rebuild started"))
}

fn restore_flow(delay_ms: u64) -> (DelayQueue, Sent, u64) {
    simulate(Encoders::PLAIN, delay_ms)
}

fn restore_flow_with(delay_ms: u64, keys_on_request: bool) -> (DelayQueue, Sent, u64) {
    simulate(
        Encoders {
            keys_on_request,
            ..Encoders::PLAIN
        },
        delay_ms,
    )
}

#[test]
fn sound_flows_through_the_rebuild_after_restore_delay() {
    let (q, sent, back_at) = restore_flow(1_000);
    assert_eq!(q.status().mode, DelayMode::Delayed);
    // No tick from the return on goes 200 ms without sound.
    let mut last = back_at;
    for &(at, ..) in sent.a.iter().filter(|r| r.0 >= back_at) {
        // The sound of the run leaves its encoder 250 ms after its time.
        assert!(at - last <= 300, "no sound sent from {last} to {at} ms");
        last = at;
    }
}

/// The picture's dts never jump or go back; the sound never overlaps itself and has
/// no gap over half a second; after the rebuild sound and picture have one offset, as
/// at the encoders (the ~70 ms lead seen on the device came from sound joining back to
/// back after its codec delay was cut away).
fn assert_continuous_and_in_sync(q: &DelayQueue, sent: &Sent) {
    assert_continuous(q, sent, 2 * FRAME_MS, FRAME_MS);
}

fn assert_continuous(q: &DelayQueue, sent: &Sent, max_dts_step_ms: u64, audio_ms: u64) {
    for w in sent.v.windows(2) {
        let step = w[1].2 as i64 - w[0].2 as i64;
        assert!(
            (1..=max_dts_step_ms as i64).contains(&step),
            "video dts jumps {step} ms: {w:?}"
        );
    }
    for w in sent.a.windows(2) {
        let step = w[1].1 as i64 - w[0].1 as i64;
        assert!(
            (audio_ms as i64 - 1..=500).contains(&step),
            "audio pts steps {step} ms: {w:?}"
        );
    }
    assert_eq!(q.aclocks[usize::from(A.0)].shift, q.vclock.shift, "in sync");
    assert_eq!(q.status().unstamped, 0);
}

#[test]
fn restore_delay_keeps_the_times_continuous() {
    let (q, sent, _) = restore_flow(1_000);
    assert_continuous_and_in_sync(&q, &sent);
}

/// The device's ~2 s jump: when the join keyframe comes late (here the encoder ignores
/// the request and the next one is up to 2 s away), the sound queued meanwhile left
/// first and the picture then jumped ahead to it.
#[test]
fn restore_delay_with_a_late_keyframe_keeps_the_picture_continuous() {
    let (q, sent, _) = restore_flow_with(1_000, false);
    assert_eq!(q.status().mode, DelayMode::Delayed);
    assert_continuous_and_in_sync(&q, &sent);
}

/// A cut's sound joins on the picture's offset: the codec delay cut away at the join
/// leaves a gap in the sound, not a lead over the picture.
#[test]
fn a_cut_join_keeps_sound_on_the_picture() {
    let mut q = queue(0, 256, 1 << 20);
    let mut dropped = Vec::with_capacity(256);
    for i in 0..10 {
        tick(
            &mut q,
            i * FRAME_MS,
            vec![video(i * FRAME_MS, i == 0), audio(i * FRAME_MS)],
            &mut dropped,
        );
    }
    q.safe_cut(ms(400), Duration::from_millis(40), &mut dropped);
    let out = tick(
        &mut q,
        500,
        vec![video(400, true), audio(420), audio(440), audio(460)],
        &mut dropped,
    );
    let v = times(&out, V);
    let a = times(&out, A);
    // Video continues one frame after 180; audio 440 lands 40 ms after it, as at the
    // encoders, leaving a 40 ms gap after the last sound (ending at 200).
    assert_eq!(v[0].0, 200);
    assert_eq!(a[0].0, 240);
}

/// The device saw the state flap between filling and full: the newest packet of a
/// stream that leaves its encoder late made the time held look short. Full holds from
/// the first packet that left on time until the next cut or return.
#[test]
fn the_delay_stays_full_once_a_packet_left_on_time() {
    let mut q = queue(1_000, 1_000, 1 << 30);
    let mut dropped = Vec::with_capacity(1_000);
    let mut fulls = Vec::new();
    for now in (300..3_000).step_by(10) {
        let mut input = Vec::new();
        if now % 20 == 0 {
            input.push(video(now - 20, now % 2_000 == 300));
        } else {
            // Sound 250 ms behind its time, so it is often the newest queued packet.
            input.push(audio(now - 250 - 10));
        }
        tick(&mut q, now, input, &mut dropped);
        fulls.push(q.status().full);
    }
    let first = fulls.iter().position(|f| *f).expect("full after one delay");
    assert!(fulls[first..].iter().all(|f| *f), "never back to filling");
    q.safe_cut(ms(3_000), Duration::ZERO, &mut dropped);
    assert!(!q.status().full);
    assert!(fulls[..first].iter().all(|f| !f), "filling first");
}

/// Review finding: a fast 60 fps encoder returns two frames after the run's two
/// pictures, so `R` less the codec delay is before the run's first sound; the run
/// still takes one packet and the loop has sound. With B-frames and AAC-sized packets.
#[test]
fn a_fast_encoder_with_b_frames_still_loops_sound() {
    let enc = Encoders {
        frame: 16_666_667,
        b_frames: true,
        audio: 21_333_333,
        video_latency: 20 * MS,
        audio_latency: 30 * MS,
        keys_on_request: true,
    };
    let (q, sent, back_at) = simulate(enc, 1_000);
    assert_eq!(q.status().mode, DelayMode::Delayed);
    let mut last = back_at;
    for &(at, ..) in sent.a.iter().filter(|r| r.0 >= back_at) {
        // At the rebuild's end the loop stops at the program keyframe's dts (four
        // frames before its pts with B-frames) and the program's sound starts at `R`
        // plus the codec delay: a gap of about 120 ms, once.
        assert!(at - last <= 150, "no sound sent from {last} to {at} ms");
        last = at;
    }
    // B-frames: a join keyframe's pts must stay above every pts sent, so its dts may
    // step up to three frames once.
    assert_continuous(&q, &sent, 51, 21);
}

/// Review finding: each audio stream completes its own run sound, so a second stream
/// whose encoder is slower still loops its sound.
#[test]
fn every_audio_stream_completes_its_own_run_sound() {
    const B: StreamIndex = StreamIndex(2);
    let mut q = DelayQueue::new(
        DelayLimits {
            delay: Duration::from_millis(1_000),
            memory_limit: 1 << 30,
            capacity: 1_000,
            frame: Duration::from_millis(FRAME_MS),
        },
        V,
        3,
    );
    let mut dropped = Vec::with_capacity(1_000);
    let b = |t| packet(B, t * MS, t * MS, true, Some(FRAME_MS * MS));
    q.safe_cut(ms(100), Duration::ZERO, &mut dropped);
    tick(
        &mut q,
        160,
        vec![video(100, true), video(120, false)],
        &mut dropped,
    );
    assert!(q.back_to_program(ms(160), Duration::ZERO, &mut |_| {}));
    // Stream A is quick: its run sound and a packet past the run end arrive.
    tick(
        &mut q,
        200,
        vec![audio(100), audio(120), audio(140), audio(160)],
        &mut dropped,
    );
    assert!(!q.run_audio_done(), "stream B has not finished");
    // Stream B's run sound arrives later and is still taken.
    tick(
        &mut q,
        300,
        vec![b(100), b(120), b(140), b(160)],
        &mut dropped,
    );
    assert!(q.run_audio_done());
    let mut looped = Vec::new();
    for now in (320..500).step_by(20) {
        looped.extend(tick(&mut q, now, Vec::new(), &mut dropped));
    }
    assert!(looped.iter().any(|e| e.stream == B), "{looped:?}");
}

/// Review finding: End stream during a rebuild whose program keyframe never comes
/// leaves the loop, so the queued program sound drains and the stream can end.
#[test]
fn ending_during_a_rebuild_drains_without_the_program_keyframe() {
    let mut q = queue(1_000, 1_000, 1 << 30);
    let mut dropped = Vec::with_capacity(1_000);
    safe_with_run(&mut q, &mut dropped);
    assert!(q.back_to_program(ms(220), Duration::ZERO, &mut |_| {}));
    // Program sound only: the keyframe at or after 220 never arrives.
    tick(&mut q, 300, vec![audio(220), audio(240)], &mut dropped);
    q.end_at(ms(240));
    tick(&mut q, 1_300, Vec::new(), &mut dropped);
    assert!(q.is_empty(), "{:?}", q.status());
}
