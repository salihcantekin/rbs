# Spec: Output ports (encode, mux, transport)

- Status: Draft
- Owner crate(s): `rbs-codec`, `rbs-mux`, `rbs-transport`
- Related ADRs: [0003](../adr/0003-ports-and-adapters.md), [0007](../adr/0007-ffmpeg-as-optional-adapter.md), [0013](../adr/0013-zero-cost-when-unused.md), [0019](../adr/0019-encode-mux-transport-ports.md)
- Builds on: [backend ports](backend-ports.md) (common factory shape, registry), [media types](media-types.md) (`rbs_core::media`: `CodecId`, `VideoFormat`, `AudioFormat`, `MemoryKind`, `VideoFrame`, `AudioBlock`, `EncodedPacket`, `StreamDescriptor`, `Bytes`; `rbs_core::timing`: `FrameRate`, `Timebase`)

## Purpose

The contracts every encoder, muxer and transport adapter implements, so that recording and streaming backends (FFmpeg, NVENC, x264, MPEG-TS, fMP4, RTMP, SRT, files, ...) can be added, replaced or removed without engine changes.

## Scope

In scope: encoder, muxer and transport traits; their configuration, capability keys, errors, threading rules and conformance suites.

Out of scope: the shared media types (packets, stream descriptors, frames, audio blocks, and the container types `ContainerId`, `StreamIndex`, `MuxChunk`; see [media types](media-types.md#containers-rbs_coremediacontainer)), GPU frame export (see the GPU compositor spec), output graph nodes and the output builder (media graph spec), decoders.

## Output chain

```
 video frame ──> VideoEncoder ──┐                         ┌─> Transport (input = packets)          e.g. RTMP
                                ├─ EncodedPacket (shared) ┤
 audio block ──> AudioEncoder ──┘                         └─> Muxer ──> MuxChunk ──> Transport (input = container.X)  e.g. file, SRT
```

- One encoder feeds any number of outputs. Packets are cloned by reference count, never by copying payload bytes, as long as the consumer takes the encoder's bitstream format.
- Bitstream conversion: containers and protocols disagree on framing (FLV, fMP4 and Matroska carry length-prefixed H.264/HEVC with parameter sets in extradata; MPEG-TS carries Annex B with parameter sets repeated before each IDR). The muxer or packet transport that needs a different framing converts it; this is one counted copy per packet for that output only, measured like any other hot-path work. When a second fMP4, MOV or Matroska output shares an encoder, the encoder attaches `EncodedPacket`'s packet share. The first of those muxers converts into a fresh buffer of [`annexb_sample_capacity`](#rbs-media-format-format-helpers), stores it there as `Bytes` and keeps that `Bytes` as its own sample. The next muxer with the same parameter-set key clones it and does not scan the Annex B again (ADR-0143 R3, F-02). Neither copies the sample until it writes its fragment or cluster, so each output copies a shared sample once. A fragment or cluster may hold both kinds of sample when sharing starts or stops in it; they are written in packet order. FLV keeps parameter sets, so it does not use this sample. One output does not attach the slot and keeps writing into its reused buffer. A second scan or a second copy of the same packet is not the steady path. Conversion code is shared through the `rbs-media-format` helper crate (depends only on `rbs-core`, see [below](#rbs-media-format-format-helpers); see the layer table in the [overview](../architecture/overview.md#layers)). The output builder prefers the encoder bitstream format that most of its consumers take.
- A transport declares its input in `transport.input`. The output builder inserts a muxer for the requested container only when the transport asks for one.
- Streams of one output are numbered `0..n` in the order of the `streams` slice given to the muxer or transport (`StreamIndex`).

## Common rules

These extend the [backend ports](backend-ports.md) rules.

- Every factory implements `rbs_core::registry::AdapterFactory`. `probe` is fast, never panics, creates no threads and opens no device sessions beyond what is needed to answer and is closed before returning.
- `create` may allocate and open devices; it must not start threads or network connections that `Drop` does not stop. Transports start network work only in `start`.
- Session objects (`VideoEncoder`, `AudioEncoder`, `Muxer`, `Transport`) are `Send` and are driven by one thread at a time.
- No method may panic across the port boundary. Errors are typed and carry `is_recoverable()`.
- Unsupported runtime changes return an `Unsupported` error; they never silently do nothing.
- Calls marked **hot** in the trait docs run per frame, block, packet or chunk ([hot paths](../architecture/hot-paths.md)): no blocking I/O, no unbounded work, no contended locks. Allocation: at most one payload allocation per produced packet or chunk (the `Bytes` header, see [media types](media-types.md#packets-rbs_coremediapacket); pooled buffers via `Bytes::from_owner`), and none otherwise once the caller's output `Vec` and the adapter's working buffers have reached their steady-state size.
- Who drives sessions: an encoder worker owns each encoder session (one encoder may feed several outputs); an output worker owns the muxer and transport sessions of one Active output. Both call the hot methods as data arrives. The output worker calls `poll_events` after each batch of sends and at least once per second while the output is Active. Installed and Standby outputs have no sessions, so nothing polls them (P13).
- Installed adapters (registered, not used by any output) cost only their probe at start-up (P13).

## `rbs-codec`

### Configuration

All configuration and outcome types are `#[non_exhaustive]` and are built with constructors and `with_*` methods (for example `VideoEncoderConfig::new(codec, format, frame_rate, memory, rate_control).with_max_b_frames(2)`), so fields can be added in minor versions. The field lists below show the current content.

```rust
pub struct VideoEncoderConfig {
    pub codec: CodecId,                 // h264, hevc, av1, ...
    pub format: VideoFormat,            // size, input pixel format (nv12, p010, i420), colour to signal
    pub frame_rate: FrameRate,
    pub memory: MemoryKind,             // input memory: system, gpu, d3d11, vulkan, ...
    pub device: Option<GpuDeviceId>,    // GPU of the input frames; required for native kinds (ADR-0147)
    pub rate_control: RateControl,
    pub keyframe_interval: KeyframeInterval,
    pub max_b_frames: u32,              // 0 for lowest latency
    pub profile: Option<String>,        // codec profile name, e.g. "high", "main10"
    pub tuning: EncoderTuning,          // { preset: Quality | Balanced | Speed, low_latency: bool }
    pub adapter_options: Vec<(String, String)>, // opaque, adapter-specific; never read by the engine
}

pub enum RateControl {
    Cbr { bitrate_bps: u64 },
    CbrPadded { bitrate_bps: u64 },     // CBR with filler data up to the full bitrate
    Vbr { target_bps: u64, max_bps: u64 },
    ConstantQuality { level: u8 },      // 0 (best) ..= 51 (worst), mapped by the adapter to CQP/CRF/CQ
}

pub enum KeyframeInterval { Frames(u32), Duration(Duration) }

pub struct AudioEncoderConfig {
    pub codec: CodecId,                 // aac, opus, ...
    pub format: AudioFormat,            // sample rate and channel layout
    pub bitrate_bps: u64,
    pub adapter_options: Vec<(String, String)>,
}
```

`CbrPadded` is CBR with filler data (H.264/HEVC filler NAL units) whenever the picture needs fewer bits than the target, so the stream carries the full bitrate every second (some ingest servers and players expect it; recordings of static content otherwise come out far below the target). It is a rate-control mode of its own, `cbr_padded` in `codec.video.rate_control`, rather than a flag on the configuration: an adapter that predates it refuses it as it refuses any mode it does not know, instead of ignoring a new field and encoding unpadded CBR (a new `non_exhaustive` field is a minor change that old adapters would silently ignore). An adapter takes it only when it lists `cbr_padded`; every other adapter refuses it with `CreateError::Unsupported`. Padding is part of the mode: a `Bitrate` change keeps it (`CbrPadded` to `CbrPadded`, the padded rate follows), and a change between `Cbr` and `CbrPadded` is a change of mode.

### Traits

```rust
pub trait VideoEncoderFactory: AdapterFactory {
    fn create(&self, config: &VideoEncoderConfig) -> Result<Box<dyn VideoEncoder>, CreateError>;
}

pub trait VideoEncoder: Send {
    /// Codec parameters and extradata. Valid from `create` on and fixed for the
    /// session: no `EncoderChange` alters it. A change of codec, size, profile or
    /// extradata means a new encoder session and a new output chain (muxer and
    /// transport restart with new headers).
    fn stream(&self) -> &StreamDescriptor;
    /// hot. Submit one frame. Never blocks longer than one frame interval.
    fn submit(&mut self, frame: &VideoFrame) -> Result<(), EncodeError>;
    /// hot. Move packets produced so far to `out`.
    fn drain(&mut self, out: &mut Vec<EncodedPacket>) -> Result<(), EncodeError>;
    /// Apply a runtime change. Not hot, but must not block the caller for long.
    fn reconfigure(&mut self, change: &EncoderChange) -> Result<(), EncodeError>;
    /// Finish: encode all pending frames and move the remaining packets to `out`.
    /// Waits only for frames already submitted; with nothing pending it returns at
    /// once, and a second flush emits nothing (the encoder node flushes on its final
    /// tick and again in `release`, ADR-0043).
    fn flush(&mut self, out: &mut Vec<EncodedPacket>) -> Result<(), EncodeError>;
    /// Input frames kept after `submit` returns while running steadily (look-ahead,
    /// reordering, frames the hardware still reads), drained once per tick. A native
    /// exporter sizes its ring from it (ADR-0147 decision 4). Provided method:
    /// `DEFAULT_FRAMES_HELD` (4); an adapter that copies its input may return 0.
    fn max_frames_held(&self) -> usize { DEFAULT_FRAMES_HELD }
}

pub enum EncoderChange {
    Bitrate(RateControl),
    RequestKeyframe,
}

pub trait AudioEncoderFactory: AdapterFactory {
    fn create(&self, config: &AudioEncoderConfig) -> Result<Box<dyn AudioEncoder>, CreateError>;
}

pub trait AudioEncoder: Send {
    fn stream(&self) -> &StreamDescriptor;
    /// Samples per channel the codec consumes per packet (1024 for AAC-LC, 960 for Opus at 20 ms).
    fn frame_size(&self) -> u32;
    /// hot. Submit any number of samples; the adapter buffers to its frame size.
    fn submit(&mut self, block: &AudioBlock<'_>) -> Result<(), EncodeError>;
    /// hot.
    fn drain(&mut self, out: &mut Vec<EncodedPacket>) -> Result<(), EncodeError>;
    fn reconfigure(&mut self, change: &EncoderChange) -> Result<(), EncodeError>;
    fn flush(&mut self, out: &mut Vec<EncodedPacket>) -> Result<(), EncodeError>;
}
```

### Invariants (checked by the conformance suite)

1. `stream()` matches the config: codec, video format and frame rate, or audio format; extradata is present for codecs that need it (H.264 and HEVC unless the bitstream is Annex B with in-band parameter sets, AAC unless ADTS, Opus).
2. The first video packet is a keyframe. A keyframe appears at least once per `keyframe_interval`.
3. Packet `pts` values are the input timestamps (no invented times): every video packet's `pts` equals the timestamp of one submitted frame, and each submitted frame yields exactly one packet by the end of `flush`, unless the adapter counts it as dropped (an encoder may drop a frame under rate control; adapters that can drop say so in their section and count drops in their metrics). A drop never takes a pending keyframe with it: if the dropped frame was to be a keyframe (first frame, `RequestKeyframe`), the next submitted frame is.
4. `dts` is non-decreasing across packets and `dts <= pts`.
5. After `RequestKeyframe`, a keyframe is produced within `max_b_frames + 1` frames, or the call returned `Unsupported`.
6. `Bitrate` changes either succeed or return `Unsupported`; the adapter declares which in `codec.reconfigure`.
7. Frames whose format, size or memory kind differs from the config are refused with `EncodeError::InvalidInput`, not encoded wrongly.
8. Audio packets' `pts` advance by exactly `frame_size` samples (converted to master-clock time with `SampleRate::duration_of` from the timeline origin) and start at the first submitted block's timestamp. The adapter keeps its own sample-count timeline: a block whose timestamp differs from the expected continuation by less than one codec frame is treated as continuous (drift is the audio graph's job, ADR-0004); a larger gap or overlap is a discontinuity, and the adapter pads the partial frame with silence, emits it, and restarts the timeline at the new block's timestamp, or at the end of the previous timeline's last packet if that is later (encoder delay can push a drained tail past the new block; invariant 4 holds across timelines). The continuity check of later blocks still uses the new block's timestamp.
9. A rate-control mode the adapter does not list in `codec.video.rate_control` is refused at `create` with `Unsupported` (checked for `cbr_padded`, the mode added after the first adapters). A `Bitrate` change between `Cbr` and `CbrPadded` (either way) is refused with `Unsupported`. The suite checks that padding is accepted, kept and refused correctly, not the padded bitrate itself, which needs a real encoder and enough frames: each adapter that lists `cbr_padded` has a hardware test that a still picture reaches at least 90 % of the target with filler NAL units, and plain CBR has none.

### Capability keys

| Key | Value | Meaning |
| --- | --- | --- |
| `adapter.hardware` | Flag | Hardware-backed (from `rbs-core`) |
| `codec.video.encode` | Set | Video codecs: `h264`, `hevc`, `av1`, `vp9` |
| `codec.audio.encode` | Set | Audio codecs: `aac`, `opus` |
| `codec.video.profiles` | Set | `<codec>.<profile>`, e.g. `h264.high`, `hevc.main10`, `av1.main` |
| `codec.video.bit_depth` | Set | `8`, `10` |
| `codec.video.width` / `codec.video.height` | IntRange | Supported sizes |
| `codec.video.fps.max` | Int | Highest frame rate at the largest size |
| `codec.video.rate_control` | Set | `cbr`, `cbr_padded`, `vbr`, `constant_quality` |
| `codec.video.b_frames.max` | Int | 0 when not supported; a bound every listed codec honours (not above any per-codec key) |
| `codec.video.b_frames.max.<codec>` | Int | Optional, per listed codec (`rbs_codec::caps::video_b_frames_max_for`): most B-frames a session of that codec uses; readers take it first, then the key above, then 0 (`caps::b_frames_max`; ADR-0219). The conformance suite fails a key for an unlisted codec or an old key above it |
| `codec.reconfigure` | Set | Runtime changes honoured: `bitrate`, `keyframe` |
| `codec.sessions.max` | Int | Concurrent sessions; absent means unlimited |
| `input.memory` | Set | `MemoryKind` names: `system`, `gpu`, `d3d11`, `d3d12`, `vulkan`, `metal`, `dmabuf` |
| `input.pixel_format` | Set | `PixelFormat` names: `nv12`, `p010`, `i420`, ... |
| `codec.audio.sample_rates` | Set | e.g. `44100`, `48000` |
| `codec.audio.channels.max` | Int | |

Native input memory (`metal`, `d3d11`, `d3d12`, `vulkan`, `dmabuf`): the encoder receives native frames exported by `rbs-gpu` ([ADR-0025](../adr/0025-encoder-surface-export.md); `metal` is a `NativeSurface::IoSurface` with `SurfaceSync::Ready`, NV12 `'420v'` or P010 `'x420'`). Encoder adapters read the handle from the payload and do not depend on `rbs-gpu`. They keep the frame (and with it the lease) until the encoder API has finished reading the surface, then drop it; holding frames longer starves the exporter's fixed ring, which then drops frames. The frames are built with `VideoFrame::exported`, so holders other than the encoder may keep them alive, but only the encoder reads the pixels ([ADR-0147](../adr/0147-native-encoder-input.md) decision 2). A native config names the render GPU in `device` (`GpuDeviceId`); an adapter that cannot open that device refuses with `CreateError::Unsupported`, and the composition root then builds the chain with `system` memory (decision 1). Native kinds name surface shapes, not vendors (`metal` IOSurface, `d3d12` shared texture, `d3d12_buffer` shared linear buffer, later `vulkan`). `d3d12_buffer` frames are `NativeSurface::D3dSharedBuffer` with `SurfaceSync::TimelineFence`; the adapter waits for the fence value on the GPU before its encoder reads.

[Platform and software encoders](output-ports/platform-encoders.md) describes the VideoToolbox, AudioToolbox, Media Foundation AAC, Opus and FFmpeg AAC encoders.

[Hardware encoders](output-ports/hardware-encoders.md) describes hardware encoder sessions and the NVENC, QSV, AMF and VA-API encoders.

## `rbs-mux`

```rust
pub struct MuxerConfig {
    pub container: ContainerId,        // mp4.fragmented, matroska, mpegts, flv, wav, flac, mov
    pub streams: Vec<StreamDescriptor>,
    pub fragment_duration: Option<Duration>, // fMP4 fragment / Matroska cluster target
}

pub trait MuxerFactory: AdapterFactory {
    fn create(&self, config: &MuxerConfig) -> Result<Box<dyn Muxer>, CreateError>;
}

pub trait Muxer: Send {
    /// Write the container header.
    fn begin(&mut self, out: &mut Vec<MuxChunk>) -> Result<(), MuxError>;
    /// hot. Add one packet of stream `stream`.
    fn write(&mut self, stream: StreamIndex, packet: &EncodedPacket, out: &mut Vec<MuxChunk>) -> Result<(), MuxError>;
    /// Write pending data and the trailer, plus patches for seekable sinks.
    fn finish(&mut self, out: &mut Vec<MuxChunk>) -> Result<(), MuxError>;
}

// From rbs_core::media (media types spec):
// MuxChunk { kind: ChunkKind, data: Bytes }
// ChunkKind::{Header, Media { keyframe, timestamp }, Trailer, Patch { offset }}
```

Invariants:

1. `begin` emits one or more `Header` chunks and nothing else; no `Header` follows a `Media` chunk; `finish` emits held-back `Media`, then `Trailer` and `Patch` chunks only.
2. Interleaving: a muxer may buffer to interleave streams, but media with dts `t` is emitted by the time a packet with dts `t + max_buffered` is written (`max_buffered` is `fragment_duration`, or 1 s when unset). The suite checks the observable consequence: the newest `Media` chunk never starts more than `2 x max_buffered` plus one packet interval before the packet being written. A stream that falls behind the others by more than that (an encoder that stalled) is not an error: its packets are written with their own timestamps.
3. A `Media` chunk with `keyframe = true` starts at a point where a reader can begin decoding every stream of the output (fMP4 fragment start, TS packet with random access indicator, FLV video keyframe tag; in an audio-only output, any chunk boundary).
4. The byte stream of `Header` + `Media` chunks alone is a valid, playable file when the muxer declares `mux.live`. Muxers for fragmented MP4, Matroska, MPEG-TS and FLV must declare it (ADR-0019), so recordings survive a crash.
5. Packets of codecs the container does not support are refused at `create` with `CreateError::Unsupported`.
6. A non-monotonic `dts` within a stream returns `MuxError::NonMonotonic` (recoverable: the packet is dropped).

Capability keys: `mux.container` (Set of `ContainerId`), `mux.codecs` (Set of `<container>.<codec>`, `container` from `ContainerId::as_str` and `codec` from `CodecId::as_str`, for example `matroska.h264`, `wav.pcm` or `flac.flac`; a bare codec name is still read as that codec), `mux.live` (Flag: playable without trailer), `mux.patches` (Flag: emits patch chunks). `mux.audio_streams` (Int, ADR-0170 decision 7): audio streams one file carries; a muxer that does not declare it takes one (`caps::audio_streams`). Matroska, fragmented MP4 and MOV declare 6; FLAC, WAV, FLV and MPEG-TS do not. Native FLAC declares `mux.live` and not `mux.patches`: the header stores an unknown length, so a crash keeps every frame already written. Fragmented MP4 declares both. On a clean `finish` it patches the movie and track durations (`mvhd` and `tkhd`, timescale 1000) over the zeros written in the header. A recording keeps only each track's latest presentation end for that, updated while a fragment is emitted, and the patch itself is a few bytes at the end. A sink that cannot seek ignores the patches. A crash never applies them, so those fields stay 0 and the file stays playable with an unknown length. The media-header duration (`mdhd`) stays 0: a 32-bit field at 90 kHz overflows past about 13 hours, and the fragments already carry each sample's duration.

[Muxer and transport adapters](output-ports/mux-and-transport-adapters.md) describes the fragmented MP4 and MOV muxer, the file, RTMP and SRT transports.

## `rbs-transport`

```rust
pub struct TransportConfig {
    pub url: String,                    // rtmp://..., srt://..., file:///...
    pub secret: Option<Secret>,         // stream key or passphrase; redacted in Debug and logs
    pub input: TransportInput,          // what this session will receive
    pub queue: QueueLimits,             // max bytes and max duration buffered
    pub reconnect: ReconnectPolicy,     // off, or back-off parameters
    pub adapter_options: Vec<(String, String)>,
}

pub enum TransportInput { Packets, Container(ContainerId) }

pub trait TransportFactory: AdapterFactory {
    fn create(&self, config: &TransportConfig) -> Result<Box<dyn Transport>, CreateError>;
}

pub trait Transport: Send {
    /// Begin delivery: open the file or start connecting in the background.
    /// Returns without waiting for the network.
    fn start(&mut self, streams: &[StreamDescriptor]) -> Result<(), TransportError>;
    /// hot. Queue one item. Never blocks. When the queue is full the adapter
    /// applies the drop policy and reports what it dropped.
    fn send(&mut self, item: TransportItem<'_>) -> Result<SendOutcome, TransportError>;
    /// Move pending events (connected, reconnecting, stats, errors) to `out`.
    fn poll_events(&mut self, out: &mut Vec<TransportEvent>);
    /// Current counters; a cheap snapshot that never waits on the I/O side.
    fn stats(&self) -> TransportStats;
    /// Deliver what is queued, close cleanly, and stop owned threads.
    /// May block up to `timeout`; never called from a hot path.
    fn finish(&mut self, timeout: Duration) -> Result<(), TransportError>;
}

pub enum TransportItem<'a> {
    Packet { stream: StreamIndex, packet: &'a EncodedPacket },
    Chunk(&'a MuxChunk),
}

pub enum SendOutcome {
    Queued,                                            // queued, nothing dropped
    QueuedAfterDrops { dropped: u32, reason: DropReason }, // queued after dropping older items
    Dropped { reason: DropReason },                    // this item was not queued
}

pub enum TransportEvent {
    Connected,
    Reconnecting { attempt: u32 },
    Disconnected { error: TransportError },
    KeyframeRequested,                                 // peer feedback (PLI/FIR, new viewer)
    BitrateHint { bps: u64 },                          // congestion control suggestion
    Dropped { items: u32, reason: DropReason },        // once per burst
}
```

Threading: `send` runs on the output worker; delivery runs on a thread or runtime the session owns (started in `start`, stopped in `finish` or `Drop`). The recommended shape, which every adapter must match in behaviour:

- A **staging queue** owned by the producer side (the session object, touched only in `send`, `poll_events` and `finish`) holds queued items as shared `Bytes` plus metadata (size, timestamp, keyframe, GOP number). All drop decisions are made here, so dropping "the oldest" items needs no synchronisation.
- A short bounded **single-producer single-consumer hand-off** (a few items, at most about 100 ms of media) carries items from staging to the I/O side. Items in the hand-off are committed and are no longer dropped by the producer.
- `send` and `poll_events` move items from staging into the hand-off while it has room and a connection takes them (network transports: the I/O side sets a `linked` flag while a connection is up, before it reports `Connected`). While connecting or reconnecting, items stay staged, where the drop policy keeps the newest GOPs within the limits. The byte and duration limits apply to staging plus hand-off, so `QueueLimits` bounds memory even when the I/O side is stalled; while not linked, committed items do not count for the duration limit (they cannot hold back newer media: see the next point).
- At the start of every connection the I/O side discards committed media older than the duration limit relative to the newest media `send` took (the producer publishes that time through an atomic before the item can reach the hand-off), then starts at a keyframe. So a destination that comes up late, or comes back, gets recent media and never a GOP that waited for it (seen on the Mac: 5 frames from time 0, then a jump of 8 s). The I/O side reports progress (bytes sent, connection state) through atomics only (P6).
- Transports that never drop (files) make no drop decisions, so they may skip staging: the whole queue is the hand-off, bounded by `QueueLimits` and the hand-off size, and a full queue returns `QueueFull`.

Drop policy for network transports, when a queue limit is reached:

1. Video, packet input: drop whole GOPs from the oldest, keyframe included, while a later keyframe is staged. When only the current GOP is staged, drop its non-keyframes and refuse the rest of that GOP (`SendOutcome::Dropped`) until the next keyframe arrives. The stream therefore never continues from a missing reference picture. When a GOP is cut the transport also emits `KeyframeRequested`, so the encoder can shorten the gap.
   If the limits still fail after the old GOPs went, the audio older than the first video kept goes too before the current GOP is cut: it only holds the queue's front back in time.
2. Audio, packet input: dropped oldest first, only when dropping video did not free enough.
3. Container input (chunks): a transport never parses the container. It applies rule 1 at chunk granularity, using the `keyframe` flag of `Media` chunks as the GOP boundary (`keyframe` means an entry point for every stream of the output, [media types](media-types.md#containers-rbs_coremediacontainer)). Audio interleaved in the dropped chunks goes with them.
4. Headers (`ChunkKind::Header`, codec configuration) are never dropped.
5. Each drop is counted in `TransportStats::items_dropped` and reported once per burst as `TransportEvent::Dropped`.

Transports that must not drop (files) return the recoverable `TransportError::QueueFull` when their queue is full; nothing was queued, and the output worker keeps the item in its own bounded buffer and retries. If that buffer also overflows, the recording is stopped with a reported error rather than written with holes. File I/O never runs on the calling thread.

Feedback (ADR-0139 decision 8, ADR-0047 decision 6, ADR-0127 decision 4): `KeyframeRequested` and `BitrateHint` reach the encoder **only for an output that owns its encoder chain** (no other output shares it); the studio builds such an output with `OutputNode::with_encoder_feedback` and its encoder with `with_keyframe_requests` / `with_bitrate_changes`. A keyframe request is forwarded as `EncoderChange::RequestKeyframe` at most once per second (by tick time). A bitrate hint goes through the output's `BitrateLimiter` (between a floor and a maximum, at most one change per 500 ms, down in one step, up by at most 10 % per step) and is applied as `EncoderChange::Bitrate` with the configured rate control mode (constant quality never changes). An output whose encoder feeds several outputs never forwards either: it only counts the events (`keyframe_requests`, `bitrate_hints`), and the output builder gives an adaptive output its own encoder.

Invariants:

1. `send` before `start` returns `TransportError::NotStarted`; an item of the wrong kind for `input` returns `TransportError::InvalidInput`.
2. `send` returns in bounded time regardless of network or disk state (checked by the suite against a destination that accepts nothing).
3. Byte-exact delivery for container input: a loopback destination receives exactly the `Header` and `Media` bytes in order (and applies `Patch` chunks when seekable).
4. After `finish` or `Drop`, no thread, socket or file handle owned by the session is left. One exception: a thread blocked inside an OS call that cannot be interrupted (a write to a hung network drive or a stalled pipe) is detached when the `finish` timeout or the `Drop` grace period runs out, so the caller is never blocked; it releases its handles as soon as that call returns. `finish(timeout)` never blocks longer than `timeout`.
5. Reconnect: with a policy set, a lost connection produces `Reconnecting` and, after recovery, resumes at the next keyframe with headers resent. Packet transports rebuild their headers from the stream descriptors given to `start`; container transports keep the `Header` chunks they received, resend them first, and resume at the next `Media` chunk marked `keyframe`, discarding staged chunks before it.
6. The secret never appears in `Debug` output, events or errors, including in failure and stall paths.
7. After a drop, delivered video resumes at a keyframe and headers are intact (checked by adapter tests that can read the destination; see Conformance tests).

Capability keys: `transport.schemes` (Set: `rtmp`, `rtmps`, `srt`, `file`, ...), `transport.input` (Set: `packets`, `container.mpegts`, ...), `transport.codecs` (Set, for `packets` input), `transport.reconnect` (Flag), `transport.bandwidth_estimate` (Flag), `transport.seekable` (Flag: applies patch chunks).

## `rbs-media-format` (format helpers)

Pure functions and immutable set-up values shared by muxer and transport adapters (ADR-0019, decision 7). No traits, no mutable session state, no I/O, no threads; bitstream errors are `FormatError::{Truncated, Invalid, Unsupported}`.

- `nal`: `annexb_units` and `length_prefixed_units` iterators (borrowing, never allocate), `annexb_first_header` (reads only up to the first start code), `annexb_to_length_prefixed` and `length_prefixed_to_annexb` (append to a caller-owned `Vec`, so a reused buffer stops allocating once it reaches the working size), `annexb_to_length_prefixed_while` (one walk that keeps or rejects each unit and restores the buffer on error), `parameter_set`, `parameter_set_key` (the bytes a shared sample is stored under), `access_unit_delimiter`, `in_length_prefixed_sample` (the filter), and `annexb_to_sample` with `annexb_sample_capacity` (the one filter-and-prefix walk fMP4, MOV and Matroska call: drops delimiters and parameter sets, refuses an in-band set that is not one of the sample entry's, bounds the sample size, returns `SampleError`), `h264_type` and the `h264` NAL type constants. A filtered length-prefixed sample is that one walk into a caller-owned buffer. Muxers do not each own a copy of the filter. When the packet carries a share slot, the first of those muxers stores the walk's bytes and the next clones them.
- `avc`: `AvcConfig` parses and builds `AVCDecoderConfigurationRecord` (avcC), and builds one from the SPS and PPS of an Annex B access unit. Session set-up only; not for hot paths.
- `hvcc`: `Hvcc` parses `HEVCDecoderConfigurationRecord` (hvcC) and builds one (`build`, `from_units`, `from_annexb`) from the VPS, SPS and PPS of an Annex B buffer, so Annex B HEVC encoders (NVENC, AMF, QSV, VA-API) record to fMP4, MOV and Matroska as H.264 does. The general profile_tier_level (profile space, tier, profile idc, compatibility and constraint flags, level) is copied from the first SPS with emulation prevention removed; chroma format and bit depths are read from it; numTemporalLayers is the larger of the SPS's and VPS's sub-layer counts and temporalIdNested the SPS's flag; min_spatial_segmentation_idc, parallelismType, avgFrameRate and constantFrameRate are 0 (unknown); lengthSizeMinusOne is 3; one array each for VPS, SPS and PPS with array_completeness 1, repeats kept once. Session set-up only; not for hot paths.
- `aac`: `AudioSpecificConfig` (parse, encode, AAC-LC constructor, sample rate) and the 7-byte ADTS header.
- `amf0`: AMF0 writers (number, boolean, string with long-string fallback, null, object, ECMA array) appending to a caller-owned `Vec`, and `decode`/`decode_all` into an owned `Decoded` tree (numbers, booleans, strings, objects, ECMA and strict arrays, dates, null, undefined) with nesting bounded at 16; XML documents decode as strings, typed objects as objects (class name dropped), the unsupported marker as undefined, and references and the AMF3 switch are refused (RTMP clients ask for `objectEncoding: 0`). Decoding allocates, never reserves from a count read off the wire, and is for size-bounded control messages (RTMP command replies) only.
- `flv`: tag header, `PreviousTagSize` and whole-tag writers, `millis_since`, and `FlvTracks`. `FlvTracks::new` checks the stream descriptors once (at most one H.264 and one AAC stream; Annex B H.264 needs SPS and PPS in the extradata) and fails with `ConfigError::{Unsupported, Invalid}`. It then gives the `onMetaData` body, the AVC and AAC sequence header bodies, and per packet `plan` (validates, returns the exact body size, and records each kept video NAL unit as a byte range in the packet; `PacketError` otherwise) and `write_body` (appends the body from those ranges: access unit delimiters left out, Annex B re-framed with 4-byte lengths, composition offset clamped to signed 24 bits). The NAL scan runs in `plan` only, which records up to 32 kept unit ranges and does not allocate. `write_body` copies those ranges and allocates only if `out` lacks capacity. The FLV muxer wraps these bodies in tags; RTMP sends them as message bodies. The caller owns the clock origin and timestamps.
- Planned: enhanced-RTMP bodies (HEVC, AV1), Opus headers, as adapters need them.

Hot functions (iterators and conversions) are linear in the payload and benchmarked through the adapters that call them.

## Errors and failure behaviour

Each port has its own `CreateError`. All have `Unsupported { what }` and `InvalidConfig(String)`; the encoder's also has `ResourceExhausted` (for example no free hardware session; recoverable, the engine tries the next candidate) and `Device(String)`. Muxer and transport creation never touches devices or the network, so their creation errors are never recoverable.

`EncodeError`, `MuxError`, `TransportError` each implement `is_recoverable()`. Recoverable: retry, reconfigure or reconnect. Unrecoverable: the output is stopped and the engine falls back to the next candidate adapter (encoders) or reports the output as failed (muxers, transports). A failing output never stops other outputs fed by the same encoder (P7).

## Performance requirements

- `submit` / `drain` / `write` / `send` are hot: no blocking I/O, at most one payload allocation per produced packet or chunk (see Common rules). Encoder adapters keep pooled output buffers.
- Packet fan-out to N outputs costs N reference-count increments; a payload copy happens only where a consumer needs a different bitstream format, and is counted per output.
- Budgets per frame are in [performance budgets](performance-budgets.md); adapter PRs on these paths follow P15.

## Conformance tests

Each port crate exports suites as library functions, run by adapter crates in `tests/conformance.rs`. They are behind each port crate's `conformance` cargo feature, which adapter crates enable in `[dev-dependencies]`, and share `rbs_core::conformance` (behind `rbs-core`'s `conformance` feature: `Report`, `Case`, `Outcome`, the `probe` case with a best-of-three 50 ms budget, panic containment). None of this is compiled into runtime builds.

- `rbs_codec::conformance::video_encoder(&factory, &mut frames)` and `audio_encoder(&factory)`: probe time and no panic; for every declared codec and rate-control mode, create, encode 45 frames at 30 fps with a 15-frame keyframe interval, a keyframe request and a bitrate change, and check invariants 1-7 (invariant 7 for a wrong size and a wrong pixel format; a wrong memory kind is checked by adapters that have a second frame source); audio checks 1 s of 48 kHz stereo against invariant 8 (pts within 1 us). The caller provides a `FrameSource` for its declared input memory (`SystemFrameSource` covers system memory); undeclared or unavailable memory kinds are skipped and listed.
- `rbs_mux::conformance::muxer(&factory)`: for every declared container, mux 3 s of synthetic H.264 and AAC packets (those the adapter declares) and check invariants 1-6, including that every keyframe chunk is an entry point (`is_entry_point`: FLV video keyframe tag, `moof`/`styp`, Matroska Cluster, TS packet with random access indicator). When `mux.live` is declared, the header and media bytes alone must pass the suite's minimal reader for the container (`read_structure`: TS sync, PAT first, PMT present and continuity counters; FLV tag walk; fMP4 and MOV box walk with `ftyp`, `moov`, `moof` + `mdat`; Matroska element walk with unknown-size Segment and Cluster). A muxer declaring `mux.audio_streams` above 1 also muxes that many named AAC streams beside the video, only the first default, under `<container>/audio-streams-<n>/...`. `mux_file(&factory, &config)` gives the file (patches applied) for interop tests.
- `rbs_transport::conformance::transport(&factory, &mut destination)`: the suite's stream descriptors are valid H.264 (Annex B, SPS and PPS in the extradata) and AAC (raw, AudioSpecificConfig), so packet transports can build their headers. The caller supplies a `Destination` (`TempFileDestination` for files; a local SRT or RTMP listener for network adapters). For every declared input it checks invariants 1, 2 (each `send` under a generous 250 ms ceiling against a stalled destination with a 1 MiB queue and 1.9 MiB GOPs, so a blocking `send` is caught without flaking; drops counted and reported; the current GOP must be cut, and once a non-keyframe is refused every later non-keyframe of that GOP must be refused too), 3 (byte-exact for container input, patches applied when `transport.seekable`) and 6 (healthy and stalled sessions). File destinations cannot stall, so file adapters prove invariant 2 in their own tests with a slow writer. Packet framing (RTMP, WHIP), drop recovery (7), reconnect (5) and handle leaks (4) are checked by adapter tests until the suite has protocol readers and a portable leak probe.

Each suite returns a report listing passed, failed and skipped cases. `Report::assert_passed` fails on any failed case; adapters that must work on CI machines (software encoders, muxers, file transports) use `Report::assert_ran(&[..])` with their core case names, so they cannot pass by skipping everything.

## Versioning

The three port crates and the container types in `rbs-core` are Draft and pre-1.0. Traits are object-safe and are the hardest part to change: adding a trait method is a breaking change for adapters and follows semver of the port crate (ADR-0003). Configuration, outcome, event and error types are `#[non_exhaustive]` with constructors, so adding a struct field, an enum variant, a capability key or a chunk kind (for example HLS segment boundaries or caption data) is a minor change. Fields of struct-like enum variants (`ChunkKind::Media`, `RateControl::Cbr`, `SendOutcome::QueuedAfterDrops`, ...) are fixed: adding one is a major change, so new data goes into a new variant instead. The suite support types `rbs_core::conformance::{Report, Case, Outcome}` are `#[non_exhaustive]` too; suite case names may change in minor versions, and adapters that use `assert_ran` update them when they upgrade. Removing or renaming anything, or changing a capability value's meaning, is a major change.

## Open questions

- Allocation checks for hot calls: `rbs-core` has an allocation guard for tests; wiring it into the suites (it needs a counting global allocator in the adapter's test binary) is a follow-up, then the suites check the per-packet allocation rule.
- Encoder delay: AAC and Opus encoders prime with silence. Adapters hide it in packet timestamps today, which shifts audio by the delay (about 21 ms for AAC-LC at 48 kHz) unless muxers can signal it (MP4 edit list, Matroska `CodecDelay`, Opus pre-skip). A `StreamDescriptor` field for the delay is proposed for the first audio encoder adapter.
- `TransportError::QueueFull` retry: there is no "space available" signal yet; the output worker retries on its next packet or `poll_events` tick. An event may be added if measurements show it matters.
- `Secret` is not zeroized on drop; a zeroizing type can replace it when a dependency for that is justified.
- WHIP/WebRTC: codec and profile are negotiated in SDP, possibly after the encoder exists. The first WHIP adapter decides whether the transport offers only what `start` received, or the output builder negotiates before creating the encoder.
- Multi-pass or look-ahead tuning beyond `EncoderTuning` is left to `adapter_options` until a second adapter needs it.
- HLS/DASH segmenting: a muxer that emits segment boundaries, or a transport that segments; decided when the first HLS adapter is written.
