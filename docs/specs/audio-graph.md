# Spec: Audio graph

- Status: Draft
- Owner crate(s): `rbs-audio`; audio values and the audio queue in `rbs-graph`; stream pacing in `rbs-engine`
- Related ADRs: [0004](../adr/0004-single-master-clock.md), [0013](../adr/0013-zero-cost-when-unused.md), [0020](../adr/0020-node-contract-and-schedule-swap.md), [0023](../adr/0023-node-parameter-channels.md), [0026](../adr/0026-partitions-and-queues.md), [0033](../adr/0033-audio-input-port.md), [0037](../adr/0037-audio-graph.md)
- Related specs: [media-graph.md](media-graph.md), [engine.md](engine.md), [audio-io-port.md](audio-io-port.md), [media-types.md](media-types.md), [output-ports.md](output-ports.md)

## Purpose

Turns audio from input streams into mixed, master-clock-timed blocks for audio encoders: alignment and drift correction per source, rate and channel conversion, gain and mute, level meters for the UI. It runs as nodes in an audio partition of the engine (ADR-0037).

## Scope

In scope: the graph format and block timing, the audio partition's pacing, audio values on links and across partitions, the input node, the resampler and channel matrix, the mixer, level meters, the audio encoder node.

Out of scope (later): audio filters, the mixer's monitor output and the host wiring of monitoring (ADR-0097 F1, later steps), the scene model's audio items and the binder that creates these nodes, mux and transport nodes, adaptive latency.

## Contract

### Graph format, time and pacing (`rbs_audio::AudioGraphConfig`)

```rust
#[non_exhaustive]
pub struct AudioGraphConfig {
    pub format: AudioFormat,     // default AudioFormat::STEREO_48K
    pub block_frames: u32,       // default DEFAULT_BLOCK_FRAMES (480), 1..=MAX_BLOCK_FRAMES (8192)
    pub latency: Duration,       // default DEFAULT_LATENCY (50 ms), MIN_LATENCY (10 ms)..=MAX_LATENCY (1 s)
}
impl AudioGraphConfig {
    pub fn new(format: AudioFormat, block_frames: u32, latency: Duration) -> Result<Self, AudioGraphError>;
    pub fn cadence(&self, origin: Timestamp) -> Cadence;   // sample_rate / block_frames per second
    pub fn period(&self) -> Duration;                      // one block
    pub fn block_time(&self, tick: Tick) -> Option<Timestamp>; // tick.time - latency; None before latency
}
```

Invariants (tests: `config.rs` unit tests, `tests/pipeline.rs`):

1. The audio partition runs on `Pacing::stream(config.cadence(origin), catch_up)` ([engine spec](engine.md), invariant 2): every due tick in order while at most `catch_up` ticks late (a few blocks; 10 is a good start). Block `i` has timestamp `block_time(Tick::of(cadence, i))`; consecutive blocks differ by exactly `block_frames` at the graph rate (to the nanosecond, from the index), and ticks before `latency` produce no block.
2. Every audio link inside an audio partition carries blocks of exactly `format` and `block_frames` frames, timestamped with `block_time` of the tick.
3. Every controller whose partition has audio pins (the audio partition, and an encoder partition with an audio queue reader) is set to the graph's block size with `Controller::set_audio_block_frames(block_frames)`.

### Audio values on links (`rbs_graph::runtime`)

| Call | Contract |
| --- | --- |
| `Controller::set_audio_block_frames(frames)` | Buffer size of each audio output pin in schedules built from now on, frames per channel (clamped to `1..=MAX_BLOCK_FRAMES`; default `DEFAULT_BLOCK_FRAMES`). Allocated on the control thread when the schedule is built |
| `Outputs::audio(pin)` | `Result<AudioOut<'_>, OutputError>`; `WrongKind` for a pin of another kind |
| `AudioOut::capacity()` / `channel_mut(c)` / `channels_mut(n)` | The buffer's frames per channel; channel `c < MAX_CHANNELS` (else `None`); the first `min(n, MAX_CHANNELS)` channels in order |
| `AudioOut::commit(format, timestamp, frames)` | Publishes the first `frames` of each of the format's channels as this tick's block. `frames > capacity` is `OutputError::AudioTooLarge`; `write` of a sample layout it cannot copy is `OutputError::UnsupportedSamples`. `frames == 0` publishes nothing. Without a commit nothing is published |
| `AudioOut::write(block)` | Copies a planar or interleaved block and commits it |
| `Inputs::audio(pin, link)` / `audios(pin)` | The planar `AudioBlock` the producer committed this tick, or `None` (consumers treat it as silence) |

Audio slots are events: emptied before their producer runs each tick and after a failed tick; nothing is carried across a swap. None of these calls allocates. Tests: `crates/rbs-graph/tests/audio.rs`.

### Audio queue (`rbs_graph::runtime::queue::audio`)

```rust
pub const AUDIO_QUEUE_BLOCKS: usize = 50;
pub const AUDIO_FILL_LIMIT: Duration = Duration::from_secs(1);
pub fn audio(blocks: usize, frames: u32, doorbell: Arc<Doorbell>) -> (AudioWriter, AudioReader, Arc<QueueStats>);
pub fn audio_ringing_every(blocks: usize, frames: u32, ring_frames: u32, doorbell: Arc<Doorbell>) -> (AudioWriter, AudioReader, Arc<QueueStats>);
```

- `blocks` pre-allocated buffers of `MAX_CHANNELS x frames` samples move between a free and a full `sync_channel`. Nothing allocates or frees per block on either side.
- The writer copies each block of its input into a free buffer, sends it (`sent`) and rings `doorbell`: after every block (`audio`), or once `ring_frames` frames were sent since its last ring and on every final tick (`audio_ringing_every`; A-12 of the 2026-11 performance audit). A block that did not ring waits for the next ring or the consumer's doorbell timer. With no free buffer, or a block longer than `frames`, the block is lost and counted (`overflows`). With the reader gone it keeps the buffer.
- The reader passes one block per tick (format and timestamp kept, `received`) and rings its own partition's doorbell while blocks are queued (a shared count, so a released and re-joined reader with an empty queue does not ring). When the queued buffer is the same length as the output slot, the reader swaps that buffer into the slot for the tick. The consumer reads those samples; there is no second copy. The reader swaps the buffer back on its next tick, before any consumer of that tick runs, and returns it to the free channel. A different length is copied into the slot and the buffer returns in the same tick. When a block's timestamp is more than half a block after the end of the previous one, and at most `AUDIO_FILL_LIMIT` after it, it first passes on silent blocks at the missing times, one per tick (`filled`), so the consumer's timeline has no gap. `release` empties the queue (`skipped`).
- The lowering turns an `Audio` link between partitions into such a queue (`QueueEnds::Audio`), with the consumer partition's doorbell and `Lowering::set_audio_queue(blocks, frames)` (defaults `AUDIO_QUEUE_BLOCKS`, `DEFAULT_BLOCK_FRAMES`) and `Lowering::set_audio_ring_frames` (`Engine::set_audio_ring_frames`; default 0, a ring per block). The studio sets two blocks (960 frames at the default block): its audio queues feed audio encoders, whose frames are 960 (Opus) or 1024 (AAC) frames, so a ring per block woke them about twice per frame for nothing.

### Input node (`rbs_audio::InputNode`)

```rust
impl InputNode {
    pub fn new(stream: Box<dyn AudioInputStream>, config: AudioGraphConfig, max_offset: Duration)
        -> (Self, ParamSender<InputParams>, Arc<InputStats>);
}
#[non_exhaustive] pub struct InputParams { pub offset_ns: i64 }   // NONE, delayed(d), advanced(d)
impl InputStats { pub fn read(&self) -> InputCounters; }
// InputCounters { frames_in, resyncs, late_frames, discarded_frames, gaps_filled,
//                 overlaps_dropped, read_errors, correction_ppm }
```

Descriptor `org.rbs.audio.input`, kind `Source`, output `out` (Audio).

- `prepare` sizes the FIFO and the resampler from the stream's format and the configuration (allocation allowed) and calls `start` (may block up to 500 ms). `release` calls `stop` and frees them.
- `process` (real time) reads every run the stream has into the FIFO, then writes exactly `block_frames` frames at `block_time(tick)` on `out` (nothing before the latency).
- **FIFO.** Holds `latency + max_offset + MAX_PACKET (100 ms) + 2 blocks` at the source rate plus the resampler's window. With less than 256 frames free before a read, the oldest quarter is dropped (`discarded_frames`). The live frames start at a moving origin and are copied back to the start only when a write would pass the end; when a gap's silence would, the run just read is copied back with them, so it lands after the silence.
- **Time map.** FIFO frame `k` is at master time `head + k x 1e9 / source_rate` ns. The first read after `prepare` anchors it. A read whose timestamp is within `MAP_TOLERANCE` (2 ms) of the map's end continues the map; the map then moves by a sixteenth of the block's mean timestamp error. A read further off (or flagged as a discontinuity and at least a frame off) is placed by its timestamp: a gap is filled with silence (`gaps_filled`) if the FIFO has room; audio at most 1 s older than the map's end is dropped as far as it overlaps (`overlaps_dropped`), and so is a run behind a head that late output moved (never mapped as continuous); otherwise the map's pending errors are cleared and the map restarts at the new run (the old content is `discarded_frames`).
- **Steering.** `want = block_time - offset`. Before the first block after an anchor the resampler's position `p` is set so that `time(p) = want`. Otherwise, with `err = time(p) - want`: if `|err| > RESYNC_THRESHOLD` (5 ms) `p` jumps to `want` in either direction (`resyncs`; frames skipped forward are `discarded_frames`); the first lock after a map restart also counts as a resync. The step per output frame is `source_rate / graph_rate x (1 - clamp(err_seconds x STEER_GAIN, ±MAX_CORRECTION))`, `STEER_GAIN` = 0.5 per second, `MAX_CORRECTION` = 0.002; `correction_ppm` reports it. Steady state: `|err|` about drift / `STEER_GAIN` (0.2 ms at 100 ppm).
- **Copy mode** (ADR-0220). A device input node (`InputAligner::set_copy_mode`, which `InputNode` turns on) whose source rate equals the graph rate locks and resyncs onto a whole frame and copies: its step is exactly 1 and each output frame is the FIFO frame at the position (the sinc's centre tap), through the route or matrix. Once per block, before the frame loop, it measures `err`; inside `COPY_BAND` (0.25 ms) it does not correct. Outside it starts a *slew* unless one runs: `SLEW_FRAMES` (500) produced frames with the sinc at step `1 - SLEW` (error positive) or `1 + SLEW` (`SLEW` = 1 / 500 = 2000 ppm), which moves the position exactly one frame; the position is then rounded onto it and copying resumes, also part way through a block. A slew runs on across blocks; a lock, a resync or a map restart cancels it. Late frames (silence) do not count toward a slew. `correction_ppm` is 0 while copying and the slew's correction during one; `copy_frames`, `slews` and `error_us` (the last block's `err`, every mode) report the mode. Producer-driven aligners (browser sound, guests) keep the sinc. With drift, `|err|` stays within `COPY_BAND` plus the time map's own lag (drift x 160 ms) plus two frames.
- **Late audio.** An output frame whose input window is not complete (audio not arrived, or older than the FIFO) is silence (`late_frames`) and `p` still advances; audio arriving later is dropped as an overlap. The window needs `TAPS / 2` frames after `p` (about 0.7 ms at 48 kHz), so the graph latency must cover the largest packet plus this look-ahead plus scheduling slack.
- **Offset.** `offset_ns` is clamped to `-(latency - period - 5 ms) ..= max_offset`; positive delays the source, negative advances it. A change below 5 ms slews; above, it resyncs once. `rbs_audio::effective_offset_ns(config, max_offset, offset_ns)` returns the same clamp for callers off the audio thread (the studio's sync measurement, ADR-0126), as `InputAligner::clamp_offset` does for the node. The studio sends an input `stored - L`, where `L` is the latency of the source's scheduled audio filters (ADR-0130 decision 4, `audio-filters.md`, "Latency"); the stored offset itself is never changed by filters.
- **Resampler** (`rbs_audio::resample`): polyphase windowed sinc, `TAPS` = 64, `PHASES` = 256 with linear interpolation between neighbouring phases, Kaiser window (`BETA` 7), transition band 0.07 cycles per input frame placed below the lower Nyquist frequency (cutoff `0.5 x min(1, graph_rate / source_rate) - 0.035`), unit DC gain per phase. The table (257 x 64 weights, 64 KiB) is built once per rate pair and shared by every node using that pair while one is alive (`Kernel::shared`, control thread). Tests: 1 kHz keeps its level within 0.1 dB (44.1 to 48, 48 to 44.1, 48 to 48 kHz); 18 kHz within 0.5 dB at 48 to 44.1 kHz; 23 kHz (48 to 44.1 kHz) and 30 kHz (96 to 48 kHz) at least 60 dB down. Equal graph and source rates of a device input or output copy instead ("Copy mode", ADR-0220) and use this kernel only during a one-frame slew; producer-driven aligners use it at every rate. Cost per 480-frame block on the cloud VM (`cargo bench -p rbs-audio --bench nodes`, 2026-12-04): input node 48 kHz mono 22.8 µs with the sinc, 2.6 µs in copy mode; output node 48 kHz stereo 37.2 µs and 6.1 µs; 44.1 kHz unchanged (about 30 µs).
- **Channels.** Output channel `o` is `sum_i m[o][i] x in[i]`, `m` fixed at `prepare`: identity for the same layout; mono feeds L and R; anything to mono averages; 3.1, 5.1 and 7.1 to stereo `L + 0.7071 C + 0.7071 Ls (+ 0.7071 Lb)` (and likewise right), LFE dropped, divided by the sum of the weights so full scale stays full scale; otherwise channel `i` to channel `i`, the rest silent. `Discrete(n)` sources (WASAPI 7.1 arrives as `Discrete(8)`) map channel by channel. When every row of `m` is a single 1 or all zeros (identity, mono to L and R, channel by channel), `prepare` keeps it as a route and the input and output nodes copy the picked sample instead of the dot (audit F-24); for every finite sample the result is the dot's bit for bit (only a `-0.0` stays `-0.0`).
- **Errors.** A read error returns `NodeError::Backend`; `EndpointLost`, `FormatChanged` and `PermissionDenied` return `Permanent` (`read_errors` counts all). A start error is `Permanent` for lost, missing, refused or unsupported endpoints, else `Failed`. A bypassed input is silence for the mixer.

Tests (`crates/rbs-audio/tests/input.rs`, scripted devices on `TestClock`): a perfect device aligned within 50 µs from the first blocks; drift of ±100 and ±1000 ppm corrected without resyncs, error within drift / gain after 4 s (in copy mode: within `COPY_BAND` plus the map's lag plus two frames, one slew per frame of drift, most frames copied, no slew for a perfect device; also at a 44.1 kHz graph rate); 2 ms timestamp jitter adds few slews; 1 ms timestamp jitter without resyncs, gaps or overlaps; 44.1 kHz stereo converted at the right level and time; delay and advance offsets; an offset change slews (in copy mode it settles within `COPY_BAND` plus a frame); a 30 ms gap filled with alignment kept; a gap that pushes a run past the FIFO's end keeps the run's samples after the silence (unit test in `input.rs`); a flagged 1.5 ms gap filled; a second of late delivery is silence, its audio dropped as overlaps, with no resync and alignment and no silence after it; lateness inside the look-ahead keeps sync; late audio in 1 ms packets is dropped, never mapped; a 2 s gap is bridged (the head moves with the position through the silence); a stray timestamp 3 s ahead or 2 s behind restarts the map and realigns. Removing the steering makes the drift tests fail.

### Input aligner (`rbs_audio::InputAligner`)

```rust
impl InputAligner {
    pub fn new(stream: Box<dyn AudioInputStream>, config: AudioGraphConfig, max_offset: Duration)
        -> (Self, Arc<InputStats>);
    pub fn start(&mut self) -> Result<(), NodeError>;   // allocates the FIFO, starts the stream
    pub fn stop(&mut self);
    pub fn clamp_offset(&self, offset_ns: i64) -> f64;
    pub fn ingest(&mut self) -> Result<(), NodeError>;   // reads every run into the FIFO
    pub fn render(&mut self, block_time: Timestamp, offset: f64, chans: &mut [&mut [f32]]);
}
```

The input node's FIFO, time map, steering, resampler and channel matrix, apart from the graph: `InputNode::process` is `ingest` then `render` at `block_time(tick)`, unchanged in behaviour. A producer whose sound arrives on its own clock runs it on its own thread and pushes what it renders (ADR-0106 decision 3: the browser sound feed below). `ingest` and `render` never allocate. Moving the input node onto it measured +1 µs per block at 48 kHz mono and +0.8 µs at 44.1 kHz stereo (median of three interleaved runs each, `audio_input_block/source/node_*`, cloud development container, 2026-11-16), inside the noise of that machine and the 50 µs budget.

### Media sound node (`rbs_nodes::MediaSoundNode`, ADR-0106 decision 3, ADR-0108 decision 5)

Descriptor `org.rbs.media.sound`, kind `Source`, one output `audio` (Audio). Generic over the runtime; adopted into the audio partition at the binder's sound node of a media source, and the mixer's producer for that source. It shares one player (the decode worker and its decoder) with the source's picture node (`rbs_nodes::media_pair`). Playback runs while either node is prepared: preparing the sound node alone plays the file, so a source that is heard but not seen (its sound node reaches a sink, its picture node is not scheduled) is not silent. With neither prepared the worker is signalled to stop and joined on a reaper thread, off the control path, and the decoder closes when that join finishes (ADR-0108 decision 7). A file the user adds while the studio runs stays stopped on its first picture until Play or Restart; after that, showing it again follows `restart_when_shown` (owner, 2026-11-20). A file the studio loads with its collection (at launch or on a collection switch) follows `restart_when_shown` from its first show, so an intro clip set to restart plays the first time its scene goes on air. While the picture node is not prepared the worker decodes pictures for the pass timing only: it copies and queues none and keeps the decoded picture due now and those within the lead (at most 16), which it queues first when the picture node is prepared, so that node shows the current picture, not a stale one. The sound node's `release` resets the underrun start, so silence before the first block of a later attach is not an underrun.

- `prepare` (`MediaSoundNode::attach`) allocates the sound ring (`LEAD` 150 ms plus `latency` plus 2 blocks, rounded up, `MediaSoundNode::ring_slots`) and a return ring one larger, and hands their other ends to the worker, then joins playback (an open that fails is the `prepare` error, and the rings are freed again); `release` frees them and leaves playback. Standby holds no ring. While the node is not prepared the worker decodes no sound and does not wait on it.
- The worker resamples (the input node's windowed-sinc kernel) and remaps channels to the graph format, stamps sound with master time from one anchor (now plus the lead, set once it holds the first picture and, while the sound node is prepared, the first sound chunk), and cuts blocks of `block_frames` on the block grid: the first block it cuts is the one holding the first frame, padded with leading silence. It learns the grid from the first `block_time` the node sees. With `loop` a pass is as long as the later end of its pictures and its sound (without sound decoded in the pass, the file's stated duration counts too): sound shorter than the pictures is padded with silence, and the last picture holds under sound that is longer, so the next pass starts after both. It never waits on the ring: a block that does not fit, finds no free buffer, or is already older than `now - latency - period` is dropped and counted (`worker_dropped_blocks`).
- Every tick writes one block at `block_time(tick)`: it drops every block in the ring older than that by more than half a block (`late_blocks`) and every block of an older worker epoch, copies the block within half a block of it, or writes silence. Buffers go back on the return ring; `process` does not allocate, free, block, or resample. Silence counts as an underrun (`sound_underruns`) only while a worker plays a file that has sound, from its first block on; a file with no audio stream, the end hold and Standby are not underruns.

### Browser sound node (`rbs_sources::BrowserSoundNode`, ADR-0106, ADR-0109 decision 6)

Descriptor `org.rbs.browser.sound`, kind `Source`, one output `audio` (Audio), generic over the runtime. Adopted into the audio partition at the binder's sound node of a browser source, and the mixer's producer for that source. The page is the producer: the helper writes sound packets into a studio-allocated section (`rbs_browser_shm::SoundRing`), each stamped with the OS monotonic clock at its first frame (`rbs_browser_shm::os_monotonic_nanos`). The composition root's supervisor thread reads them when the feed's next block is due (`BrowserSoundFeed::next_due`: the block's end plus `ARRIVAL` on the master clock; every `SOUND_POLL`, 5 ms, while the feed has no block yet) and hands them to the source's `BrowserSoundFeed`, never on the render or audio thread.

- **Feed.** Per poll: `observe(os_now)` records an (OS time, master time) pair for the edge clock (`rbs_audio_io::edge::EdgeClock`); `packet` smooths the packet's OS time (a packet within 20 ms of where the last ended is continuous, and its time moves toward its stamp by at most 50 µs, which removes callback jitter and follows a clock up to 0.5 % off), maps it to master time and queues it; `pump` runs an `InputAligner` (offset 0) for each block on the node's grid once the block ended at least `ARRIVAL` (20 ms) ago and the graph has not passed it, and pushes it into the sound ring. Blocks the graph has passed are skipped (`skipped_blocks`); a full ring or no free buffer drops the block (`dropped_blocks`); the feed never waits. A new rate or channel count starts a new aligner (`format_changes`). Without a prepared sound node the feed drops packets at once and holds no aligner; at most 500 ms of sound waits for the node's first block.
- **Node.** `prepare` allocates the sound ring (`latency / period` rounded up plus 2 blocks) and a return ring one larger and offers their other ends to the feed; `release` frees them. Every tick writes one block at `block_time(tick)` by the media sound node's rule (older blocks dropped as `late_blocks`, the block within half a block copied, else silence). Buffers go back on the return ring; `process` does not allocate, free, block or resample. Silence is not counted as an underrun: a quiet page and a page that is not running are silent strips.
- **Latency.** A block is rendered `period + ARRIVAL` after its time, plus the supervisor's wake-up delay (a wait in whole milliseconds, rounded up), so a graph latency below about `2 x period + ARRIVAL` plus 1 ms (41 ms at the default 10 ms period) loses blocks as skipped. With the earlier 5 ms poll it was `2 x period + ARRIVAL + SOUND_POLL` (45 ms). The default latency is 50 ms. Reading on the block grid instead of every 5 ms halves the supervisor's sound passes (one per block; perf finding A-21, 2026-12-04; test `reading_when_the_next_block_is_due_keeps_every_block_with_one_pass_per_block`).
- **Cost** (`cargo bench -p rbs-sources --bench browser_sound`, cloud development container, 2026-11-16): `fill` 0.32 µs per block on the audio thread; the feed 32.8 µs per 10 ms block of 48 kHz stereo on the supervisor thread (packet, aligner, push).
- **Lifecycle.** The helper runs while the picture node is prepared (ADR-0107); a sound node prepared alone is a silent strip. The helper asks its engine for the graph's rate in stereo 10 ms packets (`Configure::sample_rate`), so the aligner rarely resamples.

Tests: `rbs-sources` `browser_sound` (`TestClock`): the page's samples reach the block of their own master time, each sample within 2e-3 of the source at that time; 44.1 kHz mono is resampled and spread to stereo; up to 1.8 ms of callback jitter keeps that alignment (without the slew limit it is off by 0.45); without a prepared node nothing is buffered and a later attach plays the page's present; the node writes silence without waiting. `rbs-record` `a_browser_page_is_heard_in_the_program_mix` (studio, GPU): the page's tone reaches the master meter. `rbs-browser-shm` sound ring tests and `rbs-browser-runner` `page_sound_crosses_the_sound_section_in_order` (test-double helper with `--tone`).

### Mixer (`rbs_audio::MixerNode`)

```rust
impl MixerNode {
    pub fn new(config: AudioGraphConfig, strips: usize, params: MixerParams)
        -> (Self, ParamSender<MixerParams>, Arc<MixerStats>);
}
#[non_exhaustive] pub struct MixerParams { pub strips: Vec<Strip>, pub master: f32,
    pub master_meter: Option<Arc<LevelMeter>>, pub ramp: Duration,        // ramp default DEFAULT_RAMP (10 ms)
    pub buses: [BusOutput; MAX_BUS_OUTPUTS] }                              // ADR-0170; with_bus(slot, gain, meter)
#[non_exhaustive] pub struct BusOutput { pub gain: f32 /* 1 */, pub meter: Option<Arc<LevelMeter>> }
pub const MAX_BUS_OUTPUTS: usize = 5;                                      // six buses with `main`
pub const BUS_PINS: [&str; MAX_BUS_OUTPUTS];                               // "bus1".."bus5"
pub const MAX_RETURN_TAPS: usize = 4;                                       // ADR-0206 decision 5, ADR-0208 rule 2: one tap per guest pairing
pub const RETURN_PINS: [&str; MAX_RETURN_TAPS] = ["return1", "return2", "return3", "return4"]; // Strip::return_sends (0), MixerParams::return_outputs, with_return_send(tap, level), with_return_output(tap, gain, meter)
#[non_exhaustive] pub struct Strip { pub producer: NodeId, pub gain: f32, pub muted: bool,
    pub meter: Option<Arc<LevelMeter>>, pub monitor: MonitorMode, pub solo: bool,
    pub ramp_override: Option<(Timestamp, Duration)>,                      // ADR-0128
    pub main_send: f32 /* 1 */, pub sends: [f32; MAX_BUS_OUTPUTS] /* 0 */ } // ADR-0097 decision 9
    // with_muted, with_meter, with_monitor, with_solo, with_ramp_override, with_main_send, with_send(slot, level)
#[non_exhaustive] pub enum MonitorMode { Off /* default */, Only, Also }
impl MixerStats { pub fn invalid_inputs(&self) -> u64; pub fn unknown_inputs(&self) -> u64; }
```

Descriptor `org.rbs.audio.mixer`, kind `AudioMixer`, input `in` (Audio, many), outputs `main` (Audio), `monitor` (Audio, ADR-0097 decision 6) and `bus1` to `bus5` (Audio, pins 2 to 6, bus slots 0 to 4; ADR-0170) and `return1` to `return4` (Audio, pins 7 to 10, the return taps, one per guest pairing; ADR-0206, ADR-0208).

- Every tick writes one block at `block_time(tick)`: the sum over inputs of `strip gain x input`, times the master gain. Inputs are named by producer `NodeId`, so they must come from the same partition (a queue reader has a reserved id).
- An input whose producer has no strip is not heard (`unknown_inputs`). An input block whose format or length is not the graph's is skipped (`invalid_inputs`); the rest of the mix continues. With no inputs the block is silence.
- Gains are linear amplitude; negative and non-finite values are 0; a muted strip has gain 0. The first parameters apply at once. Later changes of a strip's or the master's gain ramp linearly from the current value to the new one over `ramp`, evaluated at block time (one gain per frame). An input that joins, or returns after a tick without a block, fades in from 0 over `ramp`. Inputs that leave stop at once.
- **Ramp override** (ADR-0128 decision 10). A strip with `ramp_override: Some((start, length))` (engine time, the clock of block times) moves its fader to a new target over that window instead of `ramp`: it holds the current value until `start`, then moves linearly, ending at `start + length`; when `start` has passed, it moves from the current value over what is left of the window. An input that joins with an override fades in from 0 over the same window (from the block time when `start` has passed, over what is left, at least `ramp`). Taking the same target again, with or without the override, keeps a running ramp, so clearing the override at the end changes nothing. Sends, the monitor and the master keep `ramp`. The override is read only when parameters are taken and when an input joins; the per-sample path is unchanged.
- At most `strips` strips are honoured (the first ones); their state is allocated in `new`. Taking new parameters in `process` does not allocate and keeps each strip's ramp by producer id. The producer-to-strip table is filled then; a block finds its strip there.
- **Group Show ([ADR-0193](../adr/0193-simple-group-show-and-scroll-resources.md); not implemented).**
  Group Show starts every hidden member's cue at one `now`, like `item.show`;
  the mixer receives ordinary parameter sends and members are heard from
  their next block. Held program copies and outgoing transitions keep their
  captured cues. A member that later fails is runtime health; nothing is
  rolled back.
- A strip's volume and mute are the source's own, with the program scene's entry over them while that scene is in Own levels (ADR-0091 decision 3): `rbs-record` builds them in one place (`mix_of`) for start, `Studio::update` and `Studio::set_mix`, so a scene switch sends the scene's levels through the existing parameter send and the mixer's 10 ms ramp. Only the program scene of the canvas that owns the mixer sets levels; the preview scene, a nested scene's own levels and a following canvas's scene never do. While a program copy is held (ADR-0063) the real scene's levels apply. The mixer itself does not know about scenes.
- `MixerParams::master` is set by the studio from the canvas's master volume and mute (0 while muted, ADR-0081, scene model spec); the mixer does not know about either.
- Meters are post-fader: a strip's meter gets the peak of its input times its gain, the master meter the peak of the output, per channel. A strip's meter records once per block whatever the outputs. A strip or master without a meter (`None`) takes add-only loops: the same lanes and the same samples written, but no peak or sum of squares is kept and `record_block` is not called (F-15a of the 2026-11 resource audit; the `Option` is the only test, once per strip and channel per block). The studio keeps a meter per audio source and one for the master, but puts them in the mixer's parameters only while something reads them (F-15b): `rbs-record` `Studio::set_meters_on`, which the studio host calls with true while the Mixer is shown in a window that is not hidden (the app sends `SetMetersUi`; every window hidden with Keep RBS running counts as not shown) or a control client subscribes to `audio.levels`, checked once per control round. A repeat sends nothing; a change is one parameter send. Putting them back first clears both banks of every meter, so a peak or clip kept from before they came off is not shown as new (`rbs-record` `tests/meters.rs`). A Studio starts with meters on, so a front end that never says otherwise (the CLI) keeps them.
- **Monitor** (ADR-0097 decisions 5 and 6). The `monitor` output is always declared; the mixer writes it only while a scheduled node reads it (`Outputs::is_linked(1)`), so an unread monitor costs one check per block and no accumulation. Linking or unlinking it is a schedule swap that keeps the node, so every ramp continues. Each strip has, besides its fader (gain and mute), a mix send and a monitor send, each 0 or 1 and ramped over `ramp` like the fader: the mix send is 0 for `Only` while the monitor is read and 1 otherwise (so `Only` is `Off` while nothing monitors, including while the monitor's output node failed and waits for a restart, and its stored gain is kept; while solo is on, an `Only` strip that is not soloed is heard nowhere); the monitor send is 1 while the monitor is read and the strip is heard there, that is soloed when any strip is soloed (a soloed `Off` strip included), else not `Off`. The mix is `sum(input x fader x mix send) x master`; the monitor is `sum(input x fader x monitor send)`, after the strip's fader and mute and before (without) the master. A change of target re-ramps from the current value; taking the same target again (new parameters, or the monitor link changing) leaves a ramp running unchanged. Strips with both sends steady at their defaults (mix 1, monitor 0) take the same per-sample path as before the monitor existed. A strip muted and settled at gain 0 with those sends adds nothing and its meter records a silent block, without a pass over its samples. The mix loops keep 8 partial peaks and sums so they vectorise: the samples written are exactly those of a per-frame loop, only the meters' sums of squares add up in another order (last bits). A strip finds its meter by its index in the parameters, taken with them, not by a search per block. The monitor mix is accumulated in a buffer allocated in `new` and copied to the pin, so linking allocates nothing.

- **Buses** (ADR-0097 decisions 6, 9 and 10, ADR-0170 decisions 1 and 2). The five bus outputs are always declared; the mixer sums a bus only while a scheduled node reads its pin (one `is_linked` check per slot per block, kept as a bit mask), so unread buses cost no pass over samples and linking one is a schedule swap that keeps every ramp. Each strip has a send level to `main` (`main_send`, default 1) and to each bus slot (`sends`, default 0), post-fader, each ramped over `ramp`; `Only` while the monitor is read makes every send 0, not only `main`'s. A read bus is `sum(input x fader x send) x bus gain` (`BusOutput::gain`, ramped, the bus's volume and mute), metered after its gain like the master; the master applies to `main` only. Per strip and read bus with a non-zero send the mixer makes one more pass over the strip's samples (the add-only lane loop); a strip whose fader is settled at 0 adds to no bus. A strip with `main_send` 1 and no read bus takes the same per-sample path as before buses existed. The bus sums are planar buffers of the graph's channel count allocated in `new` (five slots), so linking allocates nothing. A bus pin's first block after it is linked is at the bus's current level, with no fade-in (the consumer is a new output starting). Each read bus is written to its pin in one pass that applies the bus gain. Which collection bus is which slot is the studio's choice (`rbs-record` `studio/buses.rs` `MixBuses`): a new bus takes the first free slot, and a slot keeps its bus while the bus exists, so a running output's pin never changes bus when another bus is added or removed; a removed bus's slot stays silent while a chain still reads it and is given away only after. The studio sends each strip's stored sends (`Canvas::sends`) and each bus's fader with every mixer parameter set (start, `Studio::update`, `set_mix`, `set_solo`); a bus meter is given to the mixer while meters are on (`Studio::bus_meter(name)`) and reads levels only while an output takes the bus.

- **Return tap** (ADR-0206 decision 5, stage 2). Each of the four `return` outputs is a sum slot (slots 5 to 8) that works exactly like a bus slot (summed only while its pin is read, one add-only pass per strip with a non-zero send, absent from the pass otherwise, a first block at its current level, no allocation) with its own send per strip, `Strip::return_sends[tap]` (default 0, post-fader, ramped over `ramp`), and its own fader and meter, `MixerParams::return_outputs[tap]` (default gain 1). It is not a subtraction from `main`: the host that builds a return sets that tap's send to 0 on every strip of the pairing it serves (one tap per pairing, so each guest has its own mask: the others, including other guests, are heard, ADR-0208 rule 4b) (the exclusion mask, by pairing, so it follows that pairing's current strips on each parameter set), and to the send it wants on the rest: for chosen sources only those strips (the host's microphone by default) get a send, for the whole mix every other strip gets its `main_send` and the tap's output gain is the master's. A nonlinear stage later on `main` therefore leaves no residue of the guest in the return; a master or bus filter that exists on the mix has to run on the tap as its own instance, and until it does the host refuses a whole-mix return (`mix_has_filters`). Moving the exclusion to another strip, or removing a strip, ramps like any send change. `Only` while the monitor is read sets the return send to 0 like every other send. Measured in the mixer bench (release, cloud Xeon 2.1 GHz, 16 stereo strips): return not read 5.5 to 6.9 us without meters and 13.9 to 14.3 us with meters (before: 6.3 and 14.2, the same within noise); return read by every strip +1.4 us without meters, +3.4 us with meters, 1 strip +1.1 us; for scale, a block is 10 ms. With four taps instead of one (16 stereo strips, cloud machine, 2026-11-30): no taps read 4.2 us without meters and 10.5 us with meters (main before: 4.3 and 10.2, the same within noise); one tap read 7.0 us and 12.6 us.

- **Send tap** (ADR-0246 decision 2). Two more outputs, `send1` and `send2` (pins 11 and 12, sum slots 9 and 10, `MAX_SEND_TAPS`, `SEND_PINS`), work exactly like the return taps: summed only while the pin is read, one add-only pass per strip with a non-zero send, a first block at the current level, no allocation. Each strip has `Strip::device_sends[tap]` (default 0, post-fader, ramped) and the mixer `MixerParams::send_outputs[tap]` (fader and meter of the tap). The studio sets the levels: a send on bus *b* takes each strip's send to *b*, and 0 for a left-out strip; the tap's fader is *b*'s (the master for `main`). A left-out strip gets send 0, never a subtraction. With nothing reading a send pin the pass is unchanged (bench rows `16_stereo_inputs_*_device_send`).

Tests: `crates/rbs-audio/tests/mixer.rs`, `crates/rbs-audio/tests/monitor.rs`, `crates/rbs-audio/tests/buses.rs`.

### Level meter (`rbs_audio::LevelMeter`)

```rust
impl LevelMeter {
    pub fn new(channels: usize) -> Self;              // clamped to 1..=MAX_CHANNELS
    pub fn channels(&self) -> usize;
    pub fn record(&self, channel: usize, peak: f32);  // engine: fetch_max on the f32 bits; NaN, <= 0 and bad channels ignored
    pub fn take(&self) -> Levels;                     // UI: peaks since the last take, reset to 0
}
impl Levels { pub fn channels(&self) -> usize; pub fn peak(&self, c: usize) -> f32; pub fn peak_db(&self, c: usize) -> f32; }
```

`record` and `take` never allocate or wait; a peak recorded between two takes is seen by exactly one take (tests in `meter.rs`). `peak_db` feeds `rbs_ui::meter::Meter::update`.

### Encoder node (`rbs_audio::EncoderNode`)

```rust
impl EncoderNode {
    pub fn new(encoder: Box<dyn AudioEncoder>, packets: usize) -> Self;
    pub fn dropped(&self) -> Arc<AtomicU64>;
}
```

Descriptor `org.rbs.audio.encoder`, kind `Encoder`, input `in` (Audio), output `packets` (Packets). Generic over the runtime. `process` submits the input block (if any), drains into a vector reserved in `new` and passes up to `PER_TICK_EVENTS` packets per tick; up to `packets` wait for the next ticks, more are dropped and counted. The first final tick (`Tick::draining`) without an input block is the end of its input (the queue reader rings once more after its last block on final ticks): the node flushes the encoder there, passes the packets on, counts it (`flushes()`) and takes no block until it is prepared again (ADR-0045); packets the output queue refuses on that last tick and blocks arriving after the flush are counted in `tail_lost()`; the flush may block and allocate on that tick only (ADR-0043 Decision 4). `release` flushes again and discards what it returns: that is a tail lost only when the node left without final ticks (a live edit, a drain that timed out). Submit and drain errors are `NodeError::Backend`.

Built (ADR-0124; `PauseGate`, `HoldGate`): `EncoderNode<G: AudioGate = NoGate>`; `EncoderNode::with_pause(window, block_frames)` makes a recording's node (`rbs_audio::gate`). `NoGate` compiles to the plain submit; `PauseGate` costs one relaxed atomic load (`PauseWindow::version`) and two compares per block away from a window and its fades. The fade's scratch buffer (`MAX_CHANNELS` times the block length) is reserved when the node is built; a part longer than it passes without a fade (`unfaded`). `cargo bench -p rbs-audio --bench encoder` (cloud container, 2026-11-15, three alternating runs each, noisy to about 5%): main 499 / 507 / 479 ns; this change, plain node 495 / 524 / 520 ns, pausable node never paused 505 / 527 / 565 ns. In a pause window it drops the samples (a block straddling an instant is split by sample count, the fractional remainder carried) with a 5 ms fade out and in, made in a scratch buffer reserved in `prepare`, and stamps later blocks earlier by the dropped samples' duration, so the encoder sees one continuous timeline: every adapter treats a gap of a codec frame or more as a discontinuity and restarts its timeline (output ports spec, invariant 8), which would put silence and a step into the file. Holding, it submits silence in place of the input: `EncoderNode::with_hold(switch, block_frames)` makes a stream's node (`HoldGate`: one relaxed load of the `HoldSwitch` per block), and `with_pause(..).and_hold(switch)` a pausable recording's node that a stream may share (one more relaxed load per block). The silence (`block_frames` zeros) is reserved when the node is built and goes out in parts no longer than it, each stamped where its samples start. `cargo bench -p rbs-audio --bench encoder` (cloud container, 2026-11-16, three runs, noisy to about 8%): plain 488 / 466 / 504 ns, pausable 491 / 448 / 516 ns, holdable 454 / 446 / 430 ns, pausable and holdable 508 / 485 / 477 ns; device numbers pending. A stream's node also has the host-only input "hold" (`encoder_hold_descriptor`, ADR-0124 phase 2b): held with a scene, `HoldGate` sends the hold mixer's blocks in place of the program's on one timeline (recording spec, "Hold scene"). Not held, its cost is the same load plus one compare (is a scene's timeline still open?); `AudioGate::HOLDS` keeps the read of "hold" out of every other gate's node.

### Level tap (`rbs_audio::LevelTapNode`, ADR-0231)

```rust
pub const LEVEL_TAP_NODE_TYPE: &str = "org.rbs.audio.level-tap";
pub fn level_tap_descriptor() -> NodeDescriptor;   // Output, input "in" (Audio), no outputs
impl LevelTapNode { pub fn new(meter: Arc<LevelMeter>) -> Self; }
```

An output that records each block's peak and power per channel into the `LevelMeter` (`record_block`) and discards the block. The studio adds one per source that a sound-level rule listens to while the source is not an input of the program mixer, and removes it when the source is heard, no longer listened to or Deactivated. It measures before any fader, so a muted or lowered source reads at its input level while off air; the mixer's strip meter is post-fader once the source is on air. It records whether or not the mixer's meters are on, and keeps the audio branch awake while it exists. With no listened source there is no tap node.

### Bus out (`rbs_audio::BusOutNode`, ADR-0097 decision 6, ADR-0092 decision 2)

```rust
pub const BUS_OUT_NODE_TYPE: &str = "org.rbs.audio.bus-out";
#[non_exhaustive] #[derive(Clone, Default)] pub struct BusOutParams { pub meter: Option<Arc<LevelMeter>> }
impl BusOutNode { pub fn new() -> (Self, ParamSender<BusOutParams>); }
```

Descriptor `org.rbs.audio.bus-out`, kind `AudioFilter`, input `in` (Audio), output `out` (Audio). The stable last node of one bus (recording spec, "Bus filter chains"): every reader of the bus links it, so a chain edit upstream never relinks a reader. `process` takes the newest parameters (one relaxed load when none are pending), copies the input block to its output with the input's timestamp and, while `meter` is set, records each channel's peak and power into it like the level tap (one pass over the samples); with no input block it publishes nothing. A block whose format or length is not the graph's is dropped and counted (`invalid_inputs`). No allocation after `prepare`, no latency, no state but the parameters. Tests: `crates/rbs-audio/tests/bus_out.rs` (copy and timestamp, metering only while a meter is set, nothing without an input, wrong format counted, allocation guard).

### Meter sink (`rbs_audio::MeterSinkNode`, ADR-0041)

```rust
pub const METER_SINK_NODE_TYPE: &str = "org.rbs.audio.meter-sink";
pub fn meter_sink_descriptor() -> NodeDescriptor;   // Output, input "in" (Audio), no outputs
impl MeterSinkNode { pub fn new() -> Self; }
```

Generic over the runtime; runs in the mixer's partition (no queue). `process` does nothing: the node only gives the scheduler a path to an output, so a mixer whose meters a UI shows runs while nothing records or plays. `prepare` and `release` do nothing. The studio keeps it in its own graph for its life but sends it to the engine only while the audio branch is awake (ADR-0169, recording spec "Audio branch rest"): while it is left out and nothing else reads the mixer, the plan leaves out the mixer, its inputs and their filters (`SkipReason::NoSink`) and the audio partition has no worker.

### Loudness meter (`rbs_audio::loudness`, ADR-0092 stage 1)

```rust
pub struct LoudnessMeter;                          // pure DSP, no graph types
impl LoudnessMeter {
    pub fn new(format: AudioFormat) -> Self;       // allocates (about 35 KiB)
    pub fn process(&mut self, channels: &[&[f32]], frames: usize); // real-time safe
    pub fn loudness(&self) -> Loudness;
    pub fn reset(&mut self);                       // real-time safe
    pub fn clear(&mut self);                       // reset plus the filter states
    pub fn oversampling(&self) -> usize;
}
pub struct Loudness { pub momentary: f32, pub short_term: f32, pub integrated: f32,
    pub range: f32, pub true_peak: f32, pub max_momentary: f32, pub max_short_term: f32 }
pub const LOUDNESS_TAP_NODE_TYPE: &str = "org.rbs.audio.loudness-tap";
pub fn loudness_tap_descriptor() -> NodeDescriptor; // Output, input "in" (Audio), no outputs
impl LoudnessTapNode {
    pub fn new(config: AudioGraphConfig) -> (Self, Arc<LoudnessReadout>, Arc<LoudnessTapStats>);
}
impl LoudnessReadout { pub fn get(&self) -> Loudness; pub fn reset(&self); }
```

ITU-R BS.1770-4 and EBU R 128 (EBU Tech 3341 "EBU Mode", Tech 3342 loudness range). Values are LUFS (momentary, short-term, integrated and their maxima), LU (range) and dBTP (true peak). A value with no data (silence, a window not yet full since the meter started or was reset) is negative infinity, never NaN.

- **K-weighting.** The two biquads of BS.1770-4 (shelf: 1681.97 Hz, Q 0.7072, +4.0 dB; RLB high-pass: 38.135 Hz, Q 0.5003) derived for the graph's rate by the bilinear transform with prewarping; at 48 kHz they match the BS.1770 table to 1e-6 (unit test). Coefficients are computed in f64 and the two stages run in f32, one state per channel.
- **Channels.** Weight 1.0 for mono, stereo, front and discrete channels, 1.41 for the side surrounds (`Ls`, `Rs` of 5.1 and 7.1), 0 for LFE. A mono graph is one loudspeaker: the same sine reads 3 dB lower than on a stereo pair.
- **Windows.** The weighted sum of squares is kept per 10 ms of samples (a step; `round(rate / 100)` frames), independent of `block_frames`. Momentary is the last 40 steps (400 ms), short-term the last 300 (3 s); both are ungated and updated every step, so the maxima of Tech 3341 cases 11 and 14 read within 0.1 LU.
- **Integrated.** Every 100 ms (every tenth step) the momentary block is a gating block (400 ms, 75 % overlap). Blocks above -70 LUFS go into a fixed histogram of 0.1 LU bins from -70 to +30 LUFS that keeps the count and the energy sum of each bin. Integrated loudness is the power mean of the blocks above the relative gate, 10 LU below the power mean of all blocks above -70; the bin holding the gate is kept when its own mean is above it. Recomputed every 100 ms by a scan of 1000 bins.
- **Range.** Every 100 ms the short-term value goes into a second histogram of the same shape (absolute gate -70 LUFS). The range is the 95th minus the 10th percentile (nearest rank, as the Tech 3342 MATLAB code) of the values above the relative gate 20 LU below their power mean; each bin's value is the loudness of its mean energy. 0 while fewer than two values pass the gates.
- **True peak.** Oversampling by 4 below 96 kHz, 2 from 96 kHz, 1 (the sample peak) from 192 kHz: the interpolated rate stays at least 176.4 kHz. A polyphase Kaiser-windowed sinc with 12 taps per phase (48 at 4x, as the BS.1770 example filter), each phase normalised to unity at DC. The maximum since the reset is kept. The oversampling of a channel's block is skipped when it cannot raise that maximum: when the largest absolute sample of the block and of the interpolator's history before it, times the largest sum of absolute coefficients of any phase (with a 1e-4 margin for rounding), is at most the maximum; the history still moves on. The result is exact, and most blocks after the loudest moment skip. The K-weighting filters channels in pairs, bit-exact (the true-peak loop itself is unchanged: a phases-together layout was faster on x86 but slower on the M4).
- **Reset.** `reset` restarts the measurement: windows, histograms, maxima and the true-peak interpolator's history; the K-weighting states continue. It allocates nothing.
- **Tap node.** A sink in the partition of the node it reads (no queue). `process` takes a pending reset, measures the block (a block whose format is not the graph's, or longer than `block_frames`, is ignored and counted in `invalid_inputs`; no block, no measurement) and stores the values in the readout, one atomic per value: a reader may see two neighbouring blocks' values together, never a torn one. It changes nothing in the graph it reads, so adding or removing it does not affect any other consumer.

### Sync probe (`rbs_audio::SyncProbeNode`, ADR-0126 decision 3)

```rust
pub const SYNC_PROBE_NODE_TYPE: &str = "org.rbs.audio.sync-probe";
pub const SYNC_PROBE_STEP: Duration;                      // 1 ms
pub fn sync_probe_descriptor() -> NodeDescriptor;         // Output, one audio input "in"
impl SyncProbeNode {
    pub fn new(config: AudioGraphConfig, window: Duration) -> (Self, Arc<SyncProbeLog>); // allocates
}
impl SyncProbeLog {
    pub fn capacity(&self) -> usize; pub fn len(&self) -> usize; pub fn is_empty(&self) -> bool;
    pub fn dropped(&self) -> u64; pub fn invalid_inputs(&self) -> u64;
    pub fn read_from(&self, from: usize, out: &mut Vec<(i64, f32)>) -> usize; // returns the next `from`
}
pub struct SubBlockEnergy;                                // pure arithmetic, no graph types
impl SubBlockEnergy {
    pub fn new(format: AudioFormat) -> Self;
    pub fn add(&mut self, channels: &[&[f32]], frames: usize, time_ns: u64, emit: impl FnMut(u64, f32));
}
```

- **What it logs.** For every `round_down(rate / 1000)` frames (1 ms at 48 kHz; at least 1 frame) the mean square over all channels and frames, with the master time of the sub-block's first frame. Sub-blocks span block boundaries. A block continues the previous one when its time is within one frame of where that one ended; the sub-block times then follow from frame counts, not from each block's time. Otherwise (a gap, or the first block) the partial sub-block is dropped and counting restarts at the block's time.
- **Time.** A block's time is `AudioGraphConfig::block_time(tick)`, the time the program uses for it, so on the tap of a source it includes that source's sync offset.
- **Log.** A fixed array of atomics sized at `new` for `window + one block period + 1 ms` entries and a published length (release/acquire). One writer (`process`), any number of readers. A full log counts later sub-blocks in `dropped`; it never wraps.
- **Node.** A sink in the partition of the node it reads (no queue). A block whose format is not the graph's, or longer than `block_frames`, is ignored and counted in `invalid_inputs`; no block, nothing logged. It changes nothing in the graph it reads. It exists only while a measurement runs.
- **Hot path.** `process` and `add` do not allocate (allocation-guard test). `cargo bench -p rbs-audio --bench sync_probe`: at most 10 µs per 10 ms block at 48 kHz stereo; measured 1.04 µs (48 kHz stereo), 1.94 µs (5.1) and 2.10 µs (96 kHz stereo) on the cloud development container, 2026-11-16.

### Output node (`rbs_audio::OutputNode`, ADR-0097 decision 3)

```rust
pub const OUTPUT_NODE_TYPE: &str = "org.rbs.audio.output";
pub const DEFAULT_OUTPUT_TARGET: Duration;        // 30 ms
pub const MAX_OUTPUT_VOLUME: f32;                 // 1.0
pub const OUTPUT_VOLUME_RAMP: Duration;           // 20 ms from 0 to full scale
pub fn output_descriptor() -> NodeDescriptor;     // Output, input "in" (Audio), no outputs
impl OutputNode {
    pub fn new(output: Box<dyn AudioOutput>, config: AudioGraphConfig, target: Duration)
        -> (Self, ParamSender<OutputParams>, Arc<OutputNodeStats>);    // OutputMix::Stereo
    pub fn with_mix(output: Box<dyn AudioOutput>, config: AudioGraphConfig, target: Duration,
        mix: OutputMix) -> (Self, ParamSender<OutputParams>, Arc<OutputNodeStats>);
    pub fn latency(&self) -> Duration;            // graph latency + target + device latency
}
#[non_exhaustive] pub struct OutputParams { pub volume: f32 }   // UNITY, with_volume(v)
#[non_exhaustive] pub enum OutputMix { Stereo /* default */, Mono }   // ADR-0246 decision 4
impl OutputNodeStats { pub fn read(&self) -> OutputCounters; }
#[non_exhaustive] pub struct OutputCounters { pub blocks: u64, pub frames_out: u64,
    pub primes: u64, pub skipped_frames: u64, pub overflow_frames: u64,
    pub invalid_inputs: u64, pub fill: u64, pub correction_ppm: i64 }
```

Plays the blocks on its input on an `AudioOutput` (audio I/O port, "Audio output"), for monitoring. Generic over the runtime; runs in the partition of the node that feeds it (no queue).

- **Lifecycle.** `new` keeps the output opened (Standby). `prepare` takes the output's ring producer (once; a later `prepare` reuses it), allocates the FIFO, kernel and scratch, and starts the output; `release` stops it. Start errors: `EndpointLost`, `EndpointNotFound`, `PermissionDenied`, `FormatChanged` are `Permanent`; the rest `Failed`. In `process`, `status()` errors end the node the same way (`EndpointLost` and `FormatChanged` `Permanent`, else `Backend`); the host reopens it (ADR-0097 decision 4). A failing output node never holds up its partition: nothing waits on it.
- **FIFO.** Each block of the graph format goes into a planar FIFO of graph frames (8 blocks plus the window); a block of another format is ignored (`invalid_inputs`); a full FIFO drops its oldest frames (`overflow_frames`). The first `BEFORE` frames after `prepare` are silence, so the window has its history from the first frame.
- **Ring target.** The node steers the ring's fill (`OutputProducer::queued`, device frames, measured before each block's push) towards the target: `target` at the device rate, at least two blocks and at most half the ring. When the FIFO has audio for the window and the ring has never been filled, or is empty (an underrun), silence is pushed up to the target (`primes`). When the ring holds more than twice the target (the device stalled), graph frames are skipped, up to the excess (`skipped_frames`). Otherwise the fill is smoothed (`fill += (queued - fill) / 32` per block, so the device's burst-wise pulls do not steer the rate).
- **Steering.** `correction = clamp((fill - target) / device_rate x STEER_GAIN, ±MAX_CORRECTION)` (the input node's constants), and the resampler steps `graph_rate / device_rate x (1 + correction)` graph frames per device frame: a ring above the target gives the device fewer frames. `correction_ppm` reports the last block's value; its mean cancels the device's drift. A skip sets the smoothed fill to the fill expected without the skipped frames, so the error does not stay high for the smoothing time.
- **Copy mode** (ADR-0220). When the device rate equals the graph rate the node copies whole FIFO frames (it starts at `p = BEFORE`, a whole frame) and does not correct while `|fill - target|` stays within `OUTPUT_COPY_BAND` (2 ms); outside it slews one frame as the input node does, at step `1 + SLEW` when the fill is above the target. A prime cancels a slew and rounds the position. The loop stops where the FIFO runs out, as with the sinc. `copy_frames`, `slews` and `fill_error_us` report it; device pulls of 512 and 1024 frames against 480-frame blocks slew at most three times a minute without drift (test).
- **Resampling and channels.** The input node's kernel (graph rate to device rate) and channel matrix (graph layout to device layout; device channels past `MAX_CHANNELS` are silent). Each device frame is multiplied by the volume, which moves towards `OutputParams::volume` (clamped to `0..=MAX_OUTPUT_VOLUME`) by at most full scale per `OUTPUT_VOLUME_RAMP`; it starts at 0, so the first audio fades in.
- **Channel mix** (ADR-0246 decision 4). The matrix is built once in `with_mix`: `Stereo` is `matrix(graph, device)`; `Mono` is `matrix(Mono, device)` composed with `matrix(graph, Mono)`, the channels averaged and fed to the device's front left and right. A Mono node takes the general matrix loop instead of the copy route (bench row `device_48k_stereo_mono_mix`); `process` is unchanged. Device sends use it; the monitor is always `Stereo`.
- **Latency.** The device plays the graph's audio `latency()` after real time, plus up to a block; it is not a low-latency path (ADR-0097 decision 3).

## Errors and failure behaviour

- `AudioGraphError` (non-exhaustive): `InvalidFormat`, `BlockFrames`, `Latency`; construction only.
- Node errors follow the executor's rules (bypass after the failure limit, restart with back-off). A bypassed input is silence for the mixer; a bypassed mixer produces no block, which the audio queue reader fills with silence for the encoder.

## Performance requirements

Hot path (audio thread, every 10 ms): no allocation, blocking, I/O or locks in `process` of the input, mixer and output nodes, the queue endpoints, `AudioOut` and `Inputs::audio`; the encoder node allocates only what its encoder's `drain` does (tested with the allocation guard in `tests/pipeline.rs` and `rbs-graph/tests/audio.rs`). Budgets on the reference VM, `cargo bench -p rbs-audio --bench nodes` ([performance budgets](performance-budgets.md)): input node at most 50 µs per block (27 µs at 48 kHz mono, 35 µs at 44.1 kHz stereo; the reference adapter's sine generation adds about 20 to 35 µs in the `adapter_*` cases; Darwin arm64, 2026-11-19, same `cargo bench -p rbs-audio --bench nodes` run: `audio_input_split/sinc_48k_to_48k_mono` 7.16 µs for `coefficients` plus `apply` over 480 frames of one channel at a 1:1 step, `matrix_mono_to_stereo` 743 ns for a bench copy of the mono-to-stereo dot, and `node_48k_mono` 11.18 µs; the 27 µs figure stays the reference VM measurement and this run does not split it); mixer of 16 stereo inputs with meters at most 30 µs (13 µs; on the cloud development container, 2026-11-18, the bench tick with its 16 source nodes went from 59.9 µs to 11.1 µs with the vectorised loops, 61.9 to 22.1 µs with 4 monitored, 58.8 to 7.1 µs with 8 of 16 muted; with 4 of them monitored and the monitor read, 14.6 µs against 11.5 µs unmonitored on the cloud development container, 2026-11-10); output node from the 48 kHz stereo graph at most 50 µs (measured 32 µs to a 48 kHz and 30 µs to a 44.1 kHz stereo device on the cloud development container, 2026-11-10; the reference VM figure comes with the mixer's monitor output). Loudness meter (`cargo bench -p rbs-audio --bench loudness`), at most 50 µs per 10 ms block at 48 kHz stereo (0.5 % of the block): measured 19.7 µs at 48 kHz stereo, 10.4 µs mono, 57.7 µs 5.1 and 23.3 µs at 96 kHz stereo (2x true peak) on the cloud development container, 2026-11-14; the 4x true peak is about three quarters of it. On 2026-11-18 with the exact skip and K-weighting in pairs, main against this change: cloud container 18.4 to 16.8 µs at 48 kHz stereo, 14.4 to 8.8 µs at 192 kHz; M4 Pro 6.9 to 6.3 µs stereo, 20.5 to 18.5 µs 5.1, 9.5 to 5.9 µs at 192 kHz, but mono 3.6 to 4.5 µs; Windows x86 (SC-PC) 11.3 to 10.6 µs stereo, mono 6.1 to 6.9 µs, 5.1 34.4 to 38.3 µs. Blocks 6 dB below an earlier peak (`48k_stereo_480_below_max`, oversampling skipped): 18.7 to 2.3 µs (cloud), 6.9 to 1.6 µs (M4), 11.9 to 1.7 µs (SC-PC). Nothing of it runs while loudness is off (no node).

## Conformance tests

`crates/rbs-audio/tests/` (`input.rs`, `mixer.rs`, `monitor.rs`: modes, solo, mute and no master on the monitor, `Only` off the mix by a ramp only while the monitor is read, an unread monitor gets nothing, ramps continuing across the link swap, no allocation; `output.rs`: devices drifting by ±100 and ±1000 ppm steered with no underrun or skip after the first prime and the mean correction cancelling the drift, a mono graph on a 44.1 kHz stereo device, underrun and stalled-device recovery, volume ramp, no allocation per block; `pipeline.rs`: two reference-adapter inputs with a drifting device clock, one at 44.1 kHz, through mixer and audio queue to an encoder node, contiguous 10 ms blocks on the grid with no resync, queue overflow or fill, and no allocation per block on either partition), `loudness.rs`: EBU Tech 3341 (2023) table 1 cases 1 to 6, 9, 11, 12, 14 and 15 to 23 and Tech 3342 (2023) table 1 cases 1 to 4, generated in the test from their definitions, within the documents' tolerances (M, S, I ±0.1 LU; LRA ±1 LU; true peak +0.2/-0.4 dB), with blocks of 480, 512 and 1 frame, at 44.1 and 96 kHz as well, mono, silence and reset, and no allocation in `process` or `reset`; the programme-based cases need the EBU's recordings and are not run), unit tests in `config.rs`, `meter.rs`, `resample.rs` and `loudness/`; `crates/rbs-graph/tests/audio.rs`; `crates/rbs-engine/src/worker.rs` (`a_stream_worker_*`).

Hardware check (`cargo run --release -p rbs-app --example audio_graph -- <seconds>`): the default microphone and system loopback through input nodes, mixer, audio queue and the platform AAC encoder on the real engine workers. Windows (WASAPI + Media Foundation AAC, Shure MV7+ and NVIDIA HDMI loopback, 2026-11-03): 30 s idle and 60 s with all 32 cores busy both pass with no resync, read error, queue overflow, late audio tick or irregular packet, packet counts as expected, thread grant `RealTime`. Late frames occur only in the first second (before the first packets arrive). Under full load the loopback had 483 gap frames filled and the microphone's correction peaked at 409 ppm, settling within seconds.

## Implementation status

What is built, as the status page summarised it on 2026-12-04.

- **Loudness** (from the status page, 2026-12-04): Loudness stage 1 is in (ADR-0092 Accepted): BS.1770 meter in `rbs-audio`, a tap on the main mix, `loudness.*` in the control API (protocol 1.47); the Mixer's loudness bar, number, true-peak dot and details on the master, the master's menu and Settings › Audio › Loudness with the saved target and true-peak limit (protocol 1.59). The leveler (stage 3) is the Leveler audio filter on the master chain (ADR-0271). Per-recording measurement (stage 2) is not built.
- **Scene levels** (from the status page, 2026-12-04): ADR-0091 Accepted 2026-11-14 (review round 2 recorded, owner approved). Model, scene format 17, the mix on a switch and the control API `scene.audio.*` (protocol 1.48) are in the tree. The visual stage (the Mixer's scene mark and This scene menu, Properties › Sound, the Scenes row mark and Own levels in the scene menus; the window's faders edit the program scene's levels) is built (`rbs-app` `shared_levels.rs`, the Mixer and Properties in `studio.slint`)
- **A different mix for the stream, the recording and the headphones** (from the status page, 2026-12-04): ADR-0097 Accepted. Headphones (monitor) are in the tree. A strip still has one mix for stream and recording. ADR-0170 Accepted (six buses, multi-track recording). Bus and send data are in the scene model and document (format 29); the mixer sums the buses outputs read, and a stream or recording takes one bus by name (output profile `audio_bus` / `audio_tracks`, control API 1.103). A recording writes one named track per bus of its `audio_tracks` (Matroska, MP4, MOV; one encoder per track in one chain). Since then the bus filter chains (Filters… on a track or Master in the Mixer, protocol 1.166) and the Send levels card are built; see the ADR-0170 line in `docs/adr/implementation.toml`

## Open questions

- Adaptive graph latency, and a low-latency monitoring path once the port has audio output.
- Buses and tracks (several mixes for several outputs, multi-track recording); fading out an input that leaves.
- Starting several inputs in parallel instead of serially in `apply`; reopening a stream after `FormatChanged`.
- Whether moving the per-packet run logic of the adapters into the port (audio-io open item) changes the time map's input.
