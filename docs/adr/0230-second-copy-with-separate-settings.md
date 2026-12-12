# ADR-0230: A second copy of RBS with its own settings folder

- Status: Accepted (2026-12-07)
- Date: 2026-12-07
- Deciders: Salih (owner)
- Amends: [ADR-0181](0181-one-rbs-at-a-time.md) decision 7 (running a second copy is no longer parked; normal launches still enforce one RBS per settings folder)

## Context

[ADR-0181](0181-one-rbs-at-a-time.md) enforces one RBS per settings folder so a normal launch brings the running RBS forward instead of colliding on user data, ports, local IPC, global shortcuts, cameras and the virtual camera.

That leaves no way to record or demonstrate RBS with RBS itself: someone making a tutorial, demo or bug recording needs one copy capturing the screen and a second copy on screen to show and operate. Running a second copy on the same settings folder would either fall back to read-only user data (blocking scene and setting changes during a demo) or race on settings files, while sharing `exclude_own_window` (`app.toml`) would hide the demonstrated window from the recorder.

Three concrete isolation and safety hazards exist today whenever a second process runs with a different settings folder (including `RBS_CONFIG_DIR`):

1. **Shared browser-profile directory and sweep.** `rbs-app` stores kept browser profiles in a single per-user `browser-profiles/` directory beside `add_ons::default_root()` and calls `browser_profiles::sweep_at_start` (`crates/rbs-studio-host/src/browser_profiles.rs`) against it. Either copy sweeping against only its own scene collections deletes kept browser sign-ins belonging to the other copy.
2. **Shared OS keychain service.** Both copies use `SERVICE = "RBS"` (`crates/rbs-studio-host/src/stream_key.rs`, `crates/rbs-app/src/stream_key.rs`) and default profile id `"default"` (`account = "stream key"`). Editing or deleting a stream key in the second copy silently overwrites or removes the main copy's stream key.
3. **Unprotected single-writer virtual camera ring and per-folder link file.** On Windows, `rbs-vcam-mf` maps `Global\org.rbs.vcam.<SID>` lazily on its sender thread (`crates/rbs-vcam-mf/src/sender.rs`, `crates/rbs-vcam-mf/src/win/ring.rs`), whose `rbs-vcam-ring` slot protocol assumes a single writer (`crates/rbs-vcam-ring/src/lib.rs`). Two copies starting the virtual camera at once would write the same ring concurrently. In addition, `MfVcamFactory` reads `vcam-link.txt` from the settings folder (`crates/rbs-vcam-mf/src/win/factory.rs`), so a second copy with its own folder would report `NotInstalled` even when the per-user OS camera is installed.

Other shared resources behave as follows without corrupting user data: local IPC (`rbs-api-ipc`) and remote control (`rbs-api-ws`, default port 4456) refuse a second listener with an error; on Windows `global-hotkey` (`RegisterHotKey`) refuses duplicate OS registrations, while on macOS duplicate global bindings (`Ctrl/Cmd+1..9` are global by default in `crates/rbs-ui/src/shortcut.rs`) can conflict or reach only one copy; cameras and capture cards are arbitrated by the OS/driver; WASAPI opens audio in `AUDCLNT_SHAREMODE_SHARED`; diagnostics logs (`rbs-log`) and crash markers (`rbs-crash`) are keyed by process id.

## Decision

1. **Normal launches stay single-instance per settings folder.** Clicking the app icon, Finder, Dock, Spotlight or Start Menu continues to follow [ADR-0181](0181-one-rbs-at-a-time.md) unchanged.
2. **Launch a second copy from Settings › Advanced, after confirmation.**
   - Settings › Advanced (`crates/rbs-app/src/advanced_page.rs`, `crates/rbs-app/ui/studio_settings.slint`) gains a "Second copy" section with a button (`Open a second copy…`). The section is shown only in the main copy; it is hidden when RBS is already running as the second copy.
   - Clicking the button opens a confirmation dialog (`DialogActions`: Cancel / Open second copy) that explains:
     - the second copy uses its own separate, persistent settings folder and changes made there do not affect the main copy's scenes, profiles or stream keys, and
     - resources that only one app can hold at a time (such as some cameras, the virtual camera, global shortcuts, remote control port and AI tools) work in whichever copy starts them first, and adding, removing or changing the virtual camera affects the system's one RBS virtual camera.
   - Only after the user confirms does RBS launch (or bring forward) the second copy with `--second-copy`.
3. **One persistent separate settings folder, resolved consistently everywhere.**
   - `rbs-remote-settings` provides the default settings folder (`default_config_dir()`) and the sibling second-copy folder (`second_copy_config_dir()`): `<parent of default_config_dir>/RBS Second Copy` on Windows and macOS, `<parent>/rbs-second-copy` on Linux. When started with `--second-copy` (and `RBS_CONFIG_DIR` is not set), RBS uses `second_copy_config_dir()`.
   - Every caller in `rbs-app` that needs the settings folder—including `guest_feature::enabled()` (`crates/rbs-app/src/guest_feature.rs`) and `segment::install()` (`crates/rbs-app/src/segment.rs`)—must use the resolved settings folder rather than calling `rbs_remote_settings::config_dir()` directly.
   - Because the folder starts empty on first use, `exclude_own_window` defaults to `false` there while the main copy may keep it `true`, the first-run onboarding page runs once on the first launch of the second copy (useful for demos as well), and the user's demo scenes and settings persist across runs.
4. **Platform launch and bringing an already-running second copy forward (behind `PlatformShell`).**
   - OS-specific launching lives behind `PlatformShell` (`rbs-shell`, `rbs-shell-mac`, `rbs-shell-win`, `NullShell`), keeping `crates/rbs-app/src` free of new `cfg(target_os)` branches (`app-os-cfgs` ratchet).
   - On Windows and macOS, when the user confirms "Open a second copy…", the main copy first checks whether the second copy already holds `instance.lock` in `second_copy_config_dir()`. If so, it signals the running second copy directly (`signal_running` on Windows; `reopen_running` to the second copy's pid on macOS) instead of spawning a third process. Only if the lock is not held does `PlatformShell::launch_second_copy` start a new process:
     - **macOS:** For a bundled app, `open -n -a <bundle path> --args --second-copy` so macOS attributes the new process to the signed bundle and preserves camera, microphone and screen-recording permissions (`CLAUDE.md`, device rules). For an unbundled development executable, spawns `std::env::current_exe()` with `--second-copy`.
     - **Windows and Linux:** Spawns `std::env::current_exe()` with `--second-copy`.
   - Known limits: on Linux, [ADR-0181](0181-one-rbs-at-a-time.md) decision 5 skips `instance.lock`, so confirming while the second copy is running starts another read-only copy on that folder. On macOS 14+, cooperative activation may bring a hidden or minimized second copy back behind the front window, and if the reopen Apple event (`kAEReopenApplication`) is refused, `reopen_running` must not fall back to `NSWorkspace openURL:` on the shared bundle URL when targeting another copy (it reports failure rather than activating the main copy).
5. **Clear visual distinction in the second copy.**
   - The second copy sets its OS window title to `RBS — Second copy` (for task switchers, taskbar, Mission Control and window lists) and shows a compact `Second copy` badge in the main window's top frame row (which replaces the OS title bar per [ADR-0071](0071-merged-title-bar-on-windows.md) on Windows and [ADR-0180](0180-the-toolbar-row-is-the-title-bar-on-macos.md) on macOS), using existing design tokens and staying within the minimum-width check (`frame-row-width`).
6. **Do not artificially disable features; isolate shared state and guard unsafe concurrent writers.**
   - **Browser profiles:** When running with `--second-copy` or a custom `RBS_CONFIG_DIR`, kept browser profiles are stored under `<config_dir>/browser-profiles/` instead of beside `add_ons::default_root()`. The resolved directory is passed both to `sweep_at_start` and through `HostConfig` (so `studio_host` uses the same path at runtime). Each copy sweeps only its own directory at startup, so neither copy can ever delete the other's kept browser sign-ins.
   - **Stream keys (OS keychain):** When running with `--second-copy`, RBS uses a distinct keychain service name (`"RBS Second Copy"` instead of `"RBS"`), so stream keys in the second copy persist across runs without reading, overwriting or deleting the main copy's stream keys. (Custom `RBS_CONFIG_DIR` uses a separate service name derived from its folder key or `MemoryKeyStore`.)
   - **Windows virtual camera (`rbs-vcam-mf` and `rbs-vcam`):**
     - The composition root (`rbs-app` via `rbs-platform`) passes the per-user default settings folder (`default_config_dir()`) into `MfVcamFactory` for its `vcam-link.txt` and single-writer lock file (`vcam-writer.lock`), keeping the adapter free of path discovery (`docs/specs/virtual-camera.md`). Because the OS virtual camera (`HKLM` CLSID + `%ProgramData%\RBS\VirtualCamera\<SID>.fmt`) is per user, not per copy, both copies see the true install state.
     - `MfVcamFactory::open()` must take an exclusive non-blocking file lock (`File::try_lock`) on `vcam-writer.lock` before returning `Ok(session)` and hold that file handle inside `MfSession` until the session drops (no thread affinity, works across Windows sessions for the same user, and the OS releases it automatically on crash). If another copy holds the lock, `open()` fails immediately with `VcamError::Busy`.
     - Adding `VcamError::Busy` to `#[non_exhaustive] pub enum VcamError` (`crates/rbs-vcam/src/error.rs`) is a semver-minor, non-breaking port addition. Its `Display` text and `vcam_page::words` must state clearly that another copy of RBS is already using the virtual camera.
   - **All other features** (cameras, audio, remote control, AI tools, global shortcuts, recording, streaming) remain available on a first-come basis and report their existing errors when another copy already holds the resource.
7. **Zero cost when unused (P13).**
   - When the user does not open a second copy, no extra thread, process, lock or file is created. The `--second-copy` flag is checked once at startup; the confirmation dialog exists only while open.

## Consequences

- Users can record or demonstrate RBS with a second copy of RBS without risking their main scenes, profiles, stream keys or browser sign-ins, and without starting from scratch on every demo.
- Developers using `RBS_CONFIG_DIR` also gain isolated browser profiles and the Windows virtual camera single-writer lock.
- Two copies can still contend on global shortcuts (`Ctrl/Cmd+1..9` are global by default in `crates/rbs-ui/src/shortcut.rs`): Windows refuses duplicate registrations in the second copy, while macOS may deliver a binding to only one copy. The confirmation dialog makes shared-resource limits explicit.
- Follow-up work:
  - Unit tests (fast, deterministic, no device): `second_copy_config_dir` sibling resolution and `RBS_CONFIG_DIR` precedence; isolated `<config_dir>/browser-profiles/` path and sweep isolation; distinct keychain service name for `--second-copy`; `rbs-vcam-mf` `vcam-writer.lock` refuses a second `open()` with `VcamError::Busy` and succeeds after the first session drops; `MainWindow` minimum-width test passes with the `Second copy` badge in every density.
  - Spec updates: `docs/specs/platform-shell.md` (`PlatformShell::launch_second_copy`), `docs/specs/user-data.md` (second copy settings folder and browser-profile isolation), `docs/specs/virtual-camera.md` (`VcamError::Busy`, shared per-user `vcam-link.txt` and `vcam-writer.lock`), `docs/specs/settings-search.md` (Settings › Advanced entry).
  - UI review checklist (`.claude/skills/ui-review/SKILL.md`) and dark-theme screenshots of Settings › Advanced, the confirmation dialog, and the second copy's top bar for owner approval before merge.
  - Device check on macOS (signed bundle via `open -n`, verifying permissions and bringing an already-open second copy forward without activating the main copy) and Windows (launching, vcam `Busy` contention, bringing second copy forward).

## Alternatives considered

- **Allow multiple copies on the same settings folder (read-only second copy, as OBS does with a warning):** Rejected because a demo or tutorial needs to edit scenes and settings in the second copy, and sharing `app.toml` would share `exclude_own_window`, hiding the demonstrated window from the recorder.
- **Ephemeral temporary folder deleted on exit:** Rejected by the owner; keeping a persistent second-copy folder lets users reuse their demo setup without rebuilding it every time.
- **Artificially disable AI tools, remote control, global shortcuts and virtual camera in the second copy:** Rejected because it prevents demonstrating those features even when the main (recording) copy is not using them. Isolating user state (browser profiles, keychain) and guarding the single-writer Windows vcam ring is simpler and more capable.
- **Win32 named mutex (`Local\org.rbs.vcam.writer.<SID>`) for the Windows virtual camera:** Rejected because Win32 mutexes have thread affinity (conflicting with `MfSession: Send`), are re-entrant on the same thread (breaking single-threaded tests), and `Local\` does not span multiple sessions for the same user while `Global\org.rbs.vcam.<SID>` does. A per-user lock file (`File::try_lock`) has none of those limits.
- **Ask on every second icon click ("Bring forward or open second copy?"):** Rejected because normal launches should remain frictionless and macOS Launch Services intercepts Finder/Dock clicks before `main` runs anyway.

## Review

- 2026-12-07, independent AI session (round 1): changes requested, 6 blocking and 5 minor concerns. Resolved in this text: replaced Win32 named mutex with `File::try_lock` on `vcam-writer.lock` held by `MfSession` from `MfVcamFactory::open()` and stored `vcam-link.txt` + `vcam-writer.lock` in `default_config_dir()` (blocking 1 and 6); isolated kept browser profiles under `<config_dir>/browser-profiles/` for non-default config dirs so neither copy can sweep the other's sign-ins (blocking 2); used a distinct OS keychain service name (`"RBS Second Copy"`) so stream keys never collide (blocking 3); signalled an already-running second copy directly before spawning and forbade falling back to `NSWorkspace openURL:` on the shared bundle URL (blocking 4); required `guest_feature::enabled()` and `segment::install()` to use the resolved settings folder (blocking 5); fixed ADR-0071/ADR-0180 links, reconciled global-hotkey wording, placed OS launch behind `PlatformShell` and folder naming in `rbs-remote-settings`, noted `VcamError::Busy` semver-minor impact and formatting, and noted Linux carve-out and first-run page behavior (minor 1–5).
- 2026-12-07, independent AI session (round 2): approve, with 2 minor implementation notes (both folded into decision 6: `HostConfig` carries the isolated browser-profiles directory, and `rbs-app` via `rbs-platform` passes `default_config_dir()` into `MfVcamFactory` so the adapter does not pick its own path).
- 2026-12-07: Accepted by the owner (Salih), after the review above.
