# Platform shell

What RBS asks of the operating system around its windows, behind one port so that `rbs-app` holds no `unsafe` code ([ADR-0222](../adr/0222-platform-shell-adapters.md)). Drawing into windows (preview, projector, Interact and meter layers) is not part of it: those layers live in `rbs-gpu` and attach through safe methods that take a borrowed window handle (ADR-0222 decision 6).

## Crates

| Crate | Class | Holds |
| --- | --- | --- |
| `rbs-shell` | ShellPort | `PlatformShell`, `ShellError`, `Button`, `CaptionEvent`, `TrayIcon`, `NullShell`; the title bar's hit test and double-click rules (`caption`), the live state and the tray icon's pixels (`tray`). Forbids `unsafe`. |
| `rbs-shell-mac` | ShellAdapter | `MacShell`: AppKit and Foundation through `objc2`. |
| `rbs-shell-win` | ShellAdapter | `WinShell`: Win32 through `windows-sys`, the tray icon through `tray-icon`. |

Only `rbs-app` depends on the adapters; it picks one per system in `src/shell.rs` (`NullShell` elsewhere) and every other file asks `rbs_app::shell::current()`.

## Rules

1. **Thread proof.** A method that touches a window or the application object checks its thread and answers `ShellError::WrongThread` otherwise. macOS: `MainThreadMarker::new()` (the main thread). Windows: `GetWindowThreadProcessId(hwnd)` equals `GetCurrentThreadId()`. The adapter values are `!Send`, and `rbs-app` keeps one per thread.
2. **Borrowed windows.** A window is a `raw_window_handle::WindowHandle<'_>`, live for the call. Nothing keeps the handle, except the Windows caption subclass, which lives on the window itself and ends at `WM_NCDESTROY`, and the hwnd the Windows caption state keeps only to compare with (a reused hwnd value could compare equal to a destroyed window's; the subclass state is cleared at `WM_NCDESTROY`, so a stale entry cannot remain).
3. **Zero cost until used (P13).** Building a shell makes no OS call. Observers, subclasses, waits, the tray icon and its handlers are made by the method that needs them and dropped as before.
4. **No panic across the port.** Each OS callback runs the app's function under `rbs_crash::contain` or `catch_unwind` (ADR-0055); methods return `ShellError`.
5. **What a system lacks** answers `ShellError::NotYet`, or for a read the value that means "the system cannot say" (`None`, `false`, `0.0`). The caller keeps its own fallback.

## Inventory

Thread: **main** is the macOS main thread (the toolkit's event loop thread), **window** is the thread that owns the window (the UI thread), **any** has no requirement.

| Method | macOS | Windows | Thread | Precondition, callbacks |
| --- | --- | --- | --- | --- |
| `set_app_name` | `CFBundleName` and process name | `NotYet` | main | Before the event loop starts. |
| `set_icon` | Dock icon from PNG | `NotYet` | main | |
| `set_badge` | Dock tile badge text (`tray::badge`); everything paused or on hold draws a yellow pause disc on the Dock icon instead | the window's large and small icons (`WM_SETICON`) become the RBS icon with the badge text on a red pill at the top right, or the pause disc (`tray::badge_pixels`); the plain RBS icon when the state is empty | main (macOS), window (Windows) | macOS ignores the window. Not `ITaskbarList3::SetOverlayIcon`: Windows fixes the overlay at the bottom right. |
| `request_attention` | one Dock bounce | `NotYet` | main | |
| `set_hidden` | flag for the way back | no-op | any | No OS call. |
| `begin_quit_activity` | `beginActivityWithOptions` (ADR-0156) | `NotYet` | main | Token kept until the process ends. |
| `keep_awake` | `NSProcessInfo` `beginActivityWithOptions:reason:` with `NSActivityUserInitiated` (no idle system sleep, no App Nap; the display may sleep); `endActivity:` when the `Held` value drops | power request: `PowerCreateRequest`, `PowerSetRequest(PowerRequestSystemRequired)`; `PowerClearRequest` and `CloseHandle` when the `Held` value drops | any | ADR-0263. `rbs-app` `keep_awake` takes it on the change to "an output runs" (a recording or stream, main or vertical, the armed replay buffer, the virtual camera), drops it on the change back and when the shutdown has finished; no call while nothing runs or nothing changes, no retry after a refusal until the outputs stop. |
| `route_show` | reopen and activation methods added to winit's application delegate class | `NotYet` | main | After the event loop exists (winit's delegate class exists at run time; no crate edge to winit), before the first show. `show` runs on the main thread. |
| `route_quit` | `applicationShouldTerminate:` added to winit's delegate class | `NotYet` | main | As `route_show`. `quit` runs inside `terminate:`. |
| `install_tray_handlers` | `NotYet` | `tray-icon` event handler | window | Once at start; the handler runs on the UI thread. |
| `tray` | `NotYet` | tray icon (`TrayIcon` keeps it) | window | Only while Keep RBS running is set. |
| `reopen_running` | reopen Apple event to the pid, if it runs the same executable | `NotYet` | main | Before any toolkit; its own autorelease pool. |
| `reopen_other_copy` | reopen Apple event to the pid without bundle-URL fallback (ADR-0230) | `NotYet` | any | Used when the main copy brings an already-running second copy forward. |
| `launch_second_copy` | `open -n -a <bundle> --args --second-copy` (or `current_exe` unbundled) | spawns `current_exe` with `--second-copy` | any | Started after user confirmation in Settings › Advanced (ADR-0230). |
| `attach_parent_console` | `true` (standard output already reaches the terminal) | `AttachConsole(ATTACH_PARENT_PROCESS)`, then whether `STD_OUTPUT_HANDLE` is set | main | Before any toolkit; only for the `--help` and `--version` answer ("Command line"). |
| `signal_running` | `NotYet` | sets the named event `Local\RBS.Show.<SID>.<folder>` | any | Before any toolkit. |
| `show_event` | `NotYet` | creates the event and a wait-pool wait | any | `show` runs on a wait-pool thread and only queues work; the wait ends when the `Held` value drops. |
| `exclude_from_capture` | `NSWindow.sharingType` | `SetWindowDisplayAffinity` | window | `Ok(false)` while the window is not ready. |
| `bring_forward` | `makeKeyAndOrderFront:` | restore, `BringWindowToTop`, `SetForegroundWindow` | window | |
| `forget_saved_frame` | empty frame autosave name | `NotYet` | window | |
| `keep_visible` | `NotYet` | subclass that drops `WM_SETREDRAW FALSE` | window | Until the window is destroyed. |
| `screen_work_area` | `NSWindow.screen.visibleFrame` times the backing scale | `MonitorFromWindow(MONITOR_DEFAULTTONEAREST)` work area | window | Matches winit's `current_monitor` of the same window, which the projector used before. |
| `cursor_pos`, `primary_button_up` | `None` | `GetCursorPos`, `GetAsyncKeyState` | any | |
| `os_scheme_slot` | `None` | `AppsUseLightTheme`, high contrast | any | |
| `watch_os_scheme` | `NotYet` | callback from the main window's caption subclass on `WM_SETTINGCHANGE` | any | Once per process; the callback runs on the UI thread. |
| `native_menu` | `NotYet` | uxtheme preferred app mode | any | |
| `videos_folder` | `None` | Known Folder `FOLDERID_Videos` | any | |
| `in_window` | the view has an `NSWindow` | `true` | main | |
| `attach_title_bar` | full-size content, hidden title and buttons, observer (ADR-0180) | `NotYet` | main | After every show; `on_full_screen` runs on the main thread. |
| `hide_buttons_again`, `title_band_height`, `toggle_full_screen`, `zoomed`, `full_screen` | AppKit window state | `zoomed`: `IsZoomed`; others `NotYet` or the no-op value | window | |
| `press` | `miniaturize:`, zoom without animation, `performClose:` | `WM_SYSCOMMAND` posted to the window | window | |
| `hide_system_full_screen_item` | `NSFullScreenMenuItemEverywhere` = NO | `NotYet` | main | Before the event loop starts. |
| `is_double_click`, `double_click_setting` | current event's click count; user defaults | `false`, `(None, None)` | main | |
| `install_caption`, `caption_on`, `caption_installed`, `set_caption_regions`, `set_caption_full_screen` | `NotYet` or no-op | caption subclass of the main window (ADR-0071) | window | `sink` and `popup_open` run on the UI thread, outside the subclass state's borrow. |

## Behaviour per system

| Behaviour | macOS | Windows | Linux |
| --- | --- | --- | --- |
| Title bar | RBS's row in AppKit's title band (ADR-0180) | RBS's row; caption removed by a subclass (ADR-0071) | the OS title bar |
| Live state on the app icon | Dock badge "REC", "LIVE", "!", yellow pause disc while paused (ADR-0056) | the same on the taskbar button's icon | not offered |
| Keep running without a window | Dock icon, badge and bounce (ADR-0056) | tray icon and silent notification | not offered |
| Second launch | reopen Apple event (ADR-0181) | named event | read-only second copy |
| Leave out of capture | `sharingType` | display affinity | not available |
| System theme | toolkit's scheme | registry and `WM_SETTINGCHANGE` | toolkit's scheme |
| No sleep while an output runs (ADR-0263) | idle system sleep and App Nap held off; the display may sleep | idle system sleep held off by a power request; the display may sleep | not held (`NotYet`; no Linux release) |

## Command line

`rbs --help` (also `-h`, `-?`, `/?`) prints the options and `rbs --version` (`-V`) prints `RBS <version>`, then the process ends before the settings folder, the single-instance lock, the diagnostics log or any window exists (`rbs_app::cli`, run in `main` right after the app name is set). On Windows the app is a window app (in release and `--fast` builds; debug builds are console programs) with no console of its own, so the answer goes through `attach_parent_console` to the console it was started from. cmd.exe and PowerShell do not wait for a window app, so the answer appears after the prompt has come back; started from Explorer it goes nowhere and is dropped. A standard output redirected to a file or pipe is inherited and kept (`rbs --help > help.txt`, `| more`); to be confirmed on SC-PC with a `--fast` build. `-?` and `/?` are Windows conventions, accepted everywhere. `rbs-app` `tests/all/command_line.rs` runs the executable and checks that it answers and makes no settings folder. Every other argument starts RBS as before: `--second-copy` (ADR-0230), `--reset-appearance` (themes spec) and `--demo-live` (development aid); unknown arguments are ignored, since the OS can add its own. The help text names every option `main` reads (a unit test checks the list).
