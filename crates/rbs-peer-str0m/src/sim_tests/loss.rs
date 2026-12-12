//! A keyframe survives one packet that arrives late or is lost (robustness audit
//! 2026-12-11). str0m's documentation calls its video reorder window (30) a packet
//! count, which would be smaller than a 1080p keyframe; in 0.26 it counts frames
//! and holds up to 4096 packets, so a big keyframe is kept whole. These tests guard
//! that against a str0m upgrade.

use super::*;

/// A keyframe of about `bytes` bytes.
fn keyframe(bytes: usize) -> Vec<u8> {
    let mut au = Vec::new();
    au.extend_from_slice(&[0, 0, 0, 1, 0x67, 0x42, 0xc0, 0x1f, 0xda, 0x01, 0x40]);
    au.extend_from_slice(&[0, 0, 0, 1, 0x68, 0xce, 0x3c, 0x80]);
    au.extend_from_slice(&[0, 0, 0, 1, 0x65]);
    au.extend(std::iter::repeat_n(7, bytes));
    au
}

/// Sends one keyframe of about 150 packets (a 1080p keyframe at a few Mbit/s) with
/// the fifth packet's fate set; returns the video frames the host got.
fn send_keyframe_with(fate: Fate) -> Vec<Received> {
    let mut w = World::new();
    let (a, h) = live(&mut w);
    w.engine(a).set_send_bitrate(8_000_000);
    w.mangle = Some(Mangle {
        sizes: MEDIA_SIZE + 1..usize::MAX,
        nth: 5,
        seen: 0,
        fate,
        held: None,
    });
    let now = w.now;
    w.engine(a)
        .write_media(now, Track::Video, 5_000_000_000, &keyframe(150 * 1_150))
        .unwrap();
    w.run(Duration::from_millis(500));
    received(&mut w, h)
        .into_iter()
        .filter(|f| f.track == Track::Video)
        .collect()
}

#[test]
fn a_keyframe_with_one_packet_far_out_of_order_arrives_whole() {
    let got = send_keyframe_with(Fate::Delay(100));
    assert_eq!(got.len(), 1, "the keyframe is handed on once");
    assert!(got[0].keyframe && got[0].contiguous, "and whole");
}

#[test]
fn a_keyframe_with_one_lost_packet_is_repaired_by_a_resend() {
    let got = send_keyframe_with(Fate::Lose);
    assert_eq!(got.len(), 1, "the keyframe is handed on once");
    assert!(got[0].keyframe && got[0].contiguous, "and whole");
}

/// Sends 20 Opus packets of 300 bytes, 20 ms apart, with the 6th datagram's `fate`;
/// returns the sound frames the host got and how long after its write each arrived.
fn send_sound(fate: Fate) -> Vec<(Received, Duration)> {
    let mut w = World::new();
    let (a, h) = live(&mut w);
    // A datagram carries the packet and, with RED, the one before it.
    w.mangle = Some(Mangle {
        sizes: 300..MEDIA_SIZE + 1,
        nth: 6,
        seen: 0,
        fate,
        held: None,
    });
    let mut written = Vec::new();
    let mut got = Vec::new();
    for i in 0..30u64 {
        let now = w.now;
        if i < 20 {
            let mut opus = vec![0xfc];
            opus.extend(std::iter::repeat_n(i as u8 + 1, 299));
            w.engine(a)
                .write_media(now, Track::Audio, 5_000_000_000 + i * 20_000_000, &opus)
                .unwrap();
            written.push(now);
        }
        w.run(Duration::from_millis(20));
        for f in received(&mut w, h) {
            if f.track == Track::Audio {
                let at = written[usize::from(f.data[1]) - 1];
                got.push((f, w.now - at));
            }
        }
    }
    got
}

#[test]
fn a_lost_sound_packet_is_recovered_from_the_next_ones_redundancy() {
    let got = send_sound(Fate::Lose);
    let firsts: Vec<u8> = got.iter().map(|(f, _)| f.data[1]).collect();
    assert_eq!(
        firsts,
        (1..=20).collect::<Vec<u8>>(),
        "every packet arrives once, in order, the lost one from RED"
    );
}

#[test]
fn sound_after_a_packet_lost_for_good_is_not_held_back() {
    // Two datagrams in a row: the first packet is in neither of the ones that arrive.
    let got = send_sound(Fate::LoseRun(2));
    let firsts: Vec<u8> = got.iter().map(|(f, _)| f.data[1]).collect();
    assert_eq!(
        firsts.len(),
        19,
        "only the one packet is missing: {firsts:?}"
    );
    let worst = got.iter().map(|(_, d)| *d).max().unwrap();
    // str0m's default held every later packet for 15 packets or 1 s waiting for a
    // resend that sound never gets, so the receiver dropped them as late.
    assert!(
        worst <= Duration::from_millis(100),
        "the longest a packet took: {worst:?}"
    );
}
