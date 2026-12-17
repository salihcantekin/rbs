//! Writes a replay clip to a file (ADR-0088 decision 4): the packets are muxed as they
//! are, without re-encoding, by a throwaway muxer and file transport.
//!
//! [`write_clip`] blocks until the file is closed, so run it on a worker thread, never
//! on a real-time path or the control thread. It touches no output, the buffer or the
//! graph: capture and every running output go on while it writes.

use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rbs_core::media::{ContainerId, MediaError, MuxChunk, StreamDescriptor};
use rbs_mux::{MuxError, MuxerConfig, MuxerFactory};
use rbs_nodes::replay::{Clip, ClipBounds};
use rbs_transport::{
    Transport, TransportConfig, TransportError, TransportFactory, TransportInput, TransportItem,
};

use crate::recording::{Port, RecordAdapters, RecordError};
use crate::select::{self, Chosen};

/// How long `write_clip` waits without progress (no byte written by the file transport)
/// for room in its queue, and for the file to close, before it gives up. Any written
/// byte restarts the wait, so a large clip on a slow disk is saved; a stuck disk is not
/// waited for longer than this.
pub const CLIP_WRITE_TIMEOUT: Duration = Duration::from_secs(30);
/// Pause between two tries while the file transport's queue is full.
const RETRY_PAUSE: Duration = Duration::from_millis(2);

/// What `write_clip` wrote.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ClipFile {
    /// Packets handed to the muxer.
    pub packets: u64,
    /// Packets the muxer refused as out of order (should stay 0).
    pub mux_drops: u64,
    /// Where the clip starts and ends on the master clock; the clip's file starts at 0.
    pub bounds: ClipBounds,
    /// The muxer used.
    pub muxer: Chosen,
    /// The transport used.
    pub transport: Chosen,
}

/// Why a clip could not be written.
#[derive(Debug)]
#[non_exhaustive]
pub enum ClipWriteError {
    /// No muxer or transport can serve the container or URL.
    Adapter(RecordError),
    /// A packet could not be rebased (an inconsistent encoder timestamp).
    Media(MediaError),
    /// The muxer failed.
    Mux(MuxError),
    /// The transport failed, or it wrote nothing for [`CLIP_WRITE_TIMEOUT`] while its
    /// queue was full.
    Transport(TransportError),
}

impl fmt::Display for ClipWriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Adapter(e) => write!(f, "{e}"),
            Self::Media(e) => write!(f, "a packet cannot be rebased: {e}"),
            Self::Mux(e) => write!(f, "muxer: {e}"),
            Self::Transport(e) => write!(f, "transport: {e}"),
        }
    }
}

impl std::error::Error for ClipWriteError {}

/// The adapters that write one clip: chosen on the control thread (where the registries
/// live), then moved to the worker thread that runs [`ClipWriter::write`].
pub struct ClipWriter {
    muxer: Arc<dyn MuxerFactory>,
    transport: Arc<dyn TransportFactory>,
    muxer_chosen: Chosen,
    transport_chosen: Chosen,
    url: String,
    container: ContainerId,
}

impl ClipWriter {
    /// Chooses a muxer for `container` and a transport for `url`.
    pub fn new(
        adapters: &RecordAdapters,
        url: &str,
        container: ContainerId,
    ) -> Result<Self, ClipWriteError> {
        let (muxer, muxer_chosen) =
            select::muxer(&adapters.muxers, container).map_err(ClipWriteError::Adapter)?;
        let (transport, transport_chosen) = select::transport(
            &adapters.transports,
            url,
            TransportInput::Container(container),
        )
        .map_err(ClipWriteError::Adapter)?;
        Ok(Self {
            muxer,
            transport,
            muxer_chosen,
            transport_chosen,
            url: url.to_owned(),
            container,
        })
    }

    /// Writes `clip` to the URL. `streams` are the buffer's stream descriptors
    /// ([`Studio::replay_streams`](crate::Studio::replay_streams)). Timestamps are
    /// rebased so the earliest sample is 0; nothing is re-encoded. Blocks until the
    /// file is closed.
    pub fn write(
        &self,
        clip: &Clip,
        streams: &[StreamDescriptor],
    ) -> Result<ClipFile, ClipWriteError> {
        let container = self.container;
        let entries = clip.rebased().map_err(ClipWriteError::Media)?;
        let mut muxer = self
            .muxer
            .create(&MuxerConfig::new(container, streams.to_vec()))
            .map_err(|e| ClipWriteError::Adapter(refused(Port::Muxer, &self.muxer_chosen, &e)))?;
        let mut transport = self
            .transport
            .create(&TransportConfig::new(
                self.url.as_str(),
                TransportInput::Container(container),
            ))
            .map_err(|e| {
                ClipWriteError::Adapter(refused(Port::Transport, &self.transport_chosen, &e))
            })?;
        transport
            .start(streams)
            .map_err(ClipWriteError::Transport)?;

        let mut patience = Patience::new(
            CLIP_WRITE_TIMEOUT,
            Instant::now(),
            transport.stats().bytes_sent,
        );
        let pause = || std::thread::sleep(RETRY_PAUSE);
        let mut chunks: Vec<MuxChunk> = Vec::new();
        let mut send_all = |chunks: &mut Vec<MuxChunk>| -> Result<(), ClipWriteError> {
            for chunk in chunks.drain(..) {
                send_chunk(
                    &mut *transport,
                    &chunk,
                    &mut patience,
                    &Instant::now,
                    &pause,
                )
                .map_err(ClipWriteError::Transport)?;
            }
            Ok(())
        };
        let mut packets = 0_u64;
        let mut mux_drops = 0_u64;
        let result = (|| {
            muxer.begin(&mut chunks).map_err(ClipWriteError::Mux)?;
            send_all(&mut chunks)?;
            for e in &entries {
                match muxer.write(e.stream, &e.packet, &mut chunks) {
                    Ok(()) => packets += 1,
                    Err(MuxError::NonMonotonic { .. }) => mux_drops += 1,
                    Err(err) => return Err(ClipWriteError::Mux(err)),
                }
                send_all(&mut chunks)?;
            }
            muxer.finish(&mut chunks).map_err(ClipWriteError::Mux)?;
            send_all(&mut chunks)
        })();
        // Close the file whatever happened: a half-written clip is still a valid
        // fragmented file, and the transport's threads and handles must end.
        let finished = drain_and_finish(&mut *transport, &mut patience, &Instant::now, &pause)
            .map_err(ClipWriteError::Transport);
        result?;
        finished?;
        Ok(ClipFile {
            packets,
            mux_drops,
            bounds: clip.bounds,
            muxer: self.muxer_chosen.clone(),
            transport: self.transport_chosen.clone(),
        })
    }
}

/// Writes `clip` to `url` in `container`: [`ClipWriter::new`] and [`ClipWriter::write`]
/// in one call.
pub fn write_clip(
    adapters: &RecordAdapters,
    clip: &Clip,
    streams: &[StreamDescriptor],
    url: &str,
    container: ContainerId,
) -> Result<ClipFile, ClipWriteError> {
    ClipWriter::new(adapters, url, container)?.write(clip, streams)
}

/// A wait that ends after `timeout` without progress: every change of the transport's
/// written-byte counter restarts it.
struct Patience {
    timeout: Duration,
    deadline: Instant,
    seen: u64,
}

impl Patience {
    fn new(timeout: Duration, now: Instant, bytes_sent: u64) -> Self {
        Self {
            timeout,
            deadline: now + timeout,
            seen: bytes_sent,
        }
    }

    /// Restarts the wait when `bytes_sent` moved since the last call.
    fn note(&mut self, bytes_sent: u64, now: Instant) {
        if bytes_sent != self.seen {
            self.seen = bytes_sent;
            self.deadline = now + self.timeout;
        }
    }

    fn expired(&self, now: Instant) -> bool {
        now >= self.deadline
    }

    fn remaining(&self, now: Instant) -> Duration {
        self.deadline.saturating_duration_since(now)
    }
}

/// Queues one chunk, pausing while the transport's queue is full. Gives up with
/// `QueueFull` only after `patience` saw no byte written.
fn send_chunk(
    transport: &mut dyn Transport,
    chunk: &MuxChunk,
    patience: &mut Patience,
    now: &dyn Fn() -> Instant,
    pause: &dyn Fn(),
) -> Result<(), TransportError> {
    loop {
        match transport.send(TransportItem::Chunk(chunk)) {
            Ok(_) => return Ok(()),
            Err(TransportError::QueueFull) => {
                patience.note(transport.stats().bytes_sent, now());
                if patience.expired(now()) {
                    return Err(TransportError::QueueFull);
                }
                pause();
            }
            Err(e) => return Err(e),
        }
    }
}

/// Waits until the transport wrote its queue (or made no progress for the timeout), then
/// closes it with what is left of the wait.
fn drain_and_finish(
    transport: &mut dyn Transport,
    patience: &mut Patience,
    now: &dyn Fn() -> Instant,
    pause: &dyn Fn(),
) -> Result<(), TransportError> {
    loop {
        let stats = transport.stats();
        patience.note(stats.bytes_sent, now());
        if stats.queued_bytes == 0 || patience.expired(now()) {
            break;
        }
        pause();
    }
    transport.finish(patience.remaining(now()))
}

/// An adapter that was chosen but refused to create its session.
fn refused(port: Port, chosen: &Chosen, e: &dyn fmt::Display) -> RecordError {
    RecordError::NoAdapter {
        port,
        tried: vec![(chosen.adapter.clone(), e.to_string())],
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use rbs_core::media::{Bytes, ChunkKind, StreamDescriptor};
    use rbs_transport::{SendOutcome, TransportEvent, TransportStats};

    use super::*;

    /// A transport whose queue is full `full_per_send` times before each accepted
    /// chunk. Each refusal writes `written_per_refusal` bytes (the I/O thread working).
    struct Slow {
        full_per_send: u32,
        left: u32,
        written_per_refusal: u64,
        bytes: Cell<u64>,
        queued: Cell<u64>,
        finished_with: Option<Duration>,
    }

    impl Slow {
        fn new(full_per_send: u32, written_per_refusal: u64, queued: u64) -> Self {
            Self {
                full_per_send,
                left: full_per_send,
                written_per_refusal,
                bytes: Cell::new(0),
                queued: Cell::new(queued),
                finished_with: None,
            }
        }
    }

    impl Transport for Slow {
        fn start(&mut self, _: &[StreamDescriptor]) -> Result<(), TransportError> {
            Ok(())
        }
        fn send(&mut self, _: TransportItem<'_>) -> Result<SendOutcome, TransportError> {
            if self.left == 0 {
                self.left = self.full_per_send;
                return Ok(SendOutcome::Queued);
            }
            self.left -= 1;
            self.bytes.set(self.bytes.get() + self.written_per_refusal);
            Err(TransportError::QueueFull)
        }
        fn poll_events(&mut self, _: &mut Vec<TransportEvent>) {}
        #[allow(clippy::field_reassign_with_default)] // `TransportStats` is non-exhaustive.
        fn stats(&self) -> TransportStats {
            let mut stats = TransportStats::default();
            stats.bytes_sent = self.bytes.get();
            stats.queued_bytes = self.queued.get();
            stats
        }
        fn finish(&mut self, timeout: Duration) -> Result<(), TransportError> {
            self.finished_with = Some(timeout);
            Ok(())
        }
    }

    const TIMEOUT: Duration = Duration::from_secs(10);

    fn chunk() -> MuxChunk {
        MuxChunk::new(ChunkKind::Trailer, Bytes::new())
    }

    /// A fake clock: each pause advances it one second.
    struct Fake {
        now: Cell<Instant>,
    }

    impl Fake {
        fn new() -> Self {
            Self {
                now: Cell::new(Instant::now()),
            }
        }
        fn now(&self) -> Instant {
            self.now.get()
        }
        fn pause(&self) {
            self.now.set(self.now.get() + Duration::from_secs(1));
        }
    }

    #[test]
    fn a_slow_but_steady_write_outlasts_the_timeout() {
        let clock = Fake::new();
        let mut transport = Slow::new(3, 1, 0);
        let mut patience = Patience::new(TIMEOUT, clock.now(), 0);
        // 20 chunks x 3 full queues = 60 s of waiting in total, far past the timeout.
        for _ in 0..20 {
            let sent = send_chunk(
                &mut transport,
                &chunk(),
                &mut patience,
                &|| clock.now(),
                &|| clock.pause(),
            );
            assert!(sent.is_ok());
        }
    }

    #[test]
    fn a_queue_that_stops_draining_fails_after_the_timeout() {
        let clock = Fake::new();
        let start = clock.now();
        let mut transport = Slow::new(u32::MAX, 0, 0);
        let mut patience = Patience::new(TIMEOUT, start, 0);
        let sent = send_chunk(
            &mut transport,
            &chunk(),
            &mut patience,
            &|| clock.now(),
            &|| clock.pause(),
        );
        assert!(matches!(sent, Err(TransportError::QueueFull)));
        assert_eq!(clock.now() - start, TIMEOUT);
    }

    #[test]
    fn finish_waits_for_a_draining_queue_and_gives_up_on_a_stuck_one() {
        let clock = Fake::new();
        // Every `stats` call writes a byte; the queue empties after 30 calls.
        struct Draining(Slow);
        impl Transport for Draining {
            fn start(&mut self, s: &[StreamDescriptor]) -> Result<(), TransportError> {
                self.0.start(s)
            }
            fn send(&mut self, i: TransportItem<'_>) -> Result<SendOutcome, TransportError> {
                self.0.send(i)
            }
            fn poll_events(&mut self, o: &mut Vec<TransportEvent>) {
                self.0.poll_events(o);
            }
            fn stats(&self) -> TransportStats {
                self.0.bytes.set(self.0.bytes.get() + 1);
                self.0.queued.set(self.0.queued.get().saturating_sub(1));
                self.0.stats()
            }
            fn finish(&mut self, t: Duration) -> Result<(), TransportError> {
                self.0.finish(t)
            }
        }
        let mut draining = Draining(Slow::new(0, 0, 30));
        let mut patience = Patience::new(TIMEOUT, clock.now(), 0);
        let done = drain_and_finish(&mut draining, &mut patience, &|| clock.now(), &|| {
            clock.pause()
        });
        assert!(done.is_ok());
        assert_eq!(draining.0.queued.get(), 0);
        assert!(draining.0.finished_with.is_some());

        let mut stuck = Slow::new(0, 0, 5);
        let start = clock.now();
        let mut patience = Patience::new(TIMEOUT, start, 0);
        let _ = drain_and_finish(&mut stuck, &mut patience, &|| clock.now(), &|| {
            clock.pause()
        });
        assert_eq!(clock.now() - start, TIMEOUT);
        assert_eq!(stuck.finished_with, Some(Duration::ZERO));
    }
}
