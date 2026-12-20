# ADR-0278: Browser panels show a user's web page, such as a live chat, in a dockable panel

- Status: Accepted
- Date: 2026-12-20
- Deciders: Salih (owner)
- Amends: ADR-0016 decision 1 (adds one exception for user-chosen pages drawn as pictures), ADR-0109 decision 7 (a separate slot class for panel pages), ADR-0109 decision 11 (a page may now be shown in a panel, never as RBS's own UI), ADR-0132 decision 10 (the profile sweep also keeps panel profiles; panels default to keeping the sign-in)

## Context

While live, a streamer reads and answers the platform's chat, and often watches an alerts or activity feed. OBS has offered "Custom Browser Docks" for years, and adds Twitch's chat and activity docks itself when the account is linked. In RBS the only way today is a separate browser window, which is not part of a workspace, is not saved with it and does not dock next to the preview (U21, ADR-0017, whose context already names "a second monitor next to chat"). The owner asked for a browser panel (2026-12-20); the need check (rule 21) said "build smaller", and the owner chose that version.

Forces:

- **ADR-0016 decision 1:** the desktop app must not embed a web view or an HTML/CSS/JavaScript runtime for its UI. ADR-0109 and ADR-0132 list "no browser dock for the app itself" as a known gap, on purpose. The reason was resource use, a second rendering stack and the web view's attack surface inside the app process.
- **What already exists:** the browser source runs CEF in a separate, sandboxed helper tree (ADR-0109 decision 1), off screen, and hands RBS its pictures over studio-allocated memory or GPU textures (ADR-0157, ADR-0167). The Interact window (ADR-0132 decision 6) already draws such a page natively in an RBS window and forwards pointer, wheel, keys with modifiers and typed text while it has focus. Pages can keep a signed-in profile (`keep_signed_in`, ADR-0132 decision 10).
- **Slots:** at most two helper trees run for scene pages (ADR-0109 decision 7). A chat panel must not take a slot from a page that is on air.
- **Native layers:** a picture drawn by a native layer must follow its Slint host's visibility, clip and collapse (CLAUDE.md rule 13, ADR-0035).
- **Zero cost when unused** (P13, ADR-0013) and **extension-ready** (rule 19, ADR-0162).

## Decision

1. **The exception.** A *browser panel* is a panel whose content is a web page the user chose, rendered by the browser runner's out-of-process engine (ADR-0109) and drawn by RBS as a picture. This is not a web view in the sense of ADR-0016 decision 1, which stays in force for RBS's own UI: no RBS window, panel, dialog, setting or plugin panel is written in HTML (ADR-0109 decision 11 keeps that meaning), and the `deny.toml` ban on web view crates stays. The engine still must not be linked or loaded into the RBS process.

2. **Definitions belong to the studio host, per computer.** The browser panels are kept in `browser-panels.toml` in the config directory (`format_version = 1`), not in a scene collection or output profile, so they survive collection and profile switches. Each entry has an `id` (12 random lowercase letters and digits, given by RBS), a `name` (1 to 64 characters, no control characters; the panel's title), a `url` (`http` or `https` only, at most 2048 bytes; other schemes, `file` included, are refused), `keep_signed_in` (default true) and a `profile_id` (given by RBS, never by a client, the same form as a browser source's, ADR-0132 decision 10). At most 8 entries. Unknown keys are kept. Panels get no `css`, `script`, `zoom_percent`, reload timer or `keep_running`, so ADR-0149's `local_only` rule does not arise. Keep me signed in defaults to on, unlike a browser source (ADR-0132 decision 10, off), because typing in a chat is what the panel is for and needs the user's account; the field says so and can be turned off.

3. **Panel id and workspaces.** A panel's id is `rbs.browser?id=<id>`, placed in workspaces like any panel (ADR-0017), at most once per workspace. `rbs.browser` is one entry in `rbs_ui::panel::BUILT_IN_PANELS` with `UpdateRate::Display` (like the Preview), left out of the flat Panels list; its title is resolved per `id` from the definitions. A bare `rbs.browser` without `id` is refused by the workspace check. An `id` with no definition shows the unknown-panel placeholder with Remove only. Removing a definition closes its panel in the shown workspace; other saved workspace files are not rewritten and show the placeholder.

4. **Where the user finds it.** View › Panels gets a submenu "Browser panels": one checked entry per definition (opens or closes it), a divider, then "Add browser panel…". Add asks for Name, Address and Keep me signed in, then opens the panel in the right area. The panel menu (`more`) of a browser panel adds Reload (back to the saved address), "Edit browser panel…" (the same fields), "Forget sign-in" (asks first, as on the Page tab) and "Remove browser panel" (asks first; deletes the definition and its profile). The fields are one `rbs-params` schema drawn by the shared field renderer (ADR-0213). The submenu is a change to an existing menu, so it is shown to the owner before merge (rule 16, ADR-0239 decision 3); the panel and its dialog are new UI.

5. **Who owns a running page.** The studio host owns each panel's helper tree, outside the scene graph and outside the running collection: a page has no `SourceId`, no item on any canvas, no sound strip and no entry in `source.list`. A panel supervisor in `rbs-studio-host` holds the session, its own slot budget, the ADR-0024 back-off and the heartbeat check, reusing the browser source's supervisor logic (`BrowserControlSidecar`) rather than a copy; its tree comes from the host's `browser_tree`, which already outlives `Studio::start_with_tree`. The supervisor, its frame sink and the studio-allocated textures of ADR-0109 decision 8 stay with the host across a studio restart and a collection or profile switch; only the picture is added to the new studio again, so the chat keeps its place. The runner is configured without a sound section, so page sound is dropped.

6. **Slots.** Panel pages have their own slot class and budget in the host, separate from the two scene-page slots of ADR-0109 decision 7: they never take or free a scene page's slot, and a scene page never stops a panel. The class starts with **one** slot and rises to two only after the measurement in Consequences is recorded and the owner agrees. The order only hands out a free slot (a shown panel first, then the order of definitions); a running panel is never stopped for another one. A panel without a slot shows a `SettingsCallout` ("One browser panel can run at a time. Close the other one first.") and starts nothing. A missing engine shows the Interact window's "Browser engine not installed" callout with Open Add-ons. A crash restarts with ADR-0024 back-off and keeps the last picture.

7. **The picture.** A new entry point in `rbs-record` adds a page picture to the render partition that is not tied to a `SourceId`: a browser picture node made by a new `rbs-sources` constructor that reads a lent `Arc<BrowserFrameSink>` and starts no session, then the existing Normalise and preview node, as the Interact window's chain does after a source node (`studio_host/interact.rs`). The panel draws that preview surface with the picture layer the Preview, Program and Vertical panels already use in the main window. No new GPU interop or CPU copy. While shown it costs one page-size picture per frame on the render thread; while hidden the node rests (ADR-0223). This adds a node to the render partition, so rule 12 applies: before/after numbers of the render tick with one panel shown, the `hot-path-review`, a human's approval, and `risky-review` for the cross-thread page state.

8. **Lifecycle (P13).** A definition costs nothing: no process, file watch or timer. A panel's tree runs while the panel is open in the shown workspace and holds its slot. While it is open but not shown (behind another tab, in a collapsed stack, slid back, its window minimised or covered by a maximised panel), the tree keeps running at one painted frame per second (ADR-0149 decision 5's rate), its layer is hidden and no picture is made. Closing the panel, switching to a workspace without it, or removing it stops the tree. Quitting stops every tree.

9. **Drawing follows the host.** The layer sits in the panel's content rectangle, letterboxed to the page's shape. It follows the panel's visibility, clip, collapse, scroll, drag and the covers that already hide the preview layer (popovers, menus, toasts, ADR-0054). It reports `shown: false` whenever its host is hidden, and a test folds, slides back, tabs away and maximises another panel over it and checks that (rule 13). **Floating:** like the Program panel today, a floating browser panel shows "The page shows in the main window. Dock this panel back to see it." until floating windows host picture layers (a separate change for all picture panels). The page is laid out at the panel's size in logical pixels and painted at the display's scale factor (the runner's `device_scale_factor`, sent at launch and on change), so text stays sharp on HiDPI screens; a 2x screen paints four times the pixels. A resize or scale change reaches the page at most once per 100 ms while it changes (injected clock in tests).

10. **Focus and input.** A click on the page, or F6 reaching the panel, gives the page keyboard focus inside the RBS window; a click elsewhere in RBS, F6 or the OS window losing focus takes it away. Only while it has focus, pointer, buttons, wheel, keys and committed text go to the page, mapped as in the Interact window; text is never logged. While the page has focus, no in-app shortcut runs (single keys, Ctrl/Cmd+Z undo and the scene shortcuts included) and Escape goes to the page; only F6 and global shortcuts the user set to work in other apps (ADR-0060) still act. Ctrl/Cmd + C, X, V, A and Z reach the page as the engine's edit commands, so copy, paste and undo work in a chat box (new IPC events in `rbs-browser-ipc`). Not in this version: IME composition (committed text from an IME works), the page's own context menu, drag and drop into the page.

11. **Pop-ups and navigation.** The engine opens no pop-up (ADR-0109 decision 10). For panels only, a pop-up or `target=_blank` link opened with a user gesture (`on_before_popup`'s `user_gesture`) for an `https` address is reported to the host over a new runner-to-host IPC event; the host checks the scheme and opens it in the system's default browser, at most once per second per panel. Scene sources keep cancelling them silently. A link inside the page is followed in the panel, so sign-in pages on another site work; whenever the shown page's site differs from the saved address's, the panel's title row shows that host after the name (`text.secondary`), and `http` pages there add "Not secure". Reload returns to the saved address.

12. **Privacy.** A `url` can hold a private token (activity feeds often do). It is never written to the diagnostics log or to a command-log entry, and no API reply returns it; a test checks that a definition's `url` appears in no log line, entry or reply. Workspace files carry only the panel id. Profiles live under `browser-profiles/` with their `profile_id`; ADR-0132's start-up sweep also keeps every profile `browser-panels.toml` names, and does nothing when that file cannot be read. Forget sign-in stops the panel's tree, gives it a new profile, deletes the old one and starts it again.

13. **Control API parity (U20).** The panels are host state, so they are ordinary control API methods (protocol bump when built; `add-api-method` skill), not `ui.*`:
    - `browser_panel.list` (`read`): ids, names, the saved address's host, `keep_signed_in`, running state; never `url`.
    - `browser_panel.add {name, url, keep_signed_in?}` and `browser_panel.edit {id, name?, url?, keep_signed_in?}` (`edit`): they carry an address, so they join `Command::reaches_network` and need the network permission (ADR-0052 decision 4). Turning `keep_signed_in` off keeps the profile until the tree next stops and then uses a temporary one, as a browser source does; it deletes nothing, so it stays `edit`.
    - `browser_panel.remove {id}` and `browser_panel.forget_sign_in {id}` (`destructive`). Forget stops the tree, swaps the profile and starts it again, on purpose unlike `browser.forget_sign_in`, which answers `busy` while the page runs (ADR-0132 decision 10): a panel that is open is always running.
    - `browser_panel.reload {id}` (`edit`).
    - `browser_panel.view {id, open, shown, width, height, scale}` and `browser_panel.input {id, event}` (`live`, as `browser.input`). `view` is the one signal that starts and stops a tree: `open` true asks for a slot and starts it, `shown` sets the paint rate, `open` false stops it. Both are **local only**: only the desktop app's own caller may send them (ADR-0052's caller context); a token, remote or local, gets `not_permitted` with reason `local_only`, so no agent can start a signed-in page or type into it. Their network check sits on the host side next to `browser.input`'s (`studio_host/network.rs`). When the desktop app's session ends, every panel tree stops. `input` for a panel that is not running answers `browser_not_running` and starts nothing.
    - The window opens and closes the panel itself (`ui.panel.open|close` with `rbs.browser?id=...`) and then sends `view`. No new `studio_host::Command` variant is added (ADR-0163).

14. **Platforms.** macOS and Windows. Linux shows the submenu disabled with "Browser panels need macOS or Windows." because the app draws no native picture layers there (as projectors).

15. **Checks without the engine** (ADR-0032), with the test-double helper: a definition alone starts no process; a panel never takes a scene page's slot and a scene page never takes the panel's; a running panel is not stopped for another; a workspace switch stops the tree; a studio restart and a collection switch keep the tree; a hidden panel keeps its slot at one frame per second and makes no picture; the resize debounce on a `TestClock`; definition validation (scheme, 2048 bytes, 8 entries, name, unknown keys kept, bare `rbs.browser` refused); an unknown id is a Remove-only placeholder; the sweep keeps panel profiles and skips on an unreadable file; typing while the page has focus runs no command; a pop-up without a gesture or for `http` is not opened; `view` and `input` from a token are `not_permitted`/`local_only` and start nothing; the app session ending stops every tree; `url` in no log line, entry or reply; the rule-13 visibility test of decision 9.

## Consequences

- Positive: chat, alert and activity pages sit in the workspace, dock beside the preview and are saved with the layout. Most of the work reuses the runner, the Interact window's picture chain and input, the picture layer, kept profiles and the Add-ons engine. A crashing page cannot take RBS down.
- Negative: a floating browser panel shows no page until floating windows host picture layers, so chat on a second screen waits for that change.
- Negative: a running panel costs one engine tree (estimated 150 to 300 MB resident and a few percent of a core while a chat scrolls, ADR-0143 R1; not measured), so three trees can run with two scene pages. No IME composition yet, so typing Chinese, Japanese or Korean in chat waits for a later change. Some sign-in providers refuse embedded engines or need a pop-up (Google may say the browser is not secure); YouTube chat can then be read but not typed in until that is solved.
- Acceptance of a second panel slot: the implementing change measures one running chat panel (resident memory of its tree, CPU while the chat scrolls and while hidden) on the Mac and SC-PC reference computers.
- Follow-up in the implementing change: the panel-model spec (Browser panel section, workspace id, definition check), the glossary ("Browser panel"), the browser source spec (panel slot class, no sound section, sweep, the pop-up hand-off event, scale factor), control API spec (`browser_panel.*`, protocol bump), the hot-path numbers of decision 7, `docs/platform-parity.md` row, translations of every text (rule 22), `docs/ui/owner-checks.md` lines (new panel and dialog, ADR-0239), and the measurement of one running panel's memory and CPU on the reference computers.
- Later, separate decisions: IME composition, sign-in pop-ups inside the panel (they need a second page in the runner and a visible address against phishing), page sound for panels, automatic chat panels with a Twitch or YouTube account link.

## Alternatives considered

- **CEF windowed mode embedded as a native child window (what OBS does).** Needs CEF in or beside the app process with a child window in the panel; such a window ignores Slint's clip, collapse and drags (rule 13's recurring problem) and does not survive a page crash as cleanly. Rejected.
- **The system web view (WKWebView, WebView2).** Less code, no engine download, but it is exactly the in-process web view ADR-0016 forbids, adds a second engine with per-OS behaviour, and does not share sign-in or settings with browser sources. Rejected.
- **Starting the user's browser and pulling its window into RBS.** macOS does not allow putting another process's window into ours; on Windows it works only through cross-process re-parenting, which breaks focus, scaling and moves. Rejected.
- **Using a browser source plus the Interact window.** Works today, but the page sits in a scene (hidden or not), takes a scene slot, is not a dockable panel and is not saved in the workspace. Rejected as the answer; its parts are reused.
- **An "Open in browser" button only.** Zero cost but no docking or layout; it does not meet the need.

## Review

Round 1: independent AI session (fresh context; given the ADR, the specs, principles and code), 2026-12-20. Verdict: changes requested. Concerns and resolutions:

1. "Same path as the Interact window" was wrong for a panel with no studio work. -> Decision 5 now uses the Interact window's real path (studio picture into a preview surface) and the existing panel picture layer: no new GPU interop; `risky-review` and rule 12 named.
2. Pop-ups contradicted ADR-0109 decision 10 and the runner, and risked phishing. -> Dropped (decision 9): gesture `https` pop-ups and `target=_blank` go to the system browser; in-panel pop-ups are a later decision.
3. Profiles clashed with ADR-0132 decision 7 (sweep, file names, default, Forget while running). -> Server-given `profile_id`, sweep reads `browser-panels.toml` and skips when unreadable, default justified, Forget stops the tree first; ADR-0132 listed under Amends.
4. Focus and shortcuts unspecified. -> Decision 8: how focus is given and taken, which shortcuts give way, a test.
5. Four trees without a measurement; no stable order. -> One panel slot until measured (Consequences); stable order; a hidden panel keeps its slot.
6. Control API effects and `url` exposure. -> Registry entries until `ui.*` routing; effects declared; `url` never returned.
7. Parameter-blind panel lookup; placeholder wording; rewriting other workspaces. -> Definition check, Remove-only placeholder, other workspace files untouched.
8. Navigation. -> Decision 9 (system browser for pop-ups, Reload returns to the address).
9. Scripts and CSS. -> Decision 2: panels have none.
10. Export that does not exist. -> Workspace files carry ids only; log test added.
11. Testability. -> Decision 14 lists the checks without the engine.

Round 2: independent AI session (fresh context), 2026-12-20. Verdict: changes requested. Concerns and resolutions:

1. Floating windows draw no picture layer today. -> Decision 9: floating shows a note in this version; Consequences say so.
2. The Interact path needs a `SourceId`, routes input through `browser.input {source}` and a window-only command, and loses the page on restart. -> Decisions 5, 7 and 13: the host owns the tree outside the collection and keeps it across restarts; a new `rbs-record` entry point not tied to a `SourceId`; host-side `browser_panel.*` API methods, no new `studio_host::Command`; rule 12 applies without "if".
3. Slot order contradicted itself. -> Decision 6: the order only hands out a free slot; a running panel is never stopped.
4. Control API effects did not exist as written. -> Decision 13: effects from `rbs_api::Effect`, the network check through `Command::reaches_network`, ordinary methods instead of `ui.*` routing, no `url` in replies.
5. Off-site navigation with no address. -> Decision 11: the host is shown when it differs; the pop-up hand-off is a checked runner-to-host event for panels only.
6. HiDPI blur. -> Decision 9: scale factor sent to the runner.
7. Wrong ADR-0132 decision number. -> Decision 10 used.
8. ADR-0109 decision 11. -> Listed under Amends and kept in decision 1.
9. Panel table facts. -> Decision 3.
10. UI approval of the submenu. -> Decision 4: owner approves before merge.

Round 3: independent AI session (fresh context), 2026-12-20. Verdict: approve after changes. Concerns and resolutions:

1. The host could not see when a panel is open; any `control` token could start or type into a signed-in page. -> Decision 13: `browser_panel.view` is the one start and stop signal; `view` and `input` are local only (`not_permitted`/`local_only` for tokens); trees stop when the app's session ends; tests in decision 15.
2. `input` effect and where the network check sits. -> `live`, as `browser.input`; each method's check placed.
3. Where the panel supervisor lives. -> Decisions 5 and 7: host supervisor reusing `BrowserControlSidecar`, the host's `browser_tree`, a picture-node constructor on a lent sink, sink and textures kept across restarts.
4. `keep_signed_in` off and Forget. -> Decision 13 states both.

Owner approval: Salih, 2026-12-20 (project thread: "Tamamdır adr'ı onaylıyorum"), after the answers on slots, kept sign-in and input cost.
