# Spec: Ingest port (network stream receive)

- Status: Draft, 2026-12-20. Written with the first code of ADR-0275 (`rbs-ingest`, `rbs-ingest-test`), before any adapter.
- Owner crate(s): `rbs-ingest` (port, class Core), `rbs-ingest-test` (scripted fake, class Adapter). Adapter: `rbs-srt` (`IngestFactory` beside its `TransportFactory`, ADR-0275 decision 3).
- Related ADRs: [0275](../adr/0275-srt-input-source.md) (decisions 3, 6, 8, 9, 11 and 14), [0013](../adr/0013-zero-cost-when-unused.md), [0024](../adr/0024-node-restart-with-back-off.md), [0162](../adr/0162-extension-ready-registries-and-plugin-order.md)
- Related specs: [srt-source.md](srt-source.md) (the only user), [output-ports.md](output-ports.md) (the sending side and `Secret`), [backend-ports.md](backend-ports.md) (common shape of ports), [diagnostics-log.md](diagnostics-log.md)

## Purpose

Receive a live container stream from the network, in the studio process, on a thread the adapter owns. The port hands the owner (the SRT source worker) the container bytes, each piece stamped with the time the protocol released it on the master clock, plus the connection's state changes and counters. The owner demuxes, decodes and schedules; the port knows nothing about MPEG-TS, codecs or pictures.

A later protocol (RIST, a bonding protocol, a process-tier plugin) is a new adapter of this port, chosen by URL scheme, not a new source type (ADR-0275 decision 14).

## Scope

In scope: the factory and session traits, the configuration and its rules, the release timing, the state machine, the refusal and loss reasons, the counters, stopping, zero cost, the conformance checks, and the fake.

Out of scope: the SRT protocol itself (handshake, encryption, ACK and NAK, TSBPD, the listener's cookie and rate limits: `rbs-srt`, ADR-0275 decision 6), demuxing (`rbs-mpegts`), decoding, play-out timing (srt-source.md), where secrets are stored (the studio host, ADR-0275 decision 5), and the user-facing reasons (srt-source.md maps the port's reasons to wire reason ids).

The crate depends only on Core crates and `bytes` (principle P1): `rbs-core` (`Clock`, `Timestamp`, the capability model and registry) and `rbs-transport` (`Secret`, one secret type for every network port).

## Contract

All public enums and structs that may grow are `#[non_exhaustive]`; structs are built with their constructors (`IngestConfig::new` and `with_*`, `IngestChunk::new`, `IngestStats::default()`). No call panics across the port (rule 8).

```rust
// Capabilities (rbs_ingest::caps)
pub const SCHEMES: CapabilityKey;    // "ingest.schemes", Set: "srt"
pub const CONTAINER: CapabilityKey;  // "ingest.container", Set: "container.mpegts" (ContainerId::transport_input)
pub const SCHEME_SRT: &str;          // "srt"

pub trait IngestFactory: AdapterFactory {
    /// Validates the configuration; opens no socket, resolves no name, starts no thread.
    fn create(&self, config: IngestConfig) -> Result<Box<dyn IngestSession>, CreateError>;
}

pub trait IngestSession: Send {
    fn start(&mut self) -> Result<(), StartError>;          // spawns the I/O thread, returns at once
    fn take(&mut self, out: &mut Vec<IngestItem>) -> usize; // hot, never blocks, appends in order
    fn stats(&self) -> IngestStats;                         // cheap; about once a second
    fn stop(&mut self);                                     // bounded by STOP_BOUND; idempotent; Drop calls it
}

pub enum IngestMode { Caller, Listener }
pub enum KeyLength { Aes128 /* default */, Aes192, Aes256 }      // bits(), bytes(), from_bits()
pub trait Wake: Send + Sync { fn wake(&self); }                   // any Fn() + Send + Sync is one

pub struct IngestConfig {
    pub mode: IngestMode,
    pub host: String,                 // caller: host or IP; listener: local IP, "" = every interface
    pub port: u16,                    // 1..=65535
    pub latency: Duration,            // 20..=8000 ms, default 200
    pub stream_id: Option<Secret>,    // at most 512 bytes; empty = unset
    pub passphrase: Option<Secret>,   // 10..=79 bytes; empty = unset
    pub key_length: KeyLength,        // caller only
    pub clock: Arc<dyn Clock>,        // the master clock
    pub wake: Arc<dyn Wake>,          // the owner's doorbell
}
impl IngestConfig { fn new(mode, host, port, clock, wake) -> Self; fn with_latency(..); fn with_stream_id(..);
                    fn with_passphrase(..); fn with_key_length(..); fn validate(&self) -> Result<(), ConfigError>;
                    fn passphrase(&self) -> Option<&Secret>; fn stream_id(&self) -> Option<&Secret>; }

pub enum IngestItem { Chunk(IngestChunk), State(IngestState) }
pub struct IngestChunk { pub data: Bytes, pub release: Timestamp, pub after_gap: bool }
pub enum IngestState { Listening, Connecting, Connected, Lost(LossReason), Refused(RefusalReason) }
pub enum LossReason { PeerClosed, TimedOut, NetworkError }
pub enum RefusalReason { Unreachable, Passphrase, StreamId, Busy, PortInUse, BindFailed, Rejected { code: u32 } }
impl RefusalReason { pub const fn is_final(self) -> bool; }    // Passphrase, StreamId

pub struct IngestStats { pub rtt: Option<Duration>, pub packets_received: u64, pub packets_lost: u64,
    pub packets_retransmitted: u64, pub packets_dropped: u64, pub bytes_released: u64,
    pub bitrate_bps: Option<u64>, pub effective_latency: Option<Duration>, pub connections: u32 }

pub enum ConfigError { MissingHost, InvalidPort, LatencyOutOfRange, PassphraseLength, StreamIdTooLong }
pub enum CreateError { InvalidConfig(ConfigError), Unsupported { what: &'static str } }
pub enum StartError { AlreadyStarted, Spawn }

pub struct Backoff;                    // INITIAL 0.5 s, MAX 30 s, FORGIVE_AFTER 10 s; failed(), connected(now), lost(now)
pub const RELEASE_BATCH: Duration;     // 5 ms
pub const STOP_BOUND: Duration;        // 1.5 s
```

**Why the doorbell is a trait.** ADR-0275 decision 3 places the doorbell type in `rbs-core`, but `rbs-core` has none: the engine's `Doorbell` lives in `rbs-graph` (`runtime::queue`). The port therefore takes a `Wake` trait object, and the worker implements it over its own doorbell in three lines. This keeps the port free of `rbs-graph` and lets a test pass a closure. The behaviour is the one the ADR decides: one ring per batch, a timed park in the owner.

## Invariants

1. **Configuration.** Every factory calls `IngestConfig::validate` in `create` and refuses a breach with `CreateError::InvalidConfig`. The rules: a caller has a non-blank `host`; `port` is not 0; `latency` is 20 to 8000 ms; a passphrase is 10 to 79 bytes of UTF-8 (SRT counts bytes; for ASCII that is characters); a stream id is at most 512 bytes; an empty passphrase or stream id counts as unset. A listener's `host` is an IP literal or empty; a name is refused later as `Refused(BindFailed)`, since a listener never resolves names. An option the adapter cannot do is `CreateError::Unsupported`, naming the option and never its value.
2. **Zero cost (P13).** A factory's constructor and `probe` open nothing. `create` opens no socket, resolves no name and starts no thread. `start` spawns exactly one I/O thread, which owns exactly one UDP socket at a time; nothing else runs per session. An idle listener's I/O thread blocks in `recv` with a timeout of at most 1 s; a connected one wakes for the protocol's timers (10 ms for SRT's ACK) and for due releases. Nothing exists before `start` or after `stop`.
3. **Chunks.** A chunk is never empty and holds the payload bytes in stream order. Within one connection, `release` never decreases. A chunk after data that was lost for good (not received by its release time, or dropped by invariant 7) has `after_gap: true`, so the owner counts a damaged access unit instead of trusting continuity counters alone.
4. **Release timing.** `release` is the protocol's release time on the configured master clock: for SRT, the TSBPD time (the sender's timestamp, unwrapped across its 32-bit wrap, plus the effective latency, with SRT's drift tracking). A chunk is never handed out before its release time (`release <= clock.now()` when it is published). The I/O thread publishes due chunks in batches, at most once per `RELEASE_BATCH` (5 ms) for data, so a chunk is published no later than `RELEASE_BATCH` after its release time unless the thread is starved; it rings `wake` once per published batch and once per state change. The owner parks with a timed wait and wakes on the ring or at its own next due time.
5. **Connections.** Chunks appear only after a `Connected` and before the next `Lost` (or `stop`). Every `Connected` starts a new stream from a new sender or a new handshake: the owner resets its demuxer, decoders, clock map and queues. A caller never shows chunks of an earlier connection after the new `Connected`.
6. **States.** The I/O thread reports only changes, in this order:

   | Mode | From | To |
   | --- | --- | --- |
   | caller | start, `Lost`, transient `Refused` | `Connecting` |
   | caller | `Connecting` | `Connected`, `Refused(_)` |
   | caller | final `Refused` (`Passphrase`, `StreamId`) | nothing: the session stays idle until it is stopped and recreated with new settings |
   | listener | start | `Listening`, or `Refused(PortInUse \| BindFailed)` |
   | listener | `Refused(PortInUse \| BindFailed)` | `Listening` (bound again with back-off) or the same kind again |
   | listener | `Listening` or a handshake `Refused` | `Connected`, `Refused(_)` (still listening) |
   | both | `Connected` | `Lost(_)` |
   | listener | `Lost` | `Listening` |

   A caller retries a transient refusal and a loss with `Backoff` (ADR-0024's numbers: 0.5 s doubling to 30 s, never giving up, forgiven after 10 s connected; ADR-0275 decision 9) while the session runs; it reports `Connecting` when a new attempt starts and nothing while it waits. A listener never reports `Connecting` and never stops: it serves one sender at a time, refuses a second with `Busy` on the second sender's side (SRT 1407), refuses a caller with a wrong secret and keeps listening, and goes back to listening after a loss.
7. **Taking.** `take` never blocks: it takes one short, uncontended lock or reads a lock-free queue, moves every published item to the end of `out` in production order, and allocates only when `out` must grow (the owner reuses one `Vec`). The queue between the I/O thread and the owner is bounded in bytes by the adapter's receive buffer (at most 16 MiB for SRT, ADR-0275 decision 6 rule 7). When the owner falls behind, the oldest unpublished chunks are dropped and counted in `packets_dropped`, and the next chunk carries `after_gap`. State changes are never dropped.
8. **Stopping.** `stop` ends the I/O thread, closes the socket (a listener's port is free again when `stop` returns) and drops every queued item; it returns within `STOP_BOUND` (1.5 s: an idle listener's 1 s receive timeout plus a margin), and an adapter should return within 50 ms by waking its own receive (for example a datagram to its own socket). A caller's name resolution never delays `stop`: a resolve still running is left to finish on its own thread, which then exits without opening a socket or publishing anything (as an output's detach rule). `stop` is idempotent and `Drop` calls it. A `wake` call racing `stop` may still arrive afterwards; owners treat a ring as a hint, never as a promise of items.
9. **Untrusted input.** The sender, and for a listener anyone who reaches the port, is untrusted. The adapter bounds memory before allocating (receive buffer sized from latency times 40 Mbit/s, capped at 16 MiB), checks every length, ignores datagrams from any other address once connected, and never panics on any bytes; its protocol rules are ADR-0275 decision 6. The port surfaces only typed states and counters, never a peer's bytes outside chunks.
10. **Secrets and addresses.** `IngestConfig`'s `Debug` shows neither the host, the port, the stream id nor the passphrase (`<hidden>`, `<set>`). No error, state, counter or log line of the port or an adapter carries an address, a port, a stream id or a passphrase (rule 20); `CreateError::Unsupported` names an option, never a value. The owner registers the secret values with `rbs_crash::add_secret` while the session runs (ADR-0275 decision 5).
11. **Clock.** Every time the session reads or reports (release times, timers, back-off, the bit-rate window) comes from `config.clock`. Adapters keep the protocol state machine apart from I/O (sans-IO, driven by `(now, datagram)` calls) so it is tested on a `TestClock` with no real timing (ADR-0032).
12. **Counters.** `stats` is cheap (atomics or one short lock) and the owner reads it about once a second for the status line, never per chunk. `packets_lost` counts each gap once whether or not a retransmission filled it; `packets_dropped` counts packets never delivered (too late, or invariant 7); `bitrate_bps` is the received payload rate over the last second while connected; `effective_latency` is the larger of the two peers' latencies, while connected (ADR-0275 decision 6 rule 8); `connections` counts `Connected` states since `start`.
13. **Failure.** A failure inside the I/O thread (a socket error, an internal fault caught at the thread's top) is reported as `Lost(NetworkError)` when connected, or as a transient refusal otherwise, and the session behaves as after a loss. A session never ends by itself: only `stop` ends it, so the owner decides when to give up (it never does while the source is Active).

## Errors and refusal reasons

`CreateError` and `StartError` are the only `Result` errors; network failures are states, because `start` does no network work. srt-source.md maps the reasons to the user-facing reason ids of ADR-0275 decision 9:

| Port state | Final for a caller | SRT cause | Source reason |
| --- | --- | --- | --- |
| `Listening` | | bound, no caller | `srt_waiting` |
| `Refused(Unreachable)` | no | name does not resolve, network unreachable, no answer to the handshake | `srt_unreachable` |
| `Refused(Passphrase)` | yes | `REJ_BADSECRET`, `REJ_UNSECURE`, key material failing its RFC 3394 integrity check | `srt_rejected_passphrase` |
| `Refused(StreamId)` | yes | 1401 (unauthorized), 1403 (forbidden), a listener's own stream id mismatch | `srt_rejected_stream_id` |
| `Refused(Busy)` | no | 1407 (conflict), 1402 (overloaded), `REJ_BACKLOG` | `srt_busy` |
| `Refused(PortInUse)` | no | bind: address in use | `srt_port_in_use` |
| `Refused(BindFailed)` | no | bind: address not available or not allowed, or a host name given to a listener | `srt_unreachable` |
| `Refused(Rejected { code })` | no | any other reject code (version, congestion control, unsupported option) | `srt_unreachable`, code in the diagnostics count |
| `Lost(PeerClosed \| TimedOut \| NetworkError)` | | shutdown, 5 s without a packet, socket error | `srt_waiting` (listener) or `srt_unreachable` while reconnecting (caller) |

A listener reports a refused caller on its own side (`Refused(Passphrase)` for a caller with the wrong passphrase, `Refused(StreamId)` for a wrong stream id), so the user sees why a sender cannot get in; it keeps listening either way.

## Performance requirements

- **Hot paths.** The adapter's receive loop and decrypt and `take` are on the SRT receive hot-path row (ADR-0275 decision 12): receive and decrypt cost per packet is measured before merge. `take` takes at most one uncontended lock per call and allocates only when `out` grows.
- **Wake-ups.** At most about 200 data wake-ups of the owner per second per session (one per `RELEASE_BATCH`), whatever the packet rate.
- **Memory.** Bounded by invariant 7 and the receive buffer, at most 16 MiB per session plus the owner's queues.

## Conformance tests

`rbs_ingest::conformance` (feature `conformance`, for adapters' dev-dependencies) has `ItemChecker`: fed every taken item with the master time it was taken at, it reports the first broken invariant (3: empty chunk or release going backwards; 4: a chunk before its release time; 5: a chunk outside a connection; 6: a state change the table does not allow). Adapter suites run every item stream through it.

What an adapter's own suite covers, with a loopback pair on a `TestClock` and no real network timing:

- `create` validates (every `ConfigError`), opens nothing and starts no thread; `start` twice is `AlreadyStarted`.
- Release timing: chunks come out at their TSBPD time, never early, in batches no more often than `RELEASE_BATCH`, one ring per batch; the 32-bit timestamp wrap is crossed once.
- Loss: a packet lost and retransmitted in time leaves no gap; one lost past its release time gives `after_gap` on the next chunk and counts in `packets_lost` and `packets_dropped`.
- An owner that does not take: the queue stays within its byte bound, the oldest chunks are dropped and counted, state changes survive.
- States: caller back-off with a scripted unreachable peer (delays 0.5, 1, 2 s, forgiven after 10 s connected); final refusals stop retrying; a listener refuses a second caller (1407) and keeps serving the first; a listener with a passphrase refuses an unencrypted caller, and keeps listening.
- Stop: returns within the bound with an idle listener; a listener's port can be bound again at once afterwards; a caller blocked in name resolution (a scripted resolver that never returns) does not delay `stop`, and its thread publishes nothing afterwards.
- `Debug` of the configuration and every error and state carry no address, port or secret.

Live interop with `ffmpeg` and `srt-live-transmit` stays in ignored tests run by hand (`slow_*`, ADR-0275 Consequences).

**The fake** (`rbs-ingest-test`). `FakeIngest` is an `IngestFactory` with no network and no thread, declaring `ingest.schemes = [srt]` and `ingest.container = [container.mpegts]`. The test keeps a `FakeIngestControl` and scripts state changes and chunks with release times (`state`, `chunk`, `chunk_after_gap`, `stream`, which cuts bytes into 1316-byte SRT payloads at a fixed step). A scripted item is published when the session's clock reaches its release time and every item scripted before it is published; `pump` publishes and rings `wake` once, as the I/O thread does per batch, and `take` publishes what is due too. It keeps invariants 3 to 8: nothing before `start` or after `stop`, never a chunk early, `stop` drops the script and the queue. Tests read the configurations passed to `create` (`configs`), make the next `create` or `start` fail, set the counters, and count starts, stops, rings and items not yet taken. The fake's own tests run its streams through `ItemChecker`.

## Implementation status

- `rbs-ingest`: the traits, configuration and validation, states and reasons, counters, `Backoff`, `RELEASE_BATCH`, `STOP_BOUND` and the conformance `ItemChecker`, with unit tests (2026-12-20, ADR-0275 package A1).
- `rbs-ingest-test`: the scripted fake with its tests (same change).
- `rbs-srt` receiver: not started here (ADR-0275 package for the receiver).
