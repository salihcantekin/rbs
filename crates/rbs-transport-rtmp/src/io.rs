//! The I/O thread: connects, publishes, writes queued packets and answers the
//! server's control messages, reconnecting by the session's policy.
//!
//! One thread owns the socket and is its only writer. Writes block, at most
//! [`STALL_LIMIT`] without progress: a write that times out ends the connection and is
//! never retried (a timed-out send leaves the socket in an undefined state on Windows,
//! and with TLS the plain text may already be in records). To abort, the producer
//! shuts the socket down through a registered clone, which ends any blocked call.
//! For `rtmps` the socket carries a TLS session ([`crate::tls`]); writes stay
//! blocking and flush their records, reads see plain text. Reads during set-up use
//! short timeouts ([`SLICE`]) to meet their deadline. Server messages are read at
//! most every [`READ_INTERVAL`], idle or busy (between messages), with the socket
//! switched to non-blocking for that read; a long write of one message delays it.

use std::collections::VecDeque;
use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering, fence};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use rbs_core::media::EncodedPacket;
use rbs_media_format::amf0::Decoded;
use rbs_media_format::flv::{BodyPlan, FlvTracks, TrackKind};
use rbs_transport::{ReconnectPolicy, TransportError};

use crate::chunk::{self, ChunkReader};
use crate::command::{self, Reply};
use crate::tls::{self, TlsWire};
use crate::url::RtmpUrl;

/// Longest single blocking socket call, so aborts are seen promptly.
pub(crate) const SLICE: Duration = Duration::from_millis(50);
/// Longest a blocking write may wait with no byte taken by the socket before the
/// connection counts as lost and the reconnect policy applies. A peer whose path died
/// without a reset would otherwise hold the write until the kernel stops
/// retransmitting (minutes). Well above ordinary congestion pauses, which last up to
/// a few seconds; the socket's send timeout, so it also bounds a write during set-up.
pub(crate) const STALL_LIMIT: Duration = Duration::from_secs(10);
/// Most bytes one socket write is given: a link that moves this much in [`STALL_LIMIT`]
/// (52 kbit/s) is alive. Ordinary packets are smaller and go in one call as before.
const WRITE_SLICE: usize = 64 * 1024;
/// Per address, for the TCP connection.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// From the TCP connection to `NetStream.Publish.Start`.
const SETUP_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a clean close waits for the server to close after our FIN.
const CLOSE_WAIT: Duration = Duration::from_secs(2);
/// Safety net of the park/unpark handshake, and the idle read interval.
const IDLE_WAIT: Duration = Duration::from_millis(100);
/// Server messages are read at least this often while sending.
const READ_INTERVAL: Duration = Duration::from_millis(100);
/// Chunk size announced with Set Chunk Size and used for every message after it.
pub(crate) const CHUNK_SIZE: usize = 4096;
/// Largest message accepted from the server, checked from the chunk header before
/// the body is stored or AMF0-decoded. Servers send only small control messages.
pub(crate) const MAX_MESSAGE: usize = 64 * 1024;
/// Most reads per poll of the server's messages, so a flooding server cannot keep
/// the I/O thread from sending (or from seeing an abort).
const POLL_READS: usize = 4;
const HANDSHAKE_LEN: usize = 1536;
const RTMP_VERSION: u8 = 3;

/// One packet committed to the hand-off: validated, timed and sized by the producer.
pub(crate) struct Item {
    pub packet: EncodedPacket,
    pub plan: BodyPlan,
    /// RTMP timestamp (decode time) in milliseconds, wrapping at 2^32.
    pub ms: u32,
    /// Composition offset in milliseconds.
    pub cts: i64,
}

/// Written by the I/O thread, read by the producer; on its own cache line.
#[derive(Default)]
#[repr(align(128))]
pub(crate) struct Progress {
    /// Bytes put on the wire (with TLS, the records, not the plain text).
    pub bytes_sent: AtomicU64,
    /// Items taken from the hand-off and finished with (sent or discarded).
    pub done_items: AtomicU64,
    /// Items taken from the hand-off and discarded (before a keyframe after a
    /// (re)connect, or when the session ended).
    pub discarded: AtomicU64,
    /// Successful publishes (1 after the first connection).
    pub publishes: AtomicU32,
    /// Reconnect attempts started since the session began.
    pub attempts: AtomicU32,
    /// Number of the current reconnect attempt (1 for the first after a loss).
    pub attempt: AtomicU32,
    pub sleeping: AtomicBool,
}

/// The RTMP time in ms of the newest media `send` took. Written by the producer on every
/// `send`, read by the I/O thread only when a connection starts; on its own cache
/// line, so the stores do not contend with the flags the I/O thread polls.
#[derive(Default)]
#[repr(align(128))]
pub(crate) struct Newest(pub AtomicU32);

/// State shared with the I/O thread: atomics and set-once cells only (P6).
#[derive(Default)]
pub(crate) struct Shared {
    pub progress: Progress,
    /// Finish: send what is queued, close cleanly and exit. No new connection
    /// attempt starts after a failure once this is set.
    pub stop: AtomicBool,
    /// Give up now: discard what is queued and exit.
    pub abort: AtomicBool,
    /// `finish` was called: a connection that fails from now on is not tried again,
    /// and a wait before the next attempt ends at once (nobody receives the stream,
    /// so the tail is not worth the wait).
    pub ending: AtomicBool,
    /// Ask the encoder for a keyframe (set when a connection is lost).
    pub keyframe_wanted: AtomicBool,
    /// A connection is up and takes media: the producer moves staged items to the
    /// hand-off only while this is set, so nothing waits there for a connection.
    pub linked: AtomicBool,
    /// Written by the producer on every `send`; on its own cache line.
    pub newest: Newest,
    /// The error that ended the session for good.
    pub error: OnceLock<TransportError>,
    /// The I/O thread has ended: nothing will take items from the hand-off again.
    pub exited: AtomicBool,
    /// A clone of the connected socket, so an abort can shut it down and end a
    /// blocked read or write. Locked only on connect, disconnect and abort, never by
    /// `send`.
    socket: Mutex<Option<TcpStream>>,
}

impl Shared {
    /// Sets the abort flag and shuts the current socket down, which ends any call
    /// the I/O thread is blocked in (except DNS and `connect`).
    pub(crate) fn abort(&self) {
        self.abort.store(true, Ordering::SeqCst);
        let socket = self.socket.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(socket) = socket.as_ref() {
            let _ = socket.shutdown(Shutdown::Both);
        }
    }

    fn register(&self, socket: Option<TcpStream>) {
        *self.socket.lock().unwrap_or_else(|e| e.into_inner()) = socket;
    }
}

/// What the I/O thread needs. The key is the stream key in clear text: it goes on
/// the wire only, and is removed from every server text that becomes an error.
pub(crate) struct IoConfig {
    pub url: RtmpUrl,
    pub key: String,
    pub reconnect: ReconnectPolicy,
    pub tracks: FlvTracks,
    /// The queue's duration limit in ms: at the start of a connection, committed
    /// items this much older than the newest queued packet are discarded.
    pub stale_ms: i32,
    /// Roots trusted for `rtmps` besides the system's (`tls_extra_roots`).
    pub tls_roots: Vec<rustls::pki_types::CertificateDer<'static>>,
}

/// The connection's byte stream: the socket, or a TLS session over it.
enum Wire {
    Plain(TcpStream),
    Tls(Box<TlsWire>),
}

impl Wire {
    fn socket(&self) -> &TcpStream {
        match self {
            Wire::Plain(s) => s,
            Wire::Tls(t) => t.socket(),
        }
    }

    /// Bytes on the wire for a write that took `n` bytes of `data`.
    fn wire_bytes(&mut self, n: usize) -> u64 {
        match self {
            Wire::Plain(_) => n as u64,
            Wire::Tls(t) => t.take_sent(),
        }
    }

    fn set_nonblocking(&self, on: bool) -> std::io::Result<()> {
        self.socket().set_nonblocking(on)
    }

    /// Ends our side: `close_notify` first with TLS, then FIN.
    fn shutdown_write(&mut self) {
        match self {
            Wire::Plain(s) => {
                let _ = s.shutdown(Shutdown::Write);
            }
            Wire::Tls(t) => t.shutdown_write(),
        }
    }
}

impl Read for Wire {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Wire::Plain(s) => s.read(buf),
            Wire::Tls(t) => t.read(buf),
        }
    }
}

impl Write for Wire {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Wire::Plain(s) => s.write(buf),
            Wire::Tls(t) => t.write(buf),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Wire::Plain(s) => s.flush(),
            Wire::Tls(t) => t.flush(),
        }
    }
}

enum Fail {
    Aborted,
    Error(TransportError),
    /// The server answered a command with an error (not a certificate the verifier
    /// refused): final on a first connection, retried once the session has published.
    Refused(TransportError),
}

impl From<TransportError> for Fail {
    fn from(e: TransportError) -> Self {
        Fail::Error(e)
    }
}

fn connection(what: &str, e: &std::io::Error) -> Fail {
    Fail::Error(TransportError::Connection(format!("{what}: {e}")))
}

fn protocol(what: &str) -> Fail {
    Fail::Error(TransportError::Connection(format!(
        "protocol error: {what}"
    )))
}

/// Server text without the stream key, and bounded in length. The part of the key
/// before a `?` is removed too: servers such as nginx-rtmp echo only the name.
fn redact(text: &str, key: &str) -> String {
    let mut text = text.to_owned();
    let name = key.split('?').next().unwrap_or_default();
    for secret in [key, name] {
        if !secret.is_empty() {
            text = text.replace(secret, "<redacted>");
        }
    }
    if text.len() > 256 {
        let mut end = 256;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    text
}

fn rejected(what: &str, status: &command::Status, key: &str) -> Fail {
    let text = format!("{what}: {} {}", status.code, status.description);
    Fail::Refused(TransportError::Rejected(redact(text.trim_end(), key)))
}

/// One connection to the server.
struct Conn {
    stream: Wire,
    reader: ChunkReader,
    /// Message stream id from `createStream`.
    stream_id: u32,
    bytes_in: u64,
    acked: u64,
    /// The server's Window Acknowledgement Size: acknowledge every this many bytes.
    window: u32,
    /// The last Window Acknowledgement Size we sent.
    sent_window: u32,
    replies: VecDeque<Reply>,
    /// Control replies (acknowledgements, pongs), written between messages.
    control: Vec<u8>,
    read_buf: Box<[u8]>,
    shared: Arc<Shared>,
}

impl Drop for Conn {
    fn drop(&mut self) {
        // Close the clone too, or the socket would stay open.
        self.shared.register(None);
    }
}

impl Conn {
    fn write_all(&mut self, data: &[u8], shared: &Shared) -> Result<(), Fail> {
        write_all(&mut self.stream, data, shared)
    }

    /// Reads what the server sent without waiting (at most [`POLL_READS`] reads);
    /// handles control messages, queues command replies, then writes the control
    /// replies with the socket blocking again.
    fn poll_reads(&mut self, shared: &Shared, key: &str) -> Result<(), Fail> {
        self.stream
            .set_nonblocking(true)
            .map_err(|e| connection("socket", &e))?;
        let mut result = Ok(());
        for _ in 0..POLL_READS {
            if shared.abort.load(Ordering::Acquire) {
                result = Err(Fail::Aborted);
                break;
            }
            match self.stream.read(&mut self.read_buf) {
                Ok(0) => result = Err(closed()),
                Ok(n) => result = self.received(n, key),
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => result = Err(connection("receive", &e)),
            }
            if result.is_err() {
                break;
            }
        }
        self.stream
            .set_nonblocking(false)
            .map_err(|e| connection("socket", &e))?;
        result?;
        self.flush_control(shared)
    }

    /// One blocking read of at most [`SLICE`]; `Ok` also when nothing arrived.
    fn read_once(&mut self, shared: &Shared, key: &str) -> Result<(), Fail> {
        match self.stream.read(&mut self.read_buf) {
            Ok(0) => Err(closed()),
            Ok(n) => {
                self.received(n, key)?;
                self.flush_control(shared)
            }
            Err(e) if is_timeout(&e) => Ok(()),
            Err(e) => Err(connection("receive", &e)),
        }
    }

    /// Writes pending control replies (the socket must be blocking).
    fn flush_control(&mut self, shared: &Shared) -> Result<(), Fail> {
        if self.control.is_empty() {
            return Ok(());
        }
        let written = write_all(&mut self.stream, &self.control, shared);
        self.control.clear();
        written
    }

    /// Handles `n` received bytes; control replies are queued in `control`.
    fn received(&mut self, n: usize, key: &str) -> Result<(), Fail> {
        self.bytes_in += n as u64;
        self.reader.feed(&self.read_buf[..n]);
        loop {
            let action = match self.reader.next().map_err(protocol)? {
                None => break,
                Some(m) => classify(m.type_id, m.body)?,
            };
            match action {
                Action::None => {}
                Action::ChunkSize(size) => self.reader.set_chunk_size(size).map_err(protocol)?,
                Action::Abort(csid) => self.reader.abort(csid),
                Action::Window(size) => self.window = size,
                Action::PeerBandwidth(size) => {
                    if size != self.sent_window {
                        self.sent_window = size;
                        chunk::write_control(&mut self.control, chunk::MSG_WINDOW_ACK_SIZE, size);
                    }
                }
                Action::Ping(ts) => chunk::write_ping_response(&mut self.control, ts),
                Action::Reply(reply) => {
                    match &reply {
                        Reply::Status(s) if s.is_error() => {
                            return Err(rejected("server status", s, key));
                        }
                        _ => {}
                    }
                    if self.replies.len() >= 16 {
                        self.replies.pop_front();
                    }
                    self.replies.push_back(reply);
                }
            }
        }
        if self.window > 0 && self.bytes_in - self.acked >= u64::from(self.window) {
            self.acked = self.bytes_in;
            // The sequence number is the byte count, wrapping at 2^32.
            chunk::write_control(&mut self.control, chunk::MSG_ACK, self.bytes_in as u32);
        }
        Ok(())
    }

    /// Waits for a reply that `pick` accepts, up to `deadline`.
    fn wait_reply<T>(
        &mut self,
        shared: &Shared,
        key: &str,
        deadline: Instant,
        what: &str,
        mut pick: impl FnMut(Reply) -> Option<Result<T, Fail>>,
    ) -> Result<T, Fail> {
        loop {
            while let Some(reply) = self.replies.pop_front() {
                if let Some(result) = pick(reply) {
                    return result;
                }
            }
            if shared.abort.load(Ordering::Acquire) {
                return Err(Fail::Aborted);
            }
            if Instant::now() >= deadline {
                return Err(Fail::Error(TransportError::Connection(format!(
                    "no answer to {what}"
                ))));
            }
            self.read_once(shared, key)?;
        }
    }
}

fn closed() -> Fail {
    Fail::Error(TransportError::Connection(
        "the server closed the connection".into(),
    ))
}

fn is_timeout(e: &std::io::Error) -> bool {
    matches!(
        e.kind(),
        ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
    )
}

/// Socket options of every connection: no Nagle delay, set-up reads of at most
/// [`SLICE`], and writes that give up after `stall` without progress.
fn configure(stream: &TcpStream, stall: Duration) -> std::io::Result<()> {
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(SLICE))?;
    stream.set_write_timeout(Some(stall))
}

/// The connection is lost: the socket took no byte for the whole send timeout.
fn stalled() -> Fail {
    Fail::Error(TransportError::Connection(format!(
        "the server took no data for {} s",
        STALL_LIMIT.as_secs()
    )))
}

/// Writes all of `data` with the stall limit of a live connection ([`STALL_LIMIT`]).
fn write_all(stream: &mut Wire, data: &[u8], shared: &Shared) -> Result<(), Fail> {
    write_all_within(stream, data, shared, STALL_LIMIT)
}

/// Writes all of `data`, re-checking the abort flag between partial writes. A
/// blocked write ends when an abort shuts the socket down. The socket is blocking
/// here, so a `WouldBlock` or `TimedOut` is the send timeout of [`configure`]: the
/// connection stalled, and the write is not retried. One call hands the socket at most
/// [`WRITE_SLICE`], so a large message on a slow but living link shows progress well
/// inside the timeout on every system (a Windows send that times out part-way reports
/// no count). Where a timed-out send reports the bytes it did place (Linux, macOS), a
/// write that took `stall` and still did not take its whole slice is the same stall;
/// without this the error would only come one timeout later, or never while the kernel
/// takes a trickle.
fn write_all_within(
    stream: &mut Wire,
    mut data: &[u8],
    shared: &Shared,
    stall: Duration,
) -> Result<(), Fail> {
    while !data.is_empty() {
        if shared.abort.load(Ordering::Acquire) {
            return Err(Fail::Aborted);
        }
        let slice = &data[..data.len().min(WRITE_SLICE)];
        let began = Instant::now();
        match stream.write(slice) {
            Ok(0) => return Err(closed()),
            Ok(n) => {
                data = &data[n..];
                let wire = stream.wire_bytes(n);
                shared
                    .progress
                    .bytes_sent
                    .fetch_add(wire, Ordering::Relaxed);
                if n < slice.len() && began.elapsed() >= stall {
                    return Err(stalled());
                }
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                return Err(stalled());
            }
            Err(e) => return Err(connection("send", &e)),
        }
    }
    Ok(())
}

enum Action {
    None,
    ChunkSize(u32),
    Abort(u32),
    Window(u32),
    PeerBandwidth(u32),
    Ping([u8; 4]),
    Reply(Reply),
}

fn be_u32(body: &[u8]) -> Option<u32> {
    body.get(..4)
        .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

fn classify(type_id: u8, body: &[u8]) -> Result<Action, Fail> {
    let value = || be_u32(body).ok_or_else(|| protocol("short control message"));
    Ok(match type_id {
        chunk::MSG_SET_CHUNK_SIZE => Action::ChunkSize(value()?),
        chunk::MSG_ABORT => Action::Abort(value()?),
        chunk::MSG_WINDOW_ACK_SIZE => Action::Window(value()?),
        chunk::MSG_SET_PEER_BANDWIDTH => Action::PeerBandwidth(value()?),
        chunk::MSG_USER_CONTROL => match body {
            [e1, e0, t3, t2, t1, t0, ..]
                if u16::from_be_bytes([*e1, *e0]) == chunk::UC_PING_REQUEST =>
            {
                Action::Ping([*t3, *t2, *t1, *t0])
            }
            _ => Action::None,
        },
        chunk::MSG_COMMAND_AMF0 | chunk::MSG_COMMAND_AMF3 => {
            // An AMF3 command message starts with a format byte, then AMF0 values.
            let body = match (type_id, body) {
                (chunk::MSG_COMMAND_AMF3, [0, rest @ ..]) => rest,
                _ => body,
            };
            Action::Reply(command::parse_reply(body).map_err(protocol)?)
        }
        _ => Action::None,
    })
}

/// Appends a command message (its body built by `build` in `body`) to `out`.
fn push_command(
    body: &mut Vec<u8>,
    out: &mut Vec<u8>,
    stream_id: u32,
    build: impl FnOnce(&mut Vec<u8>),
) {
    body.clear();
    build(body);
    chunk::write_message(
        out,
        chunk::CSID_COMMAND,
        0,
        chunk::MSG_COMMAND_AMF0,
        stream_id,
        body,
        CHUNK_SIZE,
    );
}

/// The I/O thread's state.
pub(crate) struct Io {
    config: IoConfig,
    shared: Arc<Shared>,
    consumer: rtrb::Consumer<Item>,
    /// Message bodies are built here, then chunked into `out`; both are reused.
    body: Vec<u8>,
    out: Vec<u8>,
    /// The TLS client configuration, made at the first `rtmps` connection and kept
    /// for the reconnects.
    tls: Option<Arc<rustls::ClientConfig>>,
}

impl Io {
    pub(crate) fn new(
        config: IoConfig,
        shared: Arc<Shared>,
        consumer: rtrb::Consumer<Item>,
    ) -> Self {
        Self {
            config,
            shared,
            consumer,
            body: Vec::with_capacity(64 * 1024),
            out: Vec::with_capacity(64 * 1024),
            tls: None,
        }
    }

    /// The thread body. Signals `done` only after the socket is closed.
    pub(crate) fn run(mut self, done: mpsc::Sender<()>) {
        let (initial, max, attempts) = match self.config.reconnect {
            ReconnectPolicy::Backoff {
                initial,
                max,
                attempts,
            } => (initial, max, attempts),
            _ => (Duration::ZERO, Duration::ZERO, Some(0)),
        };
        let mut attempt = 0_u32;
        let mut delay = initial;
        let mut ever_published = false;
        loop {
            let mut published = false;
            let result = self.connect().and_then(|conn| {
                published = true;
                self.stream(conn)
            });
            if published {
                attempt = 0;
                delay = initial;
                ever_published = true;
            }
            let (error, recoverable) = match result {
                Ok(()) | Err(Fail::Aborted) => break,
                // An abort shuts the socket down; the error that follows is its echo.
                Err(_) if self.shared.abort.load(Ordering::Acquire) => break,
                Err(Fail::Error(e)) => {
                    let recoverable = e.is_recoverable();
                    (e, recoverable)
                }
                // The server took this key before: after a lost connection it may still
                // hold the old session and refuse the new one until that times out.
                Err(Fail::Refused(e)) => (e, ever_published),
            };
            let retry = recoverable && attempts.is_none_or(|n| attempt < n);
            if !retry || self.finishing() || self.shared.ending.load(Ordering::Acquire) {
                // Also while finishing with nothing queued: no reason to reconnect,
                // but what was in flight may be lost, so `finish` reports the error.
                let _ = self.shared.error.set(error);
                break;
            }
            attempt += 1;
            let progress = &self.shared.progress;
            progress.attempt.store(attempt, Ordering::Relaxed);
            progress.attempts.fetch_add(1, Ordering::Release);
            self.shared.keyframe_wanted.store(true, Ordering::Release);
            if !self.back_off(delay) {
                if !self.shared.abort.load(Ordering::Acquire) {
                    // Ended while waiting to try again: what was queued is lost.
                    let _ = self.shared.error.set(error);
                }
                break;
            }
            delay = delay.saturating_mul(2).min(max.max(initial));
        }
        self.discard_all();
        self.shared.exited.store(true, Ordering::Release);
        let _ = done.send(());
    }

    /// `finish` was called and nothing is left in the hand-off.
    fn finishing(&self) -> bool {
        self.shared.stop.load(Ordering::Acquire) && self.consumer.is_empty()
    }

    /// Waits `delay` before the next attempt; `false` if the session is aborted, or
    /// finishing with nothing left to deliver, meanwhile.
    fn back_off(&self, delay: Duration) -> bool {
        let now = Instant::now();
        let until = now
            .checked_add(delay)
            .unwrap_or(now + Duration::from_secs(86_400));
        loop {
            if self.shared.abort.load(Ordering::Acquire)
                || self.shared.ending.load(Ordering::Acquire)
                || self.finishing()
            {
                return false;
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return true;
            }
            thread::park_timeout(left);
        }
    }

    fn discard_all(&mut self) {
        let progress = &self.shared.progress;
        while let Ok(item) = self.consumer.pop() {
            drop(item);
            progress.discarded.fetch_add(1, Ordering::Relaxed);
            progress.done_items.fetch_add(1, Ordering::Release);
        }
    }

    /// TCP connection, handshake and the publish command sequence.
    fn connect(&mut self) -> Result<Conn, Fail> {
        let url = &self.config.url;
        let addrs = (url.host.as_str(), url.port)
            .to_socket_addrs()
            .map_err(|e| connection("resolve", &e))?;
        let mut last = None;
        let mut stream = None;
        for addr in addrs {
            if self.shared.abort.load(Ordering::Acquire) {
                return Err(Fail::Aborted);
            }
            match TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT) {
                Ok(s) => {
                    stream = Some(s);
                    break;
                }
                Err(e) => last = Some(e),
            }
        }
        let stream = match (stream, last) {
            (Some(s), _) => s,
            (None, Some(e)) => return Err(connection("connect", &e)),
            (None, None) => {
                return Err(Fail::Error(TransportError::Connection(
                    "the host has no address".into(),
                )));
            }
        };
        let deadline = Instant::now() + SETUP_TIMEOUT;
        let setup = |e: std::io::Error| connection("socket", &e);
        configure(&stream, STALL_LIMIT).map_err(setup)?;
        self.shared
            .register(Some(stream.try_clone().map_err(setup)?));
        // An abort that came before the registration found no socket to shut down.
        if self.shared.abort.load(Ordering::SeqCst) {
            return Err(Fail::Aborted);
        }
        let stream = if self.config.url.tls {
            Wire::Tls(Box::new(self.tls_handshake(stream, deadline)?))
        } else {
            Wire::Plain(stream)
        };
        let mut conn = Conn {
            stream,
            reader: ChunkReader::new(MAX_MESSAGE),
            stream_id: 0,
            bytes_in: 0,
            acked: 0,
            window: 0,
            sent_window: 0,
            replies: VecDeque::new(),
            control: Vec::with_capacity(64),
            read_buf: vec![0; 16 * 1024].into_boxed_slice(),
            shared: Arc::clone(&self.shared),
        };
        self.handshake(&mut conn, deadline)?;
        let shared = Arc::clone(&self.shared);
        let key = self.config.key.clone();
        let key = key.as_str();

        self.out.clear();
        chunk::write_control(&mut self.out, chunk::MSG_SET_CHUNK_SIZE, CHUNK_SIZE as u32);
        push_command(&mut self.body, &mut self.out, 0, |out| {
            command::connect(out, &self.config.url.app, &self.config.url.tc_url)
        });
        conn.write_all(&self.out, &shared)?;
        conn.wait_reply(&shared, key, deadline, "connect", |reply| match reply {
            Reply::Result { txn, .. } if txn == command::TXN_CONNECT => Some(Ok(())),
            Reply::Error { txn, info } if txn == command::TXN_CONNECT => {
                Some(Err(rejected("connect", &info, key)))
            }
            _ => None,
        })?;

        self.out.clear();
        push_command(&mut self.body, &mut self.out, 0, |out| {
            command::release_stream(out, key)
        });
        push_command(&mut self.body, &mut self.out, 0, |out| {
            command::fc_publish(out, key)
        });
        push_command(&mut self.body, &mut self.out, 0, command::create_stream);
        conn.write_all(&self.out, &shared)?;
        conn.stream_id =
            conn.wait_reply(
                &shared,
                key,
                deadline,
                "createStream",
                |reply| match reply {
                    Reply::Result { txn, value } if txn == command::TXN_CREATE_STREAM => {
                        Some(match value.as_ref().and_then(Decoded::as_number) {
                            Some(id) if id >= 0.0 && id <= f64::from(u32::MAX) => Ok(id as u32),
                            _ => Err(protocol("createStream without a stream id")),
                        })
                    }
                    Reply::Error { txn, info } if txn == command::TXN_CREATE_STREAM => {
                        Some(Err(rejected("createStream", &info, key)))
                    }
                    _ => None,
                },
            )?;

        self.out.clear();
        push_command(&mut self.body, &mut self.out, conn.stream_id, |out| {
            command::publish(out, key)
        });
        conn.write_all(&self.out, &shared)?;
        conn.wait_reply(&shared, key, deadline, "publish", |reply| match reply {
            Reply::Status(s) if s.code == "NetStream.Publish.Start" => Some(Ok(())),
            Reply::Status(s) if s.is_error() => Some(Err(rejected("publish", &s, key))),
            Reply::Error { txn, info } if txn == command::TXN_PUBLISH => {
                Some(Err(rejected("publish", &info, key)))
            }
            _ => None,
        })
        .map_err(|fail| match fail {
            // YouTube and Twitch close the connection after `publish` without a
            // status when they refuse the key: say so, since nothing else will. It
            // stays a connection error (a drop at that moment can also be the network).
            Fail::Error(TransportError::Connection(text)) => {
                Fail::Error(TransportError::Connection(format!(
                    "{text} after the publish command (servers do this when they refuse the stream key)"
                )))
            }
            other => other,
        })?;
        Ok(conn)
    }

    /// The TLS handshake over a connected socket, by `deadline`. A certificate the
    /// verifier refused is a rejection (not retried); anything else is a connection
    /// error.
    fn tls_handshake(&mut self, sock: TcpStream, deadline: Instant) -> Result<TlsWire, Fail> {
        let config = match &self.tls {
            Some(config) => Arc::clone(config),
            None => {
                let config = tls::client_config(&self.config.tls_roots)?;
                self.tls = Some(Arc::clone(&config));
                config
            }
        };
        let mut wire = TlsWire::new(config, &self.config.url.host, sock)?;
        loop {
            if self.shared.abort.load(Ordering::Acquire) {
                return Err(Fail::Aborted);
            }
            if Instant::now() >= deadline {
                return Err(Fail::Error(TransportError::Connection(
                    "TLS handshake timed out".into(),
                )));
            }
            match wire.handshake_step() {
                Ok(true) => break,
                Ok(false) => {}
                Err(tls::StepError::Io(e)) if is_timeout(&e) => {}
                Err(tls::StepError::Io(e)) => return Err(connection("TLS handshake", &e)),
                Err(tls::StepError::Tls(e)) => return Err(Fail::Error(tls::transport_error(&e))),
            }
        }
        let sent = wire.take_sent();
        self.shared
            .progress
            .bytes_sent
            .fetch_add(sent, Ordering::Relaxed);
        Ok(wire)
    }

    /// The simple handshake: C0+C1, read S0+S1+S2, C2 echoes S1.
    fn handshake(&mut self, conn: &mut Conn, deadline: Instant) -> Result<(), Fail> {
        let shared = &*self.shared;
        let mut c0c1 = vec![0_u8; 1 + HANDSHAKE_LEN];
        c0c1[0] = RTMP_VERSION;
        // Time and zero fields stay 0; the rest is arbitrary (no digest: the simple
        // handshake that ingest servers accept from encoders).
        let mut seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as u64)
            | 1;
        for b in &mut c0c1[9..] {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            *b = seed as u8;
        }
        conn.write_all(&c0c1, shared)?;
        let mut s = vec![0_u8; 1 + 2 * HANDSHAKE_LEN];
        let mut have = 0;
        while have < s.len() {
            if shared.abort.load(Ordering::Acquire) {
                return Err(Fail::Aborted);
            }
            if Instant::now() >= deadline {
                return Err(Fail::Error(TransportError::Connection(
                    "handshake timed out".into(),
                )));
            }
            match conn.stream.read(&mut s[have..]) {
                Ok(0) => return Err(closed()),
                Ok(n) => {
                    if have == 0 && s[0] != RTMP_VERSION {
                        return Err(protocol("the server does not speak RTMP version 3"));
                    }
                    have += n;
                }
                Err(e) if is_timeout(&e) => {}
                Err(e) => return Err(connection("handshake", &e)),
            }
        }
        conn.bytes_in += s.len() as u64;
        conn.write_all(&s[1..=HANDSHAKE_LEN], shared)
    }

    /// Sends queued packets until the session stops or the connection fails.
    fn stream(&mut self, mut conn: Conn) -> Result<(), Fail> {
        let shared = Arc::clone(&self.shared);
        let progress = &shared.progress;
        // Linked before the publish is counted, so a producer that sees `Connected`
        // also sees the link.
        shared.linked.store(true, Ordering::Release);
        progress.publishes.fetch_add(1, Ordering::Release);
        let key = std::mem::take(&mut self.config.key);
        let result = self.stream_loop(&mut conn, &shared, &key);
        shared.linked.store(false, Ordering::Release);
        self.config.key = key;
        result
    }

    fn stream_loop(&mut self, conn: &mut Conn, shared: &Shared, key: &str) -> Result<(), Fail> {
        let progress = &shared.progress;
        // Each connection starts at a keyframe, after the headers, and with nothing
        // older than the queue's duration limit: items committed to the hand-off while
        // a connection was being made can be far older than what is queued behind them.
        let mut waiting_for_key = self.config.tracks.has_video();
        let mut fresh_start = true;
        let mut headers_sent = false;
        let mut next_read = Instant::now() + READ_INTERVAL;
        loop {
            if shared.abort.load(Ordering::Acquire) {
                return Err(Fail::Aborted);
            }
            match self.consumer.pop() {
                Ok(item) => {
                    let stale = fresh_start && {
                        let newest = shared.newest.0.load(Ordering::Relaxed);
                        // Signed: streams interleave, so an item may be a little newer.
                        newest.wrapping_sub(item.ms) as i32 > self.config.stale_ms
                    };
                    let skip = stale
                        || waiting_for_key
                            && !(item.plan.kind == TrackKind::Video && item.packet.keyframe());
                    let result = if skip {
                        progress.discarded.fetch_add(1, Ordering::Relaxed);
                        Ok(())
                    } else {
                        waiting_for_key = false;
                        fresh_start = false;
                        let sent = self.send_item(conn, &item, &mut headers_sent, shared);
                        if sent.is_err() {
                            // Its delivery is unknown: count it as lost.
                            progress.discarded.fetch_add(1, Ordering::Relaxed);
                        }
                        sent
                    };
                    drop(item);
                    progress.done_items.fetch_add(1, Ordering::Release);
                    result?;
                    let now = Instant::now();
                    if now >= next_read {
                        next_read = now + READ_INTERVAL;
                        conn.poll_reads(shared, key)?;
                    }
                }
                Err(_) => {
                    if shared.stop.load(Ordering::Acquire) && self.consumer.is_empty() {
                        return self.close(conn, shared, key);
                    }
                    // Announce the nap, then look again. The fence pairs with the one in
                    // the producer's `wake`: either it sees `sleeping` and unparks us, or
                    // we see its item.
                    progress.sleeping.store(true, Ordering::SeqCst);
                    fence(Ordering::SeqCst);
                    if self.consumer.is_empty() && !shared.stop.load(Ordering::SeqCst) {
                        thread::park_timeout(IDLE_WAIT);
                    }
                    progress.sleeping.store(false, Ordering::SeqCst);
                    // Reads stay on their interval: a wake-up per packet does not add
                    // two socket mode switches each (perf audit E-13).
                    let now = Instant::now();
                    if now >= next_read {
                        next_read = now + READ_INTERVAL;
                        conn.poll_reads(shared, key)?;
                    }
                }
            }
        }
    }

    fn send_item(
        &mut self,
        conn: &mut Conn,
        item: &Item,
        headers_sent: &mut bool,
        shared: &Shared,
    ) -> Result<(), Fail> {
        self.out.clear();
        if !*headers_sent {
            *headers_sent = true;
            self.headers(conn.stream_id, item.ms);
            conn.write_all(&self.out, shared)?;
            self.out.clear();
        }
        self.body.clear();
        self.config
            .tracks
            .write_body(&item.plan, &item.packet, item.cts, &mut self.body);
        let (csid, type_id) = match item.plan.kind {
            TrackKind::Video => (chunk::CSID_VIDEO, chunk::MSG_VIDEO),
            TrackKind::Audio => (chunk::CSID_AUDIO, chunk::MSG_AUDIO),
        };
        let stream_id = conn.stream_id;
        // Chunk into the reusable `self.out` buffer so the entire message goes out in
        // one `write_all` call rather than one syscall (and one TLS record on RTMPS)
        // per chunk header and payload slice.
        chunk::write_message(
            &mut self.out,
            csid,
            item.ms,
            type_id,
            stream_id,
            &self.body,
            CHUNK_SIZE,
        );
        conn.write_all(&self.out, shared)
    }

    /// Appends `@setDataFrame onMetaData` and the sequence headers, stamped with the
    /// time of the first packet that follows them.
    fn headers(&mut self, stream_id: u32, ms: u32) {
        let tracks = &self.config.tracks;
        let mut message = |body: &mut Vec<u8>, csid, type_id| {
            chunk::write_message(
                &mut self.out,
                csid,
                ms,
                type_id,
                stream_id,
                body,
                CHUNK_SIZE,
            );
            body.clear();
        };
        self.body.clear();
        command::set_data_frame(&mut self.body, |out| tracks.metadata_body(out));
        message(&mut self.body, chunk::CSID_DATA, chunk::MSG_DATA_AMF0);
        if tracks.video_sequence_header(&mut self.body) {
            message(&mut self.body, chunk::CSID_VIDEO, chunk::MSG_VIDEO);
        }
        if tracks.audio_sequence_header(&mut self.body) {
            message(&mut self.body, chunk::CSID_AUDIO, chunk::MSG_AUDIO);
        }
    }

    /// `FCUnpublish` and `deleteStream`, then FIN, then waits briefly for the server
    /// to close, so unread server data cannot turn the close into a reset that
    /// discards what we sent.
    fn close(&mut self, conn: &mut Conn, shared: &Shared, key: &str) -> Result<(), Fail> {
        self.out.clear();
        push_command(&mut self.body, &mut self.out, 0, |out| {
            command::fc_unpublish(out, key)
        });
        let stream_id = conn.stream_id;
        push_command(&mut self.body, &mut self.out, 0, |out| {
            command::delete_stream(out, stream_id)
        });
        conn.write_all(&self.out, shared)?;
        conn.stream.shutdown_write();
        let until = Instant::now() + CLOSE_WAIT;
        while Instant::now() < until && !shared.abort.load(Ordering::Acquire) {
            match conn.stream.read(&mut conn.read_buf) {
                Ok(0) => break,
                Ok(_) => {}
                Err(e) if is_timeout(&e) => {}
                Err(_) => break,
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_the_key_and_bounds_server_text() {
        let text = redact("stream live_abc is already publishing", "live_abc");
        assert_eq!(text, "stream <redacted> is already publishing");
        let text = redact("stream live_abc denied", "live_abc?bandwidthtest=true");
        assert_eq!(
            text, "stream <redacted> denied",
            "nginx echoes the name only"
        );
        assert_eq!(redact(&"é".repeat(300), "").len(), 256);
    }

    #[test]
    fn connections_get_the_stall_limit_as_send_timeout() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        configure(&client, STALL_LIMIT).unwrap();
        // The kernel rounds a timeout up to its own tick, so the value read back may be a
        // few milliseconds above the one set.
        let tick = Duration::from_millis(20);
        let write = client.write_timeout().unwrap().unwrap();
        assert!(
            (STALL_LIMIT..=STALL_LIMIT + tick).contains(&write),
            "{write:?}"
        );
        let read = client.read_timeout().unwrap().unwrap();
        assert!((SLICE..=SLICE + tick).contains(&read), "{read:?}");
    }

    #[test]
    fn a_peer_that_stops_taking_data_is_a_lost_connection() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        // Accepted and never read: the socket buffers fill, then no byte is taken.
        let (_peer, _) = listener.accept().unwrap();
        // A short limit in place of `STALL_LIMIT`, so the test takes milliseconds.
        const STALL: Duration = Duration::from_millis(50);
        configure(&client, STALL).unwrap();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut wire = Wire::Plain(client);
            let shared = Shared::default();
            let chunk = vec![0_u8; 1 << 20];
            // Up to 1 GiB, far more than any socket buffer holds.
            let mut result = Ok(());
            for _ in 0..1024 {
                result = write_all_within(&mut wire, &chunk, &shared, STALL);
                if result.is_err() {
                    break;
                }
            }
            let sent = shared.progress.bytes_sent.load(Ordering::Relaxed);
            let _ = tx.send((result, sent));
        });
        // Hang guard only: the write gives up 50 ms after the buffers are full.
        let (result, sent) = rx
            .recv_timeout(Duration::from_secs(30))
            .expect("a stalled write must end");
        assert!(sent > 0, "the buffers took data before the stall");
        match result {
            Err(Fail::Error(e @ TransportError::Connection(_))) => {
                assert!(e.is_recoverable(), "a stall goes to the reconnect policy");
                assert!(e.to_string().contains("took no data"), "{e}");
            }
            Err(Fail::Error(e) | Fail::Refused(e)) => panic!("not a connection error: {e}"),
            Err(Fail::Aborted) => panic!("aborted"),
            Ok(()) => panic!("1 GiB went into a peer that reads nothing"),
        }
    }
}
