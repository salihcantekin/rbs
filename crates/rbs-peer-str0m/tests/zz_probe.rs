//! TEMPORARY probe (Windows discovery); removed before merge.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::net::{SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

use rbs_peer::{InviteSettings, PeerFactory, SideSettings};
use rbs_peer_str0m::WebRtcPeerFactory;
use rbs_peer_str0m::net::LocalConfig;

fn free_port() -> u16 {
    UdpSocket::bind("127.0.0.1:0")
        .and_then(|s| s.local_addr())
        .map(|a| a.port())
        .unwrap()
}

#[test]
#[ignore = "slow: probe"]
fn slow_probe_two_shares_answer() {
    let (a, b) = (free_port(), free_port());
    eprintln!("ports a={a} b={b}");
    let mk = |p| {
        WebRtcPeerFactory::with_local_config(LocalConfig { port: p, targets: vec![] })
            .create_local_share(&InviteSettings::new(SideSettings::with_stun_servers(Vec::new())))
            .unwrap()
    };
    let one = mk(a);
    let two = mk(b);
    let t = Instant::now();
    while one.share_number().is_none() || two.share_number().is_none() {
        assert!(t.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(5));
    }
    eprintln!("numbers ready after {:?}", t.elapsed());
    let s = UdpSocket::bind("0.0.0.0:0").unwrap();
    s.set_read_timeout(Some(Duration::from_millis(25))).unwrap();
    let mut q = [0u8; 15];
    q[..4].copy_from_slice(b"RBSq");
    q[4] = 1;
    let start = Instant::now();
    for p in [a, b] {
        eprintln!("send to {p}: {:?}", s.send_to(&q, SocketAddr::from(([127, 0, 0, 1], p))));
    }
    let mut buf = [0u8; 64];
    while start.elapsed() < Duration::from_millis(900) {
        match s.recv_from(&mut buf) {
            Ok((n, from)) => eprintln!("{:?} answer {n} bytes from {from} id {:?} port {:?}", start.elapsed(), &buf[5..13], &buf[13..15]),
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut || e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => eprintln!("{:?} recv error {e:?}", start.elapsed()),
        }
    }
    drop((one, two));
}
