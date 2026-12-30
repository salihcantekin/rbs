//! The ingest session's I/O thread: one UDP socket, the receiver behind its
//! driver, the caller's back-off and the listener's bind. Thin: every protocol
//! and port rule lives in the sans-IO receiver and driver.

use std::io::ErrorKind;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread;
use std::time::Duration;

use rbs_core::time::Clock;
use rbs_ingest::{Backoff, IngestMode, IngestState, LossReason, RefusalReason};

use super::driver::{Driver, Outcome, lock, since_zero, timestamp};

/// The longest a blocking receive waits: an idle listener wakes this often to
/// check for `stop` (ADR-0275 decision 11), though `stop` also wakes it at once.
pub(crate) const IDLE_WAIT: Duration = Duration::from_secs(1);
/// How often a caller waiting for name resolution checks for `stop`.
const RESOLVE_POLL: Duration = Duration::from_millis(20);
/// Requested socket receive buffer, for bursts (best effort).
const SOCKET_RECV_BUF: usize = 4 << 20;
/// Bytes read per datagram: more than any SRT packet.
const DATAGRAM: usize = 2048;

/// Stop signalling between the session and its thread.
pub(crate) struct Control {
    pub stop: AtomicBool,
    /// The bound socket's address, for the wake-up datagram `stop` sends.
    pub local: Mutex<Option<SocketAddr>>,
    pause: Mutex<()>,
    resume: Condvar,
}

impl Control {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            stop: AtomicBool::new(false),
            local: Mutex::new(None),
            pause: Mutex::new(()),
            resume: Condvar::new(),
        })
    }

    pub(crate) fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    /// Sets the stop flag and wakes the thread wherever it waits.
    pub(crate) fn request_stop(&self) {
        self.stop.store(true, Ordering::Release);
        {
            let _guard = lock(&self.pause);
            self.resume.notify_all();
        }
        if let Some(local) = *lock(&self.local) {
            let target = match local.ip() {
                IpAddr::V4(ip) if ip.is_unspecified() => (Ipv4Addr::LOCALHOST, local.port()).into(),
                IpAddr::V6(ip) if ip.is_unspecified() => (Ipv6Addr::LOCALHOST, local.port()).into(),
                _ => local,
            };
            let from: SocketAddr = match target {
                SocketAddr::V4(_) => (Ipv4Addr::UNSPECIFIED, 0).into(),
                SocketAddr::V6(_) => (Ipv6Addr::UNSPECIFIED, 0).into(),
            };
            if let Ok(s) = UdpSocket::bind(from) {
                let _ = s.send_to(&[0], target);
            }
        }
    }

    /// Waits up to `d` (real time), returning early on `stop`. `true` if stopped.
    fn wait(&self, d: Duration) -> bool {
        let guard = lock(&self.pause);
        if self.stopped() {
            return true;
        }
        let _unused = self
            .resume
            .wait_timeout_while(guard, d, |_| !self.stopped())
            .map(|(g, _)| drop(g));
        self.stopped()
    }
}

/// What the thread was started with.
pub(crate) struct IoConfig {
    pub mode: IngestMode,
    pub host: String,
    pub port: u16,
    pub clock: Arc<dyn Clock>,
}

fn now(clock: &dyn Clock) -> Duration {
    since_zero(clock.now())
}

/// The thread body: runs until `stop`. A panic inside is caught, reported as
/// after a loss, the driver's connection state is reset, and the loop goes on
/// (spec invariant 13).
pub(crate) fn run(
    config: IoConfig,
    control: Arc<Control>,
    mut driver: Driver,
    done: mpsc::Sender<()>,
) {
    let mut backoff = Backoff::new();
    while !control.stopped() {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match config.mode {
            IngestMode::Caller => caller(&config, &control, &mut driver, &mut backoff),
            IngestMode::Listener => listener(&config, &control, &mut driver, &mut backoff),
        }));
        if result.is_ok() || control.stopped() {
            break;
        }
        let t = now(config.clock.as_ref());
        if driver.last_state() == Some(IngestState::Connected) {
            driver.state(IngestState::Lost(LossReason::NetworkError));
        } else if config.mode == IngestMode::Caller {
            driver.state(IngestState::Refused(RefusalReason::Rejected { code: 0 }));
        }
        // The socket was dropped while unwinding; the receiver must not keep the
        // old connection, or a listener would serve the old peer on its new socket.
        driver.reset_after_panic();
        *lock(&control.local) = None;
        let delay = backoff.lost(timestamp(t));
        if control.wait(delay) {
            break;
        }
    }
    *lock(&control.local) = None;
    let _ = done.send(());
}

/// Resolves `host:port` on its own thread so that `stop` never waits for it; the
/// resolver thread, if still running at `stop`, finishes alone and its answer is
/// dropped.
fn resolve(host: &str, port: u16, control: &Control) -> Option<std::io::Result<Vec<SocketAddr>>> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Some(Ok(vec![SocketAddr::new(ip, port)]));
    }
    let (tx, rx) = mpsc::channel();
    let name = host.to_owned();
    let spawned = thread::Builder::new()
        .name("rbs-srt-resolve".into())
        .spawn(move || {
            let addrs = (name.as_str(), port)
                .to_socket_addrs()
                .map(Iterator::collect);
            let _ = tx.send(addrs);
        });
    if spawned.is_err() {
        return Some(Err(std::io::Error::other("resolver thread")));
    }
    loop {
        match rx.recv_timeout(RESOLVE_POLL) {
            Ok(r) => return Some(r),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Some(Err(std::io::Error::other("resolver ended")));
            }
            Err(mpsc::RecvTimeoutError::Timeout) if control.stopped() => return None,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
}

/// The address the next attempt calls: the first one not in `failed`, or, once all of
/// them failed, the first again with `failed` forgotten. By address, not by position,
/// because a name server may turn the order round between two answers. `None` without
/// an address.
fn next_address(addrs: &[SocketAddr], failed: &mut Vec<SocketAddr>) -> Option<SocketAddr> {
    if let Some(a) = addrs.iter().find(|a| !failed.contains(a)) {
        return Some(*a);
    }
    failed.clear();
    addrs.first().copied()
}

fn caller(config: &IoConfig, control: &Control, driver: &mut Driver, backoff: &mut Backoff) {
    let clock = config.clock.as_ref();
    let mut socket: Option<UdpSocket> = None;
    // Addresses of the host that did not answer; the one that did is called again.
    let mut failed: Vec<SocketAddr> = Vec::new();
    while !control.stopped() {
        driver.state(IngestState::Connecting);
        let addrs = match resolve(&config.host, config.port, control) {
            None => return,
            Some(addrs) => addrs.unwrap_or_default(),
        };
        let addr = match next_address(&addrs, &mut failed) {
            Some(addr) => addr,
            None => {
                driver.state(IngestState::Refused(RefusalReason::Unreachable));
                let delay = backoff.failed();
                if control.wait(delay) {
                    return;
                }
                continue;
            }
        };
        if control.stopped() {
            return;
        }
        let family_ok = socket
            .as_ref()
            .and_then(|s| s.local_addr().ok())
            .is_some_and(|l| l.is_ipv4() == addr.is_ipv4());
        if !family_ok {
            let local: SocketAddr = if addr.is_ipv4() {
                (Ipv4Addr::UNSPECIFIED, 0).into()
            } else {
                (Ipv6Addr::UNSPECIFIED, 0).into()
            };
            socket = open(local, false).ok();
            *lock(&control.local) = socket.as_ref().and_then(|s| s.local_addr().ok());
        }
        let Some(sock) = socket.as_ref() else {
            failed.push(addr);
            driver.state(IngestState::Refused(RefusalReason::Unreachable));
            if control.wait(backoff.failed()) {
                return;
            }
            continue;
        };
        driver.outcomes.clear();
        driver.rx.connect_to(now(clock), addr);
        let end = serve(sock, clock, control, driver, true);
        let t = timestamp(now(clock));
        let delay = match end {
            Served::Stopped => return,
            Served::Outcome(Outcome::Refused(r)) if r.is_final() => {
                // Final: idle until stopped and recreated with new settings.
                while !control.wait(IDLE_WAIT) {}
                return;
            }
            Served::Outcome(Outcome::Refused(_)) => {
                failed.push(addr);
                backoff.failed()
            }
            Served::Outcome(_) => {
                if let Some(at) = driver.connected_at.take() {
                    backoff.connected(timestamp(at));
                }
                backoff.lost(t)
            }
            Served::SocketError => {
                socket = None;
                if driver.rx.is_connected() || driver.last_state() == Some(IngestState::Connected) {
                    driver.rx.close(now(clock));
                    driver.state(IngestState::Lost(LossReason::NetworkError));
                    if let Some(at) = driver.connected_at.take() {
                        backoff.connected(timestamp(at));
                    }
                    backoff.lost(t)
                } else {
                    failed.push(addr);
                    driver.rx.reset_caller();
                    driver.state(IngestState::Refused(RefusalReason::Unreachable));
                    backoff.failed()
                }
            }
        };
        if control.wait(delay) {
            return;
        }
    }
}

fn listener(config: &IoConfig, control: &Control, driver: &mut Driver, backoff: &mut Backoff) {
    let clock = config.clock.as_ref();
    while !control.stopped() {
        let socket = match bind_listener(&config.host, config.port) {
            Ok(s) => s,
            Err(reason) => {
                driver.state(IngestState::Refused(reason));
                if control.wait(backoff.failed()) {
                    return;
                }
                continue;
            }
        };
        *lock(&control.local) = socket.local_addr().ok();
        *backoff = Backoff::new();
        driver.state(IngestState::Listening);
        driver.outcomes.clear();
        match serve(&socket, clock, control, driver, false) {
            Served::Stopped => return,
            Served::SocketError | Served::Outcome(_) => {
                if driver.rx.is_connected() {
                    driver.rx.close(now(clock));
                    driver.state(IngestState::Lost(LossReason::NetworkError));
                }
                driver.rx.reset_listener();
                *lock(&control.local) = None;
                drop(socket);
                if control.wait(backoff.failed()) {
                    return;
                }
            }
        }
    }
}

/// Binds the listener: every interface dual-stack for an empty host, else the
/// given IP literal (a listener never resolves names).
fn bind_listener(host: &str, port: u16) -> Result<UdpSocket, RefusalReason> {
    let map = |e: std::io::Error| match e.kind() {
        ErrorKind::AddrInUse => RefusalReason::PortInUse,
        _ => RefusalReason::BindFailed,
    };
    if host.trim().is_empty() {
        return open((Ipv6Addr::UNSPECIFIED, port).into(), true)
            .or_else(|e| {
                if e.kind() == ErrorKind::AddrInUse {
                    Err(e)
                } else {
                    // No IPv6 on this machine: IPv4 only.
                    open((Ipv4Addr::UNSPECIFIED, port).into(), false)
                }
            })
            .map_err(map);
    }
    let ip: IpAddr = host
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse()
        .map_err(|_| RefusalReason::BindFailed)?;
    open(SocketAddr::new(ip, port), false).map_err(map)
}

/// A UDP socket bound to `addr`, dual-stack when asked and possible, with a
/// larger receive buffer (best effort).
fn open(addr: SocketAddr, dual_stack: bool) -> std::io::Result<UdpSocket> {
    use socket2::{Domain, Protocol, Socket, Type};
    let socket = Socket::new(Domain::for_address(addr), Type::DGRAM, Some(Protocol::UDP))?;
    if addr.is_ipv6() {
        socket.set_only_v6(!dual_stack)?;
    }
    let _ = socket.set_recv_buffer_size(SOCKET_RECV_BUF);
    socket.bind(&addr.into())?;
    Ok(socket.into())
}

enum Served {
    Stopped,
    SocketError,
    /// Caller only: the attempt or connection ended.
    Outcome(Outcome),
}

/// The receive loop: blocks in `recv_from` until the driver's next timer (at
/// most [`IDLE_WAIT`]), hands every datagram and timer to the driver and sends
/// what it queued.
fn serve(
    socket: &UdpSocket,
    clock: &dyn Clock,
    control: &Control,
    driver: &mut Driver,
    caller: bool,
) -> Served {
    let mut buf = vec![0_u8; DATAGRAM];
    let mut current_timeout = Duration::ZERO;
    loop {
        if control.stopped() {
            driver.close(now(clock));
            let _ = flush(socket, driver);
            return Served::Stopped;
        }
        let t = now(clock);
        driver.timer(t);
        if flush(socket, driver).is_err() && caller {
            return Served::SocketError;
        }
        if caller {
            while let Some(o) = driver.outcomes.pop_front() {
                if o != Outcome::Connected {
                    return Served::Outcome(o);
                }
            }
        } else {
            driver.outcomes.clear();
        }
        let wait = driver
            .next_wake()
            .map_or(IDLE_WAIT, |due| due.saturating_sub(t))
            .clamp(Duration::from_millis(1), IDLE_WAIT);
        // A syscall only when the wait must shrink, or grow a lot (an idle
        // listener goes back to its long wait).
        if wait + Duration::from_micros(500) < current_timeout || wait > current_timeout * 4 {
            if socket.set_read_timeout(Some(wait)).is_err() {
                return Served::SocketError;
            }
            current_timeout = wait;
        }
        match socket.recv_from(&mut buf) {
            Ok((n, from)) => {
                let t = now(clock);
                driver.datagram(t, from, &buf[..n]);
            }
            Err(e) if is_transient(&e) => {}
            Err(_) => return Served::SocketError,
        }
    }
}

/// Sends what the receiver queued.
fn flush(socket: &UdpSocket, driver: &mut Driver) -> std::io::Result<()> {
    let mut result = Ok(());
    while let Some(t) = driver.rx.poll_transmit() {
        if let Err(e) = socket.send_to(&t.data, t.to) {
            if !is_transient(&e) {
                result = Err(e);
            }
        }
        driver.rx.recycle(t.data);
    }
    result
}

/// Timeouts, interrupted calls, ICMP errors reported on a later call (Windows
/// `WSAECONNRESET`, Linux `ECONNREFUSED`), oversized datagrams and full buffers:
/// none ends the session.
fn is_transient(e: &std::io::Error) -> bool {
    const WSAEMSGSIZE: i32 = 10040;
    const ENOBUFS_LINUX: i32 = 105;
    matches!(
        e.kind(),
        ErrorKind::WouldBlock
            | ErrorKind::TimedOut
            | ErrorKind::Interrupted
            | ErrorKind::ConnectionReset
            | ErrorKind::ConnectionRefused
            | ErrorKind::HostUnreachable
            | ErrorKind::NetworkUnreachable
    ) || matches!(e.raw_os_error(), Some(WSAEMSGSIZE | ENOBUFS_LINUX))
}

#[cfg(test)]
mod address_tests {
    use super::*;

    #[test]
    fn a_failed_address_is_passed_over_until_all_failed() {
        let [a, b]: [SocketAddr; 2] = [1, 2].map(|i| SocketAddr::from(([192, 0, 2, i], 9000)));
        let mut failed = Vec::new();
        assert_eq!(next_address(&[a, b], &mut failed), Some(a));
        failed.push(a);
        assert_eq!(next_address(&[a, b], &mut failed), Some(b));
        // The other order of the next answer changes nothing.
        assert_eq!(next_address(&[b, a], &mut failed), Some(b));
        failed.push(b);
        assert_eq!(next_address(&[a, b], &mut failed), Some(a));
        assert!(failed.is_empty(), "all failed: from the start");
        assert_eq!(next_address(&[], &mut failed), None);
    }
}
