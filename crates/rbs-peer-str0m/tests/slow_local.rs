//! Same-network pairing with a share number (ADR-0203 decision 1) over real sockets on
//! this machine: discovery goes to loopback on a port of each test's own. Slow (real
//! sockets, threads and the 500 ms query gap), so ignored by default (ADR-0032).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::net::{SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

use rbs_peer::{
    AcceptSettings, FailureReason, InviteSettings, InviteState, PeerFactory, PeerState,
    ShareNumber, SideSettings,
};
use rbs_peer_str0m::WebRtcPeerFactory;
use rbs_peer_str0m::net::LocalConfig;

/// Hang guard only: each test waits for a condition.
const HANG_GUARD: Duration = Duration::from_secs(30);

fn wait(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < HANG_GUARD, "hang guard: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A UDP port nothing uses right now, and none another test process will be handed.
///
/// Asking the OS for port 0 and letting go of it races with the other test processes
/// (nextest runs each test in its own): on Windows a concurrent process's own
/// ephemeral socket takes the freed port before the share binds it, and a share on a
/// port someone else holds is never asked or answered (a missing answer, or no
/// number at all). So the ports come from a range below the OS's ephemeral one, cut
/// into slots by process id: two live processes never draw from the same slot.
fn free_port() -> u16 {
    use std::sync::atomic::{AtomicU16, Ordering};
    const FIRST: u32 = 20_000;
    const SLOT: u32 = 16;
    const SLOTS: u32 = 700; // ends below 32 768, where Linux's ephemeral range starts
    static NEXT: AtomicU16 = AtomicU16::new(0);
    // Windows process ids are multiples of 4; `/ 4` keeps neighbours in separate slots.
    let slot = (std::process::id() / 4) % SLOTS;
    loop {
        let n = u32::from(NEXT.fetch_add(1, Ordering::Relaxed)) % SLOT;
        let port = u16::try_from(FIRST + slot * SLOT + n).unwrap();
        if UdpSocket::bind(("0.0.0.0", port)).is_ok() {
            return port;
        }
    }
}

fn factory(port: u16, targets: &[u16]) -> WebRtcPeerFactory {
    WebRtcPeerFactory::with_local_config(LocalConfig {
        port,
        targets: targets
            .iter()
            .map(|p| SocketAddr::from(([127, 0, 0, 1], *p)))
            .collect(),
    })
}

fn side() -> SideSettings {
    SideSettings::with_stun_servers(Vec::new())
}

fn other(n: ShareNumber) -> ShareNumber {
    ShareNumber::new((n.expose() + 1) % 1_000_000).unwrap()
}

#[test]
#[ignore = "slow: real sockets and threads"]
fn slow_the_right_number_pairs_without_a_check() {
    let port = free_port();
    let f = factory(port, &[port]);
    let mut invite = f.create_local_share(&InviteSettings::new(side())).unwrap();
    wait("number", || invite.share_number().is_some());
    let number = invite.share_number().unwrap();
    let mut host = f.pair_local(number, &AcceptSettings::new(side())).unwrap();
    let mut share = None;
    wait("paired", || {
        if share.is_none() {
            share = invite.take_session();
        }
        share.is_some() && host.state() == PeerState::Connected { confirmed: true }
    });
    let mut share = share.unwrap();
    wait("share connected", || {
        share.state() == PeerState::Connected { confirmed: true }
    });
    assert_eq!(invite.state(), InviteState::Used);
    assert_eq!(invite.share_number(), None, "the number is gone once used");
    assert_eq!(share.session_id(), host.session_id());
    assert!(invite.take_session().is_none(), "taken once");
    share.close();
    host.close();
}

#[test]
#[ignore = "slow: real sockets and threads"]
fn slow_wrong_numbers_fail_and_three_retire_the_number() {
    let port = free_port();
    let f = factory(port, &[port]);
    let mut invite = f.create_local_share(&InviteSettings::new(side())).unwrap();
    wait("number", || invite.share_number().is_some());
    let first = invite.share_number().unwrap();
    for round in 0..3 {
        let host = f
            .pair_local(other(first), &AcceptSettings::new(side()))
            .unwrap();
        wait("host failed", || {
            matches!(host.state(), PeerState::Failed(_))
        });
        assert_eq!(
            host.state(),
            PeerState::Failed(FailureReason::WrongNumber),
            "round {round}"
        );
        // The share counts the run once the host's connection ends.
        wait("share counted", || invite.state() == InviteState::Waiting);
    }
    wait("new number", || invite.share_number() != Some(first));
    assert!(invite.share_number().is_some());
    assert_eq!(invite.state(), InviteState::Waiting);
    invite.close();
}

#[test]
#[ignore = "slow: real sockets and threads"]
fn slow_no_share_and_several_shares_are_reported() {
    let (a, b, nobody) = (free_port(), free_port(), free_port());
    let host = factory(nobody, &[nobody])
        .pair_local(ShareNumber::new(1).unwrap(), &AcceptSettings::new(side()))
        .unwrap();
    assert_eq!(host.state(), PeerState::Discovering);
    wait("no share", || matches!(host.state(), PeerState::Failed(_)));
    assert_eq!(host.state(), PeerState::Failed(FailureReason::NoShareFound));

    let one = factory(a, &[])
        .create_local_share(&InviteSettings::new(side()))
        .unwrap();
    let two = factory(b, &[])
        .create_local_share(&InviteSettings::new(side()))
        .unwrap();
    wait("numbers", || {
        one.share_number().is_some() && two.share_number().is_some()
    });
    let host = factory(nobody, &[a, b])
        .pair_local(one.share_number().unwrap(), &AcceptSettings::new(side()))
        .unwrap();
    wait("several", || matches!(host.state(), PeerState::Failed(_)));
    assert_eq!(
        host.state(),
        PeerState::Failed(FailureReason::SeveralShares)
    );
}

#[test]
#[ignore = "slow: real sockets and threads"]
fn slow_ten_failed_runs_stop_the_share_and_nothing_listens_after() {
    let port = free_port();
    let f = factory(port, &[port]);
    let invite = f.create_local_share(&InviteSettings::new(side())).unwrap();
    wait("number", || invite.share_number().is_some());
    assert!(invite.code().is_none(), "a local share has no code to show");
    for _ in 0..10 {
        let Some(n) = invite.share_number() else {
            break;
        };
        let host = f
            .pair_local(other(n), &AcceptSettings::new(side()))
            .unwrap();
        wait("host failed", || {
            matches!(host.state(), PeerState::Failed(_))
        });
        wait("share counted", || invite.state() != InviteState::Pairing);
    }
    wait("stopped", || {
        matches!(invite.state(), InviteState::Failed(_))
    });
    assert_eq!(
        invite.state(),
        InviteState::Failed(FailureReason::PairingAttacked)
    );
    assert_eq!(invite.share_number(), None);
    // The responder is gone: the port binds again without SO_REUSEADDR.
    wait("port free", || UdpSocket::bind(("0.0.0.0", port)).is_ok());
}
