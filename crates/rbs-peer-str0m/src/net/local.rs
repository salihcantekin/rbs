//! Same-network pairing on the owner thread (ADR-0203 decision 1): the share's
//! responder and listener, which exist only while its number is shown, and the host's
//! discovery and number run, which happen before its engine exists.

use std::io::{ErrorKind, Read, Write};
use std::net::{
    IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream, UdpSocket,
};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use rbs_peer::{FailureReason, PeerError, ShareNumber};
use ring::rand::SystemRandom;
use socket2::{Domain, Protocol, Socket, Type};

use super::{Command, Shared, lock, random, unix_now};
use crate::engine::{Engine, Phase};
use crate::lan::discovery::{self, Announcement};
use crate::lan::pake::{RUN_TIMEOUT, Run};
use crate::lan::{AfterFailure, Attempts, HOST_RUNS};

/// Where discovery listens and where the host's queries go. The default is the
/// ADR's port, IPv4 broadcast and `ff02::1`; tests use loopback and their own port.
#[derive(Debug, Clone)]
pub struct LocalConfig {
    /// The share's UDP port.
    pub port: u16,
    /// Where the host sends its queries.
    pub targets: Vec<SocketAddr>,
}

impl Default for LocalConfig {
    fn default() -> Self {
        let port = discovery::DISCOVERY_PORT;
        Self {
            port,
            targets: vec![
                SocketAddr::new(IpAddr::V4(Ipv4Addr::BROADCAST), port),
                SocketAddr::new(IpAddr::V6(discovery::IPV6_GROUP), port),
            ],
        }
    }
}

/// Registers a share number's two written forms as crash-report secrets.
fn number_secrets(number: ShareNumber) -> [String; 2] {
    [format!("{:06}", number.expose()), number.shown()]
}

/// A uniformly random share number.
fn new_number(rng: &SystemRandom) -> ShareNumber {
    loop {
        let v = u32::from_be_bytes(random::<4>(rng)) >> 12; // 0 .. 2^20
        if let Some(n) = ShareNumber::new(v) {
            return n;
        }
    }
}

struct Sockets {
    udp4: UdpSocket,
    udp6: Option<UdpSocket>,
    listener: TcpListener,
}

fn responder(domain: Domain, port: u16) -> std::io::Result<UdpSocket> {
    let socket = Socket::new(domain, Type::DGRAM, Some(Protocol::UDP))?;
    // Two shares on one machine both answer (ADR-0203 decision 1).
    socket.set_reuse_address(true)?;
    #[cfg(unix)]
    socket.set_reuse_port(true)?;
    let addr = if domain == Domain::IPV6 {
        socket.set_only_v6(true)?;
        socket.set_unicast_hops_v6(1)?;
        SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), port)
    } else {
        socket.set_ttl_v4(1)?;
        SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port)
    };
    socket.bind(&addr.into())?;
    if domain == Domain::IPV6 {
        let _ = socket.join_multicast_v6(&discovery::IPV6_GROUP, 0);
    }
    socket.set_nonblocking(true)?;
    Ok(socket.into())
}

fn listener() -> std::io::Result<TcpListener> {
    let any6 = SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0);
    let dual = Socket::new(Domain::IPV6, Type::STREAM, Some(Protocol::TCP)).and_then(|s| {
        s.set_only_v6(false)?;
        s.bind(&any6.into())?;
        Ok(s)
    });
    let socket = match dual {
        Ok(s) => s,
        Err(_) => {
            let s = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
            s.bind(&SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0).into())?;
            s
        }
    };
    socket.listen(4)?;
    socket.set_nonblocking(true)?;
    Ok(socket.into())
}

struct Conn {
    stream: TcpStream,
    run: Run,
    pending: Vec<u8>,
}

/// The share's side: built when the engine's code is ready, ended once paired.
pub(super) struct ShareSide {
    config: LocalConfig,
    rng: SystemRandom,
    sockets: Option<Sockets>,
    number: ShareNumber,
    announcement: [u8; 8],
    attempts: Attempts,
    conn: Option<Conn>,
    done: bool,
}

impl ShareSide {
    pub(super) fn new(config: LocalConfig) -> Self {
        let rng = SystemRandom::new();
        Self {
            config,
            number: new_number(&rng),
            announcement: random::<8>(&rng),
            rng,
            sockets: None,
            attempts: Attempts::default(),
            conn: None,
            done: false,
        }
    }

    /// One turn of the owner loop.
    pub(super) fn turn(&mut self, engine: &mut Engine, shared: &Shared, now: Instant) {
        thread_local!(static LAST: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) });
        if let Some(prev) = LAST.get()
            && prev.elapsed() > Duration::from_millis(150)
        {
            eprintln!("PROBE share turn gap {:?} phase {:?} port {}", prev.elapsed(), engine.phase(), self.config.port);
        }
        LAST.set(Some(Instant::now()));
        if self.done {
            return;
        }
        match engine.phase() {
            Phase::Gathering => return,
            Phase::Waiting => {}
            ph => {
                eprintln!("PROBE share {} ends in phase {ph:?}", self.config.port);
                self.end(shared);
                return;
            }
        }
        if self.sockets.is_none() && !self.open(shared) {
            return;
        }
        self.answer_queries();
        if self.conn.is_none() {
            self.accept(engine, now);
        }
        self.drive(engine, shared, now);
    }

    fn open(&mut self, shared: &Shared) -> bool {
        let sockets = responder(Domain::IPV4, self.config.port).and_then(|udp4| {
            Ok(Sockets {
                udp4,
                udp6: responder(Domain::IPV6, self.config.port).ok(),
                listener: listener()?,
            })
        });
        match sockets {
            Ok(s) => {
                self.sockets = Some(s);
                self.show(shared);
                true
            }
            Err(_) => {
                self.done = true;
                lock(shared).fail(FailureReason::Unreachable);
                false
            }
        }
    }

    fn show(&self, shared: &Shared) {
        let mut s = lock(shared);
        for secret in number_secrets(self.number) {
            rbs_crash::add_secret(&secret);
            s.secrets.push(secret);
        }
        s.share_number = Some(self.number);
    }

    fn end(&mut self, shared: &Shared) {
        self.done = true;
        self.sockets = None;
        self.conn = None;
        let mut s = lock(shared);
        s.share_number = None;
        s.run_active = false;
    }

    fn answer_queries(&self) {
        let Some(sockets) = &self.sockets else { return };
        let Ok(port) = sockets.listener.local_addr().map(|a| a.port()) else {
            return;
        };
        let reply = discovery::answer(Announcement {
            id: self.announcement,
            port,
        });
        let mut buf = [0u8; 64];
        for socket in std::iter::once(&sockets.udp4).chain(sockets.udp6.as_ref()) {
            // A few per turn, so a flood cannot hold the owner thread.
            for _ in 0..8 {
                match socket.recv_from(&mut buf) {
                    Ok((n, from))
                        if discovery::is_query(&buf[..n]) && discovery::is_local(from) =>
                    {
                        let sent = socket.send_to(&reply, from);
                        eprintln!("PROBE share {} answers {from}: {sent:?}", self.config.port);
                    }
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
        }
    }

    fn accept(&mut self, engine: &Engine, now: Instant) {
        let Some(sockets) = &self.sockets else { return };
        let Ok((stream, from)) = sockets.listener.accept() else {
            return;
        };
        let offer = engine.code().map(|c| c.expose().as_bytes().to_vec());
        let (true, Some(offer)) = (discovery::is_local(from), offer) else {
            return; // Dropped: a public sender, or no code (cannot happen while Waiting).
        };
        if stream.set_nonblocking(true).is_err() {
            return;
        }
        let _ = stream.set_nodelay(true);
        let run = Run::share(self.number.expose(), self.announcement, offer, now);
        self.conn = Some(Conn {
            stream,
            run,
            pending: Vec::new(),
        });
    }

    fn drive(&mut self, engine: &mut Engine, shared: &Shared, now: Instant) {
        let Some(conn) = self.conn.as_mut() else {
            lock(shared).run_active = false;
            return;
        };
        lock(shared).run_active = true;
        let outcome = pump(conn, now);
        let answer = conn.run.answer().map(<[u8]>::to_vec);
        match (outcome, answer) {
            (Ok(()), None) => {}
            (Ok(()), Some(answer)) => {
                let text = String::from_utf8(answer).unwrap_or_default();
                let accepted = engine.accept_answer(&text, now, unix_now()).is_ok();
                self.conn = None;
                if accepted {
                    lock(shared).answer_taken = true;
                    lock(shared).local_paired = true;
                    self.end(shared);
                } else {
                    self.failed(engine, shared);
                }
            }
            (Err(()), _) => {
                self.conn = None;
                self.failed(engine, shared);
            }
        }
    }

    fn failed(&mut self, engine: &mut Engine, shared: &Shared) {
        lock(shared).run_active = false;
        match self.attempts.failed() {
            AfterFailure::Keep => {}
            AfterFailure::NewNumber => {
                self.number = new_number(&self.rng);
                self.announcement = random::<8>(&self.rng);
                self.show(shared);
            }
            AfterFailure::Stop => {
                self.end(shared);
                engine.abort(FailureReason::PairingAttacked);
            }
        }
    }
}

/// Reads what arrived, feeds the run and writes what it has. `Err` ends the run (an
/// abort, a timeout or a protocol error all count as one failed attempt).
fn pump(conn: &mut Conn, now: Instant) -> Result<(), ()> {
    conn.run.check_time(now).map_err(|_| ())?;
    let mut buf = [0u8; 1024];
    loop {
        match conn.stream.read(&mut buf) {
            Ok(0) => {
                return if conn.run.is_done() { Ok(()) } else { Err(()) };
            }
            Ok(n) => conn.run.receive(&buf[..n], now).map_err(|_| ())?,
            Err(e) if e.kind() == ErrorKind::WouldBlock => break,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(_) => return Err(()),
        }
    }
    conn.pending.extend(conn.run.take_outgoing());
    while !conn.pending.is_empty() {
        match conn.stream.write(&conn.pending) {
            Ok(0) => return Err(()),
            Ok(n) => {
                conn.pending.drain(..n);
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => break,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(_) => return Err(()),
        }
    }
    Ok(())
}

/// The host's run, up to the share's offer; the answer goes out once the engine made
/// it ([`HostFinish`]).
pub(super) struct HostFinish {
    stream: TcpStream,
    run: Run,
    sent: bool,
}

/// Why the host's pairing did not reach an offer.
pub(super) enum HostEnd {
    Failed(FailureReason),
    Closed,
}

/// Finds the share and runs the number check, on the owner thread before the engine
/// exists. Returns the offer (compact code text) and the open run.
pub(super) fn pair_host(
    number: ShareNumber,
    config: &LocalConfig,
    shared: &Shared,
    commands: &Receiver<Command>,
) -> Result<(String, HostFinish), HostEnd> {
    let rng = SystemRandom::new();
    lock(shared).phase = Phase::Discovering;
    let (addr, announcement) = discover(config, &rng, commands)?;
    lock(shared).phase = Phase::Pairing;
    for _ in 0..HOST_RUNS {
        closed(commands)?;
        match host_run(number, addr, announcement) {
            Ok(done) => return Ok(done),
            // The share answered SPAKE2 and then refused the MAC: the number is wrong.
            Err(true) => return Err(HostEnd::Failed(FailureReason::WrongNumber)),
            Err(false) => {}
        }
    }
    Err(HostEnd::Failed(FailureReason::WrongNumber))
}

/// Takes a `Close` (or a dropped handle) during the blocking part; other commands are
/// answered `NotConnected`.
fn closed(commands: &Receiver<Command>) -> Result<(), HostEnd> {
    loop {
        match commands.try_recv() {
            Ok(Command::Close) | Err(TryRecvError::Disconnected) => return Err(HostEnd::Closed),
            Ok(Command::AcceptAnswer(_, reply) | Command::Confirm(reply)) => {
                let _ = reply.send(Err(PeerError::NotConnected));
            }
            Err(TryRecvError::Empty) => return Ok(()),
        }
    }
}

fn discover(
    config: &LocalConfig,
    rng: &SystemRandom,
    commands: &Receiver<Command>,
) -> Result<(SocketAddr, [u8; 8]), HostEnd> {
    let none = || HostEnd::Failed(FailureReason::NoShareFound);
    let v4 = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).map_err(|_| none())?;
    let _ = v4.set_broadcast(true);
    let _ = v4.set_ttl(1);
    let v6 = UdpSocket::bind((Ipv6Addr::UNSPECIFIED, 0)).ok();
    if let Some(s) = &v6 {
        let _ = socket2::SockRef::from(s).set_multicast_hops_v6(1);
    }
    let mut found: Vec<([u8; 8], SocketAddr)> = Vec::new();
    for _ in 0..discovery::QUERY_TRIES {
        closed(commands)?;
        let query = discovery::query(random::<8>(rng));
        for &target in &config.targets {
            let socket = if target.is_ipv4() {
                Some(&v4)
            } else {
                v6.as_ref()
            };
            if let Some(s) = socket {
                let _ = s.send_to(&query, target);
            }
        }
        collect(&v4, v6.as_ref(), &mut found);
        if !found.is_empty() {
            break;
        }
    }
    eprintln!("PROBE discover found {found:?} targets {:?}", config.targets);
    choose(&found).map_err(HostEnd::Failed)
}

/// The one share that answered. One share answers with one id from at most one
/// address per family (IPv4 is preferred); anything else is `SeveralShares`, so a
/// party that copies a share's id cannot take the host's run without being seen.
fn choose(found: &[([u8; 8], SocketAddr)]) -> Result<(SocketAddr, [u8; 8]), FailureReason> {
    let Some(&(id, _)) = found.first() else {
        return Err(FailureReason::NoShareFound);
    };
    let mut v4: Option<SocketAddr> = None;
    let mut v6: Option<SocketAddr> = None;
    for &(other, addr) in found {
        let slot = if addr.is_ipv4() { &mut v4 } else { &mut v6 };
        let differs = slot.is_some_and(|seen| seen.ip() != addr.ip());
        if other != id || differs {
            return Err(FailureReason::SeveralShares);
        }
        *slot = Some(addr);
    }
    v4.or(v6)
        .map(|addr| (addr, id))
        .ok_or(FailureReason::NoShareFound)
}

/// The most answers kept from one discovery: more already means several shares.
const MAX_ANSWERS: usize = 8;

/// Gathers answers for one query gap.
fn collect(v4: &UdpSocket, v6: Option<&UdpSocket>, found: &mut Vec<([u8; 8], SocketAddr)>) {
    let began = Instant::now();
    let mut loops = 0u32;
    let mut errs: Vec<String> = Vec::new();
    let end = Instant::now() + discovery::QUERY_GAP;
    let mut buf = [0u8; 64];
    let step = Duration::from_millis(25);
    let _ = v4.set_read_timeout(Some(step));
    if let Some(s) = v6 {
        let _ = s.set_nonblocking(true);
    }
    while Instant::now() < end && found.len() < MAX_ANSWERS {
        loops += 1;
        for socket in std::iter::once(v4).chain(v6) {
            let got = socket.recv_from(&mut buf);
            if let Err(e) = &got
                && errs.len() < 6
                && e.kind() != ErrorKind::TimedOut
                && e.kind() != ErrorKind::WouldBlock
            {
                errs.push(format!("{:?}@{:?}", e.kind(), began.elapsed()));
            }
            if let Ok((n, from)) = got
                && discovery::is_local(from)
                && let Some(a) = discovery::read_answer(&buf[..n])
            {
                // Keeps the sender's IPv6 scope id (a link-local share).
                let mut addr = from;
                addr.set_port(a.port);
                if !found.contains(&(a.id, addr)) {
                    found.push((a.id, addr));
                }
            }
        }
    }
    eprintln!("PROBE collect loops {loops} took {:?} found {} errs {errs:?}", began.elapsed(), found.len());
}

/// One run up to the offer. `Err(true)` once the share had the keys (a wrong number),
/// `Err(false)` for a network failure before that.
fn host_run(
    number: ShareNumber,
    addr: SocketAddr,
    announcement: [u8; 8],
) -> Result<(String, HostFinish), bool> {
    let start = Instant::now();
    let mut stream = TcpStream::connect_timeout(&addr, RUN_TIMEOUT).map_err(|_| false)?;
    let _ = stream.set_nodelay(true);
    let mut run = Run::host(number.expose(), announcement, start);
    let mut buf = [0u8; 1024];
    loop {
        let out = run.take_outgoing();
        if !out.is_empty() {
            stream.write_all(&out).map_err(|_| run.has_keys())?;
        }
        if let Some(offer) = run.offer() {
            let text = String::from_utf8(offer.to_vec()).map_err(|_| true)?;
            return Ok((
                text,
                HostFinish {
                    stream,
                    run,
                    sent: false,
                },
            ));
        }
        let left = (start + RUN_TIMEOUT).saturating_duration_since(Instant::now());
        if left.is_zero() || stream.set_read_timeout(Some(left)).is_err() {
            return Err(run.has_keys());
        }
        match stream.read(&mut buf) {
            Ok(0) | Err(_) => return Err(run.has_keys()),
            Ok(n) => run.receive(&buf[..n], Instant::now()).map_err(|_| true)?,
        }
    }
}

impl HostFinish {
    /// Sends the answer once the engine made it; then the stream is closed.
    pub(super) fn turn(&mut self, engine: &Engine) {
        if self.sent {
            return;
        }
        if engine.phase() == Phase::Gathering {
            return;
        }
        self.sent = true;
        let Some(code) = engine.code() else { return };
        if self.run.send_answer(code.expose().as_bytes()).is_ok() {
            let _ = self.stream.set_write_timeout(Some(Duration::from_secs(1)));
            let _ = self.stream.write_all(&self.run.take_outgoing());
        }
        let _ = self.stream.shutdown(Shutdown::Both);
    }
}

#[cfg(test)]
mod tests {

    use super::*;

    fn at(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    #[test]
    fn one_share_is_one_id_from_one_address_per_family() {
        let both = [
            ([1; 8], at("[fe80::1%2]:6000")),
            ([1; 8], at("192.168.1.5:5000")),
        ];
        assert_eq!(choose(&both), Ok((at("192.168.1.5:5000"), [1; 8])));
        let v6 = [([1; 8], at("[fe80::1%2]:6000"))];
        let (addr, _) = choose(&v6).unwrap();
        assert_eq!(addr, at("[fe80::1%2]:6000"), "the scope id is kept");
        assert_eq!(choose(&[]), Err(FailureReason::NoShareFound));
        // Another id, or the same id from a second address: someone copied it.
        let two = [([1; 8], at("192.168.1.5:1")), ([2; 8], at("192.168.1.6:1"))];
        assert_eq!(choose(&two), Err(FailureReason::SeveralShares));
        let copied = [
            ([1; 8], at("192.168.1.5:1")),
            ([1; 8], at("192.168.1.66:2")),
        ];
        assert_eq!(choose(&copied), Err(FailureReason::SeveralShares));
    }
}
