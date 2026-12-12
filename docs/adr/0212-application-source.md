# ADR-0212: An Application source on macOS, and windows on other Spaces in the window list

- Status: Accepted (2026-12-03, owner, after review rounds 1 and 2; resolutions below)
- Date: 2026-12-03
- Deciders: Salih (owner)
- Supersedes in part: ADR-0077 decision 5 (automatic reconnect), for application targets only (decision 9)
- Builds on: ADR-0006 (plugin model), ADR-0013 (zero cost when unused), ADR-0077 (retarget, hints, Unavailable), ADR-0096 (capture audio companions), ADR-0162 (extension-ready registries), ADR-0165 (picture mapping), ADR-0204 (one visible area), ADR-0210 (crop a display to a window)
- Touches when built: `capture-port.md` (one target kind, two target fields, request options, one optional factory method, capability keys, ScreenCaptureKit notes), `scene-model.md` (one source type id, two settings keys), `control-api.md` (one `SourceKind` value, row fields, protocol minor from the coordinator), `docs/ui/glossary.md`, the Add source menu, the picker, Source settings and the Source tab. No scene file format change.

## Context

Two questions from the owner (2026-12-03):

1. OBS on macOS has an *Application Capture* source. Is RBS's Window source the same thing?
2. A browser in native full screen on macOS cannot be picked in RBS's Window source.

**What the code does today.**

- The capture port knows three target kinds: `Display`, `Window`, `Camera` (`rbs-capture/src/target.rs`). `TargetKind` is `#[non_exhaustive]`, and its doc already says "per-application capture may be added in a minor version". `CaptureTarget.app` is a UI label, not an identity (ADR-0096 decision 3).
- The Window source captures one window: on macOS a desktop-independent window filter, on Windows one `HWND` through WGC. Menus, context menus, tooltips and the app's other windows are separate OS windows and are not in the picture. A window id lives only as long as the window; after a restart the source finds its window again by hints (`target_app`, `target_title`), which fails when the title changes.
- So the Window source is **not** OBS's Application capture. That is ScreenCaptureKit's display filter that includes one application (`SCContentFilter initWithDisplay:includingApplications:exceptingWindows:`, macOS 12.3): every window of the app on that display, menus and pop-ups included, other apps left out, at the display's size. OBS has no Application video source on Windows (Window Capture, hook-based Game Capture and Application Audio Capture only).

**Root cause of question 2.** The ScreenCaptureKit adapter listed a window only when `isOnScreen() && windowLayer() == 0 && title non-empty`. A window in native full screen lives in its own Space, and while RBS is shown macOS reports it as not on screen, so the picker, `source.targets` and Reload by hints never saw it. Opening was never the problem: `resolve` looks the id up in all windows. OBS has the same behaviour behind an opt-in "Show fullscreen and hidden windows / applications" ([OBS knowledge base](https://obsproject.com/kb/macos-screen-capture-source)). Windows does not have the problem: an F11 browser is an ordinary visible window.

### Spike on the owner's Mac (2026-12-03, macOS 26.7.1, M4 Pro, one 1800 x 1169 pt display with a notch)

Two Swift scripts, Chrome in native full screen on its own Space, RBS not running.

| Question | Result |
| --- | --- |
| Is the full-screen window in `SCShareableContent` and how does it read? | Yes. `isOnScreen = false`, `isActive = false`, frame `(0, 120, 1800, 1049)` on a display of `(0, 0, 1800, 1169)`: same width and bottom edge, not the display's frame (the band under the notch is left out) |
| Window stream started while the Space is hidden | Starts without error. 4 s hidden: 119 sample buffers, 1 complete (the rest idle). Shown: live. Hidden again: idle only |
| Screenshot (`SCScreenshotManager`) of the window | Fails with `SCStreamErrorDomain` -3811 while hidden, works while shown |
| App-filter stream for Chrome while its Space is hidden | Starts, 0 frames; frames come while and after the Space is shown |
| App-filter background with a clear `backgroundColor` | Transparent (Finder, 1527 of 1640 samples alpha 0) |

So macOS itself does not render a window on a Space that is not shown. A capture of a full-screen app is live while its Space is shown, which is the case that matters (the user presents in the full-screen app while RBS records in the background), and holds its last picture otherwise. Thumbnails of such windows fail and keep the type icon.

## Decision

### Part A: full-screen and hidden windows in the Window list (macOS)

1. **List them.** The ScreenCaptureKit adapter lists every titled window at layer 0, on screen or not, windows on the current desktop first (a pure `listing` module, tested on every OS). `window_areas` keeps the on-screen test. Built and on the branch (commit `2ee27fe`); it needs no contract change.
2. **Say where a window is.** `CaptureTarget` gains `presence: Option<Presence>`, a snapshot taken at `enumerate`: `#[non_exhaustive] enum Presence { Shown, FullScreenElsewhere, NotShown }`; `None` when the adapter cannot tell. ScreenCaptureKit: `Shown` when `isOnScreen`; `FullScreenElsewhere` when not on screen and the window has a display's width and bottom edge and at least 80 % of its height (the spike's frame); else `NotShown`. WGC listing is unchanged (no cloaked windows: app-cloaked UWP frames would flood the list) and sets `Shown` for every listed window. The control API row carries `presence` as `"shown" | "full_screen" | "not_shown"`, always serialised when known.
3. **Picker.** Rows stay grouped by application; shown windows first, then a badge "Full screen" or "Not shown" (owner D8). No toggle, no setting.
4. **Hint.** For a window that is not shown, the Source tab says: "macOS shows this window's picture only while its desktop is shown. The picture holds until then." Advice, not a block.
5. **Hints with more listed windows.** `match_by_hints` returns no match when several windows fit (ADR-0077); listing hidden windows can add such duplicates. It prefers a single `Shown` match before giving up, with a test.

### Part B: an Application source (macOS only)

6. **Kind and type.** `TargetKind::Application` (symbol `application`, added to `TargetKind::ALL` and the `capture.target.kinds` table), source type `org.rbs.source.application` with `SourceClass::Capture(TargetKind::Application)`, `rbs_api::SourceKind::Application` (`"application"`). Until source types have a registry (ADR-0162 step 2) these extend the closed lists, all named here: `rbs-sources` `types::ALL`, `class_of`, `source_category` (category `"window"`, owner D6), the `permissions` table; studio-host `SourceKind` (`ALL`, `label` "Application capture" (D1), `api_id`, `of`), `picker_name` and `kind_noun` (explicit arms, never the `_` fallback); the app's `source_look` icon (D2) and `add_picker` texts.
7. **macOS only (owner, 2026-12-03).** The WGC adapter does not declare the kind, so the Add source menu, `studio.info.kinds` and the MCP catalogue do not offer it on Windows; `source.add {kind: "application"}` there is refused with the existing `failed` error kind and a message, as `vcam.start` does where the system cannot do it. A capability, not an OS branch (P3).
8. **Target id and identity.** `app:<bundle id>@<display id>`, for example `app:com.google.Chrome@display:1`. Only apps with a bundle id are offered (no executable paths, so no home-folder paths in ids). All running processes with that bundle id are included in the filter. The id never appears in logs. `enumerate(Application)` lists one target per bundle id that has a listed window: `name` and `app` are the app name, `size` the display's, and a new `display: Option<TargetId>` field names the display target the picture is from (`None` for other kinds). The default display is the one holding the largest on-screen window of the app, else the main display (the order of `SCShareableContent.windows` is not a z-order). The source keeps its display when the app moves (D7); a display that is gone is `TargetNotFound`, so Unavailable.
9. **Losing and getting back the app.**
   - While Active, the session watches the app's processes end (`kqueue` `EVFILT_PROC NOTE_EXIT` per pid on the adapter's watch thread, no run loop needed) and returns `Err(TargetLost)` from `latest_frame` once all have ended (port invariant 7). A pid that has already exited when it is registered (`ESRCH`) counts as ended. Conformance check: an application target whose app ends gives `TargetLost`.
   - New optional factory method `watch_return(&self, target: &TargetId, wake: Arc<dyn Fn() + Send + Sync>) -> Result<ReturnWatch, CaptureError>`, default `Unsupported`, declared by the capability `capture.target.return_event` (a set of kinds). `ReturnWatch` is a guard: dropping it unregisters, and no call to `wake` starts after the drop returns. `wake` fires only when the target's application goes from not running to running, and once at registration if it already runs; never again while it keeps running. It runs on an adapter thread, must not block, and may fire more than once over the guard's life (the app quits and starts again). The host only posts a message to its studio thread, which runs the existing Reload for every Unavailable source on that target (the picture and its audio companion, ADR-0096) and drops the guard once the source runs or is deleted.
   - The host holds a guard only while such a source is Unavailable with the `TargetGone` fault and placed (P13); another fault (display gone, permission) holds none, so a running app with a missing display gives exactly one Reload, not a loop. The ScreenCaptureKit adapter implements it with a 2 s check on one adapter thread that exists only while a guard is held. It must work without a main run loop (`rbs-cli` runs none), and `NSRunningApplication` / `NSWorkspace` state is documented to update only on the main run loop, so the check uses libproc: `proc_listallpids` and `proc_pidpath`, compared with the application's bundle path resolved once with `LSCopyApplicationURLsForBundleIdentifier` (CoreServices). No AppKit dependency is added. The next device slot confirms that a launch is seen within 2 s in a process without a main run loop.
   - This replaces ADR-0077 decision 5 (opt-in reconnect) for application targets only, because the identity is exact and cannot pick a wrong window (owner D5). Windows keep manual Reload. The retry rule in capture-port.md gets the matching sentence.
10. **Picture.** The display's size with only the app's windows at their places, transparent elsewhere (D9, measured). Frames are display-sized even for one small window, so the picker hint says Window capture is lighter for a single window (rule 17). `capture.mapping` covers the kind with the display's mapping. A full-screen app whose Space is hidden delivers nothing until it is shown (spike).
11. **Options through the port.** `CaptureRequest` gains `options: CaptureOptions`, a `#[non_exhaustive]` struct with `menu_bar: Option<bool>` and `window_shadows: Option<bool>` (`None` = the adapter's default), capability keys `capture.option.menu_bar` and `capture.option.window_shadows` (sets of kinds), and settings keys `menu_bar` and `window_shadows` in `types::keys` and the type's `rbs-params` schema. ScreenCaptureKit maps them to `includeMenuBar` (macOS 14.2+) and `ignoreShadowsDisplay` (macOS 14.0+), each declared only where the OS has it. An option the adapter does not declare is ignored by `open`, never refused (a scene saved on a newer macOS still opens), and the UI hides its row. Changing an option replaces the session (as a target change does), like the other settings that are not `CaptureChange`. "Show the menu bar" defaults to **off**, and its hint says the menu bar belongs to the frontmost app, so it can show another app (D3). "Window shadows" defaults to on. "Leave out windows" is a later step (D3).
12. **Permission.** `permission` and `request_permission` treat `Application` like `Display` and `Window`; capability keys `capture.permission.application`, `.restart`, `.prompt`; a test.
13. **Crop to window.** `window_areas` also accepts an application target: the adapter lists only that app's on-screen windows on its display, matched by process, never by the app label. The `capture.window_areas` row says so.
14. **Control API** (next protocol minor from the coordinator). `source.add {kind: "application", target}`; `source.targets {kind: "application"}` rows add `display` (the display target's name) and `presence`; `source.retarget` accepts only a target of the source's kind, as today; `source.set_settings` takes `menu_bar` and `window_shadows`. Older servers answer `invalid_params` for the unknown kind.
15. **Zero cost (P13).** Installed: nothing. Standby: no stream, no watch thread. Enumeration runs only while the picker or the Source tab is open. The process-exit watch lives only while Active, the return check only while a guard is held.
16. **Plugin-ready (ADR-0006, P16).** Stored by type id, settings in its schema, everything through the capture port (kind, options, `watch_return`), so a plugin adapter could offer applications on another OS. No engine branch on bundle ids or names (P3).
17. **No scenes inside scenes.** One picture, not a container of window sources.

### UI (owner D1 to D9; dark mockups for approval before building, rule 16)

- **Add source menu:** "Application capture" with a new icon of two overlapping windows, after "Window capture". No toolbar change.
- **Application picker:** one row per app: name; detail "N windows" plus the display when there are several; a thumbnail (an app whose only window is full screen elsewhere has none: type icon, "Full screen" badge and the hint that Window capture follows a full-screen app better, D4); bands "Recent" and "Running applications"; the existing "Capture audio too".
- **Source settings:** Video card with Frame rate, Show the cursor, Display (only with several displays), Show the menu bar, Window shadows. Visible area card as for a display; *Crop to window* lists this app's windows. No Display chrome card.
- **Properties, Source tab:** the same rows to switch app, and Reload. **Sources list:** the icon, filter category "Window", Unavailable text "<App> is not running." with "Choose another...".
- **Glossary:** "Application capture", "Full screen", "Not shown".

## Owner decisions (2026-12-03)

Recommended option for all nine: D1 "Application capture"; D2 new icon; D3 menu bar and shadows now, leave-out windows later; D4 full-screen apps listed with a badge; D5 automatic return when the app starts; D6 filter category "Window"; D7 the source keeps its display; D8 badges "Full screen" and "Not shown"; D9 transparent background. Also: macOS only; the full-screen listing fix first; hidden windows in the list, not behind a setting. Plan: https://claude.ai/artifact/7fk61j4Ve778H3rPqZnfco

## Plan

1. Part A listing (done, `2ee27fe`, no contract change).
2. Review round 2 and the owner's approval.
3. Port and host contract (cloud): `Presence`, `display`, `TargetKind::Application`, `CaptureOptions`, `watch_return`, capability keys, test adapter and conformance checks, source type, API, hint matching. Then the picker badges (Part A UI) and the Application UI after the dark mockups are approved.
4. ScreenCaptureKit adapter for the kind (Mac compile and device check, one slot). That slot also counts the off-screen titled windows a typical Mac lists; if the list is noisy, non-regular apps (`activationPolicy` other than regular, read without AppKit through the app bundle's `LSUIElement`/`LSBackgroundOnly`) are left out.

## Tests (milliseconds, no device, no sleeps)

- Listing predicate and order (done); presence rule from frames (the spike's frame, a maximised window, a window on another display, a display without a notch).
- Presence edge case: a zoomed window of a hidden app, or one with the Dock hidden, may read as `FullScreenElsewhere`; the badge is advice, and a test pins the case.
- Target id round trip (bundle ids with dots, display ids); `presence` and `display` serialisation in the API.
- Conformance with the test adapter: enumerate, open, `TargetNotFound` for a missing app, `TargetLost` when the app ends while Active, options declared or refused, permission for the kind.
- `watch_return`: register, fire, Reload runs for the picture and its companion, guard dropped after Running or delete, nothing registered while the source runs (test adapter, no clock, no sleep).
- Hints: a single shown match wins over hidden duplicates.
- Hardware tests only behind `RBS_CAPTURE_HW=1` on the Mac.

## Hot-path impact

None edited. Part A is listing; Part B reuses the display-capture stream and hand-off with a different filter; the watch threads are cold.

## Consequences

- Full-screen apps are pickable as windows on macOS; their picture is live while their Space is shown.
- macOS gets OBS's Application capture with menus and pop-ups, coming back by itself when the app restarts.
- Windows keeps Window capture, as in OBS.
- Additive port changes: one kind, two target fields, request options, one optional method, capability keys.

## Alternatives considered

- **Window capture with child windows.** `SCStreamConfiguration.includeChildWindows` (macOS 14.2) adds a window's sheets and pop-ups, and OBS uses it. It does not add menus or the app's other windows and does not survive a restart, so it does not replace Part B. It is a cheap improvement to the Window source, as a separate small change after this ADR.
- **A Windows version now** (WGC display capture with a GPU mask of the app's windows; covered parts transparent). Not now (owner): Window capture covers Windows, and the mask is a hot-path edit (rule 12).
- **Application = follow the app's main window.** No menus or pop-ups, which is why users want Application capture.
- **An OBS-style "show hidden windows" toggle.** A setting for what a badge shows without a choice.
- **Private CoreGraphics Space APIs.** Unsupported, can break on any macOS update.
- **An application as a group of window sources.** A container of sources (no scenes inside scenes).
- **`NSWorkspace` launch notifications for the return.** They need the main run loop, which `rbs-cli` does not run.

## Review

Round 1, independent AI session (2026-12-03): changes requested, 3 blocking, 8 should, 4 nits (`/mnt/project-files/app-capture/adr-0212-review.md`). Resolutions: (1) process-exit watch and `TargetLost`, decision 9; (2) `watch_return` contract, capability, guard, thread rules, supersedes ADR-0077 decision 5 in part, decision 9; (3) `CaptureOptions`, capability and settings keys, decision 11; (4) permission, decision 12; (5) `Presence` enum, decision 2; (6) WGC listing unchanged, decision 2; (7) spike recorded in Context; (8) `includeChildWindows` corrected in Alternatives, menu bar off by default with a hint, decision 11; (9) `window_areas` for application targets by process, decision 13; (10) API fields, refusal and retarget rule, decisions 7 and 14; (11) closed lists named, decision 6; (12) bundle id only, all processes, display gone, no logging, default display rule, decision 8; (13) the companion returns with the picture, decision 9; (14) display-sized cost and mapping, decision 10; (15) tests listed.

Round 2, same reviewer (2026-12-03): approve with changes, no blocking concerns. Resolved: (1) when `wake` fires and the guard only for `TargetGone`, decision 9; (2) libproc check without a run loop or AppKit, device confirmation in plan step 4, decision 9; (3) undeclared options ignored, session replaced on change, shadows from macOS 14.0, decision 11; (4) refusal uses `failed`, decision 7; nits: off-screen window count at the next slot (plan 4), the presence edge case test, one wording for window order (`listing.rs`), `ESRCH` counts as ended. Process note: Part A (`2ee27fe`) is an adapter-only bug fix with no contract change, committed on the branch before acceptance; it goes to main only with the owner's OK.

Implementation notes (2026-12-03, the decisions unchanged; fixed in place per owner decision D1):

- Decision 9: the host also holds a return watch while an application source is not running with no typed fault, because the capture node reports "Retrying…" after `TargetLost` with no fault; a refused permission or a busy device still holds none. The ScreenCaptureKit wake fires at once when the app already runs at registration, otherwise on the second 2 s check in a row that finds it running, so its windows exist when the host reloads (a launch is seen within about 4 s; device check pending).
- Decision 11: the capture types have no `rbs-params` schema yet, so `menu_bar` and `window_shadows` are plain settings keys like `color_matrix` (scene-sources spec), to move into the schema with the other capture keys.
- UI, not yet built: the picker's "N windows" detail (the port has no window count), the bands "Recent" and "Running applications" (recent targets keep the existing "Used recently" note), and the Display row in Source settings (switching display needs the adapter's id of the other display, not parsed by the UI); the source keeps its display (D7). The Unavailable text reads "Application not running", like "Window closed".

Owner decision (2026-12-03, after the first device run; an addition, the decisions above unchanged): (1) Source settings › Visible area of a window or application the OS does not draw now (`Presence` FullScreenElsewhere or NotShown) says so and, where the adapter declares `capture.region_grab.show`, offers "Show it and take a picture": the new `CaptureFactory::region_grab_shown` brings the app forward, grabs and returns to RBS; the picture stays while the window is open. Only on that click, never on its own. (2) A new Application source starts its Visible area at the box around the app's windows on its display (`window_areas` of the application target), so a half-screen app is not added display-sized; no window listed (full screen elsewhere) or a box of the whole picture keeps the whole picture. A region set meanwhile wins; the step is one Region step in the edit history, and a source retargeted meanwhile is left as it is. Before the first frame the box is in the adapter's framebuffer pixels, which an application capture delivers. Capture port and control API specs updated. Independent AI review (2026-12-03): changes requested, 2 blocking (the target listing ran on the control thread: moved to the grab worker with `Update::TargetHidden`; activation results ignored: checked, fallback and warning), 5 should (timeout is an error, retarget check, framebuffer units documented, no-window test, one shown grab at a time), 4 nits (two pictures in a row for windows, a debug line for a failed listing, the test adapter's full-screen app opt-in, spec rows); all resolved. Device check of the return to RBS pending, with the owner's merge approval. After the first device run (owner, 2026-12-03): the note and button show only while *Use a region* is on; the host keeps the last picture taken on request per source (with its target) and shows it for the hidden target until the next Show; a later picture, window list or hidden note no longer resets the window's unsaved edits (a `load` counter per host answer). Then (owner, 2026-12-03): everything of the Visible area card sits under its switch and shows only while it is on (Applies to, the hidden note and Show, Preset size, Crop to window); choosing This scene keeps the switch on, and a crop alone opens on This scene. A source that delivered no frame yet sized the editor from the region grab, which is scaled to 960 pixels, so the first Apply cropped at that scale: the grab worker now lists the target and sends its capture size first (`Update::TargetListed`, which also carries `hidden`).
