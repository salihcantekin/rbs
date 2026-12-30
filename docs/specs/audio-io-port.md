# Spec: Audio input port

- Status: Draft
- Owner crate(s): `rbs-audio-io` (port), adapters `rbs-audio-io-*`
- Related ADRs: [0003](../adr/0003-ports-and-adapters.md), [0004](../adr/0004-single-master-clock.md), [0013](../adr/0013-zero-cost-when-unused.md), [0032](../adr/0032-fast-deterministic-tests.md), [0033](../adr/0033-audio-input-port.md)
- Related specs: [backend-ports.md](backend-ports.md), [media-types.md](media-types.md), [capture-port.md](capture-port.md)

## Purpose

The port through which RBS gets audio from the operating system: microphones and line inputs, what an output device plays (system audio loopback), and the audio of one application. Every OS audio API (WASAPI and its process loopback, CoreAudio and its process taps, PipeWire, ALSA) is an adapter behind this one contract, so adapters can be added, replaced and chosen at runtime by capability.

## Scope

In scope:

- Discovering endpoints of each kind, and the permission state for each kind.
- Opening an input stream on one endpoint, starting and stopping it, and reading its samples on the audio thread.
- Sample hand-off: `f32` planar samples, master-clock timestamps per run, explicit discontinuities, counted drops.
- The two adapter-support modules every adapter uses: the lock-free sample ring and the clock edge.
- Errors, capability keys and the conformance suite every audio input adapter passes.

Out of scope:

- A virtual microphone output (a later minor). Audio output for monitoring is in this port (ADR-0097, section "Audio output").
- Resampling, drift correction against the master clock, channel up- and down-mixing, gain, filters and mixing: the audio graph (`rbs-audio`). The port delivers the device's own rate (or a rate the device offers natively) and its own channels.
- Device hot-plug watching and following the OS default device when it changes: one shared watcher owned by the registry (ADR-0013 rule 2). The port only offers `enumerate` on demand and marks the current default.
- Video: the capture port. A camera's microphone is an `Input` endpoint of this port.
- Compressed audio from devices (none of the targeted APIs deliver it for capture).

## Contract

Media types (`AudioFormat`, `ChannelLayout`, `MAX_CHANNELS`), `SampleRate`, `Cadence`, `DriftEstimator`, `ClockMapping`, `Clock` and `Timestamp` come from `rbs_core` ([media-types.md](media-types.md)). The Rust types in `rbs_audio_io` are the source of truth; the signatures below are kept in sync with them.

### Endpoints and permissions

```rust
#[non_exhaustive] pub enum EndpointKind { Input, OutputLoopback, Application, Output }   // as_str: input, output_loopback, application, output
// `EndpointKind::ALL` lists the three capture kinds; `Output` is a playback device (ADR-0097) and is opened with `open_output`.

/// Opaque, adapter-defined id. Stable for the lifetime of the endpoint; for devices
/// also across restarts where the OS allows it (WASAPI endpoint id, CoreAudio device
/// UID, PipeWire node.name), because scenes store it.
pub struct EndpointId(String);

#[non_exhaustive]
pub struct AudioEndpoint {
    pub id: EndpointId, pub kind: EndpointKind, pub name: String,
    pub format: AudioFormat,            // native: the OS mix format or the device's current format
    pub sample_rates: Vec<SampleRate>,  // rates deliverable without software resampling; includes the native rate
    pub is_default: bool,               // the OS default endpoint of its kind
}   // + new / with_sample_rates / with_default

#[non_exhaustive] pub enum Permission { Granted, Denied, NotDetermined, Restricted, Unknown }
// Restricted: the OS or an administrator forbids it and the user cannot change it.
// Unknown: the OS has a permission but no way to read it before use. Both ADR-0141.
```

### Backend (factory)

```rust
pub trait AudioBackend: AdapterFactory {
    /// Endpoints of `kind` available now. Not real-time; up to 100 ms. Never prompts,
    /// keeps no resources. Unsupported for kinds the adapter cannot list.
    fn enumerate(&self, kind: EndpointKind) -> Result<Vec<AudioEndpoint>, AudioIoError>;

    /// A stream in Standby. Never prompts and never activates the device (the
    /// microphone indicator stays off): no threads, OS streams or device handles until
    /// `start`. Decides the format with `InputRequest::format_for`.
    fn open_input(&self, request: &InputRequest) -> Result<Box<dyn AudioInputStream>, AudioIoError>;

    /// Current permission state; fast, never prompts. Default: Granted.
    fn permission(&self, kind: EndpointKind) -> Permission;

    /// Shows the OS prompt if not determined and the adapter declares the kind's
    /// `.prompt` capability; blocks. Any thread that is neither the UI thread nor a
    /// real-time thread (ADR-0141).
    fn request_permission(&self, kind: EndpointKind) -> Result<Permission, AudioIoError>;
}

#[non_exhaustive]
pub struct InputRequest {
    pub endpoint: EndpointId,
    pub sample_rates: Vec<SampleRate>,  // preferred, best first; empty = native
    pub buffer: Duration,               // ring capacity, clamped to MIN_BUFFER (50 ms)..=MAX_BUFFER (2 s); default 200 ms
    pub exclude_own_process: bool,      // OutputLoopback only: leave this process's sound out (ADR-0096); needs audio.loopback.exclude_self; default false
    pub clock: Arc<dyn Clock>,          // master clock (ADR-0004)
}   // + new / with_sample_rates / with_buffer / with_exclude_own_process / format_for / clamped_buffer
```

Format rule (`InputRequest::format_for`): the delivered rate is the first requested rate that the endpoint lists in `sample_rates`, otherwise the endpoint's native rate; the channels are the endpoint's. A rate the device cannot deliver is never an error, because the audio graph resamples anyway; adapters do not ask the OS to resample (WASAPI `AUTOCONVERTPCM`, a CoreAudio converter) and do not change the device's rate for other applications. Sample formats (16-bit, packed 24-bit, 32-bit integer, `f32`, `f64`, unsigned 8-bit) are converted to `f32` at the edge by the ring (`ring::Sample`). An endpoint whose sample format the adapter cannot convert is refused at `open_input` with `FormatUnsupported`.

Per kind and platform:

- **`sample_rates` is usually just the current rate.** Shared-mode WASAPI and CoreAudio deliver only the device's current rate without a converter, so their endpoints list one rate. Adapters list more only where the OS opens the device at another rate for this stream alone. The reference adapter lists several rates so the format rule is tested.
- **PipeWire** nodes exchange audio at the graph rate (a device at another hardware rate is converted by its own node in the daemon), so endpoints list the graph rate (`clock.force-rate`, else `clock.rate`) and a stream at that rate is not converted. When the graph rate changes later, libpipewire's stream adapter (`audioconvert`, on PipeWire's data thread in this process) resamples and the stream keeps its format, so `FormatChanged` does not occur there. That conversion is PipeWire's, not the adapter's, and is accepted (ADR-0033 decision 5).
- **PipeWire endpoints.** `Input` endpoints are `Audio/Source*` and `Audio/Duplex` nodes (their output ports), `OutputLoopback` endpoints the monitor ports of `Audio/Sink*` nodes. Loopback and application streams set `node.always-process`, so they are scheduled, and deliver silence, while nothing plays; input streams do not, so a microphone the session manager never links delivers nothing rather than silence that looks like a quiet room.
- **PipeWire `Application` endpoints** are every `Stream/Output/Audio` node with one `application.name`, captured in stereo at the graph rate: the adapter links the application's ports to the stream's two ports itself, including streams the application opens later and links someone else removes. Left positions feed `FL`, right positions `FR`, centre and mono positions both, LFE neither, and unknown positions (`AUXn`) go by port index; PipeWire's port mixer sums what is linked at unity gain, so several streams and surround audio are downmixed in the daemon's mixer, not by the adapter. The application is lost (`EndpointLost`) when its last PipeWire client disconnects, not when it merely stops playing.
- **`Application` endpoints have no device format.** WASAPI process loopback has no mix format (the OS mixes and converts to whatever the client asks), and CoreAudio process taps are read through an aggregate device. For this kind the adapter chooses the format: the first requested rate it can ask the OS for, else the default output's rate, with stereo channels; the OS mixer converts. This is the one accepted exception to "no OS resampling"; the endpoint lists the rates the adapter may ask for.
- **WASAPI endpoints.** `Input` endpoints are active capture endpoints, `OutputLoopback` endpoints active render endpoints read with `AUDCLNT_STREAMFLAGS_LOOPBACK`, both in the shared-mode mix format without `AUTOCONVERTPCM`. `Application` endpoints are processes with a live audio session (not the system sounds session) on some render endpoint, named by their program name without `.exe` (like a window's application in window capture, so "Capture audio too" finds a browser's sound), captured with process loopback of their process tree (the process and its children, so a browser's audio process is included) as 32-bit float stereo at 44.1, 48 or 96 kHz (else the default render endpoint's rate). A packet's time is its `u64QPCPosition`; the packet times of a run are smoothed with the port's `Pacing` (below), because a USB microphone's packets were seen 1 to 4 ms late with continuous audio (SC-PC, 2026-12-30); audio that comes back after filled silence is not smoothed: more than 1 ms from the end of the silence it starts a new run. When a stream stops, the adapter logs the frames it captured and dropped and its runs. Speaker masks are named only where WASAPI's channel order matches the layout (mono, stereo, 3.1, 5.1); 7.1 orders back before side and is delivered as `Discrete(8)`. Endpoint loss is `AUDCLNT_E_DEVICE_INVALIDATED` with the endpoint no longer active, or the captured process exiting; an invalidated stream whose endpoint is still active is `FormatChanged`. `Output` endpoints (monitoring, ADR-0097) are active render endpoints whose mix format is 32-bit float, ids `play:<endpoint id>`, played in the mix format (its rate and channels, up to `MAX_CHANNELS`; device channels beyond the ring's are silent) by an event-driven shared-mode render stream on its own MMCSS thread, which fills the engine buffer (20 ms asked) with silence before starting and then writes what the engine has room for on each event; the endpoint id is the `device_key` of both the `Output` and the `OutputLoopback` endpoint of a device. An endpoint of a software device (the filter its connector 0 connects to, `IConnector::GetDeviceIdConnectedTo`, names a device instance under `root#`, as virtual cables install) has `rootdevice:<instance>` as its `device_key` instead, on `Input` endpoints too, so both sides of a virtual cable compare equal (ADR-0248); devices created under `SWD\` are not matched. Loss and format changes are classified as for capture; latency is the stream latency plus the engine buffer (30 ms until the stream has started).
- **CoreAudio endpoints.** `Input` endpoints are devices with input channels, read with an IO proc in the HAL's float format at the nominal rate (no AUHAL, so no converter). `OutputLoopback` endpoints are devices with output channels, read through a private process tap of the device's stream mixed down to stereo; `Application` endpoints are the applications the HAL has a process object for (it has used audio), those playing now (`kAudioProcessPropertyIsRunningOutput`) listed first, one per application; a silent process outside any bundle is not listed, and a silent application's tap delivers silence until it plays: an application is the outermost `.app` bundle of the process's executable, so helper processes inside it (where browsers and Electron applications play their sound) are listed once, under the bundle's name, with the id of the first playing process; a process outside any bundle is its own application. A running application whose bundle id is a listed application's bundle id, a dot and more (a browser's installed web app, whose sound the browser plays) is listed under its own name with its own pid, and its tap reads the browser's processes too. They are read through a private stereo tap of every process of that bundle the HAL knows at start (like WASAPI's process tree, but by bundle, since macOS helpers are not children of their application). Taps are read through a private aggregate device clocked by the output device (the default output for applications) with drift compensation and tap auto-start off, so they deliver continuous audio, silence included (with auto-start on, macOS 26 does not run the aggregate until the tapped audio plays). A cycle's time is its input host time; a cycle whose device sample time does not continue the previous one, or whose time is more than 1 ms off, starts a new run. Taps need the "System Audio Recording" permission, which has no public query: the first tap shows the OS prompt and a tap without permission delivers silence, so `permission` reports `Unknown` for those kinds (ADR-0141; it was `Granted`), and the adapter declares their permission without `.prompt`. `Input` maps `AVAuthorizationStatus` like the camera adapter (restricted is `Restricted`) and declares `.prompt` only when this process is its own responsible app and declares `NSMicrophoneUsageDescription`. `Output` endpoints (monitoring, ADR-0097) are devices with output channels whose streams take 32-bit native float, ids `play:<UID>`, played in stereo at the nominal rate by an IO proc that writes the ring's left and right into the device's first two channels and silence into the rest; the device UID is the `device_key` of the `Input`, `Output` and `OutputLoopback` endpoints of a device (the `Input` one since ADR-0246, so a device that both records and plays, such as a virtual cable, is recognised). Device loss and rate changes are watched like input; latency is the device latency, safety offset and IO buffer.
- **WASAPI microphone permission (ADR-0141 decision 6).** `permission(Input)` reads the microphone privacy switches (`rbs_system_probe::privacy_consent`, as the Media Foundation camera adapter does): `Restricted` for a policy that forces deny, `Denied` for `Deny` anywhere, `Granted` otherwise; `E_ACCESSDENIED` from `open_input` stays `PermissionDenied`. No prompt for desktop apps. This replaced "always `Granted`" (a minor, behavioural change).
- **Loopback and application streams are continuous.** While nothing plays, WASAPI loopback and process loopback deliver no packets. Adapters for these kinds push timed silence for such periods (for example by keeping a silent render stream on the endpoint, the usual WASAPI practice, or by a timer on the adapter's capture thread), so `read` delivers continuous audio and `delivery` passes on a silent machine. Input devices always deliver packets.
- **More than `MAX_CHANNELS` channels** (8; multi-input audio interfaces): the adapter delivers the first 8 as `ChannelLayout::Discrete(8)`. Choosing other channels (a microphone on input 11) needs a channel map in the request, an open question.

### Input stream

```rust
pub trait AudioInputStream: Send {
    fn format(&self) -> AudioFormat;                       // fixed for the stream's life
    fn start(&mut self) -> Result<(), AudioIoError>;       // Standby -> Active, may block up to 500 ms; no-op when Active
    fn stop(&mut self);                                    // Active -> Standby, idempotent; unread audio is discarded and counted as dropped
    fn read(&mut self, out: &mut [&mut [f32]]) -> Result<AudioRead, AudioIoError>; // REAL-TIME
    fn available(&self) -> usize;                          // REAL-TIME
    fn stats(&self) -> InputStats;                         // captured, delivered, dropped, discontinuities
}

#[non_exhaustive]
pub struct AudioRead { pub frames: usize, pub timestamp: Timestamp, pub discontinuity: bool } // + EMPTY / new
```

Dropping a stream releases everything it holds, including what `start` acquired.

`read` rules (real-time, called by the audio thread every block):

- `out` holds exactly `format().channels.channels()` slices of equal length; otherwise nothing is read and `BufferMismatch` is returned. At most that length is read, oldest audio first, into the start of every slice.
- The frames of one read are one contiguous **run**. A read stops before a discontinuity; the next read starts the new run and reports `discontinuity: true`. A run starts with the first audio after `start`, after audio was dropped, and after a gap the OS reports (a WASAPI data discontinuity flag, a PipeWire xrun, a CoreAudio overload).
- `timestamp` is the master time of the first frame read, and is later than the previous non-empty read's (the ring floors it at the previous timestamp plus 1 ns, so OS timestamp jitter never moves time backwards). Within a run, a read's timestamp is the previous read's timestamp plus its frames at the stream's rate, up to the device's drift (the run's timestamps come from the packets' own timestamps, so drift shows as small steps, never as accumulated error). An adapter whose OS packet times jitter (PipeWire's cycle times carry the scheduler's wake-up latency, WASAPI packets of USB microphones can be milliseconds late) smooths them within a run with the port's `Pacing`: it starts each packet where the previous one ended, moved a sixteenth of the way towards its measured time and at most 1 ms either way, so it follows devices running fast or slow against the master clock (a continued packet may start up to 1 ms before the previous one ended). A packet whose measured time is further off, or that would have to move more than 1 ms to end by the time it is handled (with 0.5 ms of slack for wake-up jitter), starts a new run, which counts as a discontinuity even when nothing was dropped; a new run never starts before the previous packet ended. A packet that cannot be placed at all is dropped and counted: a graph quantum or rate change costs about 30 ms of audio this way (an audible click, counted as dropped). Quantum changes are routine on a desktop: a client asking for another latency causes one, including another stream of an application being captured starting or stopping. The CoreAudio adapter does not smooth yet: its cycles start a new run when their time is more than 1 ms off.
- `EMPTY` (zero frames) in Standby and when nothing is available. A consumer that wants a full block calls again or waits for the next block; the port never pads with silence.
- No allocation, no freeing, no blocking, no I/O, no logging, no locks of any kind. The hand-off from the OS callback is the sample ring below.

Device format changes (the user changes the device rate in the OS settings) end the stream: `read` returns `FormatChanged` (recoverable); the engine opens a new stream, which reads the new format. A stream never changes its format, so the graph never sees a block with an unexpected rate.

### Invariants

Each is checked by the conformance suite, with the hook it needs in brackets. Without the hook the check is skipped and reported; with `strict` a skip fails the run.

1. **Zero cost before start.** A backend and an opened but not started stream own no threads, OS streams or device handles (P13), and `enumerate` keeps none. [`resources`]
2. **Master time, at capture.** A read's timestamp is the capture instant of its first frame in master time, converted at the edge from the OS capture time of its packet (WASAPI `u64QPCPosition`, CoreAudio `mHostTime`, PipeWire and ALSA `CLOCK_MONOTONIC` times) with the clock edge below. Timestamps strictly increase across reads of a stream, including across `stop` and `start`, and a read never ends after the master time at which it was made (with `timestamp_tolerance`, default 2 ms). Stamping at callback time instead of capture time is a bug the suite cannot always see; the reference adapter has its own offset and drifting device clock and a test that bounds the conversion error.
3. **Runs are honest.** The first non-empty read after `start` is a discontinuity. A read that is not a discontinuity continues the previous one: its timestamp is within `timestamp_tolerance` of the previous timestamp plus the previous frames.
4. **Format honoured.** `format()` is decided by the format rule and never changes; every read fills exactly that many channels.
5. **Nothing silently lost.** The producer never blocks and never overwrites unread audio: a packet that does not fit is dropped whole and counted, and the next audio starts a new run. After `stop`, `captured == delivered + dropped`, and `delivered` equals the frames `read` returned. Audio the OS loses before the adapter sees it is reported as a gap when the OS says so, otherwise it is invisible.
6. **Endpoint loss is an error, not silence.** An unplugged device or exited application makes `read` return `Err(EndpointLost)` within `audio_timeout`. [`remove`]
7. **Stop and drop release.** After `stop` and after dropping the stream, resources return to the level before `open_input` (ADR-0013 rule 5); `read` after `stop` returns nothing; `start` after `stop` delivers audio again, starting a new run. [`resources`]
8. **Real-time calls do not allocate.** `read`, `available` and `stats` neither allocate nor free. [`measure_allocations`]

### Capability keys

Constants in `rbs_audio_io::caps`.

| Key | Value | Meaning |
| --- | --- | --- |
| `audio.input.kinds` | Set of `input`, `output_loopback`, `application` | Kinds `open_input` accepts |
| `audio.input.enumerate` | Set of kinds | Kinds `enumerate` can list |
| `audio.input.channels.max` | Int | Most channels a stream delivers (at most `MAX_CHANNELS`) |
| `audio.input.permission` | Flag | Deprecated alias of `audio.permission.input` (ADR-0141), set to the same value: true on CoreAudio and WASAPI, false on PipeWire and the reference adapter |
| `audio.permission.<input\|loopback\|application>` | Flag | The OS has a user permission for this kind (ADR-0141). Absent: `permission` is always `Granted` and a UI says no permission is needed |
| `audio.permission.<kind>.prompt` | Flag | `request_permission(kind)` can show the OS prompt in this process now. Absent: it never prompts |
| `audio.loopback.exclude_self` | Flag | `OutputLoopback` streams honour `InputRequest::exclude_own_process` (WASAPI process-loopback exclude mode, Windows 10 2004+; CoreAudio tap with an exclusion list, macOS 14.4+). Absent: the request field is ignored and the UI hides the Display sound companion (ADR-0096) |
| `audio.output` | Flag | The adapter implements `open_output` (ADR-0097) |
| `audio.output.enumerate` | Flag | `enumerate(EndpointKind::Output)` lists playback devices |
| `audio.output.latency_ns` | Int | Best estimate of the device latency in nanoseconds, for the UI |
| `adapter.hardware` | Flag | `true` for OS audio paths (from `rbs-core`) |

## Audio output

ADR-0097. A playback device the engine can play audio on, for monitoring. Source of truth: `rbs_audio_io::output`.

```rust
// AudioBackend, a default method (a minor version): Err(Unsupported) when absent.
fn open_output(&self, request: &OutputRequest) -> Result<Box<dyn AudioOutput>, AudioIoError>;

#[non_exhaustive] pub struct OutputRequest { pub endpoint: EndpointId, pub ring_frames: usize }
//   clamped_ring_frames(): ring_frames clamped to MIN_RING_FRAMES (256)..=MAX_RING_FRAMES (65_536); default 4_096

pub trait AudioOutput: Send {
    fn format(&self) -> AudioFormat;                    // the device's shared-mode mix format
    fn producer(&mut self) -> Option<OutputProducer>;   // the engine's half of the ring, taken once
    fn start(&mut self) -> Result<(), AudioIoError>;    // opens the OS stream; Standby until then
    fn stop(&mut self);                                 // releases OS stream and threads; can start again
    fn latency_ns(&self) -> u64;
    fn stats(&self) -> OutputStats;
    fn status(&self) -> Result<(), AudioIoError>;       // Ok, or EndpointLost / DeviceBusy / FormatChanged
}

#[non_exhaustive] pub struct OutputStats { pub written: u64, pub played: u64, pub silence: u64, pub dropped: u64 }
```

- **Format.** The adapter never resamples in the OS: the output plays at the device's mix format and the engine converts to it (an `OutputNode` in `rbs-audio` resamples and steers drift like `InputNode`).
- **Ring.** `rbs_audio_io::output::channel(channels, frames)` makes an `OutputProducer` and an `OutputConsumer`, a lock-free single-producer single-consumer ring of interleaved `f32` (the reverse direction of the sample ring). The engine calls `OutputProducer::push` (and reads `capacity`, `queued` and `space`, the fill the output node steers on); the OS render callback owns the `OutputConsumer` and calls `pull`. Neither allocates, locks or waits (P6). An empty ring plays silence and counts it (`silence`, underrun); a full ring drops the frames that do not fit, whole, and counts them (`dropped`, overrun).
- **Counters.** `written` counts frames offered to the ring, `played` frames the callback took, so `written == played + dropped + queued`; `silence` counts frames the OS asked for that the ring could not supply.
- **Zero cost.** `open_output` opens no OS stream and starts no thread; `start` does. `stop` and drop release everything (ADR-0013).
- **Failure.** A lost or busy device ends the output with the matching error from `status`; it is recoverable as for input (ADR-0024, back-off in the host). A failing output never stalls the engine: the producer keeps dropping and counting.
- **`device_key`.** `AudioEndpoint::device_key` is an opaque key equal for the endpoints of one device (WASAPI: the IMMDevice id shared by a render endpoint and its loopback endpoint, so capture endpoints have none, except that every endpoint of a software device, such as a virtual cable, has `rootdevice:<instance>`, ADR-0248; CoreAudio: the device UID, on input endpoints too), so a host can warn when a monitor device is also captured and leave a source that captures a device send's device out of that send (ADR-0246 decision 8). `None` when unknown; aggregate and virtual devices may not compare equal, so a warning built on it is best effort.
- **Platforms.** WASAPI render (shared mode) and CoreAudio output; PipeWire has no output adapter yet, so `audio.output` is absent there and a UI hides monitoring.

## Sample ring

`rbs_audio_io::ring` is an adapter-support module: versioned with the port crate but outside the port contract, and it may change in a minor version (third-party adapters that use it pin `rbs-audio-io` to a minor version), like `rbs_capture::handoff`.

```rust
pub fn channel(format: AudioFormat, capacity_frames: usize, marks: usize) -> (RingProducer, RingConsumer); // allocates: in start
pub fn frames_for(rate: SampleRate, duration: Duration) -> usize;   // rounded up
pub const DEFAULT_MARKS: usize = 256;
pub trait Sample: Copy { fn to_f32(self) -> f32; }  // f32, f64, i16, i32, u8, I24 (packed little-endian)

impl RingProducer {   // the OS callback or the adapter's thread
    pub fn push<S: Sample>(&mut self, timestamp: Timestamp, interleaved: &[S]) -> Push;   // Written | Dropped
    pub fn push_planar<S: Sample>(&mut self, timestamp: Timestamp, channels: &[&[S]]) -> Push;
    pub fn push_silence(&mut self, timestamp: Timestamp, frames: usize) -> Push;          // OS "silent" packets
    pub fn lost(&mut self, frames: u64);   // counted as captured and dropped; new run
    pub fn gap(&mut self);                 // the next packet starts a new run (OS-reported gap)
    pub fn free(&self) -> usize;  pub fn channels(&self) -> usize;
}
impl RingConsumer {   // the stream, on the audio thread
    pub fn read(&mut self, out: &mut [&mut [f32]]) -> Result<AudioRead, AudioIoError>;    // implements AudioInputStream::read
    pub fn available(&self) -> usize;  pub fn stats(&self) -> InputStats;
    pub fn close(self) -> InputStats;      // after the OS stream stopped: unread frames count as dropped
}
```

- Single producer, single consumer, fixed size, lock-free and allocation-free after `channel`. Samples are plain `f32`. The producer writes a slot only before publishing the write index, and the consumer reads it only after acquiring that index and before publishing the read index. Those indexes are atomic. Frame positions are `u64` totals, so they never wrap in practice.
- Every pushed packet leaves a **mark** (frame position, master time of its first frame, starts-a-run flag) in a second fixed ring of `marks` entries, published before the packet's samples, so a consumer that sees samples also sees the mark that times them. A read takes its timestamp from the newest mark at or before its first frame, extrapolated at the nominal rate with `Cadence`, crosses marks of the same run and stops before a mark that starts a new run.
- **Capacity.** A packet larger than the free space is dropped, so a ring must hold at least two of the largest packets the OS may deliver: adapters size it with `ring::capacity_frames(rate, request.clamped_buffer(), max_packet_frames)`, which is `max(buffer, 2 × max_packet_frames)` (a PipeWire quantum of 4096 frames, a CoreAudio buffer of 4096 frames, a WASAPI period). Marks lose only timing detail when they run out, so `DEFAULT_MARKS` (256) suits OS periods down to `buffer / 256`; adapters with smaller periods (CoreAudio 32 to 64 frames) pass more marks or push every few periods as one packet.
- When the sample ring is full, the incoming packet is dropped whole (newest audio is lost, the oldest unread audio is kept) and the next stored packet starts a new run. When the mark ring is full, a packet that continues a run is stored without a mark (its time is extrapolated from the run's last mark) and a packet that starts a run is dropped.
- Dropping the newest audio rather than the oldest keeps the ring single-producer: discarding unread audio would need the producer to move the consumer's position. A consumer that falls behind sees old audio first and then a discontinuity; the audio graph aligns sources by timestamp and discards what is too old.
- Benchmark: `cargo bench -p rbs-audio-io --bench ring`. Release build, cloud container, 2026-11-03: a 10 ms stereo 48 kHz packet pushed as `f32` and read back costs about 1.8 µs (as `i16`, about 2.1 µs), 0.02% of the 10 ms period; a read with nothing available about 5 ns. Allocation guard: `crates/rbs-audio-io/tests/no_alloc.rs`.

## Clock edge

`rbs_audio_io::edge::EdgeClock` is an adapter-support module like the ring. It turns the OS capture time of a packet into master time (ADR-0004):

```rust
impl EdgeClock {
    pub fn new(bucket: Duration) -> EdgeClock;                         // default bucket 1 s
    pub fn observe(&mut self, source_nanos: u64, master: Timestamp);   // a pair read back to back
    pub fn to_master(&mut self, source_nanos: u64, duration: Duration, now: Timestamp) -> Timestamp; // duration: the packet's
    pub fn restart(&mut self);                                         // new OS stream; results keep increasing
}
```

- The adapter calls `observe` with the OS clock and `clock.now()` read back to back (per callback is enough) and `to_master` with the packet's OS capture time. A `DriftEstimator` fits the mapping; the mapping is refreshed when a bucket completes (`DriftEstimator::closed_buckets` changes, for the whole session, not only while the 64-bucket window fills), so it changes at most once per bucket.
- Results are clamped so the packet ends at `now` at the latest (it is never stamped in the future) and are strictly increasing.
- When the OS flags a packet's time as invalid (WASAPI `AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR`), the adapter stamps it with the previous packet's time plus that packet's duration instead. Fixed size, no allocation: safe on the OS callback thread.

## Pacing

`rbs_audio_io::pacing::Pacing` is an adapter-support module like the ring and the clock edge. It turns the measured master times of packets into the timestamps of continuous runs, for OS packet times that jitter. The PipeWire and WASAPI adapters use it.

```rust
impl Pacing {
    pub fn new(rate: SampleRate) -> Pacing;
    pub fn with_floor(self, floor: Timestamp) -> Pacing;      // a restarted stream starts later
    pub fn stamp(&mut self, measured: Timestamp, frames: usize, now: Timestamp) -> Option<Stamp>; // None: lost
    pub fn break_run(&mut self);                              // audio was lost: the next packet starts a run
    pub fn follow(&mut self, end: Timestamp);                 // the caller stored filler silence up to `end`
    pub fn expected(&self) -> Option<Timestamp>;              // where the open run goes on
    pub fn end(&self) -> Option<Timestamp>;                   // where the last packet ended
}
pub struct Stamp { pub timestamp: Timestamp, pub new_run: bool }
pub const MAX_STEP: Duration;                                 // 1 ms, the largest step inside a run
```

- A packet measured within half its length (at least 3 ms, at most 16 ms) of where the run goes on continues it: it starts there, moved a sixteenth of the error and at most 1 ms. So one late packet inside a run moves the timestamps by a fraction of a millisecond, opens no hole and leaves room for the next packet.
- Further off, it starts a new run at its measured time, never before the previous packet ended.
- A packet ends at most 0.5 ms after the master time at which it is handled. When it cannot follow the previous packet within that, `stamp` returns `None` and the adapter counts it as lost.
- A gap shorter than half a packet that the OS does not report is smoothed over, not shown as a gap. Adapters call `break_run` for every gap the OS reports.
- **Limits.** A packet that starts a run (the first after `start`, after an OS-reported gap or after filler silence) keeps its measured time, so when that is more than about 1.5 ms late the next packet can still be lost; so can the packet after one more than half its length late, and the first on-time packet after about nine late by 3.6 ms in a row. WASAPI's device position could tell late times from lost audio without these limits; it is not used yet because drivers report it with varying quality and the recorded fault stays inside the smoothing.
- The audio graph's input node bridges timestamp errors up to its `MAP_TOLERANCE` (2 ms). With 10 ms packets a smoothed 5 ms error stays below it (1.9 ms at most); with 20 ms packets a 10 ms error can just pass it.
- Fixed size, no allocation: safe on the OS callback thread.

## Pull, not push

The audio thread pulls with `read`; adapters do not call into the graph.

- **Chosen: pull from a sample ring.** The OS callback thread only converts and copies into the ring; the audio thread reads one block per tick, aligned by timestamp. OS threads of unknown priority never run graph code, and one rule (no allocation, no locks) covers every adapter because they share the ring.
- **Alternative: push callback** (the adapter calls the graph per packet). Graph code would run on OS threads, and every source would need its own queue and drift handling in the callback.
- **Alternative: latest wins, like video capture.** Audio cannot skip samples without an audible click; every sample is delivered once, and losses are explicit discontinuities.

## Errors and failure behaviour

```rust
#[non_exhaustive]
pub enum AudioIoError {
    Unsupported(&'static str), EndpointNotFound, EndpointLost,
    PermissionDenied, PermissionNotDetermined,
    FormatUnsupported,             // the endpoint's sample format cannot be converted
    FormatChanged,                 // the device format changed; open a new stream
    DeviceBusy,                    // opened exclusively elsewhere
    BufferMismatch,                // read buffers do not match the channels (caller bug)
    Backend { domain: ErrorDomain, code: i64, recoverable: bool },   // HResult | Errno | OsStatus | Library
}
impl AudioIoError { pub const fn is_recoverable(&self) -> bool; }   // EndpointLost, DeviceBusy, FormatChanged, recoverable Backend
```

- `EndpointLost`, `DeviceBusy` and `FormatChanged` are recoverable: the source node outputs silence and the engine reopens with back-off (ADR-0024). Permission errors are never retried automatically; they are surfaced to the user.
- Errors carry no heap data, so building them never allocates on the audio thread.
- Adapters never panic across the port boundary; the host wraps calls with `catch_unwind` as a last resort.

## Evolution and semver

The port follows semver like the capture port.

- Enums and structs are `#[non_exhaustive]` with constructors or builders, so kinds, errors and fields (a channel map, a latency hint) can be added in a minor version.
- New trait methods (audio output, a latency query) come with a default implementation that returns `Unsupported`.
- New capability keys are minor; changing the meaning of a key is major.
- The conformance suite (`rbs_audio_io::conformance`, feature `conformance`) is test support for adapter crates in this workspace, not a stable API yet.
- `InputStats::new` keeps its four arguments when fields are added; new fields get builders.
- The adapter-support modules `ring` and `edge` are unstable for third parties while the port is `0.x`.

## Performance requirements

- `read`, `available` and `stats` are on the audio thread and listed in [hot paths](../architecture/hot-paths.md), as are the adapters' OS callbacks and the ring's producer side. Rules above; costs in the sample ring section.
- Idle cost: installed adapters cost nothing; opened streams in Standby own nothing (invariant 1). An Active stream costs the OS callback and one copy of its samples.
- Memory: a stream's ring holds `buffer` of audio (default 200 ms: 75 KiB for 48 kHz stereo) plus 256 marks (6 KiB), allocated in `start` and freed in `stop`.
- Latency added by the port: none beyond the OS packet size; a consumer that reads every block sees each packet within one block of its arrival.

## Conformance tests

`rbs_audio_io::conformance::run(&backend, &mut pacer, &options) -> Report` (the `rbs_core::conformance::Report`).

- `pacer`: `TestPacer` for software adapters (a `TestClock` that advances on each wait, so runs are deterministic and take milliseconds), `RealTimePacer` for hardware adapters, whose tests are gated by an environment variable and ignored by default (ADR-0032).
- `options`: `poll_interval` (10 ms), `audio_timeout` (2 s, a hang guard for first audio and for endpoint loss), `run_length` (300 ms of audio for the timestamp checks), `timestamp_tolerance` (2 ms), `max_endpoints` per kind (2), `measure_allocations`, `hooks` (`remove(id)`, `resources()`), `strict`.

Cases: `probe` (shared probe check), `enumerate` (agrees with `audio.input.enumerate` and `audio.input.kinds`, only the asked kind, unique ids, native rate listed, channels within `audio.input.channels.max`, other kinds `Unsupported`, no resources kept), `unknown endpoint` (`EndpointNotFound`), then per endpoint: `format` (format rule with listed, unlisted and no rates), `standby` (no resources, no audio, zero counters), `buffer mismatch`, `delivery` (`run_length` of audio within `audio_timeout`), `timestamps` (invariants 2 and 3 over the run), `no allocation`, `overflow` (stop reading for twice the buffer: drops counted, a discontinuity follows), `accounting` (invariant 5 after `stop`), `stop` (nothing read after, resources back), `reads` (invariants 2 and 3 over every read of the stream), `restart` (new run, later timestamps), `drop`, `endpoint lost`.

Reads are bounded per poll (64), so an adapter that returns audio forever fails instead of hanging the suite. The `no allocation` case repeats its measured read, one poll interval apart, until it returns audio (within `audio_timeout`), because an OS packet can be longer than the poll interval (a PipeWire quantum of 1024 frames is 21 ms); every attempt must neither allocate nor free.

`rbs-audio-io-test` runs the suite strictly against the reference adapter and against wrappers that each break one invariant (allocates in `read`, starts in `open_input`, shifts timestamps inside a run, steps timestamps backwards, stamps in the future, no discontinuity on the first read, presents a new run as continuous, hides drops, delivers after `stop`, ignores endpoint loss, ignores the requested rate) to prove each check fails.

## Adapters planned

| Adapter crate | Platform | Kinds | Notes | Phase |
| --- | --- | --- | --- | --- |
| `rbs-audio-io-test` | All | Input, OutputLoopback | Reference adapter: sine waves, drifting device clock, no threads | Done |
| `rbs-audio-io-pipewire` | Linux | Input (`Audio/Source` nodes), OutputLoopback (sink monitor ports), Application (stream nodes of one `application.name`) | Strict conformance in CI against a private daemon with test endpoints in child processes; `cargo bench -p rbs-audio-io-pipewire --bench cycle` | Done |
| `rbs-audio-io-wasapi` | Windows | Input (`capture:<endpoint id>`), OutputLoopback (`loopback:<endpoint id>`, loopback flag), Application (`app:<pid>`, process loopback of the process tree, Windows 10 2004+) | Event-driven shared mode on one MMCSS ("Pro Audio") capture thread; timed silence while loopback gets no packets; `cargo bench -p rbs-audio-io-wasapi --bench packet`; hardware suite `RBS_AUDIO_HW=1` with a tone-playing fixture process | Done |
| `rbs-audio-io-coreaudio` | macOS | Input (`input:<device UID>`), OutputLoopback (`output:<device UID>`) and Application (`app:<pid>`) through process taps (macOS 14.4+) | IO proc on the device or on a private aggregate device reading a private tap (no AUHAL, so nothing converts input); microphone permission; `cargo bench -p rbs-audio-io-coreaudio --bench cycle`; hardware suite `RBS_AUDIO_HW=1` with a tone-playing fixture process | Done |
| `rbs-audio-io-alsa` | Linux | Input | For systems without PipeWire | Later |

## Review

Independent review per ADR-0014: see [ADR-0033](../adr/0033-audio-input-port.md#review). The PipeWire adapter's review (pacing, application linking, test scope) is recorded in its pull request. Open items from it: a `loom` model test of the ring's publication order (the threaded test runs on x86 only, which is strongly ordered), and a `FormatChanged` case in the suite (needs a hook that changes a device's format).

## Open questions

- Audio output (monitoring) and a virtual microphone: the `open_output` contract, when the monitoring feature needs it.
- Following the OS default device as it changes: a registry-level watcher reopens the stream (a discontinuity), or adapters that can follow it themselves declare a capability.
- Whether a latency hint (requested OS packet size) is needed for low-latency monitoring, or the OS default packet (10 ms on WASAPI shared mode) is always enough.
- Exclusive-mode capture (WASAPI exclusive, hog mode): not planned; a capability if a user need appears.
