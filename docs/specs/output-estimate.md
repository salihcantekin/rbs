# Output cost estimate

Status: Draft. Decision: [ADR-0087](../adr/0087-output-cost-estimate-and-hardware-limits.md) (Accepted). This spec covers the estimate function (step A), the disk probe and the `calibration.toml` file (step B), the plan of a start and `record.estimate` (step C, control API 1.53), the start gate (control API 1.54) and the calibration run *Test this computer* (step D1, control API 1.55); the export measurement and the UI are later steps, listed at the end.

## Purpose

Say before a start what it will cost on this computer, which resource sets the limit, and how many separate video and audio tracks fit, so a take does not fail or fall to a CPU encoder halfway through. An unknown limit is reported as unknown, never guessed.

## Parts and layers

| Part | Crate | Notes |
| --- | --- | --- |
| `estimate()`, `EstimatePlan`, `Limits`, `Estimate` | `rbs-record` (`estimate`) | Pure: no clock read, no OS call, no thread, no adapter. Tested with synthetic plans |
| `Studio::start_plan`, `Studio::separate_video_plan` | `rbs-record` (`studio::estimate_plan`) | The plan of a start next to what runs, and the adapters' declared capabilities; reads state only, opens nothing |
| `record.estimate` and the host's limits | `rbs-app` (`studio_host`) | Control API 1.53 (the gate 1.54); `calibration.toml` and the disk probe keyed on the profile's recording folder |
| `separate_video_bound`, `gate` (`GateRequest`, `GatePolicy`, `GateDecision`, `GateRefusal`, `LimitCause`) | `rbs-record` (`estimate::gate`) | Pure: the start gate of control API 1.54 over a plan and limits |
| The start gate in the host | `rbs-app` (`studio_host`) | Decided once before the take folder is made; the desktop buttons are older requests until step F |
| `DiskProbe` (free space per folder, short-lived thread, cache) | `rbs-record` (`estimate`) | Takes the caller's master-clock time and a `ReadFreeSpace` function (`rbs-system-probe` in the app, a fake in tests) |
| `calibration.toml` (`CalibrationFile`, `load`, `save`, `for_estimate`, `prune`) | `rbs-app` (`calibration_file`) | Beside `app.toml`, outside the `UserData` library |
| `calibration::run_encoders`, `measure_write_speed`, `CalibrationPlan` | `rbs-record` (`calibration`) | The calibration run (ADR-0087 decision 4, step D1): plain functions over injected `Lanes`, `Clock`, `Pacer`, `WriteSink` and a stop flag; threads belong to the caller |
| `Studio::calibration_plan` | `rbs-record` (`studio::estimate_plan`) | What a run measures: the classes of a start's plan and each class's candidates |
| The run in the host (`calibration.run`, worker and session threads, merge and save) | `rbs-app` (`studio_host::calibration`) | Control API 1.55 |

## Inputs

- **`EstimatePlan`**: what the start would run, outputs already running included.
  - `video`: one `VideoEncode` per encoder session (encoders shared by several outputs, ADR-0047, are listed once): who uses it (`Recording`, `Stream` or `Iso(track)`), the adapter id the selection would pick and whether it is hardware, codec, width, height, frames per second, rate-control class (`cbr`, `vbr`, `cq`), bytes per second written, whether it falls to a CPU encoder (`falls_to_cpu`, ADR-0087 decision 2), the ISO encode worker it runs on and the pooled export buffers it holds.
  - `audio`: one `AudioEncode` per audio encoder, with its user and bytes per second.
  - `images`: image tracks (ADR-0117), listed and not counted against encoders.
  - `active_sources` (count, informational) and `inactive`: marked sources that cannot be kept active.
  - `video_template` and `audio_template`: one more separate track of each kind, with `used_by` an `Iso` track, for the "at most N" count. `None` when the recording has no picture or no sound.
  - `iso_workers`, `tick` (the canvas tick interval), `give_way_share` (ADR-0086 decision 9, `DEFAULT_GIVE_WAY_SHARE`) and `planned_duration` (default `DEFAULT_PLANNED_DURATION`, 1 hour).
- **`Limits`**: what is known about this computer.
  - `adapters`: per adapter id, `adapter.hardware`, `codec.sessions.max` and `codec.video.pixel_rate.max` as declared.
  - `calibration`: the last measurement, already filtered by the reader to adapters that still probe with the same `adapter.version`. Encoder entries are keyed by adapter, codec, size class, frame-rate class and rate-control class, each with the highest session count, the highest pixel rate and the encode time of one frame; export times per size class; the folder's write speed.
  - `free_space`: the cached probe's free space of the recording folder, `None` when unknown.
  - `previous_tick`: the median of the render partition's last previous-tick times, `None` until it is published.

## Classes

- Size class: the smallest of 720, 1080, 1440 and 2160 lines at or above the frame height, else `above-2160`.
- Frame-rate class: 30, 60 or `above-60`, at or below.
- Rate-control class: `cbr`, `vbr`, `cq`.

## Rows

Every row has a resource, an optional scope (the adapter id, or `video`/`audio` for the ceilings), a need, a limit (`None` when unknown or unlimited), a unit, a level (`None` on informational rows) and whether the limit was measured on this computer.

| Resource | Scope | Unit | Need | Limit | Kind |
| --- | --- | --- | --- | --- | --- |
| `encoder_sessions` | adapter | `sessions` | sessions on the adapter | measured, read by `stopped_by` ("Measured encoder entries"), else declared `codec.sessions.max`; absent on hardware is unknown, on software unlimited (level `fits`) | count |
| `encoder_throughput` | hardware adapter | `pixels_per_second` | sum of width × height × fps | measured pixel rate per class (a limit or a lower bound, "Measured encoder entries"), else declared `codec.video.pixel_rate.max`; mixed classes give the limit at which the same share is used | rate |
| `cpu_load` | none | `pixels_per_second` | software video encoders' pixel rate | measured pixel rate of the software encoders; unknown without a calibration | rate |
| `iso_workers` | none | `ratio` | the busiest ISO encode worker: sum of frame time × fps of its tracks | 1.0; unknown without a calibration of every track's class | rate |
| `iso_render_share` | none | `ratio` | (previous tick + export time per track of its size class) / tick | `give_way_share`; unknown until both the previous tick and the export times are known | rate |
| `memory` | none | `bytes` | width × height × 4 × export buffers per ISO video track | none | informational |
| `disk_speed` | none | `bytes_per_second` | sum of all encoders' bytes per second | measured write speed | rate |
| `disk_space` | none | `bytes` | bytes per second × planned duration | free space | `fits` or `heavy` only |
| `iso_ceiling` | `video`, `audio` | `tracks` | separate tracks of that kind | `MAX_ISO_VIDEO` 16, `MAX_ISO_AUDIO` 32 | count |
| `active_sources` | none | `sources` | sources kept active | none | informational |

`iso_workers`, `iso_render_share` and `memory` are present only when the plan has separate video tracks; `encoder_throughput` only for hardware adapters; `cpu_load` only when a video encoder is software.

## Measured encoder entries

Each `[[encoders]]` entry of `calibration.toml` (an `EncoderMeasure`) carries `stopped_by` (`StopReason`), which says what its `sessions` and `pixels_per_second` mean:

| `stopped_by` | Cause | `sessions` means |
| --- | --- | --- |
| `refused` | an open of session `n ≥ 2` refused (`ResourceExhausted` or `Unsupported`) | a session cap: exactly `n - 1` |
| `late` | step `n` failed (a late round or a lost frame) | a throughput limit: `n - 1` keep up |
| `ceiling` | step 24 passed (`SESSION_CEILING`, `MAX_CHAINS + MAX_ISO_VIDEO`; 20, `MAX_OUTPUTS + MAX_ISO_VIDEO`, before ADR-0127 let outputs share chains) | no session cap for any plan |
| `limit` | the series' share or the run's time ended it during step `n ≥ 2` | a lower bound: at least `n - 1` |
| `cancelled` | a cancel during step `n ≥ 2` | a lower bound |
| `error` | an open or encode error after step 1 | a lower bound |

- **`encoder_sessions`, hardware adapter.** The cap is the lowest `sessions` of the adapter's `refused` entries among the plan's classes; the row is measured against it. Without one: when every class the adapter serves in the plan has a `ceiling` entry, the row `fits` (measured, no cap); otherwise the largest `sessions` among the adapter's entries is a lower bound (a session cap belongs to the adapter): a need up to it `fits` (measured), above it the declared `codec.sessions.max` decides, else the row is unknown (`sessions_unknown`).
- **`encoder_sessions`, software adapter**: unlimited unless `codec.sessions.max` is declared.
- **`encoder_throughput` and `cpu_load`** combine the classes by share. A `late` entry's `pixels_per_second` is a limit, any other entry's a lower bound. When the combined share is at most 1 the row is measured; above 1 it is `over` only when every entry in the sum is `late`, else unknown (hardware falls back to a declared `pixel_rate_max` first).
- **A measured 0** (`late` with `sessions = 0`: one session of the class does not keep up) makes the throughput or CPU row `over` with limit 0, never unknown. A refusal at step 1 writes no entry, so `encoder_sessions` is never measured 0.
- An entry written before 1.55 or by hand without `stopped_by` reads as `limit` when `partial` is true and as `late` otherwise.

## Levels

- `HEAVY_SHARE` = 0.7.
- Count: `fits` when need ≤ limit, `over` when need > limit.
- Rate: `fits` when need < 0.7 × limit, `heavy` when 0.7 × limit ≤ need ≤ limit, `over` when need > limit.
- Disk space: as a rate, but `over` is reported as `heavy`; a disk with no room for the start itself is found when files open.
- Unknown limit: level `unknown`, never `over`.
- `Estimate::gate_level` is the same level computed without the `disk_space` row: what a start's gate judges (ADR-0087 decision 2: disk space never refuses a start).
- The plan's level is the worst of `fits`, `heavy` and `over`; the resources with an unknown limit are listed beside it in `unknown`. A track that falls to a CPU encoder raises the plan to at least `heavy`. A marked source that cannot be kept active makes it `over`.

## Reasons

Closed codes, as ADR-0087 decision 7: `unknown`, `no_adapter`, `open_failed`, `sessions`, `sessions_unknown`, `throughput`, `software_fallback`, `cpu_load`, `workers`, `render_share`, `disk_unknown`, `disk_full`, `disk_slow`, `ceiling`, `source_inactive`.

- A row at `heavy` or `over` adds its code (`sessions`, `throughput`, `cpu_load`, `workers`, `render_share`, `disk_slow`, `disk_full`, `ceiling`).
- An unknown row adds `sessions_unknown` (hardware sessions), `disk_unknown` (disk rows) or `unknown` (the rest).
- `Resource::calibration_measures` says whether *Test this computer* can measure the resource (`encoder_sessions`, `encoder_throughput`, `iso_workers`, `cpu_load`, `disk_speed`), so the advice is given only there. Each row also carries `calibrate` (control API 1.57): true while the row is `unknown` and either its resource is one of those, or it is `iso_render_share` and a separate video track's (size class, export format) has no export entry, unless the last run in this app skipped exports as unmeasurable (`gpu_unavailable`, `export_failed`; `Calibration::exports_unmeasurable`). Known and informational rows have `calibrate: false`. `iso_render_share` stays `unknown` until step E, also when every track has an entry. `no_adapter` and `open_failed` come from the start itself, not from this function.

## At most N

`max_video` and `max_audio` count the total separate tracks of that kind (the plan's own included) that fit before the first resource that grows with them becomes `over`.

- The plan is evaluated with n tracks of the kind, n from 0 to the ceiling: the plan's own tracks first, then copies of the template (video copies take workers in turn).
- Resources that grow with video tracks: `encoder_sessions`, `encoder_throughput`, `iso_workers`, `iso_render_share`, `cpu_load`, `disk_speed` and the video ceiling. With audio tracks: `disk_speed` and the audio ceiling.
- `count` is n − 1 at the first n with such a resource `over`, and `limit` is that resource. When none is `over` up to the ceiling, `count` is the ceiling and `limit` is `iso_ceiling`.
- `partial` is true, and `unknown` lists them, when a growing resource is unknown: the count is then an upper bound. The unknown rows of the step where a known row is `over` are left out of `unknown`: they cannot change the count.
- `known_count` is the largest n such that at every step up to n neither the `encoder_sessions` nor the `cpu_load` row (the two that `separate_video_limit` checks) was unknown; a row the plan does not have counts as known, and other rows do not matter (`iso_render_share` stays unknown until the export measurement). `None` when no step beyond 0 was known.
- `count` and `limit` are `None` when no growing resource other than the ceiling is known.
- No template (no picture or no sound): `count` 0.

## Track costs

Each separate track lists what it adds per resource: a video track one session, its pixel rate, its bytes per second, its export memory and, when measured, its export time over the tick; an audio track its bytes per second.

## The studio's plan

`Studio::start_plan(adapters, collection, request)` builds the `EstimatePlan` of a start (`StartPlanRequest`) next to what runs now, and the `DeclaredAdapter` list of the adapters it names. `Studio::separate_video_plan(adapters, collection, start)` is the same with only the separate video files of `start` added. It reads the studio's state and the registries' probe results only; nothing opens.

- Every running video encoder chain is one `VideoEncode` (`Recording`), at the size it was opened with and the canvas frame rate; every running audio chain one `AudioEncode`. Chains used only by the outputs in `request.replacing` are left out. The running separate files are listed as they opened (their encoder, size and worker), unless `request.replacing_separate`.
- Each added output (`PlannedOutput`: its `OutputSettings` and the encoder the user picked, if any) adds nothing when the start would share a running chain (same canvas, settings and resolved size, an adapter that is a candidate, ADR-0047 decision 7); otherwise one `VideoEncode` (`Recording`) on the picked encoder, else the likely one, and one `AudioEncode` at its bit rate (PCM at its bit depth for a lossless one).
- With `request.sound_files`, each source marked for sound is one `AudioEncode` (`Iso`) of 24-bit PCM at the graph's format, and the audio template is one more.
- The files' encoder is the one the selection would most likely use for the start's settings at the canvas size: the first candidate in registry order that a running chain already uses (it is known to open), else the first candidate. The real selection passes over an encoder that refuses to open, so this is a best guess.
- Each source marked for video (`iso::plan`) is one `VideoEncode` (`Iso`) at its picture size, or the canvas size before it has a picture, on the shared engine workers in turn, holding `DOWNLOAD_BUFFERS` export buffers. Image tracks are listed. The template is one more such file at the canvas size.
- Bytes per second: the bit rate over 8 (VBR: the target); constant quality is planned at 0.1 bit per pixel per frame.
- `adapter.hardware` and `codec.sessions.max` come from the registry's probe; `codec.video.pixel_rate.max` is not a port key yet and is left out.

## Separate video limit

`separate_video_limit(estimate)` is the number of separate video files a start opens; marked sources past it are skipped with the reason `limit`, in source id order.

- It is `max_video.count` when what an encoder can take is known.
- While `encoder_sessions` or `cpu_load` is among `max_video.unknown` (a hardware encoder whose session limit is neither measured nor declared, or a software encoder whose load is not measured), it is `min(count, max(known_count, 3))` (`MaxTracks::unknown_capacity_cap`, with `UNKNOWN_SESSIONS_VIDEO_LIMIT` = 3), and 3 when the count is `None`: the owner's choice of 2026-11-14 (ADR-0087 Review). A measured lower bound raises it above 3 up to what was measured; with no measurement it stays 3. Three 1080p60 files kept the master whole on an M4 Pro with its hardware encoder; four did not.
- A measured or declared session limit decides, above or below 3.
- `separate_video_bound(plan, estimate)` returns the same number with its cause: `Encoder` (the cap of 3, or `encoder_sessions`, `encoder_throughput`, `cpu_load`), `Resource` (another growing resource) or `NoEncoder` (the plan has no video template: no encoder can take a file). The start gate (control API 1.54) refuses or skips by cause.

## The start gate

`gate(plan, limits, marked, request)` decides which marked video sources (source id order) open a file, once, before the take folder is made (control-api "Protocol 1.54", ADR-0087 decisions 5 to 7). It never looks at `disk_space` (`Estimate::gate_level`).

- `GateRequest::Asked { acknowledge_heavy, policy }`: extra files with cause `Encoder` are skipped under `Skip`, refused under `Ask` (`HardwareLimit`); cause `Resource` the same with `OverLimit`; cause `NoEncoder` is refused (`OverLimit`) under both. The kept plan then refuses at gate level `over` (`OverLimit`) and at `heavy` without `acknowledge_heavy` (`Heavy`). `keep` is the exact list of sources that may open.
- `GateRequest::Older`: never refused. Extra files are skipped; with `NoEncoder` every file. Then, per row (resource, scope) that grows with the files, while it is `heavy` or `over` with the kept files and was neither with none, the last kept file is skipped. `count` is how many files open, a later source taking the slot of one without a picture.
- The decision carries the estimate of the kept plan, and for a refusal the plan that was judged and the files concerned.

- Until *Test this computer* runs (step D1) no encoder entry is measured, and no adapter in the tree declares `codec.sessions.max`, so a computer gets 3; after a run it gets the measured number, which may be more or fewer than 3. The Settings card still shows the fixed 3 (`SEPARATE_VIDEO_LIMIT`); the live number comes with the UI step.

## Disk probe

- `DiskProbe::free_space(folder, now)` never waits. It answers `Known(bytes)` when the folder was read less than `CACHE_FOR` (60 s) ago on the caller's clock, `Unknown(reason)` when the last read failed or timed out, and `Pending` otherwise. A missing or stale reading starts a read for the next estimate.
- A read runs on its own short-lived thread, which ends after the one read and is never joined, so a hung network share never holds the control thread. One read runs at a time: while one is running (also after it timed out), no other starts.
- A read that has not answered `PROBE_TIMEOUT` (2 s) after it started makes the folder `Unknown` with a reason (`poll`), until the late answer or a later read replaces it. A failed read is cached like a value, so a missing folder is not read again for 60 s.
- The estimate takes `FreeSpace::bytes()` as `Limits::free_space`; `Pending` and `Unknown` are an unknown disk space row (`disk_unknown`), never `over`.
- Nothing runs between requests: no thread exists unless a read is running (P13).

## calibration.toml

A per-computer file beside `app.toml` in the config directory, outside the `UserData` library: never part of a profile or collection, never exported, imported or synced (`user-data.md`). Read once at app start, with `app.toml`, before the control thread serves anything (`HostConfig::calibration`), and kept until a calibration rewrites it. The estimate uses the entries of the profile's recording folder, never the take folder, which is new on every start; the disk probe reads the same folder.

```toml
format = 1
kind = "calibration"
rbs_version = "0.1.0"        # the RBS version that last wrote it

[[encoders]]
adapter = "nvenc"
version = "560.94"           # the adapter's adapter.version; absent when it reports none
codec = "h264"
size = "1080"                # 720, 1080, 1440, 2160, above-2160
fps = "60"                   # 30, 60, above-60
rate = "cbr"                 # cbr, vbr, cq
sessions = 3
pixels_per_second = 373248000
frame_time_us = 2100
measured_at = 1763150000     # seconds since the Unix epoch
partial = false              # stopped_by is limit, cancelled or error
stopped_by = "late"          # refused, late, ceiling, limit, cancelled, error

[[exports]]
size = "1080"                # the size class
format = "nv12"              # nv12 or p010; absent reads as nv12
time_us = 900                # render-thread time per export tick
gpu_us = 1200                # sustained GPU time per conversion; absent below 8 conversions
kept_up = true               # absent reads as true
pixels = 2073600             # width × height measured (diagnosis only)
gpu = "106b:0000:Metal::|15.1" # adapter key | OS version (see below)
measured_at = 1763150000

[[folders]]
path = "D:/Recordings"       # kept in this local file only
write_speed = 412000000      # bytes per second
measured_at = 1763150000
partial = false              # the write stopped early
```

- **Read** (`load`): a missing file is empty. A file that cannot be read, of another `kind` or another `format` is taken as empty with a message, and replaced when a calibration next writes.
- **For the estimate** (`for_estimate(this computer, folder)`): an encoder entry holds when its adapter still probes with the same `version`; an entry without a version holds only while `rbs_version` equals the running version. Export entries hold while `rbs_version` is unchanged and, when they carry `gpu`, while it equals the running studio's key: `GpuContext::adapter_key` of the live context (the numeric vendor and device ids, the backend, `driver` and `driver_info`; never the adapter name, P3) plus `|` and the OS version (`rbs_system_probe::os_version`; Metal leaves the driver strings empty, so a macOS update changes the key). An entry without `gpu` holds until the RBS version changes. A track looks up the entry of its own size class and export format. The write speed is the entry of the start's recording folder. Entries with a class name this build does not know are skipped.
- **Before a write** (`prune`): entries that no longer hold are dropped, folder entries whose folder no longer exists are dropped, the newest `MAX_ENTRIES` (64) of each kind are kept, and `rbs_version` is stamped.
- **After a run** (`merge_run`): the file is pruned, then each encoder entry replaces the one with the same key (adapter, version, codec, size, fps, rate), except that an entry with a lower-bound reason (`limit`, `cancelled`, `error`) replaces an old one only when its `sessions` is higher, so a cancelled run never lowers a full measurement. A complete folder entry replaces the old one; a partial one only a partial one. Each export entry replaces the one with the same (`size`, `format`); a cancelled run keeps the classes it finished. Then the file is pruned again and written.
- Written in one step (a temporary file, then a rename).

## Calibration run

*Test this computer* (ADR-0087 decision 4, step D1, control API 1.55 `calibration.run`) measures what the plan of a start with a recording profile can use on this computer, and merges it into `calibration.toml`.

- **What.** `Studio::calibration_plan` takes the plan of `record.estimate` for the profile and canvas: the master and every separate video file of a marked source. The classes are the distinct (codec, size class, frame-rate class, rate-control class) of its video encodes, the master's first; each class uses the profile's video settings at the canvas frame rate, NV12 in system memory, at the largest planned size of the class. The candidates of a class are the encoders the selection would consider for it (hardware first, `picture_outside` applied; only the picked one when the profile picks one); the one the plan uses is `likely`. Stream encodes are not measured. The encoder part uses no graph and no GPU work: frames are pre-filled system-memory frames, the default recording path (ADR-0038).
- **Layout.** As a take: session 1 on its own lane (the master's partition), session `i ≥ 2` on lane `1 + (i - 2) % 2`, the `SHARED_ENGINE_PARTITIONS` (2) shared workers. When ADR-0119 steps (c) and (d) give files partitions of their own, the layout follows. Stream outputs on their own partitions are not modelled, which is conservative.
- **Frames.** A ring of `RING_FRAMES` (8) frames of a moving picture (`moving_ring`: a diagonal gradient that shifts each frame and a bright block moving across it), used in order. It costs an encoder about what a screen or a camera does; noise cost VideoToolbox about 40 % more than any real picture on an M4 Pro (2026-11-15 measurement, the owner's choice in ADR-0087's Review). Every frame differs; timestamps increase per session for the life of the series. Sessions stay open across steps: step `n + 1` opens one more. Frame memory is per class and freed before the next.
- **A step** `n` (1 to `SESSION_CEILING`, 24) opens session `n`, runs a warm-up (unjudged rounds until no session's backlog has grown for `WARMUP_STABLE` (10) rounds, at least `WARMUP_MIN` 10, at most `WARMUP_MAX` 120, each bounded by `WARMUP_ROUND_LIMIT` 1 s; a backlog still growing at the end fails the step as late), then `JUDGED_SECONDS` × fps (2 s of video) judged rounds back to back. Each session's backlog at the end of warm-up is its `L`.
- **A late frame** (decision 4's definition). With period `P = 1 / fps`, the round's duration `d_k` (all waiting inside it included) and `e_{-1} = t_start`: `e_k = max(e_{k-1}, t_start + k·P) + d_k`. A judged round is late when (a) `e_k > t_start + (k + Q)·P` with `Q` = `JITTER_DEPTH` (3), so slack is never banked and a single round of up to `Q·P` passes; or (b) any session holds more than `L + Q` frames not yet drained. The step also fails when (a') the mean `d_k` without the `Q` longest is above `P` (a steady shortfall), or (c) a judged frame older than the newest drained one minus `LOST_WINDOW` (16) frames has no packet (a lost frame, checked again at the next step and after the flush). A step stops at its first late round. Two runs on one machine can differ by one step.
- **`Busy`.** A refused submit drains and retries, yielding, until the frame is accepted, the round can no longer be on time (late), or the stop flag is set. The method runs unpaced, so an encoder that clocks down when idle may measure higher than it runs (decision 10).
- **The entry** of a series: `sessions` the highest passing step, `pixels_per_second` = `sessions × width × height × fps`, `stopped_by` ("Measured encoder entries"), and `frame_time_us`: after step 1, session 1 runs `FRAME_TIME_SETTLE + FRAME_TIME_ROUNDS` (5 + 30) rounds paced at `P` and the mean submit-plus-drain call time of the last 30 is the worker's own cost per frame. A series that does not finish step 1 for a reason other than `late` or `refused` writes no entry; it is `skipped` (`busy` or `unsupported` for a refused first open, `open_failed`, `encode_failed`, `time_limit`, `cancelled`). A lost device ends the whole run `failed` (`device_lost`) and nothing is written.
- **Time.** `CALIBRATION_LIMIT` 60 s for the run; `WRITE_RESERVE` 15 s is kept for the write, which runs last. Pass 1 measures the likely candidate of each class (`FIRST_PASS` 30 s shared equally), pass 2 the other candidates with the rest up to 45 s; unused time passes to the next series. A series whose share is below its estimated step-1 cost (`(WARMUP_MIN + 2 × fps) × frame_time` of the class's first measured series, or 1 s) is skipped with `time_limit`.
- **The folder write** (`measure_write_speed`). Skipped (`no_room`) when the probe's free space is known and below twice `CALIBRATION_WRITE_BYTES`. Left-over `.rbs-calibration-<pid>.tmp` files of other processes older than `LEFTOVER_AGE` (10 min) are removed. Then `.rbs-calibration-<this pid>.tmp` gets 256 MiB of incompressible data in 8 MiB chunks, is synced (`sync_all`, `F_FULLFSYNC` on macOS) and removed in every case; the speed is bytes over the time to the end of the sync. A stop between chunks syncs what was written and records it as `partial` from `PARTIAL_MIN_BYTES` (32 MiB); an unsynced rate is never recorded.
- **The export part** (step D2, control API 1.57) runs first, before the encoders. Its classes are the distinct size classes of the plan's separate video encodes (a plan with no marked source measures the template's class at the canvas size), with the profile's export format, colour and open-shadows grade, largest first; each is measured at its 16:9 bound (`720` 1280×720, `1080` 1920×1080, `1440` 2560×1440, `2160` 3840×2160) or at the largest planned size when that has more pixels (always for `above-2160`), rounded to even. A (class, format) is measured once per run. The run makes a throwaway context on the live context's adapter (`GpuContext::sibling`, `gpu-compositor.md`) and, per class, a throwaway graph on its own `Executor<GpuRuntime>`: a feed that uploads `EXPORT_FEED_FRAMES` (3) frames of the moving picture as `Rgba8UnormSrgb` and publishes one per tick with a new sequence, the normalisation pass, a `VideoExportNode` converting every tick (no give-way) and a sink that drops what it receives. This is the costliest default chain (a screen capture through normalisation and the 1:1 conversion and readback); cameras and filter tails cost a little less. The native-surface path is not measured (nothing uses it yet).
  - **Rounds by time.** Warm-up `clamp(0.25 s / P, 8, 30)` ticks, then `clamp(0.5 s / P, 16, 60)` ticks paced at `P`. `time_us` is the mean wall time of a paced tick on the calibration worker, the same clock as the render worker's `previous_busy`, rounded up to whole microseconds.
  - **Keeping up.** The paced part keeps up when `ExportNodeStats::busy` did not grow and the sink received at least the rounds minus `DOWNLOAD_RING` (4) frames; stale frames (`lost`) are not judged. When it did not, `time_us` is at least `P` and `kept_up = false`, so the estimate judges that track `over`.
  - **GPU part.** After one bounded wait and a collect tick drain the paced part, ticks run back to back until 60 conversions or `GPU_PART_LIMIT` (0.5 s), then one bounded wait for the queue ends the timing. Conversions are the ticks that did not find every readback in flight (ticks minus the growth of `busy`; an `every_tick` export converts on every other tick). `gpu_us` = elapsed / conversions, absent below `GPU_MIN_FRAMES` (8). It is the sustained rate of conversions through the take's `DOWNLOAD_RING` (4) readback slots, so it includes the readback's latency spread over the ring, not only the GPU's busy time; on the owner's M4 Pro it was larger than `time_us` while the paced part kept up (ADR-0087 Review). It is stored, not judged (ADR-0087 Review, D2).
  - **Waits** are slices of `WAIT_SLICE` (250 ms) on `GpuContext::wait_until`, never past the end of `EXPORT_LIMIT` (6 s for the whole part, the throwaway context included, with 1 s reserved for it before the first class). A class whose estimate (`(warm-up + rounds) × P + 0.5 s + 0.25 s`) does not fit in what remains is skipped `time_limit`; so is the class whose wait timed out, which ends the part. Cancel is checked between ticks and between wait slices.
  - **Errors.** No throwaway context: every class `gpu_unavailable`, and the encoder part runs. A node that fails: that class `export_failed`. A lost throwaway device ends the part (remaining classes `device_lost`); the run then checks the live context after the live render worker's next tick (bounded by 1 s): lost too, the run ends `failed` with `device_lost`, otherwise the encoder part runs. A throwaway context whose wait timed out or whose device was lost is never dropped on the worker (dropping may block without a bound); a detached reaper thread inside `rbs_crash::contain` drops it.
  - **Time.** The export part comes out of pass 1: pass 1 ends at the export time used plus `FIRST_PASS`, capped by pass 2's end, which stays at 45 s from the start.
- **In the app.** A worker thread and two session threads, each body inside `rbs_crash::contain`, talk over channels; a panicked or disconnected lane ends the run `failed` (`panicked`). The worker reports to the control thread through its message channel. The host ends a run that has not ended by its deadline (start + 65 s, or 5 s after a cancel) itself, with what it received, and detaches the threads; sessions a hung worker holds stay open until the app restarts. Nothing runs while no test runs (P13), and the run never touches the render loop or a running encoder: it is refused while any output runs and every start is refused while it runs.

## Cost

Nothing runs unless the caller asks. The function is called by the control thread when the UI opens the Separate files card or the Record separately row, when one of their settings changes, and when Record or Go live is pressed (later steps). It touches no hot path.

## Later steps

- C: the desktop app's and the API's picture files take their limit from the estimate (C1, done); `calibration.toml` read at app start, the disk probe in the host, the plan of a whole start and `record.estimate` (C2a, control API 1.53, done). The start gate (`acknowledge_heavy`, `on_hardware_limit`), the profile setting `recording.iso.on_hardware_limit`, the per-file open rules and the manifest's `[[skipped]]` (C2b, control API 1.54, done).
- D1: *Test this computer* (`calibration.run`, `calibration.cancel`, `calibration.status`, topic `calibration.state`, control API 1.55): the encoder sessions and the folder write speed (done; see "Calibration run").
- D2: the export time per size class and format in a throwaway GPU context (ADR-0087 decisions 4 and 9, control API 1.57, done; see "Calibration run"). `iso_render_share` stays unknown until E. The native-surface path is measured with ADR-0086 step 4's acceptance.
- E: the render partition's previous-tick time published for the estimate (hot path: measurements and sign-off).
- F: built smaller (owner, 2026-12-18, after a need check): the *Test this computer* card and the left-out note, below. The meter, the sentence of decision 3 and the start confirmation of decision 6 are parked, with E.

## In the desktop app

- **The card.** Settings › Recording › *Test this computer* (last on the page, hidden for a sound-only recording; card id `settings.recording.test`, search key `recording.test-computer`). Its row names when this computer was last measured (the newest `measured_at` in `calibration.toml`) or "Not tested yet". *Test* sends `calibration.run {profile, canvas}` for the profile in use on the canvas Settings shows; it is greyed while a recording or stream runs, and the host's `conflict` (virtual camera, replay buffer) shows in the error bar. While a test runs the button reads *Cancel* (`calibration.cancel`) and a status line names the part and step ("Testing NVIDIA NVENC… step 3 of 9"). When it ends the card lists each encoder series (adapter name, codec and class, "3 at once", or "3 or more at once" for a lower bound: `stopped_by` other than `refused` or `late`), each export class ("1.2 ms a frame", or "Too slow to keep up" as a warning) and the folder's write speed, with "Done", "Cancelled", a partial note or "could not be saved".
- **How it learns.** The host sends `Update::Calibration { state, measured_at }` once at the start and after each change of `calibration.state`, from the control loop's round (a flag check while nothing changed); the window keeps no timer (P13).
- **The left-out note.** A recording whose start skipped video files of marked sources with reason `limit` (decision 7's older-request rule, which the window's Record uses) shows a problem note in Live controls and the status bar: "Recording. 2 separate video files were left out: this computer cannot record that many at once. Test this computer in Settings › Recording measures what it can take." (`RecordingUpdate::Started::left_out`).
- **Refusal words.** The gate's refusals of a request with the new parameters (`recording.refused-heavy`, `recording.refused-over-limit`, `recording.refused-hardware-limit`) say what is too much for this computer, what to change (mark fewer sources) and the parameter that accepts it, and point to *Test this computer* where it can help.

## Implementation status

What is built, as the status page summarised it on 2026-12-04.

- **Output estimate and recording protection** (from the status page, 2026-12-04): ADR-0087 is Accepted (its pure estimate function, disk probe and the plan of a start are in `rbs-record`, `calibration.toml` is read at app start, `record.estimate` is in the control API (protocol 1.53) and the start gate in `record.start` (protocol 1.54), spec `output-estimate.md`; *Test this computer* (`calibration.run`, protocol 1.55, step D1: encoder sessions and the folder write speed; step D2, protocol 1.57: the export time of each separate video size class on a throwaway GPU context) is in `rbs-record` and `rbs-app` with no desktop button yet, the previous-tick time (E) and the UI are not built, so `iso_render_share` stays unknown, and the separate video files take their limit from it, 3 until a computer is measured or its encoder declares a session limit, recorded in its Review) and ADR-0090 is Accepted (0091 is Accepted, see Scene levels)
- **Say it will not fit, and check the disk, before Record or Go live** (from the status page, 2026-12-04): ADR-0087 Accepted (encoder sessions, throughput, disk space and write speed before the start): the pure estimate function and the disk probe are in `rbs-record` and the `calibration.toml` model in `rbs-app` (spec `output-estimate.md`); `record.estimate` and the start gate (protocol 1.53, 1.54) and *Test this computer* (`calibration.run`, protocol 1.55, encoder sessions and the folder write speed) are in; the export measurement and the UI are later steps. ADR-0090 Accepted 2026-11-14 (after review rounds 2 and 3). Its phase one (while a take runs: time left per disk, stop cleanly at the reserve, lag, render, audio and memory warnings, `protection.status` and `protection.changed`, spec `recording-protection.md`) is in the tree. Settings, the visible parts and shedding are later phases. The replay length estimate is unrelated
