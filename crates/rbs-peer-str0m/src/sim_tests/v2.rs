//! Version 2 pairing (ADR-0203): `RBS2` codes without SDP and the 6-digit check
//! number agreed over the data channel.

use super::*;

fn is_v2(code: &str) -> bool {
    code.starts_with("RBS2") && code.bytes().all(|b| b.is_ascii_alphanumeric())
}

#[test]
fn v2_peers_on_one_network_agree_on_one_check_number() {
    let mut w = World::new();
    let (a, h) = pair_as(&mut w, false, false, true);
    let (invite, answer) = (w.code(a), w.code(h));
    assert!(is_v2(&invite), "{invite}");
    assert!(is_v2(&answer), "the answer follows its invite: {answer}");
    assert!(invite.len() <= 170, "{}", invite.len());
    connect(&mut w, a, h);
    assert_eq!(w.engine(a).phase(), Phase::Connected { confirmed: false });
    assert_eq!(w.engine(h).phase(), Phase::Connected { confirmed: false });
    let pa = w.engine(a).phrase().unwrap();
    assert!(pa.number().is_some(), "a number, not words: {pa}");
    assert_eq!(Some(pa), w.engine(h).phrase());
    assert!(w.events(a).contains(&PeerEvent::Connected { phrase: pa }));
    w.engine(a).confirm().unwrap();
    assert_eq!(w.engine(a).phase(), Phase::Connected { confirmed: true });
}

#[test]
fn v2_peers_behind_nats_pair_through_their_stun_addresses() {
    let mut w = World::new();
    let (a, h) = pair_as(&mut w, true, true, true);
    let invite = w.code(a);
    let payload = rbs_peer::Envelope::decode(&invite).unwrap().payload;
    let decoded = crate::compact::CompactPayload::decode(&payload).unwrap();
    assert!(
        decoded.candidates.contains(&addr("203.0.113.10:40000")),
        "the invite carries the public address: {:?}",
        decoded.candidates
    );
    connect(&mut w, a, h);
    assert!(
        matches!(w.engine(a).phase(), Phase::Connected { .. }),
        "{:?}",
        w.engine(a).phase()
    );
    let n = w.engine(a).phrase().and_then(|p| p.number());
    assert!(n.is_some());
    assert_eq!(n, w.engine(h).phrase().and_then(|p| p.number()));
}

#[test]
fn a_substituted_v2_invite_gives_different_check_numbers() {
    let mut w = World::new();
    let life = Duration::from_secs(600);
    let s = || setup_as(addr("0.0.0.0:0"), false, life, true);
    let guest = w.add_offerer("10.0.0.1:5000", None, s());
    let mallory_offer = w.add_offerer("10.0.0.66:5000", None, s());
    w.run(Duration::from_secs(4));
    let guest_invite = w.code(guest);
    let mallory_invite = w.code(mallory_offer);
    let host = w
        .add_answerer(&mallory_invite, "10.0.0.2:6000", None, s())
        .unwrap();
    let mallory_answer = w
        .add_answerer(&guest_invite, "10.0.0.67:6000", None, s())
        .unwrap();
    w.run(Duration::from_secs(4));
    connect(&mut w, mallory_offer, host);
    connect(&mut w, guest, mallory_answer);
    let host_number = w.engine(host).phrase().and_then(|p| p.number());
    let guest_number = w.engine(guest).phrase().and_then(|p| p.number());
    assert!(host_number.is_some() && guest_number.is_some());
    // Each leg's number has its own fingerprints and fresh nonces: they match only by
    // a one-in-a-million chance, which the commitment keeps Mallory from steering.
    assert_ne!(host_number, guest_number);
    assert_eq!(
        w.engine(host).phase(),
        Phase::Connected { confirmed: false }
    );
}

#[test]
fn v2_frames_reach_the_host_after_both_sides_confirm() {
    let mut w = World::new();
    let (a, h) = pair_as(&mut w, false, false, true);
    connect(&mut w, a, h);
    w.engine(a).confirm().unwrap();
    w.engine(h).confirm().unwrap();
    for i in 0..3u64 {
        let now = w.now;
        let au = access_unit(i == 0, i as u8 + 1);
        w.engine(a)
            .write_media(now, Track::Video, 1_000 + i * 33_333_333, &au)
            .unwrap();
        w.engine(a)
            .write_media(now, Track::Audio, 1_000 + i * 33_333_333, &[0xfc, 1])
            .unwrap();
        w.run(Duration::from_millis(40));
    }
    w.run(Duration::from_millis(200));
    let frames = received(&mut w, h);
    let video = frames.iter().filter(|f| f.track == Track::Video).count();
    let audio = frames.iter().filter(|f| f.track == Track::Audio).count();
    assert_eq!((video, audio), (3, 3));
    assert!(frames.iter().any(|f| f.keyframe));
}

#[test]
fn a_side_that_closes_ends_the_other_at_once() {
    let mut w = World::new();
    let (a, h) = pair_as(&mut w, false, false, true);
    connect(&mut w, a, h);
    w.engine(a).confirm().unwrap();
    w.engine(h).confirm().unwrap();
    w.run(Duration::from_millis(100));
    w.events(h);
    w.engine(a).close();
    w.flush(a);
    w.run(Duration::from_millis(200));
    // Well before the 30 s consent timeout.
    assert_eq!(w.engine(h).phase(), Phase::Closed);
    assert!(w.events(h).contains(&PeerEvent::Closed));
}

#[test]
fn a_peer_that_never_finishes_the_check_fails_after_ten_seconds() {
    let mut w = World::new();
    let (a, h) = pair_as(&mut w, false, false, true);
    w.engine(h).mute_check();
    connect(&mut w, a, h);
    // DTLS is up, but no number: the offerer waits, then fails well before the
    // invite's 10-minute expiry.
    assert_eq!(
        w.engine(a).phase(),
        Phase::Failed(FailureReason::FingerprintMismatch)
    );
}

#[test]
fn the_send_estimate_runs_once_media_flows() {
    let mut w = World::new();
    let (a, h) = pair_as(&mut w, false, false, true);
    connect(&mut w, a, h);
    w.engine(a).confirm().unwrap();
    w.engine(h).confirm().unwrap();
    w.engine(a).set_send_bitrate(1_000_000);
    // Two seconds of 30 fps video with sound: enough feedback for an estimate.
    for i in 0..60u64 {
        let now = w.now;
        let au = access_unit(i % 30 == 0, (i % 200) as u8 + 1);
        w.engine(a)
            .write_media(now, Track::Video, 1_000 + i * 33_333_333, &au)
            .unwrap();
        w.engine(a)
            .write_media(now, Track::Audio, 1_000 + i * 33_333_333, &[0xfc, 1])
            .unwrap();
        w.run(Duration::from_millis(33));
    }
    w.run(Duration::from_millis(500));
    assert!(
        w.engine(a).bitrate_estimate().is_some(),
        "the sharing side's estimate moves (ADR-0205 decision 6)"
    );
}
