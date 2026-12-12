# Spec: NDI source

- Status: Draft
- Owner crate(s): `rbs-ndi-ipc` (messages, Helper), `rbs-ndi-shm` (section and rings, Support), `rbs-ndi-runner` (the helper executable, Adapter), `rbs-sources` (`ndi/`: worker logic, node, record), `rbs-app` (`ndi_tree.rs`: supervisor and ring reader)
- Related ADRs: [0229](../adr/0229-ndi-source-through-a-runtime-loaded-helper-process.md) (decisions are numbered as there), [0006](../adr/0006-three-tier-plugin-model.md), [0162](../adr/0162-extension-ready-registries-and-plugin-order.md), [0221](../adr/0221-source-type-registry-and-type-ids-in-the-control-api.md)
- Related specs: [guest-source.md](guest-source.md) (clock map, sound feed), [scene-sources.md](scene-sources.md), [params.md](params.md)

## Purpose

Receive NDI picture and sound from a network sender as one source (`org.rbs.source.ndi`). The NDI runtime is the user's and is opened only by the helper executable. Sending is out of scope.

## Scope

In scope: discovery, one receiver per Active source, picture and sound hand-off, timing, failure. Out of scope: the points of ADR-0229 decision 14.

## Contract

**Type.** `org.rbs.source.ndi`; `SourceClass::Ndi`, `SourceKind::Ndi` (wire `ndi`); `SourcePort::Network`; category `other`; picture and sound; never still; capture activity traits. Settings (`rbs-params`): `ndi_name` (identity, text), `url_address` (text, loopback, link-local or private-range address only), `quality` (`full` | `low_bandwidth`), `latency` (`low` 100 ms | `balanced` 250 ms | `smooth` 500 ms | number 40 to 2000), `sound` (bool, default on), `alpha` (bool, default off). Live keys: `latency`, `sound`.

**Control channel** (`rbs-ndi-ipc`, newline-free binary frames, a `version` in the hello). Studio to helper: `Find{start|stop}`, `Open{receiver, ndi_name, url_address?, quality, sound, alpha, section}`, `Bandwidth{receiver, video: bool}`, `Close{receiver}`, `Shutdown`. Helper to studio: `Hello{version, runtime_version}`, `Found{sources: [{name, url}]}`, `Opened{receiver, width, height}`, `Resized{receiver, section}`, `Status{receiver, connected, hx, fps, bit_rate, dropped}`, `Failed{receiver, reason}`.

**Section** (`rbs-ndi-shm`, one per receiver). Header: magic `RBSN`, layout `version`, heartbeat, doorbell word, ring sizes. Picture ring: 6 slots; each slot has `seq`, `timestamp_ns`, `timecode_ns`, `width`, `height`, `stride`, `format` (NV12 or Rgba8), `matrix`, `range`, `aspect`, `len`. Sound ring: interleaved `f32` frames with `sample_rate`, `channels` and `timestamp_ns` per block. Overrun overwrites the oldest slot and counts it.

**Invariants.**
1. The studio treats every field of the header, slots and sound blocks as untrusted: width and height at most 8192, `len` at most 128 MiB and equal to the size the format needs for `stride`, `seq` strictly increasing, before any slot is read.
2. The helper is the only process that loads `libndi`, by absolute path (ADR-0229 decision 3); the studio only tests that the file exists.
3. The worker drains the ring at least every 10 ms and owns the jitter buffers (2 s, 240 frames, 128 MiB per receiver); on overflow it drops the oldest and counts.
4. Sender time is `timestamp_ns`; an undefined, constant or non-advancing stamp falls back to arrival time and is flagged.
5. Timestamp checks: backwards by more than 50 ms, or forward ahead of elapsed arrival time by more than 2 s, is an outlier; 50 in a row restart the receiver; more than 120 pictures in a second of sender time are dropped.
6. A helper crash, or a heartbeat missing for 3 s, kills the helper, blanks every NDI picture, silences the sound and restarts under ADR-0024's back-off; 5 crashes in 5 minutes stop the restarts (`ndi_helper_stopped`).
7. Not shown for 2 s (`PICTURE_REST_AFTER`): `Bandwidth{video: false}` (audio-only); sound stays continuous.
8. Reasons: `ndi_runtime_missing`, `ndi_runtime_too_old`, `ndi_source_offline`, `ndi_helper_stopped`, `ndi_local_network`.
9. Logging (rule 20): counts once a minute, source id and reason only; no name, address or path.

## Errors and failure behaviour

As invariants 6 to 8 and ADR-0229 decision 5 ("Other failure modes").

## Performance requirements

Ceilings to measure before merge (ADR-0229 decisions 6 and 11): helper conversion 2 ms at 1080p60 and 6 ms at 3840×2160; four 1080p60 receivers as a CPU budget target; guest numbers before and after the timeline extraction.

## Conformance tests

A fake runner speaking `rbs-ndi-ipc` and the injected clock: jitter and drop counts, outlier rules, bandwidth switch keeps sound continuous, helper-loss behaviour, header validation (property test and fuzz target), ABI size and offset test of the hand-declared NDI structs.

## Implementation status

Built on branch `feat/ndi-source` (visual UI approved by owner 2026-12-07); awaiting device trial with a real NDI Runtime on macOS Apple silicon and Windows x64:
- Shared timeline module (`rbs-sources/src/timeline/`) extracted from `guest/`.
- Protocol (`rbs-ndi-ipc`), user-only SHM rings with untrusted validation and fuzz target (`rbs-ndi-shm`), and helper executable with `--fake` mode (`rbs-ndi-runner`).
- NDI source type (`org.rbs.source.ndi`), schema, worker, node, and `PermissionKind::LocalNetwork` (`rbs-sources`).
- Control API protocol 1.138 (`SourceKind::Ndi`, `NdiStreamInfo`), studio wiring (`rbs-record`, `rbs-studio-host`), `RunnerNdiTree` supervisor (`rbs-app`), Settings › Advanced NDI Runtime card, Add NDI picker, and macOS `Info.plist`.
