# Spec: Crash resilience

- Status: Draft
- Owner crate(s): `rbs-crash` (boundary, reports, running marker); `rbs-app` (`src/entry.rs`, `clippy.toml`, `studio_host`, `src/studio_start.rs`)
- Related ADRs: [ADR-0055](../adr/0055-crash-resilience.md), [ADR-0099](../adr/0099-studio-in-its-own-process.md), [ADR-0024](../adr/0024-node-restart-with-back-off.md), [ADR-0041](../adr/0041-studio-recording-on-a-running-engine.md), [ADR-0051](../adr/0051-user-data-profiles-and-scene-collections.md)

## Purpose

How the desktop app keeps running when its own code panics, how it records what happened, and how it tells the user after a session that ended badly. The media graph's own containment (P7) is in [media-graph.md](media-graph.md) and [engine.md](engine.md).

## Scope

In scope: panic boundaries on the UI thread and the studio's control thread, restarting a stopped studio without closing the window, crash reports, unclean-exit detection, the ban on nested event loops and blocking on the UI thread, and the UI thread's stall watch.

Out of scope (ADR-0055 follow-up work): the studio in its own process (dropped by ADR-0099), a watchdog for a hung control thread, heartbeats, native crash dumps, GPU device loss, isolated adapters and plugins.

## Contract

### Panic boundary (`rbs-crash`)

```rust
/// Runs `f`; a panic is caught and returned, never unwound further.
pub fn contain<R>(f: impl FnOnce() -> R) -> Result<R, Caught>;

/// A caught panic.
#[non_exhaustive]
pub struct Caught { pub message: String }

/// The error bar's text for a caught panic.
pub const CAUGHT_TEXT: &str;
```

- `contain` returns `Ok` with `f`'s value when `f` returns, and `Err(Caught)` with the panic's message (`&str` or `String` payload, else `"unknown panic"`) when it panics.
- While `f` runs, the thread is marked as inside a boundary, so the hook writes `Kind: caught`.

### UI thread (`rbs-app`)

- `src/entry.rs` is the only module that calls `slint::Timer::single_shot`, `slint::Timer::start`, `slint::invoke_from_event_loop`, `slint::spawn_local`, `slint::Window::on_close_requested` and `slint::Window::set_rendering_notifier`. Its wrappers (`single_shot`, `start`, `invoke`, `spawn_local`, `on_close_requested`, `set_rendering_notifier`) run the body (for a task: each poll, and its drop) under `contain`. A panic in a close handler keeps the window; a panic in a task ends the task, which is then dropped inside the boundary.
- `Ctx::update` runs the change, and each change queued while the state was borrowed, under `contain`. Callbacks of the generated globals are installed through the `on!` macro (its body runs in `Ctx::update`) or start with `entry::guard`; `tests/entry_points.rs` checks every `.on_*(` in `src/`.
- A caught panic shows `CAUGHT_TEXT` in the error bar, at most once every 5 s. The bar then closes on its own with the other notices (`delay.toast`), or sooner with Dismiss. Crash texts (`CAUGHT_TEXT`, also from the studio's thread, and the unclean-exit notice) use the error bar's notice kind (`Shell.error-kind` 3), which shows the text as it is, without the "That did not work:" prefix of failed actions.

### Studio control thread (`rbs-app::studio_host`)

- Each round of the control loop (the message that woke it, one API request, the studio's service and output checks) runs under `contain`. A caught panic sends `Update::Error(CAUGHT_TEXT)`, then runs `Host::recover`.
- An API request runs under its own `contain`; a panic answers it with error kind `internal` and message `CAUGHT_TEXT`, and the round then runs `Host::recover`.
- While a UI command runs, the host keeps the answer the UI waits for if it panics: `StartRecording` → `Update::Recording(NotStarted(CAUGHT_TEXT))`, `StartStream` → `Update::Stream(NotStarted(CAUGHT_TEXT))`.
- Stopping a recording or a stream keeps it tracked until the stop is done.
- Every failure with a host (`CAUGHT_LIMIT` panics in a row, a panic while a canvas change or collection switch restarts the studio, `dead`, the engine's own failure) goes through `Host::fail` (ADR-0099 decisions 2 and 3): it records the failure first, then ends the recording (stopped and finalised; frames still in flight are dropped), the stream, the vertical outputs, the guest shares, the virtual camera and every other output the studio runs, each step under its own `contain`, and only then sends `Update::Failed`. A failed start sends `Update::Failed` directly. A failed host ignores window commands and refuses control API requests with the reason.
- `Host::recover`, each step under its own `contain`:
  1. sends the kept answer, if any;
  2. a panic while the studio restarted (a canvas change or a collection switch, `restarting` set from before the old studio's shutdown through the fallback restart) fails the studio in that recovery (`Host::fail`);
  3. every output the studio runs that is neither the tracked recording nor the tracked stream is stopped;
  4. a tracked recording or stream that the studio no longer runs is ended again, with an error;
  5. after 3 rounds in a row that panicked: `Host::fail`;
  6. snapshots are published.
- With the `fault-injection` feature (tests only), `HostConfig::fault` makes the host panic once at a chosen step (`Fault::AfterOutputStart`, `Fault::InRecordingStop`, `Fault::AfterStreamStart`, `Fault::InStreamEnd`, `Fault::DuringCanvasRestart`, `Fault::DuringCollectionSwitch`), `Fault::RoundsWhileRecording(n)` panics at the start of `n` rounds in a row once the main canvas records, `Fault::RestartFails` makes every studio restart return an error without a panic (the `dead` path), and `recover` sends `Update::Recovered { stopped }`. A panic while the canvas restart is still in progress fails the studio in that same recovery, with `Update::Failed`.
- Starting the studio runs under `contain`; a panic there is reported as `Update::Failed(CAUGHT_TEXT)`.

### Restart the studio (`rbs-app` `src/studio_start.rs`)

Owner request 2026-11-21 (the window must survive a studio that stopped); ADR-0099 (Accepted 2026-12-04) adds the bounded automatic restart. It covers only a studio that stopped inside the process (`Update::Failed`, a start that failed, a collection that could not be read for a restart); a native fault still ends the whole app.

- When the studio stops (`Update::Failed`), the picture layers close at once (`studio_start::after_apply`): a native layer draws above the panel and would keep the last frame over the note and the button.
- At every failure the old `StudioHost` is stopped at once: every update a studio started before now is dropped from then on (a generation number checked when the update reaches the UI thread); the preview layers, projectors and Interact windows close; remote control and AI tools stop (`sync_remote` without a host); the old host is dropped on a thread `rbs-studio-stop`, which joins its control thread; the UI thread never waits for it (ADR-0156). Its outputs had already ended when it failed.
- `AutoRestart` decides what follows (pure, the caller passes the time): fewer than 3 automatic restarts since the count was last reset gives a wait of 1 s, 2 s, then 4 s; the count resets when the user presses Restart the studio, and when a studio fails after running 10 minutes. Past the limit, only the button is left.
- When the old studio has stopped: after a press, a new studio starts at once; for an automatic restart, one `entry::single_shot` waits. A wait carries a token; it starts nothing when a press, a later failure or a cancel came after it, when a restart already runs, when the studio is no longer stopped, or while RBS quits.
- While `Studio.state` is 2 (stopped) and no restart runs, every picture panel that shows "The studio is not running: …" (preview state `STOPPED`) shows a secondary **Restart the studio** button under that text, also during a wait. Pressing it hides the button (`Studio.restart-busy`) and the panels show "The program is starting." (state 0).
- Starting: the collection in use is read as last saved on the user-data writer thread, behind every save asked for before (`UserSession::load_collection_later`, awaited with `entry::when_done`; the button stays hidden while it reads, `Restart::Reading`), and a new studio starts on the same canvas with the same stream-key store, the same per-computer files read again (monitor, loudness, calibration) and a new collection saver. Once it runs, everything a launch starts runs again as at launch: remote control, AI tools (when "Start when RBS opens" is on), the virtual camera check, the replay buffer when it is armed on start, and automation rules. What ran at the failure is not started again by the restart itself. Its `Update::Started` brings the preview back.
- A collection that cannot be read, or a studio that cannot start, leaves state 2 with the reason and counts as a failure for `AutoRestart`.
- When the old studio has not stopped within 8 s (the studio budget of ADR-0156 decision 5): the panels say "The studio is not running: the studio did not stop. Quit RBS and open it again.", the button stays hidden and no restart follows on its own. If the old studio stops later, the text becomes "… the studio stopped." and the button shows again.
- Quit: no studio starts once RBS quits, whether a wait ends, a stop ends or a collection read ends.
- Zero cost (P13): nothing runs while the studio runs; the stop thread, the budget timer and the wait timer exist only after a failure.
- `cargo xtask check-layers` fails when a `Cargo.toml` sets `panic = "abort"` or `.cargo/config.toml` passes `panic=abort` (ADR-0099 decision 6).

### Crash reports (`rbs-crash`)

```rust
/// Installs the panic hook (once per process) and this process's running marker in
/// `dir`. Returns what the previous sessions left behind.
pub fn install(dir: &Path) -> std::io::Result<Session>;

/// Panics on the calling thread get a crash report from now on.
pub fn report_panics_on_this_thread();

pub struct Session { /* holds the marker's lock */ }
impl Session {
    /// Processes that ended without a clean exit since the last start.
    pub fn unclean(&self) -> &[Unclean];
    /// Removes the marker: call on a clean exit only.
    pub fn end_clean(self);
    /// Ends the session cleanly from a C runtime exit handler; false when it
    /// could not be registered.
    pub fn end_clean_at_exit(self) -> bool;
}

#[non_exhaustive]
pub struct Unclean {
    pub pid: u32,
    pub report: Option<PathBuf>,
    /// The shutdown step that ran past its budget (ADR-0156), if that ended it.
    pub unfinished: Option<String>,
}

/// Ends the process at once after a shutdown step ran past its budget (ADR-0156
/// decision 6): writes the unfinished-shutdown note, keeps the marker, runs no exit
/// handler.
pub fn exit_unfinished(step: &str) -> !;

/// `text` with the home directory as `~` and stream URLs redacted.
pub fn redact(text: &str, home: Option<&str>) -> String;

/// Text that must never appear in a report (a stream key, a stream URL in use).
pub fn add_secret(secret: &str);
/// Forgets a secret no longer in use (ADR-0139 decision 14); unknown text is ignored.
pub fn remove_secret(secret: &str);
pub const MAX_SECRETS: usize = 64;

pub const KEEP_REPORTS: usize = 20;
pub const MAX_REPORTS_PER_PROCESS: u32 = 5;
```

- `dir` is `<config>/crash-reports/` and is created when missing. The hook is installed even when the marker fails.
- **Who gets a report:** only threads that called `report_panics_on_this_thread` (the app: the UI thread and the studio's control thread). The hook does nothing else on other threads, so real-time threads never capture a backtrace or write a file. The previous hook runs on every thread (the message on stderr stays).
- **Report file:** `panic-<pid>-<unix seconds>-<n>.txt`, written once per panic with `create_new`, UTF-8 text with these lines first: `RBS <version>`, `OS: <os> <arch>`, `Time: <RFC 3339 UTC>`, `Kind: caught|uncaught`, `Thread: <name or unnamed>`, `Message: <message>`, `Location: <file>:<line>:<column>`, then a blank line and the backtrace, then a blank line and `Recent log lines:` with the last diagnostics log lines (up to 500, oldest first), or `Recent log lines: not available` when no log runs or its writer held them at that moment (ADR-0158; the app registers `diag_log::recent` with `rbs_crash::set_recent_lines(fn() -> Vec<String>)`, a function that never waits). Message, backtrace and the log lines pass through `redact`.
- **Redaction:** the home directory (`HOME`, on Windows `USERPROFILE`, without a trailing separator) becomes `~` where it is followed by a separator, the end or one of `"' :)` and a newline (on Windows ignoring ASCII case), so `/Users/sc` does not touch `/Users/scott`. Every secret from `add_secret` (4 bytes or longer; the newest 64, minus those removed with `remove_secret`) becomes `<redacted>`; the studio host adds the stream key and URL when a stream starts. After `rtmp://`, `rtmps://`, `srt://`, `rist://` or `whip://` (any case), everything up to whitespace or one of `"'>)` becomes `<redacted>`.
- **Limits:** at most `MAX_REPORTS_PER_PROCESS` per process, of which caught panics use at most one less; at `install`, reports beyond the newest `KEEP_REPORTS` (by time, then `n`) are deleted, except one that `unclean()` points to.
- **Hook robustness:** it never waits on a lock (secrets are read with `try_lock`; when busy they are not applied); thread-locals are read with `try_with`; a thread-local flag stops a nested panic from writing again; the writer uses no panicking operation (a panic inside a hook aborts); a failed write is ignored.
- **Running marker:** created as `starting-<pid>.tmp`, locked with `File::try_lock`, `started <unix seconds>` written, then renamed to `running-<pid>.lock`, and held for the life of the `Session`. `end_clean` writes `clean\n` into it while still locked, deletes it, then closes it. Renaming and deleting the open file works on Windows because std opens files with `FILE_SHARE_DELETE`. Dropping the `Session` without `end_clean` releases the lock and keeps the file, as a crash would.
- **Unclean detection:** at `install`, every `running-*.lock` whose lock can be taken belongs to a process that ended without `end_clean`. A marker that holds `clean\n` is deleted without a notice. Each other one is listed in `unclean()` with that pid's newest report whose time is not before the marker's start, then deleted. A marker still locked belongs to a running instance and is left alone. A `starting-*.tmp` whose lock can be taken is deleted.
- **Exit handler:** `end_clean_at_exit` stores the session and registers (once) an `atexit` handler in a marked low-level module. The handler runs on every exit through the C runtime's `exit`: a return from `main` and the OS's normal quit (macOS Cmd+Q and Quit call `exit` from inside `NSApplication`). It calls `end_clean` unless a panic on the thread that called `install` was not caught (`contain`), never waits on a lock and never unwinds. Aborts, signals, kills and native faults run no exit handler, nor does `std::process::exit` on Windows (std calls `ExitProcess`); the app on Windows returns from `main`.
- **Quit on macOS:** `terminate:` (Cmd+Q, Dock > Quit, logout) never ends the app directly. `PlatformShell::route_quit` in `rbs-shell-mac` (marked low-level crate, ADR-0222) adds `applicationShouldTerminate:` to the application delegate's class once the event loop exists; it answers `NSTerminateCancel` and queues the main window's close request on the event loop, which is the close button's path: it asks while streaming or recording (U4, ADR-0156), saves, hides every window and stops the studio on the shutdown thread; the event loop ends after the last step and `main` returns. A panic in that path answers `NSTerminateNow`. If the delegate already answers the selector, nothing is routed and stderr says so.
- **Unfinished shutdown (ADR-0156):** `exit_unfinished` writes `unfinished-<pid>-<unix seconds>.txt` (`create_new`, synced) with the line `shutdown did not finish: <step>`, then ends the process without exit handlers or static destructors (`_exit` on Unix, `TerminateProcess` on the current process on Windows, declared in the marked low-level module `hard_exit`), so the marker is kept. The note is not limited by `MAX_REPORTS_PER_PROCESS`. At `install`, an unclean marker's `unfinished` is the step of that pid's newest note not older than the marker's start; every note is deleted once read.
- The app calls `end_clean_at_exit` right after `install`, and shows one notice per start when `unclean()` is not empty (when one has `unfinished`: "RBS did not finish closing last time. The last recording may be cut short; a Matroska recording stays playable up to that moment."), with the newest report's path and a note that reports may contain file names. When `install` fails, the app goes on and says so on stderr.
- Nothing in this crate sends data anywhere.

### Standard output and error (`rbs-crash::out`)

```rust
/// `println!` / `eprintln!` that drop the line when the write fails.
macro_rules! outln { ... }
macro_rules! errln { ... }
```

- `println!` and `eprintln!` panic when the write fails. It fails when the reader of a pipe or the terminal went away: a parent that closed its end (Windows `ERROR_NO_DATA`, Unix `EPIPE`; Rust ignores `SIGPIPE`, so the process is not killed), a closed terminal, `| head`. The app and the command-line programs never end for that: their lines are dropped instead.
- `rbs-app` and `rbs-cli` write every stdout and stderr line with `rbs_crash::outln!` and `rbs_crash::errln!`, including examples and tests. `rbs-mcp` (stdout is its MCP channel) writes stdout with `writeln!` and ends when that fails, and its stderr lines go through a `note` function that drops a failed line.
- `clippy.toml` of `rbs-app`, `rbs-cli` and `rbs-mcp` lists `std::println`, `std::eprintln`, `std::print`, `std::eprint` and `std::dbg` in `disallowed-macros`. A build script, whose stdout cargo reads, allows them.
- The default panic hook, which the crash hook calls last, already ignores a failed write. Slint's debug log does too.

### Nested event loops and blocking (`rbs-app/clippy.toml`)

`disallowed-methods` in the app crate bans: the Slint functions wrapped by `entry.rs` (allowed inside it only); `rfd::FileDialog::{pick_file, pick_files, pick_folder, pick_folders, save_file}` and `rfd::MessageDialog::show`; `slint::run_event_loop`; `slint::ComponentHandle::run` (allowed once, in `main`); `std::thread::sleep` (allowed at the studio thread's shutdown, with a comment). Examples that are measurement tools allow them at file level. UI code uses `rfd::AsyncFileDialog` (or `AsyncMessageDialog`) under `entry::spawn_local`.

### UI thread waits and stalls (`rbs-studio-host` `src/ui_thread.rs`, `rbs_app::ui_thread`)

The waiting rule and the thread map are in [threads.md](../architecture/threads.md). At run time:

```rust
/// Marks the calling thread as the UI thread and starts the stall watch (once).
pub fn loop_started();
/// Takes the mark away: the event loop has ended.
pub fn loop_ended();
/// Runs the event loop `run` between the two.
pub fn run_loop<R>(run: impl FnOnce() -> R) -> R;
/// Whether the calling thread is the UI thread while its event loop runs.
pub fn on_ui_thread() -> bool;
/// `debug_assert!(!on_ui_thread())`, at the top of a helper that waits on another thread.
pub fn assert_off_ui(what: &str);
/// Stamps one UI entry; the entry ends when the value drops.
pub fn enter(at: &'static Location<'static>) -> Entry;
/// Runs a call in which the OS runs its own loop until the user is done (a native menu).
pub fn os_loop<R>(run: impl FnOnce() -> R) -> R;
pub const STALL: Duration; // 100 ms
pub const HANG: Duration;  // 1 s
```

- `main` runs `slint::run_event_loop_until_quit` through `run_loop(f)`, which calls `loop_started` before it and `loop_ended` after it returns, before `Ctx::after_loop`.
- `assert_off_ui` is called by `StudioHost::drop`, `Saver::drop` and the calibration lanes' `open`, `round` and `close`. It does nothing in release builds and on other threads.
- Every wrapper in `entry.rs` (and so `Ctx::update`) calls `enter` with the place the entry was installed (`#[track_caller]`; for `Ctx::update`, the `on!` site). Only the outermost entry on the UI thread stamps; nested ones and other threads only count depth.
- An entry that returns after `STALL` or more logs, on the UI thread, `rbs: ui: the UI thread was busy <ms> ms in the entry installed at <file:line:col>`.
- The thread `rbs-ui-watch` logs `rbs: ui: the UI thread is not answering: busy <ms> ms so far in the entry installed at <place>` when one entry has run `HANG`, then at 2, 4, 8 ... times `HANG` while it still runs. The place is `an unknown entry` when the UI thread could not take the place's lock (it only tries it). It parks with no timeout while no entry runs; the first entry after that unparks it.
- `os_loop` wraps the projector's native menu (ADR-0137 decision 1), whose OS loop runs inside the entry that opened it until the user picks or dismisses. While it runs, the open entry is not timed (the watch sees the thread idle) and the entries that loop runs stamp as outermost ones, so a stall in one of them is still logged with its own place. After it, the open entry is timed again, and its stall line and long-task time leave out the time in the menu. Off the UI thread, or before the watch started, it only runs the call.
- Not covered: time Slint spends outside our entry points (its own layout and rendering, OS calls in its event dispatch).
- Cost: per outermost entry two clock reads, two atomic stores, one atomic swap and one uncontended `try_lock`, measured at 284 ns per entry in an unoptimised test build (Linux cloud container, 1,000,000 entries); nothing per nested entry (one thread-local take more per outermost entry for `os_loop`). One parked thread; while the UI works, the watch wakes at most about once per `HANG`. Lines go to standard error until the diagnostics log (quality plan WP-21) exists.

Tests (`ui_thread::tests`): the watch's decisions with a fed clock (idle parks, a short entry is never reported, a hang is reported at 1 s, 2 s, 4 s, a new entry starts over), the stall line with its place, the debug check fails on a marked thread and not after `loop_ended`, nested entries stamp once, an `os_loop` is not the open entry's time while the entries it runs stamp.

### Build

No `Cargo.toml` may set `panic = "abort"`, and no `.cargo/` config may pass `panic=abort`; CI checks both.

### FFI callbacks (ADR-0055 decision 7)

Audit of 2026-11-11: callbacks RBS registers and an OS or vendor library calls back into (function items and blocks). Type aliases used only to call out are not callbacks (`CreateTap` and `DestroyTap` in the CoreAudio adapter).

Already caught at the callback edge:

- `crates/rbs-audio-io-coreaudio/src/mac.rs` — `io_proc` and `render_proc`, the real-time IO procs. Left as they were: one `catch_unwind` at that edge, nothing added on the cycle.
- `crates/rbs-codec-audiotoolbox/src/mac.rs` — `input_proc`.
- `crates/rbs-codec-videotoolbox/src/mac/session.rs` — `output_callback`.
- `crates/rbs-shell-mac/src/quit.rs` — `should_terminate` (`rbs_crash::contain`).

The same CoreAudio file's property-listener block and microphone permission block did not catch; they do now. Also wrapped in this audit: `crates/rbs-capture-sck/src/mac.rs` (completion blocks, `stream:didOutputSampleBuffer:ofType:`, `stream:didStopWithError:`), `crates/rbs-capture-avf/src/mac.rs` (camera permission block, sample-buffer delegate, disconnect and runtime-error block), `crates/rbs-shell-mac/src/background.rs` (`should_reopen`, `did_resign`, `did_become_active`; the show path was already under `contain`). `crates/rbs-shell-mac/src/capture.rs` registers no callback.

## Errors and failure behaviour

- `install` fails only when `dir` cannot be created or the marker cannot be created, locked or renamed (for example on a file system without locks). The app then runs without unclean-exit detection.
- A failed report write is ignored (the hook runs while the process may be dying).
- Not reported (the notice still appears): out-of-memory aborts, stack overflows, panics during unwinding, a panic inside the hook, native faults, panics on threads that did not opt in that end the process.

## Performance requirements

None on hot paths: `contain` is used on the UI and control threads only, and the hook does nothing on threads that did not opt in. Installed cost: one open file and one lock per process.

## Conformance tests

`rbs-crash` (unit and `tests/hook.rs`):

1. `contain` returns the value of a closure that returns, and `Caught` with the message for `&str`, `String` and other payloads; the inside-a-boundary mark is cleared after a panic.
2. A report has the fields above in order; RFC 3339 times are right across leap days.
3. A marker left by a dropped `Session` is reported as unclean by the next `install` with that pid's newest report written after it started, and is deleted.
4. A marker held by a live `Session` is not reported and not deleted.
5. `end_clean` leaves no marker and the next `install` reports nothing.
10. In child processes (`tests/exit.rs`): one that returns from `main`, or (not on Windows) calls `exit`, after `end_clean_at_exit` leaves no marker; one whose installing thread panics uncaught keeps it.
6. Retention keeps the newest `KEEP_REPORTS`.
7. `redact` hides the home directory (only as a whole path, ignoring case on Windows) and stream URLs; registered secrets are hidden.
9. A marker that says `clean` and a leftover `starting-*.tmp` are deleted without a notice; the report a notice points to survives pruning.
8. With the hook installed, a panic on a thread that did not opt in writes no report; one on a thread that did writes one with `Kind: caught`.

`rbs-crash` (`src/out.rs`): a line to a writer whose every write fails is dropped; a line ends with a line end.

`rbs-cli` (`tests/closed_output.rs`) and `rbs-mcp` (`tests/closed_output.rs`): with stdout and stderr writing into a pipe whose reader was dropped before the child started, `rbs-cli help` exits 0, a `rbs-cli` usage error exits 2 and a `rbs-mcp` usage error exits 2 (a panic would be 101).

`rbs-studio-host` (ADR-0159):

- `tests/studio/faults.rs`: with a capture adapter whose `enumerate` panics, `ListTargets` answers `Update::Error(CAUGHT_TEXT)`, the studio does not fail, and the next commands (list, add a source) work.
- `tests/studio/record.rs`: a panic after a recording's output started answers `NotStarted(CAUGHT_TEXT)`, stops that one untracked output, and the next recording starts and stops normally; a panic in the middle of a recording stop still ends it with an error, the file is complete, and a new recording starts.

`rbs-app`:

- `tests/entry_points.rs`: every generated callback is guarded.
- `src/studio_start.rs` unit tests: the action is offered only while the studio is stopped and no restart runs; `AutoRestart` waits 1, 2, 4 s and then leaves only the button, a press or 10 calm minutes reset the count, a failed start counts; a wait starts nothing once stale, quitting or already restarting.

`rbs-studio-host` (ADR-0099 decision 7): `tests/studio/record/failure.rs` (repeated panics while recording: the recording ends with the reason and a finished file before `Update::Failed`; a later command does not start anything); `tests/studio/host.rs` (a collection switch that panics while restarting, a canvas change whose restarts fail without a panic: both fail the studio).

`xtask` (`check_panic`): no manifest or `.cargo` config sets `panic = "abort"`.

## Implementation status

What is built, as the status page summarised it on 2026-12-04.

- **Crash isolation** (from the status page, 2026-12-04): `catch_unwind` around `Node::process`, `rbs-crash`. ADR-0055 Accepted 2026-11-10. Fault injection covers recording, stream start and end, and a canvas restart. A separate studio process was dropped (ADR-0099)
- **A failed piece does not end the show, and says why in one sentence** (from the status page, 2026-12-04): A node that panics is skipped (`catch_unwind`, ADR-0055). A studio that fails keeps the window, ends its outputs first and restarts on its own up to three times (ADR-0099, 2026-12-04); a native fault, an abort or a hang still ends or freezes the app. A source fault is not yet one plain sentence on screen and on the control API

## Open questions

- Should the notice offer to open the reports folder? It needs a "reveal in Finder / Explorer" helper in the shell.
