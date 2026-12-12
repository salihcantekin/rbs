//! The send pacer drains a keyframe fast enough that the frames behind it stay
//! within the receiver's jitter target (owner's device test 2026-12-11: with str0m's
//! pacing at 1.1 times the estimate, a large keyframe held the next frames for
//! 150 to 300 ms and the host dropped them as late).

use super::*;

/// An access unit of about `bytes` bytes.
fn sized_unit(key: bool, bytes: usize, fill: u8) -> Vec<u8> {
    let mut au = Vec::new();
    if key {
        au.extend_from_slice(&[0, 0, 0, 1, 0x67, 0x42, 0xc0, 0x1f, 0xda, 0x01, 0x40]);
        au.extend_from_slice(&[0, 0, 0, 1, 0x68, 0xce, 0x3c, 0x80]);
    }
    au.extend_from_slice(&[0, 0, 0, 1, if key { 0x65 } else { 0x41 }]);
    au.extend(std::iter::repeat_n(fill, bytes));
    au
}

/// Sends `seconds` of 30 fps video at `bps` with a keyframe ten times a P-frame's
/// size every two seconds; returns the longest time a P-frame took to arrive.
fn worst_frame_delay(bps: u64, seconds: u64) -> Duration {
    let mut w = World::new();
    let (a, h) = live(&mut w);
    w.engine(a).set_send_bitrate(bps);
    let frame = (bps / 8 / 30) as usize;
    let base = 5_000_000_000u64;
    let mut written = HashMap::new();
    let mut worst = Duration::ZERO;
    for i in 0..seconds * 30 {
        let key = i % 60 == 0;
        let capture = base + i * 33_333_333;
        let au = sized_unit(
            key,
            if key { frame * 10 } else { frame },
            (i % 200) as u8 + 1,
        );
        let now = w.now;
        w.engine(a)
            .write_media(now, Track::Video, capture, &au)
            .unwrap();
        written.insert(capture / 1_000_000, (now, key));
        w.run(Duration::from_millis(33));
        for f in received(&mut w, h) {
            let Some(c) = f.capture_nanos else { continue };
            // abs-capture-time is exact to well under a millisecond.
            let ms = (c + 500_000) / 1_000_000;
            if let Some(&(at, false)) = written.get(&ms) {
                worst = worst.max(w.now.saturating_duration_since(at));
            }
        }
    }
    worst
}

#[test]
fn frames_behind_a_keyframe_arrive_within_the_jitter_target() {
    let worst: Vec<_> = [1_000_000, 8_000_000]
        .into_iter()
        .map(|bps| (bps, worst_frame_delay(bps, 3)))
        .collect();
    assert!(
        worst.iter().all(|(_, w)| *w < Duration::from_millis(150)),
        "bit/s and the longest a P-frame waited behind a keyframe: {worst:?}"
    );
}
