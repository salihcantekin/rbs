# ADR-0279: Floating browser panels draw their page, and a later change resizes the page in place

- Status: Accepted
- Date: 2026-12-21
- Deciders: Salih (owner)
- Amends: ADR-0278 decision 9 (the floating note)

## Context

ADR-0278 decision 9 let a floating browser panel show "The page shows in the main window. Dock this panel back to see it." until floating windows host picture layers, which it called "a separate change for all picture panels". On the first device test (SC-PC, 2026-12-21) the owner floated a chat panel and expected the page there: chat on a second screen is the main reason to float it. He chose to have floating panels show the page, in the change after ADR-0278's (2026-12-21, "Evet, ama sonraki PR'da").

The same test showed that a resize is not smooth: the page restarts at the new size after a 750 ms debounce, so it vanishes during a drag and reloads after it. The owner asked for that to be better; the coordinator asked for a proposal with this change.

What exists:

- The picture layer (`rbs_gpu::share::PreviewLayer`, ADR-0034 macOS, ADR-0036 Windows) is attached to an OS window (`attach`) and then placed, clipped and cut out by `rbs-app/src/preview.rs`. It can be attached to another window later, but on Windows a moved layer shows nothing until its next frame (`awaiting_frame`). The projector already attaches the same layer type to a window that is not the main one (`projector.rs`).
- The four main-window pictures (Program, Preview, Vertical, Browser) each have one connection to their preview surface. A connection can end and a new subscriber connect to the same endpoint; the preview node republishes its last canvas to a new subscriber (`PreviewNode::process`).
- Floating windows (`FloatWindow`) have their own copies of the window globals (Shell, Overlays, menus), install the same window-event hook (`window_events::install`) and get their dock areas through the same `relayout` callback as the main window.
- The panel page, its slot and its picture are host state (ADR-0278 decisions 5 to 8) and do not care which window draws the picture.

## Decision

1. **A floating browser panel draws its page.** The browser panel's picture layer is attached to the window that holds the panel as its active tab: the main window or a floating window. Program, Preview and Vertical stay main-window only; this is the browser panel's part of the "separate change for all picture panels", and the parts it adds (a placement entry for one window, covers read from that window, a layer that follows the panel to another window) are what the others will reuse.

2. **Moving between windows connects again.** When the panel's page goes to another window (docked, floated, or its floating window's panels change), the window closes its connection to the picture and connects again to the same endpoint, and the new layer attaches to the new window as soon as it connects. Moving the attached layer would also work, but on Windows a moved layer waits for a new frame, which a still page (a quiet chat) does not send, while a new connection is given the last picture again by the preview node. The page itself keeps running when the new place has the same size and scale; usually it has another size, and the page restarts at it as any resize does (ADR-0278 decision 9). When the host meanwhile replaces the picture (a restart, or the panel hidden for a moment while a new floating window appears), the newer connection wins and the older one ends quietly.

3. **The rest follows the panel's window.** The page's size and scale (`browser_panel.view`) are the floating window's when the panel is there; it is shown while that window is visible and not minimised and the app is not hidden. Unlike the main window, a floating window covered by other apps still counts as shown, so its page keeps painting at the full rate there; tracking that is left for the change that brings the other pictures to floating windows. The covers that keep clicks off the page and the cut-outs of the layer are read from that window's own menus, popups and overlays; a floating window draws no toast, error bar or slid-out panel and lays its questions out above its panels, so those cover nothing there. Only that window's pointer and key events reach the page; focus rules (ADR-0278 decision 10) are unchanged and per window: the page loses the keyboard when its window loses focus. The floating note and its text are removed; the other notices (engine missing, no slot, removed, platform) show in a floating panel as before.

4. **Zero cost when unused (P13).** No floating window adds anything while it holds no browser panel: its placement entry returns at once, its event hook compares one number while a page shows elsewhere and returns at once while none shows, and nothing is connected. One layer exists for the one running panel, as before.

5. **Proposed for a later change, not built here: resize in place.** For the owner to decide after this change, with its own hot-path numbers (rule 12):
   - **Capacity.** The panel's shared slots (memory section and GPU textures) and its picture chain are made at a *capacity* size: the page size rounded up to the next 256 physical pixels in each direction. Resizes within the capacity reuse them.
   - **Resize message.** A new runner control message `Resize {width, height, scale}` makes the running page change its view size (`was_resized`, and the screen info for a scale change) without a restart. The runner paints into the top left of the same slots, and each slot records the painted width and height (shared-memory layout version 3; the GPU copy writes the same corner).
   - **Drawing.** The picture chain and the preview surface stay at the capacity size, and the painted part is in their top left. The host tells the window the painted size of the newest picture (a new window update, never the address), and the window draws the picture through the layer's view rectangle (`set_view`, as preview zoom does) so that the painted part fills the panel and the rest is clipped away. No scaling of the page and no extra copy on the render thread; while a drag is under way the newest painted part is shown at its own size, and for the frame or two between a new picture and its size update it may be cut or show a strip of the old capacity.
   - **Growing past the capacity.** The host makes new slots at the new capacity and hands them to the running runner with a second control message, which switches at its next paint; only a runner that cannot take them is restarted, as today.
   - **Rate.** ADR-0278 decision 9 named a 100 ms throttle; the built page waits 750 ms after the last size change (SC-PC, 2026-12-21: at 100 ms a slow drag restarted the page again and again), which this ADR records as the current rate. With resize in place it goes back to 100 ms, since a resize no longer reloads the page.
   - **Cost.** New IPC messages and a shared-memory layout bump to version 3 (both helper and host), the painted size carried per picture through the sink to the window (control path), the slot hand-off on the host's control path; the render thread's node is unchanged, but the picture's shape on the hot path is, so rule 12's numbers are taken; memory grows by at most the rounding (under 256 px each way).

## Consequences

- Positive: chat can sit on a second screen in a floating window, as the owner expected; the code for a picture in a floating window exists for the other picture panels later.
- Positive: docking and floating keep the page running; only the picture reconnects.
- Negative: moving the panel between windows shows no picture for the moment the new connection takes (one connect, well under a second), and the page restarts once if the floating window has another scale factor or size (as any resize does today).
- Negative: a second window now owns a native layer, so floating windows need the same visibility discipline as the main window (CLAUDE.md rule 13): the layer is placed before every redraw of its window and hidden when the panel is not the active tab. The window identity used to send a window's events to the page (`browser_panel_ui::window_key`, the address of the `slint::Window` Slint passes to its event callbacks) is checked on both devices.
- Changed UI: a floating browser panel shows the page where the note was (rule 16); the owner checks it on the device before merge.
- Follow-up in this change: the panel-model spec (floating panels), `docs/platform-parity.md`, `docs/ui/owner-checks.md` (floating panel, dock and float back), CHANGELOG, `implementation.toml` when accepted.
- Later, separate decision: decision 5 (resize in place); Program, Preview and Vertical in floating windows.

## Alternatives considered

- **One layer moved between windows.** Both layer types can be attached to another window, with no connect gap. On Windows the moved layer waits for a new frame, so a still page would stay blank until it changes (the same failure as SC-PC's blank panel after a resize); the layer would need a way to show its held picture again. Connecting again uses the existing, tested path and the preview node's republish; rejected for now, worth revisiting if the connect gap shows.
- **A layer in every floating window, connected all the time.** Costs a connection and a frame thread per floating window while one panel shows; against P13.
- **Keep the note.** The owner chose against it (2026-12-21).
- **Resize: keep a large fixed slot (the screen size).** No hand-off code, but up to about 100 MB of memory and VRAM per panel at 4K for three slots; rejected for decision 5 in favour of the rounded capacity.

## Review

Round 1: independent AI session (fresh context; given the ADR, ADR-0278, the rules and the code of decisions 1 to 4), 2026-12-21. Verdict: approve after changes. Concerns and resolutions:

1. "A layer cannot move to another window" was wrong: both layer types can be attached again. -> Context, decision 2 and Alternatives give the real reason (on Windows a moved layer waits for a new frame; a new connection gets the last picture again).
2. Decision 2 overstated that the page keeps running, and a reconnect to an endpoint the host had just replaced logged a false warning. -> Decision 2 says when the page restarts; the window ignores the end of a connection a newer one replaced.
3. Covers in a floating window used the main window's toasts, bars and questions, which a floating window does not draw over its panels. -> Decision 3; `LayerHost::draws_bars` and the floating window's own drop guide.
4. The floating window's placement was an untested closure. -> `browser_panel_ui::float_place`, with a test for a hidden tab and a window not shown.
5. A floating window covered by other apps keeps the page painting. -> Stated in decision 3, left for the change that brings the other pictures.
6. The event hook cloned the shown page for every window's events. -> It compares the window first; decision 4 says what it costs.
7. Decision 5 would have stretched the page for good: the layer letterboxes to the capacity's shape. -> The window draws the painted part through the layer's view rectangle; the 750 ms debounce against ADR-0278's 100 ms is recorded.
8. Follow-up docs missing, and the floating page is a change to existing UI. -> Docs in the same change; the owner checks it on the device (Consequences).

Owner approval: Salih, 2026-12-21 (project thread decision card: "Yes, accept and merge"), after the SC-PC device check of decisions 1 to 4. Decision 5 stays a proposal for a later decision.
