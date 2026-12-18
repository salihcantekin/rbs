# ADR-0266: Pressed shortcuts are a kind of the text source

- Status: Accepted
- Date: 2026-12-18
- Deciders: Salih (owner)
- Supersedes: ADR-0165 decision 4 (keys as a separate source `org.rbs.input.keys`), and the parts of ADR-0165 decisions 6 and 7 that describe that source
- Builds on: ADR-0013 (zero cost when unused), ADR-0129 (text source, live kinds), ADR-0141 (OS permissions), ADR-0158 (diagnostics log), ADR-0165 (input port, phase 1 built), ADR-0213 (`rbs-params` schemas)

## Context

ADR-0165 phase 1 (mouse effects on Windows and macOS) is built: the `rbs-input` port, `rbs-input-win` (Raw Input) and `rbs-input-mac` (listen-only `CGEventTap`), and the Input monitoring permission row (`docs/specs/input-port.md`). `EventMask::KEYS` and the `input.keys` capability are named and refused. ADR-0165 decision 4 planned phase 2 as a new source type, `org.rbs.input.keys`, drawn through the text port, with its own style settings, "Shortcuts only" or "All keys", repeat grouping, several lines and mouse buttons.

The owner asked on 2026-12-18 whether pressed shortcuts can be a kind of the existing text source instead, next to `clock`, `countdown`, `stopwatch`, `recording_time` and `stream_time` (ADR-0129 decision 11). The independent need check (CLAUDE.md rule 21; owner chose "build smaller" on 2026-12-18) found real demand from tutorial, course and software-demo makers (OBS Input Overlay plugin about 1.07 million downloads, mostly gamers; KeyCastr about 15k GitHub stars; OBS forum requests for "keystrokes only, not a whole keyboard"; Screen Studio shows shortcuts built in) and asked for the smallest version: Windows and macOS, shortcuts only, plain text in the text source's style, one setting for how long a shortcut stays.

Facts this decision rests on:

- The text worker (`rbs_sources::text_worker`, `docs/specs/scene-sources/text.md` "Live kinds") already draws a live kind only when its text changes and only while the source is on air, and keeps a `next` time per source. The control loop (`rbs-studio-host` `control_loop.rs`) parks with no timeout when no output runs and no worker has a due time, so a source waiting for an outside event needs a wake (`rbs_graph::runtime::ControlWake`).
- The text source already has font, size, colour, outline, shadow, background, box and alignment, and Properties has a Text tab with a Kind list.
- On macOS 26 the mouse tap already needs Input Monitoring, so a key tap adds no new prompt there; on macOS 12.3 to 15 a key tap may prompt where the mouse tap did not. Windows needs no permission for Raw Input keyboard. While secure input is on (password fields), macOS does not deliver key events to the tap.
- On many layouts a modifier types characters: AltGr on Windows arrives as Ctrl+Alt, and left Ctrl + left Alt also acts as AltGr (Turkish and German Ctrl+Alt+Q type `@`); left Alt with numpad digits types any character (Alt codes); Option or Option+Shift on macOS types characters. Showing those combinations would show parts of typed text, including passwords.
- Raw Input delivers make and break codes only: no modifier state and no auto-repeat flag. A missed release (input to an elevated window under UIPI, the secure desktop, Win+L) would leave a modifier "held" if the adapter tracked modifiers from events alone.
- Raw Input registration is per process and per usage page: the keyboard registration is shared with the UI toolkit's window, and `RIDEV_REMOVE` removes it for the whole process.
- `rbs-input` depends only on `rbs-core`; `ControlWake` is in `rbs-graph`.

## Decision

1. **A text kind, not a new source type.** `TextKind` gains `Keys`, stored as `keys` in the text source's `kind` key (`TEXT_SCHEMA`, `KINDS`). It uses every existing look and box setting of the text source. No new source type, node type or `SourceClass`; a `keys` text is not still (`is_still` answers false, as for every live kind). An older build reads the unknown kind as `text` with `SourceSettingsAdjusted` (ADR-0129 decision 11), so a document stays readable. ADR-0165 decision 4's `org.rbs.input.keys` type is not created.

2. **One kind-specific setting.** `keys_hold_ms` (Int, default 1500, range 300 to 10 000): how long a shortcut stays shown after its key is released. Like the other kind keys, it is kept when the kind changes and is not an option key for Reset source or Paste attributes. Repeat grouping (`Ctrl+Z ×3`), several lines, mouse buttons shown as keys, keycap pictures, "only while the captured window has focus", an "All keys" mode and an app block list are not built; each needs its own need check when users ask.

3. **Only shortcuts ever leave the adapter.** `InputEvent` gains key-down and key-up events (a layout-independent key code, a neutral modifier set, and for a character key the character the current layout gives it without modifiers; all `Copy`, no allocation). The rule is one pure function in `rbs-input` over neutral inputs (left and right Ctrl, Alt, Shift, Meta, and an "a modifier combination types a character on this layout" flag); each adapter maps its platform to these on its own thread before the ring, so `rbs-input` has no OS branch (P1, P3). A key-down counts as a shortcut, and only then is pushed, when:
   - Meta is held (Win on Windows; Command or Control on macOS), which never types a character; or
   - Ctrl is held on Windows and the layout gives no printable character for the held Ctrl, Alt and Shift state and the key; or
   - left Alt alone (with or without Shift) is held on Windows; Option with or without Shift alone on macOS never counts; or
   - the key is F1 to F24, Escape, an arrow, Home, End, Page Up, Page Down or Insert, with or without modifiers.
   "Printable" excludes C0 and C1 control characters and DEL, so Ctrl+C (U+0003 from `ToUnicodeEx`) is a shortcut while Ctrl+Alt+Q on an AltGr layout (`@`) is not. On macOS no translation decides whether a key is a shortcut (Command and Control never type, Option alone never counts); the translation with the Shift state only gives the character shown, so Cmd+K shows as `⌘K`. On Windows the Win key is ignored by `ToUnicodeEx`, so the printable test applies only to Ctrl combinations. A dead-key result (`ToUnicodeEx` returns a negative count) counts as typing a character. While either Alt is held on Windows (right Alt is plain Alt on layouts without AltGr), every key in a numpad position (a scan code without the E0 prefix in the numpad block, which with NumLock off arrives as Insert, End, arrows or Home) is dropped, and once one is dropped nothing more is pushed until that Alt is released, so Alt codes, hex Alt codes (numpad `+` then letters) included, never show, whichever bullet a key would match.
   Shift alone, plain typing, Enter, Tab, Backspace, Delete and Space alone are never pushed, nor is a modifier pressed alone or a repeat (the adapter keeps a fixed key-down bitset and drops a down for a key already down, since Raw Input marks no repeat). A key-up is pushed only for a key whose key-down was pushed (the same bitset), never for a plain key.
   - **Modifiers cannot stick or arrive early.** On macOS the modifier set is the flags each event carries. On Windows a modifier (Ctrl, Alt, Shift and Win alike) counts only when both the state tracked from Raw Input events and `GetAsyncKeyState` say it is down (the async state is read when the queued message is handled, so alone it could turn a plain key followed quickly by Ctrl into a shortcut); the tracked state is cleared when the async state says up. The bitset, and the shown shortcut, are cleared when the subscription opens and on a session lock or secure-desktop switch the adapter can see, and a shown shortcut clears at most 10 s after its key-down even if no key-up comes.
   - **Layout reads stay off the callback's slow paths.** Windows: the "types a character" flag and the base character come from `ToUnicodeEx` with the no-state-change flag (`0x4`) and the keyboard layout of the foreground window's thread (`GetKeyboardLayout(GetWindowThreadProcessId(GetForegroundWindow()))`), into a stack buffer. macOS: the current layout (`TISCopyCurrentKeyboardLayoutInputSource`, `UCKeyTranslate` data) is read on the main thread at subscription start and again when the system posts the input-source change notification, and handed to the tap thread through a lock-free swap; the tap only calls `UCKeyTranslate` on that cached data. Until the first cached layout arrives the tap pushes nothing (fails closed). A replaced layout's retained data is released only when the subscription closes (the tap thread may still read it), so a session keeps at most one copy per layout change; this is part of the `risky-review`.
   - A table test per platform covers AltGr, left Ctrl + left Alt on an AltGr layout, Ctrl+C's control character, Cmd+K, Ctrl+Cmd+K, Win+E, Win+Shift+S, left and right Alt with numpad digits with NumLock on and off, a hex Alt code, a dead key at a Ctrl+Alt position, Option, a repeat, a plain key's release, a missed Ctrl release (no shortcut for the next plain key) and a Ctrl pressed just after a plain key.
   So typed text, and with it a password, does not enter RBS's memory beyond the OS callback. On macOS secure input also blocks the tap. This mode needs neither ADR-0165 decision 6's UI Automation password check nor `input.secure_input`; both stay with a possible later "All keys" mode.

4. **Zero cost when unused (P13).** The text host opens a `KEYS` subscription on the control thread when a visible item of a `keys` text source is in the on-air set (ADR-0129 decision 7) and closes it when none is, or the kind changes; a hidden item does not keep it open. Installed and Standby `keys` sources hold no subscription and add no thread, tap or per-frame work. The render path does not change: a new picture is drawn only when the shown text changes.
   - **OS registration per class.** The adapter asks the OS only for the classes some subscription wants, and changes that on its listener thread. Windows: today `set_mask` only stores an atomic and the sink always registers the mouse; this changes so the mouse usage is registered only while a mouse class is wanted and the keyboard usage only while `KEYS` is wanted, each by a message posted to the listener thread. A keys-only subscription takes no mouse messages. Raw Input registration is per process: winit (0.30, under Slint) registers raw mouse and keyboard input for its own window, RBS's registration replaces that target and `RIDEV_REMOVE` removes it, while Slint's text input uses only window messages (`WM_KEYDOWN`, `WM_CHAR`). The device check on SC-PC confirms this by typing into RBS's own text fields with a `keys` source on air and after it is removed. macOS: the tap is already rebuilt on a mask change; its mask gains key-down, key-up and flags-changed only while `KEYS` is wanted.

5. **Updates.** The keys reader is drained on the control thread by the text host. Because the loop parks with no timeout when nothing is due, `InputMonitor::subscribe` takes an optional waker, a small trait in `rbs-input` (no new dependency), stored per channel and called by the adapter thread only after a push into that channel (written before the channel's state store and tagged with the subscription generation, so the adapter reads it without a lock when a reused channel gets a new subscription; an old waker is released only when the backend stops; part of the `risky-review`). It is a new `subscribe_waking(mask, waker)` beside `subscribe(mask)`, so existing callers do not change; the host implements it with `rbs_graph::runtime::ControlWake`. Without a waker nothing changes, so the pointer filters and the idle loop are unchanged. A test shows a key reaches the worker with no output running. The waker call is added to the `rbs-input` hot-path row. A shortcut replaces the shown text at once, formatted in one line by the host OS's convention, chosen by the composition root (`rbs-app` passes the style; engine code does not branch on the OS): `⌃⌥⇧⌘K` style on macOS, `Ctrl+Shift+K` on Windows. The text clears `keys_hold_ms` after the key is released, through the worker's existing `next` time. A shortcut must be on screen within one control loop turn plus one text render of the key press, measured in decision 9.

6. **Privacy.** Key events and the shown text of a `keys` source are never logged (ADR-0158; only counts and faults), never sent through the control API, MCP or recording metadata, and never saved. The control API and MCP cannot create one: `source.set_settings` refuses setting `kind` to `keys` from a client (`forbidden`), as a caller check next to `check_text_file` (`network.rs`, the `file` refusal of ADR-0129 decision 8), so the window's own `Command::Api` path, which skips the `handle_as` checks, still works (ADR-0163 decision 3, ADR-0164 decision 7). A client may read and change the look settings of a `keys` source the user made. Where the user puts one on air, the picture is visible to whoever sees the program, screenshots included, by the user's choice. ADR-0165's pause shortcut `input.overlay.pause` is not built for this mode; the user hides the item.

7. **Platforms and permission.** Adapters declare `input.keys` when they deliver key events: `rbs-input-win` and `rbs-input-mac`. Where `input.keys` is absent (Linux), the Kind list still shows the kind with one sentence saying the system does not let apps see keys, and the source draws nothing. On macOS the existing Input monitoring row and note are reused on every supported version (12.3 and later), including where the key tap prompts and the mouse tap did not: a `keys` source without the grant shows the same Allow note the pointer filters show (ADR-0165 decision 7, built in phase 1).

8. **UI.** The Kind list gains "Keys pressed" with its one row ("Shows for", seconds). This is a change to existing UI and follows rule 16 (proposal and dark screenshots before merge). No separate Add source entry: it would be a hand-built entry outside the source type registry (rule 19); if users miss it, a preset concept in the registry is its own decision.

9. **Measurements (P15).** The adapter callbacks are on the `rbs-input` hot-path row: before and after numbers of the adapter thread's CPU with mouse only (the per-class registration must not raise it) and with keys while typing fast (about 15 keys a second), and the key-to-picture delay with and without an output running, on the Mac and on SC-PC.

10. **No scene format bump.** Unknown settings keys are kept (ADR-0213 decision 4) and an unknown `kind` reads as `text` (`TextKind::parse`), so `keys_hold_ms` and `keys` need no scene format change; the building change adds a fixture test that an older document and a document with a `keys` source both load.

## Consequences

- Users get shortcuts on screen with the text styling they already know and no new settings window; RBS keeps one text renderer path.
- `rbs-input` contract change (key events, the neutral shortcut rule, per-class OS registration, `KEYS` accepted), `input-port.md`, `text.md` (kind table, `keys_hold_ms`), the control API (the `keys` kind refused from clients; protocol minor at merge, `add-api-method`), and the hot-path note need updates in the building change.
- Gamer-style full keyboard drawings and typed-text casting are not covered; they stay out unless a new need check says otherwise.
- The input-port contract change and the hot-path numbers need the independent reviews ADR-0165 asks for (P14, P15).
- Showing combinations that type a character on the current layout is deliberately not possible, so a few real shortcuts on some layouts (Ctrl+Alt ones on AltGr layouts) are not shown.
- A `keys` source can only be made in the app, not by API or MCP clients.
- **Remaining risk for the owner to accept:** a client with `control` scope can still bring a `keys` source the user made on air (item visibility, a scene switch, `source.duplicate`, `scene.duplicate`) and then capture shortcuts through `screenshot.take` or a recording. The same client can already capture any window or display source the user made, so this adds no new kind of access; refusing these methods for scenes that hold a `keys` source is the alternative if the owner wants it.
- An older build reads `keys` as `text`; if it saves the document after `SourceSettingsAdjusted`, the kind is lost.

## Alternatives considered

- **ADR-0165 decision 4 unchanged (separate `org.rbs.input.keys` source).** A second set of style settings, a new source type and a new Properties page for what the text source already draws.
- **Shortcuts filtered in the host, not the adapter.** Simpler adapters, but every typed character, passwords included, would pass through the ring into RBS's memory.
- **Low-level keyboard hook (`WH_KEYBOARD_LL`) on Windows for reliable modifier state.** Rejected in ADR-0165 (slows everyone's input when the reader stalls, keylogger signature); `GetAsyncKeyState` per event gives the state without it.
- **Let API clients create `keys` sources.** Useful for automation, but a client could then read shortcuts back through screenshots.
- **An "All keys" mode now with UI Automation password checks on Windows.** Best effort only on Windows, and the need check found no demand for it from the target users.

## Review

Independent review per ADR-0014. Record: reviewer, date, verdict, concerns and how each was resolved.

Reviewer: independent AI session (given only the ADR, specs, principles and code)
Date: 2026-12-18
Verdict: changes requested (round 1)
Concerns:
1. Blocking: the control loop parks with no timeout when idle, so "about 100 ms" was wrong -> decision 5: the producer unparks the loop through `ControlWake` while a `KEYS` subscription exists; test with no output running.
2. Blocking: key-ups of plain keys would leak typing -> decision 3: a key-up only for a pushed key-down (fixed bitset), in the table test.
3. Blocking: Raw Input carries no modifier state, so a missed release would make plain keys look like shortcuts -> decision 3: modifiers read per event (`GetAsyncKeyState`, macOS event flags), bitset cleared on lock and secure-desktop switch, missed-release test.
4. Blocking: left Ctrl + left Alt acts as AltGr, Alt + numpad types characters, Raw Input marks no repeat -> decision 3: "types a character on this layout" flag from `ToUnicodeEx` (no state change), numpad never under Alt, repeat dropped by the bitset.
5. Blocking: an API client could add a `keys` source and read it through `screenshot.*` -> decision 6: the API and MCP refuse `kind: keys`.
6. Blocking: no per-class OS registration on Windows; Raw Input registration is per process -> decision 4: per-class registration on the listener thread, keys-only takes no mouse messages, SC-PC check that RBS's own text fields still get keys.
7. Blocking: where the layout is read -> decision 3: Windows foreground thread's HKL with `ToUnicodeEx` into a stack buffer; macOS layout cached on the main thread and swapped to the tap thread.
8. Nit: no OS branches in `rbs-input` -> decision 3: the rule works on neutral modifiers.
9. Nit: macOS 12.3 to 15 may prompt for keys -> decisions and context say the same row and note cover them.
10. Nit: hidden items kept the listener on -> decision 4: only visible items open the subscription.
11. Nit: an Add source entry outside the registry breaks rule 19 -> decision 8: no separate entry.
12. Nit: decide the format bump now -> decision 10: none needed, with a fixture test.
13. Nit: Delete vs Backspace, pause and secure input -> Delete is not shown; `input.overlay.pause` and `input.secure_input` are not built for this mode (decisions 3 and 6).

Reviewer: independent AI session (fresh, round 2)
Date: 2026-12-18
Verdict: changes requested (round 2); round-1 resolutions 2, 6, 8, 10, 11 and 12 confirmed against the code
Concerns:
1. Blocking: `ControlWake` is in `rbs-graph`, which `rbs-input` must not depend on -> decision 5: an optional waker trait in `rbs-input` passed to `subscribe`, called per channel after a push, implemented by the host with `ControlWake`; hot-path row.
2. Blocking: "gives a character" was true for control characters (Ctrl+C is U+0003) -> decision 3: printable only; macOS translates with Shift and Option only; table test.
3. Blocking: with NumLock off, Alt codes arrive as navigation keys -> decision 3: every numpad-position key is dropped while left Alt is held; table test.
4. Blocking: `GetAsyncKeyState` can read a modifier pressed just after the key -> decision 3: a modifier counts only when tracked state and async state agree; test.
5. Blocking (owner acceptance): a `control` client can still put a user-made `keys` source on air and screenshot it; `source.add` has no kind parameter -> decision 6 names the `source.set_settings` caller check; the remaining risk is stated in Consequences for the owner.
6. Nit: lifetime of the swapped macOS layout data -> released when the subscription closes; risky-review.
7. Nit: a missed key-up kept the shortcut on screen -> cleared with the bitset and at most 10 s after key-down.
8. Nit: winit's raw input registration -> stated; the SC-PC check confirms it.
9. Nit: an older build can save `keys` back as `text` -> in Consequences.

Reviewer: independent AI session (fresh, round 3)
Date: 2026-12-18
Verdict: changes requested (round 3); round-2 resolutions confirmed (wait-free `ControlWake::unpark` with no lost wake, `check_text_file` in `ApiTarget::handle_as` also covers automation actions, `kind` is not an option key)
Concerns:
1. Blocking: the printable test dropped Cmd+K (translated as `k`) and Win+E (`ToUnicodeEx` ignores Win) -> decision 3: Meta (Win, Command, macOS Control) always counts; the printable test applies only to Ctrl on Windows; table tests add Cmd+K, Ctrl+Cmd+K, Win+E, Win+Shift+S.
2. Nit: lock-free waker on reused channels -> written before the state store, generation-tagged, old one released at backend stop; risky-review.
3. Nit: macOS before the first cached layout -> the tap fails closed.
4. Nit: `subscribe` signature change -> a separate `subscribe_waking`.
5. Nit: cite ADR-0163 decision 3 -> added.

Reviewer: independent AI session (fresh, round 4)
Date: 2026-12-18
Verdict: changes requested (round 4); round-3 resolutions confirmed
Concerns:
1. Blocking: right Alt is plain Alt on non-AltGr layouts, so Alt codes leaked through it -> decision 3: numpad-position keys dropped while either Alt is held; table test.
2. Blocking: a dead key (negative `ToUnicodeEx` count) at a Ctrl+Alt position would show the accent -> counts as typing a character; table test.
3. Nit: hex Alt codes continue with letter keys -> nothing more is pushed for the rest of that Alt hold once a numpad key was dropped.
4. Nit: the agreement rule covers every modifier -> stated.
Round-4 resolutions applied by the author; not yet seen by a reviewer. The owner's approval is still needed before the status changes.

Owner approval: Salih, 2026-12-18, approved the decision and accepted the remaining risk named in Consequences (a `control` client can bring a user-made `keys` source on air and capture it).
