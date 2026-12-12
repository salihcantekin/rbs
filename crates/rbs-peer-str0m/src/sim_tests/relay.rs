//! Pairing through the user's own TURN relay (ADR-0243 decision 1): version 3 codes,
//! a path only the relay can carry, and a relay that is wrong or silent.

use rbs_peer::{PeerPath, RelaySecret, RelaySettings, RelayState};

use super::*;
use crate::compact::{CandidateType, CompactPayload, PAYLOAD_V3};
use crate::turn::fake::FakeTurn;

const RELAY: &str = "198.51.100.9:3478";

fn relay_setup(password: &str) -> Setup {
    let mut s = setup_as(addr("0.0.0.0:0"), true, Duration::from_secs(600), true);
    s.side.relay = Some(RelaySettings::new(
        format!("turn:{RELAY}"),
        "alice",
        RelaySecret::new(password),
    ));
    s.relay_server = Some(addr(RELAY));
    s
}

fn payload(code: &str) -> CompactPayload {
    CompactPayload::decode(&Envelope::decode(code).unwrap().payload).unwrap()
}

/// A sharer with a relay and a host without one, both behind NATs.
fn relay_pair(w: &mut World, password: &str) -> (usize, usize) {
    let a = w.add_offerer(
        "192.168.1.10:5000",
        Some("203.0.113.10:40000"),
        relay_setup(password),
    );
    w.run(Duration::from_secs(4));
    let invite = w.code(a);
    let h = w
        .add_answerer(
            &invite,
            "192.168.7.20:6000",
            Some("203.0.113.20:50000"),
            setup_as(addr("0.0.0.0:0"), true, Duration::from_secs(180), true),
        )
        .unwrap();
    w.run(Duration::from_secs(4));
    (a, h)
}

fn send_frames(w: &mut World, a: usize, h: usize) -> usize {
    for i in 0..3u64 {
        let now = w.now;
        w.engine(a)
            .write_media(
                now,
                Track::Video,
                5_000_000_000 + i * 33_333_333,
                &access_unit(i == 0, 1),
            )
            .unwrap();
        w.run(Duration::from_millis(40));
    }
    w.run(Duration::from_millis(300));
    received(w, h)
        .iter()
        .filter(|f| f.track == Track::Video)
        .count()
}

#[test]
fn peers_that_cannot_reach_each_other_connect_through_the_relay() {
    let mut w = World::new();
    w.relay = Some(FakeTurn::new(addr(RELAY), "alice", "pw"));
    w.direct_blocked = true;
    let (a, h) = relay_pair(&mut w, "pw");
    let invite = payload(&w.code(a));
    assert!(invite.typed, "a side with a relay writes version 3");
    assert_eq!(Envelope::decode(&w.code(a)).unwrap().payload[0], PAYLOAD_V3);
    assert!(
        invite.types.contains(&CandidateType::Relayed),
        "{:?}",
        invite.types
    );
    assert!(
        !payload(&w.code(h)).typed,
        "a side without a relay writes version 2"
    );
    assert_eq!(w.engine(a).relay_state(), RelayState::Ready);
    assert_eq!(w.engine(h).relay_state(), RelayState::Off);
    connect(&mut w, a, h);
    assert!(
        matches!(w.engine(a).phase(), Phase::Connected { .. }),
        "{:?}",
        w.engine(a).phase()
    );
    assert!(
        matches!(w.engine(h).phase(), Phase::Connected { .. }),
        "{:?}",
        w.engine(h).phase()
    );
    w.engine(a).confirm().unwrap();
    w.engine(h).confirm().unwrap();
    assert_eq!(
        send_frames(&mut w, a, h),
        3,
        "every access unit arrives through the relay"
    );
    assert_eq!(w.engine(a).path(), PeerPath::Relayed);
    assert!(w.relay.as_ref().unwrap().forwarded > 10);
    // A minute later (permissions and channels refreshed at their own times) it holds.
    w.run(Duration::from_secs(60));
    assert!(matches!(w.engine(a).phase(), Phase::Connected { .. }));
    assert_eq!(send_frames(&mut w, a, h), 3);
}

#[test]
fn the_relay_is_left_unused_while_the_direct_path_works() {
    let mut w = World::new();
    w.relay = Some(FakeTurn::new(addr(RELAY), "alice", "pw"));
    let (a, h) = relay_pair(&mut w, "pw");
    connect(&mut w, a, h);
    w.engine(a).confirm().unwrap();
    w.engine(h).confirm().unwrap();
    assert_eq!(send_frames(&mut w, a, h), 3);
    assert_eq!(
        w.engine(a).path(),
        PeerPath::Direct,
        "ICE prefers every direct pair"
    );
}

#[test]
fn a_wrong_password_or_a_silent_relay_still_gives_a_code_and_says_why() {
    for (relay, password, why) in [
        (true, "nope", "wrong user name or password"),
        (false, "pw", "the relay server did not answer"),
    ] {
        let mut w = World::new();
        if relay {
            w.relay = Some(FakeTurn::new(addr(RELAY), "alice", "pw"));
        }
        let a = w.add_offerer(
            "192.168.1.10:5000",
            Some("203.0.113.10:40000"),
            relay_setup(password),
        );
        w.run(Duration::from_secs(4));
        let invite = payload(&w.code(a));
        assert!(invite.typed);
        assert!(!invite.types.contains(&CandidateType::Relayed));
        assert!(invite.candidates.contains(&addr("203.0.113.10:40000")));
        assert_eq!(w.engine(a).relay_state(), RelayState::NotReached(why));
    }
}
