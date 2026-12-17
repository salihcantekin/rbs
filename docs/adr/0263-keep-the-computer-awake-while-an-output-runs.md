# ADR-0263: Keep the computer awake while an output runs

- Status: Accepted
- Date: 2026-12-17
- Deciders: Salih (owner)
- Builds on: [ADR-0222](0222-platform-shell-adapters.md) (platform shell port and adapters), [ADR-0156](0156-ask-before-quitting-while-recording-and-stop-off-the-ui-thread.md) (what a quit would end), [ADR-0056](0056-keep-running-after-the-main-window-closes.md) (live state on the app icon), [ADR-0013](0013-zero-cost-when-unused.md) (P13)
- Finding: S-01 of the 2026-12-17 read-only analysis; the owner approved fixing it with a small ADR.

## Context

RBS asks the operating system for nothing while it records, streams, keeps a replay buffer or sends the virtual camera. The only related call is `begin_quit_activity` (ADR-0156 decision 3), which starts an `NSProcessInfo` activity on macOS once Quit is decided, so App Nap does not slow the shutdown. So:

- A laptop on battery, or any computer with a sleep timer, goes to sleep in the middle of an unattended recording or stream once the user has not touched it for the idle time. The take is cut, the stream drops.
- On macOS, App Nap may throttle RBS while its windows are hidden (ADR-0056 keeps it running without a window), which slows timers and the control thread.

Both systems offer a hold that lasts while a process keeps it:

- macOS: `IOPMAssertionCreateWithName` (IOKit, an assertion type such as `kIOPMAssertionTypePreventUserIdleSystemSleep`), or `NSProcessInfo` `beginActivityWithOptions:reason:` (Foundation), whose `NSActivityUserInitiated` option includes `NSActivityIdleSystemSleepDisabled` and also turns App Nap off for the process.
- Windows: `SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED)`, which belongs to the calling thread and ends when that thread ends or calls it again; or a power request (`PowerCreateRequest`, `PowerSetRequest(PowerRequestSystemRequired)`, `PowerClearRequest`), which is a handle any thread may hold and close, shown by `powercfg /requests` with its reason.

Reference: OBS calls `os_inhibit_sleep_set_active` when its outputs become active. On Windows it uses `SetThreadExecutionState` with `ES_SYSTEM_REQUIRED`, `ES_AWAYMODE_REQUIRED` and `ES_DISPLAY_REQUIRED` from whichever thread calls it. On macOS it uses an `IOPMAssertionCreateWithName` `kIOPMAssertionTypeNoDisplaySleep` assertion, after declaring user activity (OBS `libobs/util/platform-windows.c` and `platform-cocoa.m`, read 2026-12-17). So OBS keeps the display on too.

Where RBS knows what runs: the UI thread's `Ctx::sync` already runs after every studio update and builds the Dock badge and taskbar state in `sync_background` (`LiveState`: main stream and main recording only). `quit::live_state` (ADR-0156 decision 1) also counts the vertical stream and recording, from their start until they have ended. The replay buffer's armed state (`replay_page::Replay::armed`) and the virtual camera's (`vcam_page::Camera::is_sending`) are on the same `App`.

## Decision

1. **What counts as "an output runs".** A recording or a stream, main or vertical, from its start until it has ended (exactly what `quit::live_state` counts, the set a quit would end; a paused recording and a reconnecting stream count), and the virtual camera while RBS sends to it. An armed replay buffer alone does not count: with "Arm on start" it would hold the computer awake, and App Nap off, for as long as RBS runs, and a buffer nobody is watching loses no take when the system sleeps; during a recording or stream it is covered by them. A projector window does not count either. The headless `rbs-cli record` and `stream` are out of scope here: only `rbs-app` may use the shell adapters (ADR-0222 decision 2), so the CLI needs its own decision (widen that rule to `rbs-cli`, or a small power function in `rbs-platform`). A guest call alone does not count: it is a conversation the user takes part in, and it reaches the audience only through a stream or recording, which counts already. The three flags are `rbs_app::keep_awake::Outputs`. `quit::outputs(app)` builds them, in the same place as `live_state`.
2. **System sleep is held off. Display sleep is not.** An unattended take needs the computer, not the panel. A lit display wastes battery, can burn in, and leaving it on would override the user's own display timeout and the screen lock that follows it, which are their privacy and security settings. This differs from OBS on purpose. The cost: a display capture of a display that has gone to sleep freezes on its last picture or turns black, while the recording or stream itself goes on (the engine ticks from its own clock, not from the display). The strongest case for a later setting is an unattended stream of a display or game capture. That is what a user who set a display timeout asked for, and the user can change the timeout. A setting for it is a follow-up if users ask (decision 6).
3. **Taken on a change, never polled (P13).** The hold is taken once on the change from "nothing runs" to "an output runs" and dropped on the change back. A second output that starts, or the first one that stops while another runs, changes nothing. `Ctx::sync` passes `quit::outputs` to `keep_awake::sync`. That compares three flags with the last value and calls the shell only when "any" changed. Nothing runs per frame, no timer is added, and no OS call is made while nothing runs. A refusal (`ShellError::Os`) is logged once as a warning and is not retried until the outputs stop and start again. `NotYet` is silent. Once Quit is decided, `sync` no longer runs, so the hold lasts through the shutdown that closes the files. It is dropped when the shutdown has finished (`quit::check_shutdown`, `State::Finished`), and in any case when the process ends.
4. **Through the shell port.** `rbs_shell::PlatformShell` gains `fn keep_awake(&self, reason: &str) -> Result<Held, ShellError>`. The hold lasts while the returned `Held` value is kept, and dropping it ends the hold, like `show_event`. Any thread, no window. No OS call is made in `rbs-app` or any core, engine or studio-host crate: `rbs-app` `keep_awake` keeps the `Held` value in a UI-thread local and calls `rbs_app::shell::current()`.
5. **Per system.**
   - macOS (`rbs-shell-mac`): `NSProcessInfo` `beginActivityWithOptions:reason:` with `NSActivityUserInitiated` (`0x00FFFFFF | NSActivityIdleSystemSleepDisabled`). The token is retained, and `endActivity:` plus `release` run when the value drops. Chosen over an IOKit assertion because the one call also keeps App Nap off (the second problem in Context), it is the call the crate already makes for the quit (ADR-0156), and it needs no new binding: `objc2` is there, and IOKit would need a new crate or hand-written `extern` declarations. `NSActivityIdleDisplaySleepDisabled` is not set (decision 2). The mask also contains the sudden- and automatic-termination bits, so macOS does not end RBS without asking at logout while an output runs, which is wanted.
   - Windows (`rbs-shell-win`): a power request. `PowerCreateRequest` with a simple reason string, then `PowerSetRequest(PowerRequestSystemRequired)`. On drop, `PowerClearRequest` and `CloseHandle`. It is handle-based, so it does not depend on which thread holds it or on a thread staying alive, unlike `SetThreadExecutionState`. `windows-sys` gains the `Win32_System_Power` feature. No new crate. `PowerRequestDisplayRequired` and `PowerRequestAwayModeRequired` are not set.
   - Linux: `NullShell` answers `NotYet`. RBS has no Linux release. An inhibitor through the desktop portal or logind is a follow-up if one comes.
6. **No user setting and no control API change in v1.** Losing a take to sleep is never what a user wants. The hold ends with the outputs and lets the display sleep, so it costs nothing to a user who would turn it off. A setting would add a row, a stored key and a format bump with no known need (rule 21). The hold follows outputs that the control API already starts and stops, so remote clients get it with no new method.
7. **Reason text.** The systems show one sentence (`pmset -g assertions`, `powercfg /requests`): "RBS is recording, streaming or sending the virtual camera". It is not a UI string in the `rbs_ui::text` catalogue: the system shows it in diagnostics tools only.

## Consequences

- An unattended recording or stream no longer ends because the computer went to sleep. On macOS a hidden RBS that is recording is no longer throttled by App Nap.
- One port method, two small adapter modules with `unsafe` blocks (each with `// SAFETY:`), one new `windows-sys` feature, one call in `Ctx::sync`, a release in the shutdown. The cost while nothing changes is one comparison of three flags per UI sync.
- A display capture can show a sleeping display's picture after the user's display timeout (decision 2).
- A lid closed on a MacBook without an external display still sleeps. The systems ignore these holds for a closed lid, and RBS does not fight that.
- Tests: `rbs-app` `keep_awake` unit tests with a fake shell's `keep_awake` (taken once on the first output, kept while another starts and the first stops, dropped after the last and at shutdown, no call while nothing runs, no retry after a refusal); the `NullShell` contract test; adapter tests that take and drop a hold on macOS and Windows. Device check: `pmset -g assertions` on the Mac and `powercfg /requests` (elevated) on SC-PC show RBS while recording and not after stopping; a display capture keeps recording (frozen picture) after the display sleeps and the UI does not stall; and, on a Windows laptop with Modern Standby (`powercfg /a` lists "Standby (S0 Low Power Idle)"), a recording on battery continues past the screen-off timeout. If that last check fails, decision 2 needs a Windows exception (`PowerRequestDisplayRequired` while an output runs) in a superseding ADR. No such laptop is at hand (SC-PC is a desktop), so this check is open.
- Spec `docs/specs/platform-shell.md` gains the inventory row and the behaviour row; `docs/platform-parity.md` its row.

## Alternatives considered

- **`SetThreadExecutionState` on Windows.** It is per thread: it must be set and cleared on one thread that lives as long as the hold. On the UI thread that works today, but it ties the hold to that thread silently, and the system shows no reason. The power request has neither problem.
- **`IOPMAssertionCreateWithName(kIOPMAssertionTypePreventUserIdleSystemSleep)` on macOS.** It does the same for sleep, but not App Nap, and it needs IOKit bindings that the crate does not have. Two holds (an assertion and an activity) would be more code for the same effect.
- **Keep the display awake too (as OBS does).** It overrides the user's display timeout and lock. See decision 2.
- **Drive it from `sync_background`'s `LiveState` (the Dock badge).** It does not count vertical outputs or the virtual camera, and its `problem`, `paused` and `held` flags change without a change in what runs.
- **Hold it in the studio host or the record crate when an output starts.** Those crates must not make OS calls or depend on the shell port (ADR-0222 decision 2). The host would need a new callback for what `App` already knows.
- **A timer that re-asserts every N seconds (`UpdateSystemActivity` on macOS, a repeated `SetThreadExecutionState(ES_SYSTEM_REQUIRED)` without `ES_CONTINUOUS` on Windows).** That is polling, which P13 forbids. Both chosen calls hold until released.
- **Count a guest call.** See decision 1.
- **Count the armed replay buffer.** See decision 1 ("Arm on start" would make the hold permanent).
- **Cover `rbs-cli` now.** It cannot reach the shell port (ADR-0222 decision 2); see decision 1.

## Review

Independent review per ADR-0014.

- Reviewer: independent AI session (inputs: this ADR, CLAUDE.md, the principles, ADR-0222, the platform-shell spec, the diff and the binding crates' sources). Date: 2026-12-17. Verdict: changes requested; the decision and the code are sound.
- An armed replay buffer with "Arm on start" made the hold permanent: resolved, the replay buffer no longer counts (decision 1).
- The headless CLI is not covered and cannot reach the shell port: resolved as out of scope with the follow-up named (decision 1, alternatives).
- Windows Modern Standby may still suspend with the screen off: an open device check, with the fallback named (consequences).
- Wording of decision 2 (a frozen or black picture, the output goes on) and the termination bits of the macOS mask: corrected (decisions 2 and 5).
- Tests of the `quit::outputs` mapping: not added; it reads the Slint window state and has no test seam. The `KeepAwake` transitions are covered.
- Owner: Salih accepted the ADR on 2026-12-17 (project thread), after the review changes above.
