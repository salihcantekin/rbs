# Recording protection

Status: Draft. Decision: [ADR-0090](../adr/0090-recording-protection-disk-lag-and-adaptive-bitrate.md) (Accepted). This spec covers phase one and the stream's adaptive bitrate (decision 5); later phases are listed at the end.

## Purpose

Warn early, while a take runs, when a disk a recording writes to is about to fill, when an output loses frames, when the render or audio worker is late, or when system memory is low; and end a recording cleanly before its disk is full. Nothing about it runs while nothing records or streams.

## Parts and layers

| Part | Crate | Notes |
| --- | --- | --- |
| `Guard` (pure state machine), `ProtectionSettings`, `Sample`, `GuardStatus` | `rbs-record` (`protection`) | No OS call, no clock read, no thread. Tested with synthetic samples |
| `SystemProbe` port, `ProbeWorker` (one worker thread, request cadence, timeout) | `rbs-record` (`protection`) | Takes the caller's master-clock time |
| OS readings (`volume_space`, `available_memory`) | `rbs-system-probe` (adapter support) | Plain functions, read-only OS information; `unsafe` FFI with `// SAFETY:` comments; no other RBS crate; `libc` and `windows-sys` only |
| Host wiring, `protection.status`, `protection.changed` | `rbs-app` (`studio_host::protection`) | `SystemProbeFactory::os()` in the app, a fake in tests |

## Lifetime and cost

- A guard is created by the studio host when the first recording or stream output of any canvas runs, and dropped in the first host round after the last one ended. The replay buffer and the virtual camera do not create one.
- While a guard runs, the host steps it once a second on the master clock through the control loop's existing `wait`; no timer of its own.
- One probe worker thread per guard. A request (every recording folder, then memory) goes out every 5 s (`PROBE_INTERVAL`) and is taken on a later step without waiting. A request unanswered after 10 s (`PROBE_TIMEOUT`) makes disk and memory `unavailable` (reported once per request); later requests are skipped and counted until it answers. Dropping the worker closes its channel and joins it only when no request is pending, so a hung drive never holds the control thread.
- No hot-path structure is written. The guard reads `Studio::output_counters` (atomics the nodes already keep).

## Inputs

Per running output, from `Progress` counted from the output's start:

- frames lost = `export_drops + encoder_skipped + encoder_drops`, plus `transport_drops` for a stream;
- `late_render_ticks` and `late_audio_ticks` (worker-wide, the same for every output; reported as `render` and `audio`, not per output).

`backlog_peak` is not used (a run-long maximum). Per probe answer: each recording folder's volume key and free bytes, and available memory.

## Rules (defaults in `ProtectionSettings::default()`)

| Setting | Default | Meaning |
| --- | --- | --- |
| `notice_minutes` | 30 | Disk `notice` below this much time left |
| `warning_minutes` | 3 | Disk `warning` below this much time left |
| `reserve_bytes` | 1 GiB | Disk `critical` at or below this free space |
| `at_critical` | stop cleanly | Or warn only |
| `lag_limit` | 1 per second | Lost frames per second above which an output lags |
| `lag_seconds` | 3 | Seconds in a row to start and to stop lagging |
| `min_memory_bytes` | 1 GiB | Memory `warning` below this |
| `rate_window` | 60 s | Free-space readings the write rate is measured over |

- **Disk, per volume.** The write rate is the fall of free space between the oldest and newest readings in the window, with at least three readings; with fewer, or when free space does not fall, there is no time left estimate and only `critical` can be reached. Time left = (free − reserve) / rate. A level falls back only with a margin: 20 % more time left than the threshold, or free space above the reserve plus 10 %. A volume no running recording uses is forgotten.
- **Critical, stop cleanly.** Every recording on that volume (any canvas) is asked once to end through the host's normal stop (`end_recording`, then `stop_recording` when the tail is in, ADR-0045). Its separate audio files end with it. The user gets the sentence at once through the app's error notice, and the recording's summary `failure` (`record.state` `last.failure`) is that sentence. Streams are never stopped by the guard.
- **Lag.** Per output and for `render` and `audio`: lagging after `lag_seconds` of seconds above `lag_limit`, cleared after `lag_seconds` at or below it. Level `warning`. Phase one only warns: the shedding steps of ADR-0090 decision 4 are inert.
- **Memory.** `warning` below the minimum, cleared above it plus 10 %. macOS reports `unavailable` in phase one.
- **Telling the user.** Each item that reaches `warning` or `critical` (or a higher level than before) is written to the developer log and shown once with the existing error notice; a protection stop is told by its own sentence. `notice` is only in the API state. Lag, render and audio are told by cause through the problem watch below, not by the guard's generic sentence.

## Problems by cause and the Program panel strip (ADR-0237)

`rbs-studio-host` `studio_host::problems::ProblemWatch` (pure) is stepped in the same round as the guard, only while a guard runs. It reads the guard's alerts, each output's `encoder_skipped + encoder_drops`, `export_drops` and (streams) the running destinations' `transport_drops`, each running stream destination's state, and the on-air scene's and global sources that are visible or heard, Active and failed.

| Problem | When | Level | Button |
| --- | --- | --- | --- |
| Lag, cause `encoder` / `gpu` / `network` | the guard's lag (1 lost frame/s for 3 s, cleared after 3 s); the cause is the counter that grew most over the last 3 s | warning | encoding card / Stats panel / stream encoding card |
| Render, audio, memory | the guard's alerts | warning | Stats panel |
| Disk | the guard's `warning` or `critical` | warning / critical | `recording.folder` |
| Connection | a destination `Reconnecting` 3 s, or still `Connecting` 10 s after its start | critical | `settings.stream.connection` |
| Destination failed | a destination `Failed` while others go on | critical | `settings.stream.connection` |
| Source | a failed on-air source for 3 s | warning | its source settings |

A network lag of a stream that also has a connection problem is not listed twice. A problem stays listed at least 10 s after it appeared (`STRIP_HOLD`). The host sends `Update::Problems` (most severe first) only when the list changes, and an empty list when the take ends. Each problem is told once with the error notice (disk and memory by the guard, a failed destination by its own notice). When the take ends and it had problems, one notice gives the count and the first one's sentence. None of this is in `protection.status` (owner, 2026-12-11: no API change).

The window shows the most severe problem of each canvas as the `ProblemStrip` on the panel of that canvas's on-air picture (`ui-design-system.md`), and tones the line round the picture; Settings › General › Problems turns the strip off (`app.toml` `show_problems`).

## Control API (protocol 1.49)

`protection.status` (scope `read`) answers a snapshot (`seq` of `protection.changed`):

```json
{"guarded": true, "level": "critical",
 "disks": [{"level": "critical", "free_bytes": 429496729, "recordings": ["main"]}],
 "outputs": [{"canvas": "main", "output": "record", "level": "ok"}],
 "render": "ok", "audio": "ok",
 "memory": {"level": "unavailable"},
 "alerts": [{"kind": "disk", "level": "critical",
             "text": "Recording stopped before the disk was full: 0.4 GiB left on the disk."}]}
```

- `level` values: `unavailable`, `ok`, `notice`, `warning`, `critical`. A client treats an unknown level as `warning`. The top-level `level` is the highest of everything; `unavailable` never raises it.
- `kind` values: `disk`, `lag`, `render`, `audio`, `memory`. `canvas` and `output` are set on a `lag` alert.
- `free_bytes` and `available_bytes` are rounded down to a tenth of a GiB and `seconds_left` to whole minutes, so the state changes about once a minute, not every second. Optional fields are absent when unknown.
- `alerts`: every item at `notice` or above, and a disk that could not be read, most severe first.
- `guarded` is false and the lists empty while no guard runs.
- `protection.changed` (state topic, scope `read`, no object id) carries the same object whenever it changes. Nothing is published while no guard runs and the state is unchanged.
- There is no method to change the settings or to turn the guard off in this version.

## Adaptive stream bitrate (ADR-0090 decision 5, protocol 1.159)

Owner scope (2026-12-18, need check "build smaller"): streams only, one switch, the existing lag rule and the encoder's existing bitrate channel. Recording, the shedding list and the `[protection]` settings card stay parked.

- **Switch.** Settings › Stream › While live › "Lower bitrate when the network is slow" (`stream.adaptive-bitrate`), stored as `adaptive_bitrate = true` in the output profile's stream section (omitted while off, the default; an optional key, the section's format version stays) and `adaptive_bitrate` in `stream` of `settings.get/set/changed`. A live stream keeps what it started with; the next Go live uses a change. Each destination inherits it; a destination with its own encoding adapts on its own encoder.
- **When it can adapt.** The stream's video chain is its own (not shared), its rate control is CBR (padded or not) and its adapter lists `bitrate` in `codec.reconfigure`. Then the chain's encoder gets the bitrate channel of ADR-0139 decision 8 (`VideoEncoderNode::with_bitrate_changes`): one more relaxed atomic load per frame beside the keyframe request it already reads. Otherwise it is `unavailable` with the reason `not_cbr`, `not_supported` or `shared`, told once a take with the error notice. A stream that starts on a running recording's encoder is `shared` for the take. When a recording (or another destination) joins a stream's chain later, the studio asks the encoder for the configured bitrate before the next frame, the stream is `shared` while both run, and it adapts again from the configured bitrate when it is the chain's only user (ADR-0047 decision 6: a shared encoder never follows one output).
- **Controller.** `rbs_record::protection::AdaptiveBitrate`, pure, stepped by the host's guard round once a second with the stream's network losses (`transport_drops`, per destination). Only the network counts: encoder or GPU losses are not helped by a lower bitrate. It lags by the guard's lag rule (above 1 per second for 3 s, cleared after 3 s at or below). While lagging it lowers one step (20 % of the configured bitrate) at most once per 10 s, down to 40 %; after 30 s without lag it raises one step, and each later step up waits another 30 s, up to the configured bitrate (`AdaptiveSettings::default()`). The studio applies a change through `Studio::set_adaptive_bitrate`, never above the configured bitrate.
- **Telling the user.** Each change is a developer log line (`Record`, info). The first lowering of a take is told once with the error notice ("The stream's bitrate was lowered to N kbit/s ..."). `protection.status` shows it per stream output: `bitrate: {configured_bps, current_bps}` while it can adapt, `bitrate: {unavailable}` while it cannot, absent for a recording or with the switch off. ADR-0237's network lag problem stays as it is.
- **Cost.** Off: no channel, no controller, no reads (P13). On: the controller runs in the guard's existing once-a-second round; the encoder reads one more atomic per frame (hot path, measured: `rbs-nodes` bench `encoder`, `keyframe_requests` against `bitrate_changes`).

## Tests

- `rbs-record` `protection::guard::tests`: every rule above on synthetic samples and explicit timestamps (no clock, disk or sleep).
- `rbs-record` `protection::adaptive::tests`: steady network, step down per hold to the floor, step up per recover time, lag during recovery, a resumed controller clamped.
- `rbs-record` `tests/all/adaptive_bitrate.rs`: a CBR stream gets the channel and a change reaches the encoder; VBR is `not_cbr`; an adapter without `bitrate` is `not_supported`; a recording joining restores the configured bitrate and makes it `shared`, and it adapts again after the recording ends; off asks nothing.
- `rbs-record` `protection::probe::tests`: cadence, timeout reported once, skipped requests, a late answer, a drop over a hung fake probe that returns at once.
- `rbs-system-probe`: the temporary folder has a volume and free space; a missing folder fails; memory is read or unsupported; `/proc/meminfo` parsing.
- `rbs-studio-host` `studio_host::problems::tests`: causes by counter growth, a recording never blames the network, reconnecting and never-connected destinations, the merged connection lag, the 10 s hold, failed sources, ordering, notices below warning. `tests/studio/record.rs` (`a_recordings_problems_reach_the_window_and_are_counted_when_the_take_ends`): the disk problem reaches the window, the list empties and the count follows when the take ends.
- `rbs-app` `tests/all/problem_strip.rs`: no strip without a problem, the strip and its end, none on the preview scene's panel, stacked under the audio-only strip, the vertical panel's own problem; `below_strip` unit tests.
- `rbs-studio-host` `tests/studio/record.rs` (`a_recording_stops_cleanly_with_the_reason_when_its_disk_reaches_the_reserve`): a fake disk below the reserve; the user is told, `protection.status` shows `critical` with the main recording, the recording stops with the sentence as its summary, the file stays, and the guard is gone afterwards. The engine runs on a `TestClock`; real time bounds only as a hang guard.

## Later phases (not in this tree)

The `[protection]` section of the output profile and its settings card, `settings.get/set` for it, (`protection.acknowledge`, the live-indicator line and toasts for every level are replaced by ADR-0237's strip), events in the finish report, markers (ADR-0089), shedding separate video tracks, adaptive bit rate for recordings and its step, floor and recover settings, the replay buffer evicting earlier under memory pressure, a per-interval backlog counter, macOS available memory, and `rbs-cli` wiring.
