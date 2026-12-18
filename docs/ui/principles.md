# UI principles

These are binding rules for the RBS desktop app and the plugin panels shown in it (native UI, [ADR-0016](../adr/0016-native-desktop-ui.md)). Remote control clients are separate products outside rule U6; they are encouraged to use the exported tokens. They are decided in [ADR-0015](../adr/0015-ui-design-rules.md). A UI change that breaks a rule is not merged unless a new ADR changes the rule.

Rules use **must** and **must not**. Each rule has an ID (U1, U2, ...) so reviews and issues can cite it.

**Interaction** means one click, tap, key press or drag. Typing a name or value counts as one interaction.

## Who we design for

| Persona | Needs |
| --- | --- |
| First-time streamer | Go live with a good-looking setup in minutes, without reading docs |
| Regular creator | Fast scene and source work, reliable live control, no surprises |
| Producer / power user | Dense information, keyboard control, multiple canvases and outputs, audio routing |

The default experience is designed for the first two. Power features are one step away, never in the way (U2).

## U1. Core tasks are fast and obvious

Each core task below must be **started** from the main window in at most two interactions, without opening a menu bar menu or a settings dialog. The full flow, with its maximum interaction count, is defined in the [design system spec](../specs/ui-design-system.md#core-flows-contract-for-u1).

| Core task | Target for a first-time user (usability test) |
| --- | --- |
| Create a scene | under 10 s |
| Add a source (screen, window, camera, image, text, media, browser, audio) | under 20 s |
| Move, resize and crop a source | under 15 s, directly on the preview |
| Add a filter to a source and adjust it | under 30 s |
| Pick and apply a transition between scenes | under 15 s |
| Mute or adjust an audio source | under 5 s |
| Go live and stop | under 5 s each, after first setup |
| Start and stop recording | under 5 s each |

Before a minor release that changes one of these flows, at least five people from the first persona (remote, unmoderated tests are fine) perform it. The flow passes when the median time is within the target and at least 80 % complete it unaided. A failing flow blocks the release unless the owner waives it with a written reason in the release notes.

## U2. Progressive disclosure, three levels

1. **Simple** (default): the controls needed for the core tasks, with sensible defaults chosen from probed capabilities.
2. **Advanced**: shown with an explicit "Advanced" toggle or section in the same place. It does not move the user to another screen.
3. **Expert**: raw settings, the media graph view, per-node metrics, adapter selection. Expert sections are drawn in place when `experience` is `pro`, and otherwise reached through the "More options are hidden" line. The media graph view and per-node metrics keep a single "Expert" entry point.

Rules:
- Every setting has a level (`simple`, `advanced`, `expert`). Until a settings schema exists, the level is declared by the section the setting sits in ([ADR-0113](../adr/0113-experience-level-and-first-run.md)). The level is chosen in review using the personas above, and the review checks the declared level, not the rendered screen.
- The `experience` setting decides which levels are drawn; a place that leaves options out says so and offers to show them.
- A setting that the second persona changes regularly must not be `expert`.
- Every option shows its default and a one-line explanation: the `Tooltip` (hover and keyboard focus) gives the short line and the default, and the `InfoHint` popover (press) carries longer text, never inline paragraphs ([ADR-0094](../adr/0094-ui-interaction-patterns-and-tabler-icon-set.md)).

## U3. Direct manipulation first

- Sources are positioned, resized, rotated and cropped directly on the preview with handles, snapping guides and keyboard nudging. Numeric fields exist as well, but are never the only way.
- Drag and drop works everywhere it is meaningful: files and windows onto the preview to add sources, sources between scenes, filters to reorder.
- Every list item has a context menu with the same actions as its toolbar.

## U4. Safe when live

- The live state (streaming, recording, which outputs) must be visible at all times, in the same place, and must not rely on colour alone.
- Studio mode (separate preview and program) is available in one interaction. While live, edits to the program scene are marked clearly.
- Every edit to scenes, sources, filters, transitions, audio and settings is undoable through the command log.
- Actions that cannot be undone are listed in the design system spec (for example: end stream, stop recording, delete a scene collection). They need a confirmation while live.
- The UI must never stop or restart outputs as a side effect of a settings change without saying so first.

## U5. The UI never blocks and never stutters

- No operation runs on the UI thread for more than 8 ms. Long work runs in the engine or in the background with progress shown.
- The UI renders at the display refresh rate during interaction and animation. Input-to-visual-feedback latency must be under 50 ms.
- When nothing changes on screen, the UI does not redraw. Meters animate only while visible and while their audio is active; the preview redraws at the canvas frame rate only while visible.
- Panels that are hidden or collapsed do no rendering and no polling, except that a collapsed panel renders its declared compact view, if it has one ([ADR-0049](../adr/0049-main-window-areas-panel-states-and-sizes.md)). Hidden plugin panels go to Standby (P13, ADR-0013).
- The desktop preview and program use the engine's shared GPU surface, not frames copied over IPC (ADR-0008). Remote clients receive a reduced-rate encoded preview instead.

## U6. One design system, no exceptions

- All colours, spacing, radii, typography, elevation and motion come from design tokens ([ui design system spec](../specs/ui-design-system.md)). Hard-coded values are not allowed in UI code (`.slint` and Rust alike): sizes, spacing, padding, radii, line widths, font sizes and weights, durations and colours are all tokens, so user themes ([ADR-0057](../adr/0057-user-themes-and-appearance-settings.md)) reach every part of the UI. When no token fits, a new token is added to the token file, every built-in theme and the design system spec in the same change; the `ui-review` skill lists the steps and the few literals that are not design values (such as `0px`).
- All UI is built from the shared component library. A new component is added to the library, documented and reviewed before it is used.
- One icon set and one font family (with tabular figures for numbers). One accent colour per theme.

## U7. Accessible by default

- Contrast meets WCAG 2.2 AA (4.5:1 for text, 3:1 for UI elements and graphics) in RBS's own themes. A theme a user makes may break it and then shows a warning ([ADR-0072](../adr/0072-theme-colour-rules-warn.md)).
- Every action is reachable by keyboard; focus is always visible; a complete, rebindable shortcut map exists.
- Every control has an accessible name for screen readers.
- Text scales to 200 % without loss of function.
- Status, meters and alerts never rely on colour alone (shape, icon or text as well).
- "Reduce motion" setting is respected.

## U8. Global by default

- All user-facing strings go through the i18n system: gettext `.po` catalogues, through Slint `@tr` in `.slint` files and `rbs_ui::text` messages in Rust (ADR-0215). No concatenated sentences, no text in images.
- Layouts work with 40 % longer strings and with right-to-left languages.
- Dates, numbers and units follow the user's locale.

## U9. Clear status and helpful errors

- A status bar always shows: live and recording state with duration, bitrate, dropped frames with their cause, CPU and GPU load.
- Problems are described in plain language with what happened, why, and a button that fixes it or goes to the right setting. Error codes are secondary detail.
- Warnings appear before trouble when possible (for example, "your upload speed is lower than the bitrate").

## U10. Guide, do not lecture

- First run offers an auto-configuration wizard that uses capability probing to pick encoder, resolution and bitrate, and can be skipped.
- First run also offers importing an OBS scene collection and settings.
- First run asks how the user wants to start (Simple, Standard, Pro) and sets the starting layout, density and drawn levels from the answer.
- Every empty state (no scenes, no sources, no filters) shows the next action as a button, not just text.
- Scene templates (just chatting, gameplay with camera, podcast, vertical) are offered when creating a scene.

## U11. Layout

- Default layout: scenes and sources on the left, preview (and program in studio mode) in the centre, audio mixer and controls at the bottom, properties of the selected item on the right.
- The default layout is only a starting point; everything about panels and workspaces is defined in U21. "Reset layout" is always available.
- The main window must work from 880 x 520 upwards (owner, 2026-12-05: small enough to run beside a screen recording; it was 1280 x 720). Panels keep the sizes the user set and the preview absorbs the shrinking, down to a small minimum; nothing is cut off.
- Interactive targets are at least 24 x 24 px at 100 % scale with spacing that meets WCAG 2.5.8; 28 px is the default and 24 px is only used in dense Advanced and Expert views.

## U12. Visual style

- Modern, calm and dense where needed: neutral surfaces, one accent colour, clear hierarchy through type size and weight rather than borders and boxes.
- Dark and light themes are both first-class and follow the OS setting by default. They are the only built-in themes ([ADR-0123](../adr/0123-remove-the-high-contrast-theme.md)).
- Colour meanings are reserved. `color.state.live` (red) is used only for live and recording. Errors, clipping and destructive actions use their own tokens with a hue clearly distinct from live in RBS's own themes (a user theme that breaks this shows a warning), and always with an icon or text. Amber is for warnings, green for healthy, and the accent for selection and primary actions.
- Users may pick the accent from a curated set and may install custom themes. A theme is a token file that cannot change `color.state.live`. Built-in themes pass the contrast check; a user theme that does not is used with a warning ([ADR-0072](../adr/0072-theme-colour-rules-warn.md)).
- Motion is short (120-200 ms), purposeful (shows where something came from or went), and never delays an action.
- The calm setting is the tinted look ([ADR-0225](../adr/0225-tinted-default-look.md)): two faint static corner tints on the window ground, a light lift under panels, cards, buttons and the chosen plate of a switch or segment, rim-light faces on buttons and a neutral ring round a hovered button. It has no skeuomorphism, heavy shadows, glow, glass or decorative animation. A theme may choose livelier effects ([ADR-0120](../adr/0120-theme-effects.md), [ADR-0122](../adr/0122-bold-theme-effects.md)); they are then drawn only by library components, never carry meaning, never use or spread the live colour, never lower a pair below its contrast rule, never reach another control (the primary's halo keeps a clear zone), and never animate.

## U13. Words are part of the design

- User-facing terms come from the [glossary](glossary.md) and are used consistently.
- Labels are short, sentence case, and describe the result ("Add camera"), not the mechanism.

## U14. Plugins look native

- Plugin settings are generated from their schema with library components (ADR-0008); plugins do not draw their own settings UI.
- Plugin panels are declarative trees of design-system components rendered natively by the host (ADR-0016). Plugins cannot ship HTML, CSS or JavaScript UI.
- Plugin dock panels run isolated from the main UI in the sandbox or process tier. Native-tier plugins may not provide panels directly; they declare settings schemas, or ship a separate sandbox or process panel. A crashing or hung panel is replaced by an error card with a reload button; the rest of the UI keeps working (P7).
- Plugins cannot place UI in the status bar, title bar or live controls.
- Plugin registry submissions validate panel descriptions against the panel schema; panels that misuse components (for example colour tokens outside their meaning) are marked non-compliant.

## U15. Multiple canvases are easy

- The canvas being edited is always shown and can be switched in one interaction.
- Scenes belong to one canvas or are shared; the scene list shows which.
- Horizontal and vertical canvases can be previewed side by side. Sources can be placed in several canvases at once with independent layout.

## U16. Mixer

- Meters show dBFS on a labelled scale, with peak hold and a clip indicator (not colour alone).
- Each strip offers mute, volume, monitoring and filters at the Simple level; tracks, routing to buses and per-output mixes are Advanced.
- Volume is adjustable by drag, scroll, keyboard and typed value.

## U17. Settings

- One settings window with a search field and a flat list of sections. No nested dialogs; a setting is never more than one section away.
- Every setting is a `SettingRow` (or a `SettingBlock` for content that needs the card's width): name on the left, control or shown value (`SettingValue`) ending at the row's right edge, so a card's values form one column. Checked by `cargo xtask check-ui` (`row`) and `tests/overlays.rs`.
- Changes apply immediately where safe, and are undoable. Settings that need an output restart say so and offer to apply when not live.

## U18. Notifications

- Three levels only: status bar indicator (ongoing state), toast (one-off information, auto-dismissed, keyboard reachable), modal dialog (decision needed now).
- While live, modal dialogs are not opened automatically; problems go to the status bar and toasts.

## U19. Projectors and multiple monitors

- Any canvas, scene, source or the multiview can be opened as a projector on any display, in one interaction from its context menu.
- Projectors have no chrome and do not steal focus.

## U20. Control surfaces

- Every UI command is a control API command (ADR-0008), so Stream Deck, MIDI, touch panels and hotkeys can trigger anything the UI can.
- A touch-friendly layout of live controls (scenes, transition, go live, record, mute) is available for tablets and secondary screens.

## U21. Flexible panels and workspaces

The user decides what is on screen. RBS ships good defaults, never a fixed layout.

- **Every panel can be closed, reopened, moved, resized, docked to any edge, stacked as tabs, or floated** as its own window, including onto another monitor. This applies to the preview and program too (a user may watch them on a projector instead). Every move is also possible with the keyboard alone: a panel's menu offers move to an edge, move to a tab stack, float and dock back (U7).
- **Always reachable, never in the way:** the only element that cannot be hidden is the live state (rule U4). It always shows, in text and not colour alone, whether RBS is live and recording, the duration and the names of the active outputs, in the same place in every workspace: the status bar says it in words at all times ("Not live · not recording", "Recording 0:00:07 · <file>"), and while live or recording a compact live indicator ("REC", "LIVE", "LIVE · REC") also shows in the toolbar row just before Go live and Record, which keep one width in every state, so the indicator's coming and going moves no control (owner, 2026-12-17; the Settings button and the window buttons follow them). While nothing goes out the toolbar row shows no indicator, so it takes no room (owner's decision, 2026-11-07). If the status bar can be hidden, the frame's indicator must then show the duration and outputs too, and say "Not live" while idle. The workspace menu and the Panels menu also live in the window frame, so they stay reachable when every panel is closed. Closed panels are reopened from the Panels menu, the command palette or their shortcut, in one interaction.
- **The picture stays:** while its panel is visible, the preview or program picture is never hidden by a popup, picker, menu, dialog, toast or window the user opens; at most the part it covers is not shown ([ADR-0054](../adr/0054-preview-never-disappears.md)).
- **Safe while live:** closing the program, live controls or mixer while live shows an undo toast ("Program closed. Undo"). Turning on studio mode reopens the preview if it is closed.
- **Workspaces:** a workspace is a saved arrangement of panels and projectors across all windows and monitors. It holds layout only, never scenes, sources or output settings (see the [glossary](glossary.md)). Users create, rename, duplicate, delete (with a confirmation), export and import them, and switch with one interaction. Switching is instant (under 100 ms) and never touches sources or outputs. Each workspace can get a shortcut; none is bound by default, because Ctrl+Alt combinations clash with AltGr on many keyboard layouts and with some Linux desktops.
- **Layout undo:** layout changes (close, move, resize, switch) have their own undo history in the UI, separate from the engine command log (U4), so undoing a layout change never undoes an edit to a scene and the other way around.
- **Built-in workspaces:** Edit (full layout), Live (preview, program, live controls, chat-sized space, mixer), Minimal (program, live controls and the live indicator only), Audio (mixer and audio routing large). Built-ins can be modified and restored to default.
- **Automatic switching (opt-in):** the user can choose a workspace that is applied when going live and another when the stream ends. The switch shows a toast with a one-click way back, and the switch itself is in the layout undo history.
- **Per-display memory:** a workspace remembers which monitor each floating window and projector was on. If that monitor is missing, the window docks back into the main window instead of opening off-screen. Floating windows follow the same minimum size rules as the main window (U11) and are reachable by focus cycling (F6 moves between the main window and floating windows; every window has an accessible name).
- **Per-canvas panels:** with several canvases (U15), the preview and program panels can be opened once per canvas, for example a horizontal and a vertical program side by side.
- **Out of the way without closing** ([ADR-0049](../adr/0049-main-window-areas-panel-states-and-sizes.md)): any docked panel can collapse to its title row, auto-hide to a tab on the window edge, or be maximized, and the left, right and bottom areas can be hidden and shown with one interaction each. Sizes between panels can be dragged within each panel's limits and are kept with the workspace.
- **Hidden means idle:** closed and hidden panels do no rendering and no polling, and plugin panels go to Standby (U5, ADR-0013). A lean live workspace really is cheaper to run.
- **Locked layout:** a workspace can be locked so panels cannot be moved, resized or closed by accident with the mouse; unlocking is one interaction. Commands (palette, shortcut, control API) still work.
- Plugin panels follow the same rules; a plugin cannot force its panel to stay open or float on top.

## How rules are checked

| Rule | Check |
| --- | --- |
| U6 | Test `no_hard_coded_visual_values` (`rbs-app`) fails on literal lengths, durations and colours in `.slint` files; review (Rust and values the test allows by marker) |
| U6, U2 (inline help), component library | `cargo xtask check-ui` counts raw `TouchArea` outside the library, component names declared twice, `help:` texts over 90 characters effects drawn outside the library (`drop-shadow-*`, `inner-shadow-*`, gradients, `Theme.effects-*`; [ADR-0120](../adr/0120-theme-effects.md)) and built-in elements such as a raw `Text` in a `SettingRow`'s control column (`row`; values right-aligned, owner 2026-11-17) against `docs/ui/baseline.toml` and the approved `docs/ui/exceptions.toml` ([ADR-0115](../adr/0115-ui-stop-rule-for-agents.md)); a test in `xtask` runs it |
| U5 | UI frame-time and UI-thread-blocking metrics in debug builds; CI scenario |
| U7 | Automated contrast check on tokens; keyboard-only and screen reader walkthrough per release |
| U1, U2, U10 | Usability tests with target times and success rate |
| U2 | Declared section levels reviewed against the personas |
| U14 | Plugin registry panel schema validation |
| U15-U19 | `ui-review` checklist; usability tests for canvas switching and the mixer |
| U18 | Automated test: no modal dialog opens automatically while live |
| U20 | Test that every UI command maps to a control API command |
| U21 | Automated tests: every panel can be closed and reopened with the keyboard alone; workspace round-trip (save, switch, export, import); missing-monitor fallback; switch time under 100 ms; a hidden panel performs zero redraws and zero polls, and a collapsed panel redraws only its declared compact view at its declared rate (counted frames and polls); automatic switching on go live sends no command to sources or outputs; the live indicator shows state, duration and outputs in every built-in workspace. Usability test for building a custom live workspace |
| All | `ui-review` skill checklist on every UI pull request; dark screenshots and the owner's approval for changes to existing UI, an entry in `docs/ui/owner-checks.md` for new windows and cards ([ADR-0239](../adr/0239-new-ui-is-checked-by-the-owner-after-merge.md)) |
