//! The return feed (ADR-0206 stage 1): the host sends its sound and picture back to the
//! sharing side over the same pairing, behind four gates.

use super::*;
use crate::compact::{CAP_EXCLUDE_CAPTURE, CAP_HEADPHONES, ReturnCaps};

/// A confirmed version 2 pairing: sharer `a`, host `h`.
fn live_v2(w: &mut World) -> (usize, usize) {
    let (a, h) = pair_as(w, false, false, true);
    connect(w, a, h);
    w.engine(a).confirm().unwrap();
    w.engine(h).confirm().unwrap();
    w.run(Duration::from_millis(200));
    (a, h)
}

fn send_return(w: &mut World, h: usize, frames: u64) -> Vec<Result<(), WriteError>> {
    let mut results = Vec::new();
    for i in 0..frames {
        let now = w.now;
        let capture = 7_000_000_000 + i * 33_333_333;
        results.push(w.engine(h).write_media(
            now,
            Track::Video,
            capture,
            &access_unit(i == 0, i as u8 + 1),
        ));
        results.push(
            w.engine(h)
                .write_media(now, Track::Audio, capture, &[0xfc, 9, 8]),
        );
        w.run(Duration::from_millis(40));
    }
    w.run(Duration::from_millis(200));
    results
}

#[test]
fn the_return_reaches_the_sharing_side_after_the_host_turns_it_on() {
    let mut w = World::new();
    let (a, h) = live_v2(&mut w);
    w.engine(a)
        .set_local_return_caps(Some(ReturnCaps::new(CAP_HEADPHONES | CAP_EXCLUDE_CAPTURE)));
    w.run(Duration::from_millis(300));
    let caps = w
        .engine(h)
        .peer_return_caps()
        .expect("the host heard the sharer");
    assert!(caps.headphones() && caps.excludes_capture());
    w.engine(h).set_return_enabled(true);
    assert!(w.engine(h).return_open());
    let results = send_return(&mut w, h, 3);
    assert!(results.iter().all(Result::is_ok), "{results:?}");
    let frames = received(&mut w, a);
    let video: Vec<_> = frames.iter().filter(|f| f.track == Track::Video).collect();
    let audio: Vec<_> = frames.iter().filter(|f| f.track == Track::Audio).collect();
    assert_eq!(video.len(), 3, "every access unit arrives whole");
    assert_eq!(audio.len(), 3);
    assert!(video[0].keyframe && !video[1].keyframe);
    assert_eq!(&audio[0].data[..], &[0xfc, 9, 8]);
    assert!(
        video[2].capture_nanos.is_some(),
        "the master-clock capture time is kept"
    );
}

#[test]
fn nothing_is_sent_until_the_sharer_says_it_can_receive() {
    let mut w = World::new();
    let (_a, h) = live_v2(&mut w);
    w.engine(h).set_return_enabled(true);
    assert!(!w.engine(h).return_open(), "an older sharer never says it");
    let results = send_return(&mut w, h, 1);
    assert!(results.iter().all(|r| *r == Err(WriteError::NotConfirmed)));
}

#[test]
fn nothing_is_sent_until_the_host_turns_it_on() {
    let mut w = World::new();
    let (a, h) = live_v2(&mut w);
    w.engine(a)
        .set_local_return_caps(Some(ReturnCaps::new(CAP_HEADPHONES)));
    w.run(Duration::from_millis(300));
    assert!(w.engine(h).peer_return_caps().is_some());
    assert!(!w.engine(h).return_open());
    let results = send_return(&mut w, h, 1);
    assert!(results.iter().all(|r| *r == Err(WriteError::NotConfirmed)));
}

#[test]
fn a_skipped_check_closes_the_return_unless_a_pake_authenticated_the_pairing() {
    let mut w = World::new();
    let (a, h) = live_v2(&mut w);
    w.engine(a)
        .set_local_return_caps(Some(ReturnCaps::new(CAP_HEADPHONES)));
    w.engine(h).skip_check_for_test();
    w.run(Duration::from_millis(300));
    w.engine(h).set_return_enabled(true);
    assert!(!w.engine(h).is_authenticated());
    assert!(
        !w.engine(h).return_open(),
        "a man in the middle could receive it"
    );
    w.engine(h).set_pake_authenticated();
    assert!(
        w.engine(h).return_open(),
        "the same-network number authenticates"
    );
}

#[test]
fn the_sharer_never_sends_the_return_and_the_host_ignores_nothing_else() {
    let mut w = World::new();
    let (a, h) = live_v2(&mut w);
    // A sharer cannot open the host's return, and a host's caps message is ignored.
    w.engine(a).set_return_enabled(true);
    assert!(!w.engine(a).return_open());
    w.engine(h)
        .set_local_return_caps(Some(ReturnCaps::new(CAP_HEADPHONES)));
    w.run(Duration::from_millis(300));
    assert!(w.engine(a).peer_return_caps().is_none());
}

#[test]
fn the_one_way_share_still_reaches_the_host_while_the_return_is_open() {
    let mut w = World::new();
    let (a, h) = live_v2(&mut w);
    w.engine(a)
        .set_local_return_caps(Some(ReturnCaps::new(CAP_HEADPHONES)));
    w.run(Duration::from_millis(300));
    w.engine(h).set_return_enabled(true);
    let now = w.now;
    w.engine(a)
        .write_media(now, Track::Audio, 1_000, &[0xfc, 1])
        .unwrap();
    w.engine(h)
        .write_media(now, Track::Audio, 1_000, &[0xfc, 2])
        .unwrap();
    w.run(Duration::from_millis(300));
    let to_host = received(&mut w, h);
    let to_sharer = received(&mut w, a);
    assert_eq!(&to_host[0].data[..], &[0xfc, 1]);
    assert_eq!(&to_sharer[0].data[..], &[0xfc, 2]);
}

#[test]
fn the_guest_hears_when_the_host_records_or_streams_and_each_change() {
    use crate::compact::OnAir;
    let mut w = World::new();
    let (a, h) = pair_as(&mut w, false, false, true);
    connect(&mut w, a, h);
    // Set before the host is confirmed: nothing goes before that.
    w.engine(h).set_on_air(Some(OnAir::Recording));
    w.run(Duration::from_millis(200));
    assert_eq!(w.engine(a).peer_on_air(), None);
    w.engine(a).confirm().unwrap();
    w.engine(h).confirm().unwrap();
    w.run(Duration::from_millis(200));
    assert_eq!(w.engine(a).peer_on_air(), Some(OnAir::Recording));
    w.engine(h).set_on_air(Some(OnAir::Live));
    w.run(Duration::from_millis(200));
    assert_eq!(w.engine(a).peer_on_air(), Some(OnAir::Live));
    w.engine(h).set_on_air(Some(OnAir::None));
    w.run(Duration::from_millis(200));
    assert_eq!(w.engine(a).peer_on_air(), Some(OnAir::None));
    // Only the sharing side reads it: a sharer's own value never reaches the host.
    w.engine(a).set_on_air(Some(OnAir::Live));
    w.run(Duration::from_millis(200));
    assert_eq!(w.engine(h).peer_on_air(), None);
}
