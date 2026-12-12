//! The owner thread of one pairing (ADR-0139 decision 2, Threading) and the port's
//! facades over it. The thread owns the UDP socket and the [`Engine`]; the control
//! thread reads a small shared snapshot and sends commands. Created only by
//! `create_invite` or `accept_invite` (P13); it ends with the pairing.

mod local;

pub use local::LocalConfig;

use crate::share_transport::{GuestShareTransports, Shares};
use std::collections::VecDeque;
use std::io::ErrorKind;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::panic::AssertUnwindSafe;
use std::sync::mpsc::{self, Receiver, Sender, SyncSender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rbs_core::thread::{ThreadClass, ThreadPolicy, ThreadRequest};
use rbs_peer::{
    AcceptSettings, CheckPhrase, CodeKind, Envelope, FailureReason, InviteSettings, InviteState,
    MediaHandle, PairingCode, PeerError, PeerEvent, PeerFactory, PeerRole, PeerSession, PeerState,
    PendingInvite, SessionId, ShareNumber, SideSettings, TransportKind,
};
use ring::rand::{SecureRandom, SystemRandom};

use crate::engine::{Engine, Phase, Setup};
use crate::link::{OwnerSide, WebRtcMedia};
use crate::stun::TransactionId;

/// Registry type id of this adapter.
pub const TYPE_ID: &str = "org.rbs.peer.webrtc";
/// Longest wait of the socket loop, so commands are seen promptly.
const LOOP_WAIT: Duration = Duration::from_millis(20);
/// How long a control-thread call waits for the owner thread's reply.
const REPLY_WAIT: Duration = Duration::from_secs(2);
/// A UDP datagram's largest size. Our own datagrams fit in 1500 bytes, but a larger
/// stray datagram must not be an error: on Windows a datagram larger than the buffer
/// fails the read with `WSAEMSGSIZE` (robustness audit 2026-12-11).
const RECV_BUFFER: usize = 64 * 1024;

/// What the control thread sees of a pairing.
#[derive(Debug)]
struct Snapshot {
    phase: Phase,
    code: Option<PairingCode>,
    phrase: Option<CheckPhrase>,
    events: VecDeque<PeerEvent>,
    expires_at_unix: u64,
    answer_taken: bool,
    /// Closed by this side: the owner thread's later updates are ignored.
    closed: bool,
    /// Registered with `rbs_crash`; removed when the owner thread ends.
    secrets: Vec<String>,
    /// Same network: the number shown while the share waits (a secret).
    share_number: Option<ShareNumber>,
    /// Same network: a host's run is in progress.
    run_active: bool,
    /// Same network: a run succeeded and the engine took its answer.
    local_paired: bool,
    /// Same network, host: the session id the share's offer named.
    session_id: Option<SessionId>,
    /// The media path and this side's relay (ADR-0243 decision 1).
    path: rbs_peer::PeerPath,
    relay: rbs_peer::RelayState,
}

impl Snapshot {
    fn is_over(&self) -> bool {
        matches!(self.phase, Phase::Failed(_) | Phase::Closed)
    }

    /// Ends the pairing with `reason` unless it already ended.
    fn fail(&mut self, reason: FailureReason) {
        if !self.is_over() {
            self.phase = Phase::Failed(reason);
            self.events.push_back(PeerEvent::Failed(reason));
        }
    }
}

type Shared = Arc<Mutex<Snapshot>>;

fn lock(shared: &Shared) -> MutexGuard<'_, Snapshot> {
    // A poisoned lock means the owner thread panicked mid-update; the snapshot is
    // still a plain value, so reading it on is safe.
    shared.lock().unwrap_or_else(|e| e.into_inner())
}

enum Command {
    AcceptAnswer(String, SyncSender<Result<(), PeerError>>),
    Confirm(SyncSender<Result<(), PeerError>>),
    Close,
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn random<const N: usize>(rng: &SystemRandom) -> [u8; N] {
    let mut out = [0u8; N];
    // SystemRandom only fails when the OS has no entropy source at all; a zero id is
    // then refused by `SessionId::new`, and a zero transaction id only costs a retry.
    let _ = rng.fill(&mut out);
    out
}

/// The address of the interface the default route uses, found without sending
/// anything (connecting a UDP socket only picks a route).
fn primary_interface() -> Option<IpAddr> {
    let probe = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    probe.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    let ip = probe.local_addr().ok()?.ip();
    (!ip.is_unspecified()).then_some(ip)
}

/// Resolves `host:port` or `stun:host:port` entries to IPv4 addresses. Runs on the
/// owner thread (DNS may block).
fn resolve(servers: &[String]) -> Vec<SocketAddr> {
    servers
        .iter()
        .filter_map(|s| s.strip_prefix("stun:").unwrap_or(s).to_socket_addrs().ok())
        .flat_map(|addrs| addrs.filter(SocketAddr::is_ipv4).take(1))
        .collect()
}

/// Built for each pairing on the owner thread.
type Build = Box<
    dyn FnOnce(Setup, Instant, u64, &mut dyn FnMut() -> TransactionId) -> Result<Engine, PeerError>
        + Send,
>;

/// What the owner thread does besides the engine (ADR-0203 decision 1).
enum Hook {
    None,
    Share(Box<local::ShareSide>),
    Host(Box<local::HostFinish>),
}

impl Hook {
    fn turn(&mut self, engine: &mut Engine, shared: &Shared, now: Instant) {
        match self {
            Hook::None => {}
            Hook::Share(share) => share.turn(engine, shared, now),
            Hook::Host(finish) => finish.turn(engine),
        }
    }
}

/// How the owner thread starts.
enum Start {
    /// Builds the engine at once.
    Build(Build, Hook),
    /// Same network, host: finds the share and runs the number check first.
    Host(ShareNumber, LocalConfig),
}

struct Owner {
    commands: Sender<Command>,
    shared: Shared,
    media: Arc<WebRtcMedia>,
    /// Dropped, not joined, on close: the thread may be inside a DNS lookup, and a
    /// close must not block the caller. It ends at its next loop turn.
    thread: Option<JoinHandle<()>>,
}

impl Owner {
    fn spawn(
        session_id: SessionId,
        side: SideSettings,
        lifetime: Duration,
        shared: Shared,
        start: Start,
        policy: Option<Arc<dyn ThreadPolicy>>,
    ) -> Result<Self, PeerError> {
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
            .map_err(|_| PeerError::Io("cannot open a UDP socket".into()))?;
        size_buffers(&socket);
        let (commands, rx) = mpsc::channel();
        let owned = Arc::clone(&shared);
        let media = WebRtcMedia::new();
        let link = OwnerSide::new(&media, &socket);
        let pairing = Pairing {
            session_id,
            side,
            lifetime,
        };
        let thread = std::thread::Builder::new()
            .name("rbs-peer".into())
            .spawn(move || {
                // Responsive class while the pairing lives (ADR-0243 decision 2): the
                // pacer and the socket wake on time under load.
                let _class = policy.and_then(|p| {
                    p.enter(&ThreadRequest::new("rbs-peer", ThreadClass::Responsive))
                        .ok()
                });
                owner_main(socket, pairing, owned, start, rx, link);
            })
            .map_err(|_| PeerError::Io("cannot start the pairing thread".into()))?;
        Ok(Self {
            commands,
            shared,
            media,
            thread: Some(thread),
        })
    }

    fn ask(
        &self,
        make: impl FnOnce(SyncSender<Result<(), PeerError>>) -> Command,
    ) -> Result<(), PeerError> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.commands
            .send(make(tx))
            .map_err(|_| PeerError::Closed)?;
        rx.recv_timeout(REPLY_WAIT).map_err(|_| PeerError::Closed)?
    }

    fn close(&mut self) {
        let _ = self.commands.send(Command::Close);
        self.thread = None;
        let mut s = lock(&self.shared);
        if !s.is_over() {
            s.phase = Phase::Closed;
            s.events.push_back(PeerEvent::Closed);
        }
        s.closed = true;
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        self.close();
    }
}

/// The owner thread: runs the pairing, then makes sure the snapshot shows an end
/// (also after a panic, which `rbs_crash` reports) and forgets the secrets.
/// What one pairing starts with.
struct Pairing {
    session_id: SessionId,
    side: SideSettings,
    lifetime: Duration,
}

fn owner_main(
    socket: UdpSocket,
    pairing: Pairing,
    shared: Shared,
    start: Start,
    commands: Receiver<Command>,
    mut link: OwnerSide,
) {
    let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let (build, hook) = match start {
            Start::Build(build, hook) => (build, hook),
            Start::Host(number, config) => {
                match local::pair_host(number, &config, &shared, &commands) {
                    Ok((offer, finish)) => {
                        lock(&shared).session_id =
                            Envelope::decode(&offer).ok().map(|e| e.session_id);
                        let build: Build = Box::new(move |setup, now, unix, ids| {
                            Engine::answerer(&offer, setup, now, unix, ids).map(|mut engine| {
                                engine.set_pake_authenticated();
                                engine
                            })
                        });
                        (build, Hook::Host(Box::new(finish)))
                    }
                    Err(local::HostEnd::Failed(reason)) => {
                        lock(&shared).fail(reason);
                        return;
                    }
                    Err(local::HostEnd::Closed) => return,
                }
            }
        };
        run(socket, pairing, &shared, build, hook, commands, &mut link);
    }));
    link.end();
    let mut s = lock(&shared);
    s.fail(if outcome.is_err() {
        FailureReason::Disconnected
    } else {
        FailureReason::Unreachable
    });
    for secret in s.secrets.drain(..) {
        rbs_crash::remove_secret(&secret);
    }
}

fn run(
    socket: UdpSocket,
    pairing: Pairing,
    shared: &Shared,
    build: Build,
    mut hook: Hook,
    commands: Receiver<Command>,
    link: &mut OwnerSide,
) {
    let Pairing {
        session_id,
        side,
        lifetime,
    } = pairing;
    let rng = SystemRandom::new();
    // Transaction ids must be unpredictable (an off-path host could otherwise forge a
    // STUN answer); with no working random source the pairing does not start.
    if rng.fill(&mut [0u8; 12]).is_err() {
        lock(shared).fail(FailureReason::Unreachable);
        return;
    }
    let mut ids = || random::<12>(&rng);
    let port = socket.local_addr().map_or(0, |a| a.port());
    let local = SocketAddr::new(
        primary_interface().unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST)),
        port,
    );
    if let Some(relay) = &side.relay {
        // The relay password is a secret for the crash reporter, as the ICE
        // credentials are (removed with them when the owner thread ends).
        let password = relay.password.expose().to_owned();
        rbs_crash::add_secret(&password);
        lock(shared).secrets.push(password);
    }
    let setup = Setup {
        session_id,
        stun_servers: resolve(&side.stun_servers),
        relay_server: side
            .relay
            .as_ref()
            .and_then(|r| r.host_port())
            .and_then(|hp| resolve(&[hp]).first().copied()),
        side,
        lifetime,
        local,
        // New invites are version 2 (ADR-0203); an answer follows its invite.
        compact: true,
    };
    let mut engine = match build(setup, Instant::now(), unix_now(), &mut ids) {
        Ok(engine) => engine,
        Err(_) => {
            lock(shared).fail(FailureReason::Unreachable);
            return;
        }
    };
    lock(shared).expires_at_unix = engine.expires_at_unix();
    let mut buf = vec![0u8; RECV_BUFFER];
    loop {
        loop {
            // The snapshot is updated before each reply, so a caller that reads the
            // state right after a call sees its effect.
            match commands.try_recv() {
                Ok(Command::AcceptAnswer(answer, reply)) => {
                    let result = engine.accept_answer(&answer, Instant::now(), unix_now());
                    if result.is_ok() {
                        lock(shared).answer_taken = true;
                    }
                    publish(&mut engine, shared);
                    let _ = reply.send(result);
                }
                Ok(Command::Confirm(reply)) => {
                    let result = engine.confirm();
                    publish(&mut engine, shared);
                    let _ = reply.send(result);
                }
                // Closed, or every handle dropped.
                Ok(Command::Close) | Err(TryRecvError::Disconnected) => engine.close(),
                Err(TryRecvError::Empty) => break,
            }
            if engine.phase() == Phase::Closed {
                break;
            }
        }
        let now = Instant::now();
        engine.handle_timeout(now, &mut ids);
        hook.turn(&mut engine, shared, now);
        link.pump(&mut engine, now);
        while let Some((to, bytes)) = engine.poll_transmit() {
            // A full send buffer keeps the datagram for the next turn (the pacer's
            // bursts must not become losses); another error (no route) is a lost
            // datagram, and ICE retries.
            if let Err(e) = socket.send_to(&bytes, to)
                && buffer_full(&e)
            {
                engine.unsend(to, bytes);
                break;
            }
        }
        publish(&mut engine, shared);
        if matches!(engine.phase(), Phase::Failed(_) | Phase::Closed) {
            return;
        }
        let now = Instant::now();
        let wait = engine.next_timeout(now).saturating_duration_since(now);
        let wait = wait.min(LOOP_WAIT);
        if link.before_wait() {
            link.after_wait();
            continue;
        }
        let Ok(got) = receive(&socket, &mut buf, wait) else {
            return; // `owner_main` ends the pairing.
        };
        link.after_wait();
        match got {
            Ok((n, from)) if link.is_wake(from, &buf[..n]) => {}
            Ok((n, from)) => engine.handle_datagram(Instant::now(), from, &buf[..n]),
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::ConnectionReset
                ) => {}
            // Any other read error (a datagram too large, an ICMP error reported on
            // the socket, a network change) loses that datagram only; a path that
            // stays dead ends the call through ICE consent. The wait keeps a
            // repeating error from spinning the loop.
            Err(_) => std::thread::sleep(wait.max(MIN_WAIT)),
        }
    }
}

/// Socket buffers for a burst of the pacer (up to 40 ms of video at the highest
/// share bitrate) with room to spare. The OS defaults are far smaller (macOS sends at
/// most about 9 KiB, Windows receives 64 KiB), so a keyframe burst was lost.
const SOCKET_BUFFER: usize = 4 << 20;

fn size_buffers(socket: &UdpSocket) {
    let s = socket2::SockRef::from(socket);
    // The OS may cap the size; what it grants is enough for the common case.
    let _ = s.set_send_buffer_size(SOCKET_BUFFER);
    let _ = s.set_recv_buffer_size(SOCKET_BUFFER);
}

/// The send buffer is full (`EWOULDBLOCK` or `ENOBUFS`, 55 on macOS, 105 on Linux,
/// `WSAENOBUFS` on Windows).
fn buffer_full(e: &std::io::Error) -> bool {
    e.kind() == ErrorKind::WouldBlock || matches!(e.raw_os_error(), Some(55 | 105 | 10055))
}

/// A socket read timeout is counted in timer ticks (4 ms on Linux, up to 16 ms on
/// Windows), so the pacer's short waits (a fraction of a millisecond while video
/// drains) would each cost a whole tick. Shorter waits read without blocking and sleep
/// on the precise timer instead.
const SHORT_WAIT: Duration = Duration::from_millis(2);
/// The shortest sleep of the socket loop.
const MIN_WAIT: Duration = Duration::from_micros(100);

/// One datagram, waiting at most about `wait`. `Err` only when the socket cannot be
/// set up for the wait.
fn receive(
    socket: &UdpSocket,
    buf: &mut [u8],
    wait: Duration,
) -> std::io::Result<std::io::Result<(usize, SocketAddr)>> {
    if wait >= SHORT_WAIT {
        socket.set_read_timeout(Some(wait))?;
        return Ok(socket.recv_from(buf));
    }
    socket.set_nonblocking(true)?;
    let got = socket.recv_from(buf);
    socket.set_nonblocking(false)?;
    if matches!(&got, Err(e) if e.kind() == ErrorKind::WouldBlock) {
        // Never a busy loop, even when str0m asks for a time already past.
        std::thread::sleep(wait.max(MIN_WAIT));
    }
    Ok(got)
}

fn publish(engine: &mut Engine, shared: &Shared) {
    let mut s = lock(shared);
    for secret in engine.take_secrets() {
        rbs_crash::add_secret(&secret);
        s.secrets.push(secret);
    }
    if s.closed {
        return;
    }
    s.phase = engine.phase();
    s.path = engine.path();
    s.relay = engine.relay_state();
    if s.code.is_none() {
        s.code = engine.code().cloned();
    }
    s.phrase = engine.phrase();
    while let Some(event) = engine.poll_event() {
        s.events.push_back(event);
    }
}

fn snapshot(expires_at_unix: u64) -> Shared {
    Arc::new(Mutex::new(Snapshot {
        phase: Phase::Gathering,
        code: None,
        phrase: None,
        events: VecDeque::new(),
        expires_at_unix,
        answer_taken: false,
        closed: false,
        secrets: Vec::new(),
        share_number: None,
        run_active: false,
        local_paired: false,
        session_id: None,
        path: rbs_peer::PeerPath::Direct,
        relay: rbs_peer::RelayState::Off,
    }))
}

/// The WebRTC pairing factory (`org.rbs.peer.webrtc`).
#[derive(Debug, Default)]
pub struct WebRtcPeerFactory {
    /// Its sharing sessions, for [`WebRtcPeerFactory::share_transports`].
    shares: Arc<Shares>,
    /// Same-network discovery (ADR-0203 decision 1).
    local: LocalConfig,
    /// The thread class policy for pairing threads, set once by the composition root
    /// (ADR-0243 decision 2).
    policy: PolicySlot,
}

/// The factory's thread policy, set once.
#[derive(Default)]
struct PolicySlot(OnceLock<Arc<dyn ThreadPolicy>>);

impl std::fmt::Debug for PolicySlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.get().is_some() {
            "set"
        } else {
            "unset"
        })
    }
}

impl WebRtcPeerFactory {
    /// A factory with no sessions.
    pub fn new() -> Self {
        Self::default()
    }

    /// A factory whose same-network discovery uses `config` (tests: loopback and a
    /// port of their own).
    #[doc(hidden)]
    pub fn with_local_config(config: LocalConfig) -> Self {
        Self {
            local: config,
            ..Self::default()
        }
    }

    /// Pairing threads started from now on run in the Responsive class through
    /// `policy` (ADR-0243 decision 2). Only the first call counts; false after that.
    pub fn set_thread_policy(&self, policy: Arc<dyn ThreadPolicy>) -> bool {
        self.policy.0.set(policy).is_ok()
    }

    fn thread_policy(&self) -> Option<Arc<dyn ThreadPolicy>> {
        self.policy.0.get().cloned()
    }

    /// The transport factory that opens this factory's sharing sessions as outputs
    /// to [`share_url`](crate::share_url) (peer-port.md, "Share transport").
    pub fn share_transports(&self) -> GuestShareTransports {
        GuestShareTransports::new(Arc::clone(&self.shares))
    }
}

impl PeerFactory for WebRtcPeerFactory {
    fn type_id(&self) -> &'static str {
        TYPE_ID
    }

    fn transport(&self) -> TransportKind {
        TransportKind::WebRtc
    }

    fn create_invite(
        &self,
        settings: &InviteSettings,
    ) -> Result<Box<dyn PendingInvite>, PeerError> {
        settings.validate()?;
        let rng = SystemRandom::new();
        let session_id = SessionId::new(random::<16>(&rng))
            .ok_or_else(|| PeerError::Io("no random source".into()))?;
        let shared = snapshot(unix_now().saturating_add(settings.lifetime.as_secs()));
        let build: Build = Box::new(|setup, now, unix, ids| Engine::offerer(setup, now, unix, ids));
        let owner = Owner::spawn(
            session_id,
            settings.side.clone(),
            settings.lifetime,
            Arc::clone(&shared),
            Start::Build(build, Hook::None),
            self.thread_policy(),
        )?;
        Ok(Box::new(Invite {
            local: false,
            session_id,
            shared,
            owner: Some(owner),
            code: OnceLock::new(),
            shares: Arc::clone(&self.shares),
        }))
    }

    fn accept_invite(
        &self,
        invite: &str,
        settings: &AcceptSettings,
    ) -> Result<Box<dyn PeerSession>, PeerError> {
        settings.validate()?;
        // Refuse a bad code at once, before any socket or thread exists.
        let envelope = Envelope::decode(invite)?;
        envelope.expect(CodeKind::Invite, None, unix_now())?;
        if envelope.transport != TransportKind::WebRtc {
            return Err(PeerError::Code(rbs_peer::CodeError::UnknownTransport));
        }
        check_payload(&envelope.payload)?;
        let shared = snapshot(unix_now().saturating_add(settings.lifetime.as_secs()));
        let text = invite.to_owned();
        let build: Build =
            Box::new(move |setup, now, unix, ids| Engine::answerer(&text, setup, now, unix, ids));
        let owner = Owner::spawn(
            envelope.session_id,
            settings.side.clone(),
            settings.lifetime,
            Arc::clone(&shared),
            Start::Build(build, Hook::None),
            self.thread_policy(),
        )?;
        let media = owner.media.handle();
        Ok(Box::new(Session {
            local: false,
            session_id: envelope.session_id,
            role: PeerRole::Answerer,
            shared,
            owner,
            code: OnceLock::new(),
            media,
        }))
    }

    fn create_local_share(
        &self,
        settings: &InviteSettings,
    ) -> Result<Box<dyn PendingInvite>, PeerError> {
        settings.validate()?;
        let rng = SystemRandom::new();
        let session_id = SessionId::new(random::<16>(&rng))
            .ok_or_else(|| PeerError::Io("no random source".into()))?;
        let shared = snapshot(unix_now().saturating_add(settings.lifetime.as_secs()));
        let build: Build = Box::new(|setup, now, unix, ids| {
            Engine::offerer(setup, now, unix, ids).map(|mut engine| {
                // The same-network number authenticates the peer (ADR-0203).
                engine.set_pake_authenticated();
                engine
            })
        });
        let share = local::ShareSide::new(self.local.clone());
        let owner = Owner::spawn(
            session_id,
            local_side(&settings.side),
            settings.lifetime,
            Arc::clone(&shared),
            Start::Build(build, Hook::Share(Box::new(share))),
            self.thread_policy(),
        )?;
        Ok(Box::new(Invite {
            local: true,
            session_id,
            shared,
            owner: Some(owner),
            code: OnceLock::new(),
            shares: Arc::clone(&self.shares),
        }))
    }

    fn pair_local(
        &self,
        number: ShareNumber,
        settings: &AcceptSettings,
    ) -> Result<Box<dyn PeerSession>, PeerError> {
        settings.validate()?;
        let shared = snapshot(unix_now().saturating_add(settings.lifetime.as_secs()));
        lock(&shared).phase = Phase::Discovering;
        // The session id comes with the share's offer; until then a random one
        // stands in for it (`Session::session_id` reads the real one once known).
        let rng = SystemRandom::new();
        let placeholder = SessionId::new(random::<16>(&rng))
            .ok_or_else(|| PeerError::Io("no random source".into()))?;
        let owner = Owner::spawn(
            placeholder,
            local_side(&settings.side),
            settings.lifetime,
            Arc::clone(&shared),
            Start::Host(number, self.local.clone()),
            self.thread_policy(),
        )?;
        let media = owner.media.handle();
        Ok(Box::new(Session {
            local: true,
            session_id: placeholder,
            role: PeerRole::Answerer,
            shared,
            owner,
            code: OnceLock::new(),
            media,
        }))
    }
}

/// Same network: no check to confirm (the PAKE authenticated both fingerprints) and
/// no STUN (both sides are on one network, and the run's 5 s bound covers gathering).
fn local_side(side: &SideSettings) -> SideSettings {
    let mut side = side.clone();
    side.check_phrase = false;
    side.stun_servers.clear();
    side.relay = None;
    side
}

/// Refuses an invite payload that cannot start a session: version 2 (ADR-0203) must
/// decode, version 1 must carry SDP with a fingerprint.
fn check_payload(payload: &[u8]) -> Result<(), PeerError> {
    let malformed = || PeerError::Code(rbs_peer::CodeError::Malformed);
    if matches!(
        payload.first(),
        Some(&crate::compact::PAYLOAD_V2 | &crate::compact::PAYLOAD_V3)
    ) {
        crate::compact::CompactPayload::decode(payload).map_err(|_| malformed())?;
        return Ok(());
    }
    let sdp = crate::payload::decode(payload).map_err(|_| malformed())?;
    crate::engine::sdp_fingerprint(&sdp).ok_or_else(malformed)?;
    Ok(())
}

struct Invite {
    /// Same network: shown by its number; its code is internal and it takes no
    /// pasted answer (the check is off, the PAKE authenticates the peer).
    local: bool,
    session_id: SessionId,
    shared: Shared,
    owner: Option<Owner>,
    code: OnceLock<PairingCode>,
    shares: Arc<Shares>,
}

impl Invite {
    /// The offering session, which takes the owner thread.
    fn take_owner_session(&mut self) -> Option<Box<dyn PeerSession>> {
        let owner = self.owner.take()?;
        self.shares.add(self.session_id, &owner.media);
        let media = owner.media.handle();
        Some(Box::new(Session {
            local: false,
            session_id: self.session_id,
            role: PeerRole::Offerer,
            shared: Arc::clone(&self.shared),
            owner,
            code: OnceLock::new(),
            media,
        }))
    }
}

impl PendingInvite for Invite {
    fn session_id(&self) -> SessionId {
        self.session_id
    }

    fn state(&self) -> InviteState {
        let s = lock(&self.shared);
        if s.answer_taken && !s.is_over() {
            return InviteState::Used;
        }
        match s.phase {
            Phase::Gathering => InviteState::Gathering,
            Phase::Waiting if s.run_active => InviteState::Pairing,
            Phase::Waiting | Phase::Discovering | Phase::Pairing => InviteState::Waiting,
            Phase::Failed(reason) => InviteState::Failed(reason),
            Phase::Closed => InviteState::Closed,
            Phase::Connecting | Phase::Connected { .. } => InviteState::Used,
        }
    }

    fn code(&self) -> Option<&PairingCode> {
        if self.local {
            return None;
        }
        lend(&self.code, &self.shared)
    }

    fn relay(&self) -> rbs_peer::RelayState {
        lock(&self.shared).relay
    }

    fn expires_at_unix(&self) -> u64 {
        lock(&self.shared).expires_at_unix
    }

    fn accept_answer(&mut self, answer: &str) -> Result<Box<dyn PeerSession>, PeerError> {
        if self.local {
            return Err(PeerError::Unsupported);
        }
        let owner = self.owner.as_ref().ok_or(PeerError::AlreadyUsed)?;
        let text = answer.to_owned();
        owner.ask(|reply| Command::AcceptAnswer(text, reply))?;
        self.take_owner_session().ok_or(PeerError::AlreadyUsed)
    }

    fn share_number(&self) -> Option<ShareNumber> {
        lock(&self.shared).share_number
    }

    fn take_session(&mut self) -> Option<Box<dyn PeerSession>> {
        if !lock(&self.shared).local_paired {
            return None;
        }
        self.take_owner_session()
    }

    fn close(&mut self) {
        if let Some(mut owner) = self.owner.take() {
            owner.close();
        }
    }
}

/// Lends the code: copied out of the snapshot once the owner thread made it, so a
/// `&self` call can return a reference that outlives the lock.
fn lend<'a>(cell: &'a OnceLock<PairingCode>, shared: &Shared) -> Option<&'a PairingCode> {
    if let Some(code) = cell.get() {
        return Some(code);
    }
    let code = lock(shared).code.clone()?;
    Some(cell.get_or_init(|| code))
}

struct Session {
    /// Same network, host: the answer travels over the PAKE run, so no answer code.
    local: bool,
    session_id: SessionId,
    role: PeerRole,
    shared: Shared,
    owner: Owner,
    code: OnceLock<PairingCode>,
    media: MediaHandle,
}

impl PeerSession for Session {
    fn session_id(&self) -> SessionId {
        lock(&self.shared).session_id.unwrap_or(self.session_id)
    }

    fn role(&self) -> PeerRole {
        self.role
    }

    fn state(&self) -> PeerState {
        lock(&self.shared).phase.peer_state()
    }

    fn path(&self) -> rbs_peer::PeerPath {
        lock(&self.shared).path
    }

    fn relay(&self) -> rbs_peer::RelayState {
        lock(&self.shared).relay
    }

    fn answer_code(&self) -> Option<&PairingCode> {
        match self.role {
            PeerRole::Answerer if !self.local => lend(&self.code, &self.shared),
            _ => None,
        }
    }

    fn poll_event(&mut self) -> Option<PeerEvent> {
        lock(&self.shared).events.pop_front()
    }

    fn check_phrase(&self) -> Option<CheckPhrase> {
        lock(&self.shared).phrase
    }

    fn confirm_phrase(&mut self) -> Result<(), PeerError> {
        self.owner.ask(Command::Confirm)
    }

    fn media(&self) -> MediaHandle {
        self.media.clone()
    }

    fn take_receiver(&mut self) -> Option<Box<dyn rbs_peer::PeerReceiver>> {
        if self.role != PeerRole::Answerer {
            return None;
        }
        WebRtcMedia::receiver(&self.media).map(|r| Box::new(r) as Box<dyn rbs_peer::PeerReceiver>)
    }

    fn close(&mut self) {
        self.owner.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_send_buffer_is_kept_and_other_errors_are_losses() {
        let full = |code| buffer_full(&std::io::Error::from_raw_os_error(code));
        assert!(full(55) && full(105) && full(10055), "ENOBUFS on each OS");
        assert!(buffer_full(&std::io::Error::from(ErrorKind::WouldBlock)));
        assert!(!buffer_full(&std::io::Error::from(
            ErrorKind::ConnectionRefused
        )));
    }

    /// Counts the threads that asked for a class.
    #[derive(Default)]
    struct CountingPolicy(std::sync::atomic::AtomicUsize);

    impl ThreadPolicy for CountingPolicy {
        fn enter(
            &self,
            request: &ThreadRequest<'_>,
        ) -> Result<rbs_core::thread::ThreadGuard, rbs_core::thread::ThreadPolicyError> {
            assert_eq!(request.name, "rbs-peer");
            assert!(matches!(request.class, ThreadClass::Responsive));
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(rbs_core::thread::ThreadGuard::new(
                rbs_core::thread::ThreadGrant::Raised,
            ))
        }
    }

    #[test]
    fn a_pairing_thread_asks_for_the_responsive_class_once() {
        let factory = WebRtcPeerFactory::new();
        let policy = Arc::new(CountingPolicy::default());
        assert!(factory.set_thread_policy(policy.clone()));
        assert!(!factory.set_thread_policy(policy.clone()), "only once");
        let invite = factory
            .create_invite(&InviteSettings::new(SideSettings::with_stun_servers(
                Vec::new(),
            )))
            .unwrap();
        // Hang guard only: the thread asks first thing.
        let start = Instant::now();
        while policy.0.load(std::sync::atomic::Ordering::SeqCst) == 0 {
            assert!(start.elapsed() < Duration::from_secs(10), "never asked");
            std::thread::yield_now();
        }
        assert_eq!(policy.0.load(std::sync::atomic::Ordering::SeqCst), 1);
        drop(invite);
    }

    #[test]
    fn a_datagram_larger_than_a_packet_is_read_whole() {
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let sender = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let big = vec![9u8; 9_000];
        sender.send_to(&big, socket.local_addr().unwrap()).unwrap();
        let mut buf = vec![0u8; RECV_BUFFER];
        let (n, _) = receive(&socket, &mut buf, Duration::from_secs(2))
            .unwrap()
            .unwrap();
        assert_eq!(n, big.len(), "not cut, not an error");
    }

    #[test]
    fn the_socket_asks_for_room_for_a_burst() {
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let before = socket2::SockRef::from(&socket).send_buffer_size().unwrap();
        size_buffers(&socket);
        let after = socket2::SockRef::from(&socket).send_buffer_size().unwrap();
        // The OS may cap it, but never below what it gave before.
        assert!(after >= before, "{before} -> {after}");
    }
}
