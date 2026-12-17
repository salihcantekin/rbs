# ADR-0264: A replugged camera comes back by an arrival event

- Status: Accepted
- Date: 2026-12-17
- Deciders: Salih (owner)
- Supersedes in part: [ADR-0077](0077-source-health-retarget-and-settings-window.md) decision 5 (automatic reconnect), for camera targets only; [ADR-0212](0212-application-source.md) decision 9, only its limit of the host's return watch to application sources (decision 5 below)
- Builds on: [ADR-0038](0038-io-graph-nodes.md) (capture node, missing-target errors are permanent), [ADR-0024](0024-node-restart-with-back-off.md) (restart with back-off), [ADR-0013](0013-zero-cost-when-unused.md) (P13), [ADR-0096](0096-capture-audio-companions-and-camera-microphone.md) (audio companions)
- Finding: S-06 of the 2026-12-17 read-only analysis; the owner chose the event-driven way (2026-12-17).

## Context

A camera or capture card that is unplugged while its source runs, and plugged back, does not come back. Displays have the same gap. The code path:

- The session returns `TargetLost` (port invariant 7). `crates/rbs-nodes/src/capture.rs` `capture_error` maps it to `NodeError::Backend`, and `capture_fault` records `SourceFault::TargetGone`. The controller restarts the node with back-off (ADR-0024).
- The restart opens the target again. It is gone, so the adapter answers `TargetNotFound`, which `capture_error` maps to `NodeError::Permanent("capture target not found")`. Nothing retries it. The row shows Unavailable with "Camera unplugged" (ADR-0077 decision 1).
- Only Reload (ADR-0077 decision 3b), turning the source off and on, or loading the collection again brings it back.

This is by accepted decision: ADR-0038 decision 2 (missing-target errors are permanent), ADR-0077 decision 1 (no endless polling) and decision 5 (automatic reconnect "needs its own decision"). This ADR is that decision for cameras.

**What exists.** ADR-0212 decision 9 added `CaptureFactory::watch_return(target, wake) -> ReturnWatch` (`crates/rbs-capture/src/session.rs`), declared per kind by `capture.target.return_event` (`caps::RETURN_EVENT`, a set of kinds). The contract is kind-neutral: `wake` fires when the target goes from absent to present, and once at registration when it is present. The host side is `crates/rbs-studio-host/src/studio_host/return_watch.rs`: `gone_applications` keeps only sources of type `SourceKind::Application`, `sync_return_watches` runs only when the edited scene's Sources rows change (`rows.rs`), and the wake posts `Msg::AppReturned`, which runs `reload_source` for the source and its audio companion.

| Adapter | Target ids (code) | Stable across a replug? | `watch_return` today |
| --- | --- | --- | --- |
| `rbs-capture-avf` (macOS cameras and capture cards) | `camera:<AVCaptureDevice uniqueID>` (`mac.rs` `CAMERA_PREFIX`, `target_of`) | Apple documents `uniqueID` as kept across connections and reboots. For USB devices it is believed to contain the USB location, so another port may give another id: device check | Default `Unsupported`. The session observes `AVCaptureDeviceWasDisconnectedNotification` with the open device as the object filter (`mac.rs` `observe`) |
| `rbs-capture-mf` (Windows cameras and capture cards) | `camera:<symbolic link>` (`win.rs` `CAMERA_PREFIX`, `devices`) | Stable for a device on the same port. A device without a USB serial number gets a port-based instance id, so another port is another id | Default `Unsupported` |
| `rbs-capture-test` | fixed ids | Yes | Application only. `restore_target` wakes the watches of a target |

**Three gaps in the host path, found by the review.**

- *Retrying or given up.* The engine reports `RuntimeEvent::Failed { retry_at }` (`crates/rbs-graph/src/runtime/restart.rs`) and `Engine::fault(node)` returns a `FaultStatus` with `retry_at` (`crates/rbs-engine/src/engine.rs`), but `rbs-record` drops `retry_at` for source entries (`studio/service.rs`), and `SourceState` (`recording.rs`) has no field for it. The default `RestartPolicy` has no attempt cap (`max_attempts: None`), so a `Backend` error retries without end and only a permanent error stops it.
- *A reload never shows as running.* `Studio::reload_source` calls `Engine::retry`, which clears the node's fault record (`Controller::retry`). The `Restarted` event comes only from a fault record (`rejoined`), and `SourceState::failed` is cleared only on `Restarted` or `Recovered` (`service.rs`). So after a reload that succeeds, the row keeps its old failure. The browser path clears `failed` and `fault` by hand after a retry (`studio.rs`). Today's application return is affected too: its watch is likely never dropped, so the 2 s libproc thread of `rbs-capture-sck` keeps running (against P13); `app_return.rs` checks only that the wake reopened the source.
- *Studio mode.* A source placed only in the program scene, while another scene is edited, changes no edited-scene row, so it never gets a watch.

**Audio.** Microphones have the same gap: `rbs-audio` maps `EndpointLost` and `EndpointNotFound` to permanent errors, and the audio I/O port (`crates/rbs-audio-io/src/stream.rs`, `AudioBackend`) has no watch method. Core Audio listens only per open session, and WASAPI registers no `IMMNotificationClient`.

## Decision

1. **Scope.** Camera targets (cameras and capture cards; both are `TargetKind::Camera` to the adapters). Displays, windows and audio endpoints are out:
   - Displays are a named follow-up that needs a device spike on id stability first (decision 9).
   - Window targets: a reopened window is a new window with a new id; Reload by hints covers it (ADR-0077 decision 3b).
   - Application targets keep ADR-0212 decision 9, with the host fix of decision 5 below.
   - Audio endpoints need a port method (`AudioBackend::watch_return` or similar) with its own review (rule 11), which this ADR does not add. A camera's microphone companion is covered by decision 5's companion reload.
2. **Identity is exact.** A watch wakes only for the stored target id. A device that comes back under another id (another USB port) does not wake it. The source stays Unavailable and the user uses "Choose another..." as today. Nothing is guessed, so a wrong device is never picked (the reason ADR-0077 decision 5 gave for caution). Matching a camera by name is a possible follow-up.
3. **The port does not change.** The `watch_return` signature, `ReturnWatch`, `ReturnWake` and `caps::RETURN_EVENT` stay as they are. Each adapter declares the kinds it watches in that set. The capture port spec gets three sentences: the example in the `watch_return` text names a device as well as an application; an adapter may register a well-formed id that is absent now (it never fires if the target never comes back), and answers `TargetNotFound` only for an id it cannot parse; and an adapter may need the host's main run loop to deliver its wake. Which adapter needs it, and why, goes into `docs/specs/capture-port/adapter-notes.md` per adapter when that adapter is built, not now.
4. **Mechanism per adapter.** Event-driven. No thread, observer, callback or handle exists while no watch is held (P13), and nothing runs on a hot path.
   - **Arrival settle (both adapters).** The adapter, not the host, decides that a target arrived. After an OS arrival event it checks the watched ids with the same lookup `open` uses, on a short bounded schedule after the event: 0, 250 ms, 1 s and 3 s. It stops at the first check that finds the id and wakes only then; if none finds it, it waits for the next event. The schedule is a pure function with a unit test. It runs only after an event and ends after four checks, so it is not polling (ADR-0077 decision 1). A burst of events restarts the schedule and gives at most one wake per absent-to-present change.
   - **AVFoundation cameras** (`rbs-capture-avf`): one adapter-level `NSNotificationCenter` observer for `AVCaptureDeviceWasConnectedNotification` (no object filter: the device does not exist yet), added with the first camera watch, shared by all camera watches and removed with the last. Its lookup is `device(unique_id)` plus `isConnected`, as in `activate`. At registration it wakes once when that lookup succeeds. `removeObserver` does not wait for a block that is running, so wakes are called under an adapter mutex that the drop of a watch also takes, in the style of `rbs-capture-sck` `mac/app.rs` (`CALLS`): a dropped watch returns only after a wake in progress ends, and later checks no longer see it. No new crate feature: `AVCaptureDevice` and `NSNotification` are enabled already.
   - **Media Foundation cameras** (`rbs-capture-mf`): `CM_Register_Notification` with `CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE` for the interface class GUID read from the stored symbolic link (its last `{...}` part), so it needs no window and no COM. On `CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL` it runs the settle of the watched ids with the lookup `open` uses (`devices()` lists the link), not a comparison of the event's link. At registration it wakes once when `devices()` lists the link. The callback runs on a system thread pool thread. `CM_Unregister_Notification` waits for callbacks in flight, so it must never be called from the callback or while holding a lock the callback takes, and the callback's context must stay alive until it returns (owned by the watch, freed only after `CM_Unregister_Notification` returned). `windows` gains the feature `Win32_Devices_DeviceAndDriverInstallation` (verified in 0.62.2). No new crate. Rejected: a WinRT `DeviceWatcher` (enumerates every device first, needs WinRT activation) and `RegisterDeviceNotification` (needs a window).
   - **Test adapter**: `watch_return` accepts camera targets, `RETURN_EVENT` lists `camera`, and `restore_target` wakes them as it does for applications. It gains a count of all registrations ever made (`return_watches()` counts only live ones) and a hook that keeps a target present but makes its next `open` fail with `TargetNotFound`.
   - **PipeWire**: not built, `Unsupported`.
5. **Host.** `return_watch.rs` stops filtering by `SourceKind::Application`. The rule, for every kind:
   - **Take** a watch for source S when S is scheduled, S's type's port is `SourcePort::Capture(k)` (`rbs_sources::type_registry::source_type`), S's adapter declares `k` in `caps::RETURN_EVENT`, `failed` is `Some`, `fault` is `TargetGone`, and S is not retrying. Application sources keep their extra case of no typed fault (`return_watch.rs`). No new closed list of types is added (rule 19); a plugin adapter gets the behaviour by declaring the kind.
   - **Retrying.** `rbs-record` gains a field such as `SourceState::retrying: bool`, filled from the engine's fault `retry_at` (`Engine::fault`): true while the ADR-0024 back-off will prepare the node again. No watch is taken while it is true, so a device that is present but fails to open stays inside the back-off.
   - **Keep** the watch while S is scheduled and its adapter and target are unchanged, also while `failed` is `None` during a reopen.
   - **Drop** it on a typed fault that is not `TargetGone`, when S stops being scheduled or is deleted, or when S's node delivered a frame since the reload (the `CaptureNodeStats::frames` test of `Studio::sources_delivered`, `studio/health.rs`).
   - **Wake.** The studio thread reloads S and its audio companions (ADR-0096) only if S is failed now, then runs `apply`. A late or duplicate wake does nothing.
   - **Companion once more.** A camera's microphone may arrive after its picture, and audio has no watch. When the picture source delivers its first frame after a wake-driven return, the host reloads its companions once more. Once per return, never in a loop.
   - **Re-registration guard.** After a wake-driven reload, no new watch is taken for the same (S, adapter, target) until S delivered a frame or the user acted on S (Reload, retarget, settings change, off and on). So a device that arrives but still fails gives one reload per return and no spin.
   - **When to sync.** Watches are synced when the Sources rows change and also when `Studio::source_health()` changes, so a source placed only in the program scene in studio mode is covered.
   - **Renames** when built: `Msg::AppReturned` becomes `Msg::TargetReturned`, and the factory is looked up by the source's own type id, not `SourceKind::Application.type_id()`.
6. **Accepted decisions kept.** ADR-0038 decision 2 is unchanged: `TargetNotFound` stays a permanent error, and the return is a fresh start triggered by an event. ADR-0077 decision 1 (no endless polling) holds. ADR-0077's and ADR-0212's files are not edited.
7. **No setting in v1 (owner decision D1, 2026-12-17).** ADR-0077 decision 5 asked for an opt-in setting, off by default. This ADR proposes none, for the reason ADR-0212 owner decision D5 gave for applications: the identity is exact (decision 2). The privacy cost, stated plainly: a camera that the user unplugged on purpose comes back live by itself when it is plugged in again, as long as its source is still in a scene that is shown or scheduled.
8. **What the user sees.** No change while the device is away: the row stays Unavailable with "Camera unplugged", and "Choose another..." and Reload stay. When the device returns, the source runs, its row turns normal and the picture comes back. No new text and no new control. Wording such as "Waiting for the camera" would change existing UI and need the owner's approval (rule 16). A one-line Changelog entry says that cameras come back by themselves.
9. **Rollout, each step separately mergeable.**
   1. Host and test adapter (cloud, fully testable): decision 5, the `SourceState::retrying` field, and `reload_source` clearing `failed` and `fault` when `Engine::retry` returns true (as the browser path does). That fix also changes today's application return: the row reaches Running and the watch is dropped. The spec sentences of decision 3, and the tests below.
   2. AVFoundation cameras. Compiles on the macOS CI; the settle schedule and the id match are tested on every OS. Device check on the Mac.
   3. Media Foundation cameras. Link parsing and the settle schedule are a pure module tested on every OS. Device check on SC-PC.

   Each step adds its `docs/platform-parity.md` row and its adapter notes. `implementation.toml` moves from "not started" as the steps land.

   **Later: displays** (ScreenCaptureKit, Windows Graphics Capture), with their own decision after a device spike on id stability: replug, monitor power off and on, a dock. A GDI name such as `\\.\DISPLAY1` and a `CGDirectDisplayID` are both doubtful across a replug. For Windows that follow-up should prefer a windowless `CM_Register_Notification` on `GUID_DEVINTERFACE_MONITOR` plus the same settle over a hidden window for `WM_DISPLAYCHANGE`; for macOS the candidate is `CGDisplayRegisterReconfigurationCallback` plus the settle.

**Owner decisions.**

- D1: no setting in v1 (decision 7). Accepted by the owner, 2026-12-17.
- D2: cameras first; displays later, after a device spike and their own decision (decision 9). Accepted by the owner, 2026-12-17.

The other review points were resolved as the reviewer recommended (see Review).

## Tests

- In the cloud, with the test adapter and `TestClock`, no sleeps (ADR-0032), next to `crates/rbs-studio-host/tests/studio/app_return.rs`:
  - a camera source that loses its target becomes Unavailable with one watch; after `restore_target` the row reaches Running and `return_watches() == 0`;
  - the same for a source placed only in the program scene in studio mode;
  - its audio companion is reloaded on the wake and once more after the first frame;
  - a device that is present but fails to open gets no wake-driven reload while it is retrying (frozen `TestClock`);
  - after a wake-driven reload that failed, the total registration count does not rise;
  - a window source and a source that is not scheduled hold no watch;
  - the application test also checks that the row reaches Running and the watch is dropped.
- Adapter unit tests on every OS: the settle schedule, the interface class GUID from a symbolic link.
- Device checks: unplug and replug a USB camera while it is shown and while a recording runs, then a capture card, then the same camera on another port (stays Unavailable); the wake arrives with the window unfocused or minimised; Windows sleep and resume; a USB hub reset with two cameras; on Media Foundation, the time from arrival to the first successful open; the camera's microphone comes back.

## Consequences

- A camera or capture card plugged back into the same port comes back by itself, usually within a second, without a click and without polling.
- One more user of an existing optional port method. No port, control API or scene format change, and no new crate. `rbs-record` gains `SourceState::retrying` and changes `reload_source` (clears `failed` and `fault` on a successful retry), which also fixes the application return. One new binding feature: `Win32_Devices_DeviceAndDriverInstallation` for `rbs-capture-mf`.
- New `unsafe` blocks in two adapter crates, each with `// SAFETY:` and the `risky-review` skill (callbacks from OS threads, a drop that waits for a wake in progress).
- A device on another USB port still needs "Choose another..." (decision 2).
- AVFoundation device notifications need the main run loop, which `rbs-app` runs. `rbs-cli` gets no automatic camera return without its own decision.
- Privacy: a camera unplugged on purpose comes back live when replugged, while its source is in a shown or scheduled scene (decision 7, owner decision D1).
- Follow-ups: displays (decision 9); microphones and other audio endpoints (a port method, its own ADR); matching a camera by name after a port change; PipeWire.

## Alternatives considered

- **Cold retry through ADR-0024.** Make `TargetNotFound` after `TargetLost` recoverable, so back-off keeps reopening. The owner saw it and chose the event. It opens a missing device again and again while the source waits (P13, ADR-0077 decision 1), comes back only at the next back-off step, and changes ADR-0038 decision 2.
- **Per-node retry hints** (the node asks the controller to retry a `TargetNotFound` source on a slow timer). The same polling, placed in the engine.
- **A poll in the host** that lists the targets of each Unavailable source every few seconds. Simple, but `enumerate` is heavy (Media Foundation opens a media source per camera) and it is polling.
- **Matching the MF event's symbolic link** instead of the open lookup. The device may be announced before `open` can use it; the settle checks what `open` will see.
- **Displays in v1** (ScreenCaptureKit reconfiguration callback, a WGC hidden window for `WM_DISPLAYCHANGE`). Moved to decision 9's follow-up: the ids are not proven stable across a replug, and a wrong id would wake nothing or the wrong display.
- **An opt-in setting, as ADR-0077 decision 5 proposed.** Exact identity removes the wrong-pick risk the setting was for, and a setting adds a row and a stored key with no known user who wants it off (rule 21). The owner decided against it (D1, 2026-12-17).

## Feature need check (rule 21)

This is a robustness fix to an existing feature (camera sources), chosen by the owner on 2026-12-17. A USB camera or capture card that drops off the bus for a moment (a loose cable, a hub that resets, a camera that re-enumerates) costs a manual Reload while live today. OBS reopens a reconnected camera on macOS and Linux (reviewer's knowledge, not verified). The smallest useful version is this ADR: cameras only, same id only, no setting, no new text.

## Review

Independent review per ADR-0014.

- Reviewer: independent AI session. Date: 2026-12-17. Verdict: changes requested.
- B1, retrying not told from given up (`retry_at` dropped by `rbs-record`, no attempt cap): `SourceState::retrying` from the engine's fault `retry_at`, no watch while retrying, "retries used up" wording dropped (decision 5, Consequences).
- B2, a reload never shows as running (`Engine::retry` clears the fault record, so no `Restarted`): `reload_source` clears `failed` and `fault` when the retry returns true, with a test; also changes today's application return (decision 9 step 1).
- B3, exact watch rule: take, keep, drop, wake, re-registration guard and an adapter-side arrival settle with the open lookup on a bounded 0 / 250 ms / 1 s / 3 s schedule; MF uses `devices()`, not the event's link (decisions 4 and 5).
- S4, studio mode: watches also sync when `Studio::source_health()` changes; studio-mode test (decision 5, Tests).
- S5 and S6, display ids and mechanisms: displays leave v1 and become a follow-up after a device spike, with the windowless monitor-interface notification preferred on Windows (decisions 1 and 9, Alternatives).
- S7, releasing a watch while an OS callback runs: AVF shares one observer and waits under a wake mutex; MF never unregisters under a lock the callback takes and keeps the context alive; the wrong "no object filter" statement about the disconnect observer is corrected (Context, decision 4).
- S8, late microphone companion: companions reloaded once more on the first frame after a return; device check added (decision 5, Tests).
- S9, tests: total-registration counter, present-but-failing hook, `watch_return` for Camera, and the listed cases and device checks (decision 4, Tests).
- S10, run loop: the port text only says an adapter may need the main run loop; per-adapter notes at build time; `rbs-cli` needs its own decision (decision 3, Consequences).
- M11, renames: `Msg::TargetReturned`, factory looked up by the source's own type id (decision 5).
- M13, no setting: kept, with the privacy point (decision 7); the owner accepted it as D1 on 2026-12-17.
- M14, need-check wording: limited to the reviewer's unverified knowledge of OBS on macOS and Linux (Feature need check).
- Owner: Salih accepted the ADR with D1 and D2 on 2026-12-17 (project thread).
