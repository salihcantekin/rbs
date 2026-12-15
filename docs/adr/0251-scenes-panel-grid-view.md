# ADR-0251: Scenes panel grid view with scene thumbnails

- Status: Proposed
- Date: 2026-12-15
- Deciders: Salih (owner)
- Builds on: [ADR-0059](0059-scenes-lock-and-source-audio-in-the-studio.md), [ADR-0061](0061-studio-mode-in-the-desktop-app.md), [ADR-0152](0152-source-activity-when-a-source-runs-and-what-it-does-on-return.md), [ADR-0195](0195-inactive-scenes-and-list-filters.md), [ADR-0223](0223-the-picture-rests-while-no-window-shows-it.md)

## Context

The Scenes panel lists scenes as text rows ([studio panels spec](../specs/ui-design-system/studio-panels.md), "Scenes"). An operator running a show with many scenes wants to see them all at once, large, with the one on air and the one in preview marked, the way a multiview monitor does in a hardware switcher or in vMix. The owner (2026-12-15) asked for this as a second view of the existing Scenes panel, not a new window: the panel can already float and be docked anywhere (ADR-0197), so a large floating Scenes panel in a grid view is the multiview.

Forces:

- **Zero cost when unused (P13, ADR-0013).** Today a scene that is neither program nor preview is not composed at all, and its sources are closed when nothing else uses them (ADR-0152). A picture of every scene, kept live, would open every camera and capture of every scene and compose each one every frame. That cannot be the default.
- **Static pictures are almost free.** The program (and in studio mode the preview) is already composed. One small picture of it, taken once when a scene is shown, costs one GPU scale pass and one small readback, the same mechanism `screenshot.take` uses (`Studio::add_program_grab`, protocol 1.120). A Slint `Image` shows it, so no native layer is needed.
- **A scene never shown has no picture.** Its layout is known without rendering: every item's box and kind are in the scene model.
- **Existing UI rules.** This changes existing UI (rule 16): proposal and dark screenshots first, owner approval before merge. Native-layer drawing must follow the Slint host's visibility (rule 13).
- **Lean and beyond parity (rule 17).** OBS has no scene grid; its multiview is a separate fixed projector that composes every scene live, all the time it is open. RBS can do better with remembered pictures that cost nothing per frame, plus an opt-in live mode.

## Decision

### A. The grid view (static pictures, the default)

1. **Two views of one panel.** The Scenes panel has a **List** view (today's rows, unchanged) and a **Grid** view. The title row gets one `IconButton` between Add scene and Filter: `grid` "Show as grid" in List view, `menu` "Show as list" in Grid view. The panel's menu (right-click on empty space, and the title row's menu) repeats it as a command, `ui.scenes.view?mode=grid|list` (U3). Default: List, so nothing changes for a user who never asks.
2. **Where the choice is kept.** The view is a property of the panel's place in the workspace layout (panel-model spec), saved with the workspace, so a "Show" workspace can float a large Scenes panel in Grid while the default workspace keeps the docked list. The workspace file's format version rises (`bump-format` skill). It is not stored in the scene collection and is not an undo step.
3. **Tiles.** Each scene the List view would show (same order, same ADR-0195 filter) is a tile: the picture at the main canvas's aspect ratio with `radius.sm` corners, then a name line (the number in `text.secondary`, the name in the label weight, elided). Tiles fill the panel's width in as many columns as fit the tile size plus `space.2` gaps; a panel narrower than one tile shows one column. The tile size is Small, Medium or Large, chosen in the panel's menu and kept with the view (decision 2), each a new token (`size.scene-tile.sm`, `.md`, `.lg`: 112, 168 and 240 px minimum width; default Medium). The grid scrolls vertically in the existing `ScrollArea`.
4. **Marks (calm, U12, as the rows).** The scene the canvas shows (outside studio mode) or the program scene (studio mode) has the selected-row plate (`surface.overlay`), a `color.accent` border of a new token `size.scene-tile.mark` (2 px) and the name in the title weight; in studio mode an accent "Program" pill on the picture tells it from the preview. While something goes out it adds a pill with the `state.live` dot and "Live", "REC" or "Live · REC", exactly the words of the row. In studio mode the preview scene has a `border.strong` border of the same width and a "Preview" pill. No tile is filled or framed in the live colour. Every mark is also in the accessible label, as on the row.
5. **Pictures.** A tile shows, in this order of preference:
   - the scene's **remembered picture** (below), or
   - a **layout sketch** when none exists: the picture area in `preview.ground`, each visible item's box drawn as a `preview.frame` outline of a new token `size.scene-tile.sketch-line` with the item kind's icon in `text.disabled`, and "Not shown yet" in `type.caption` on the name line where it fits (always in the accessible description). It is drawn by Slint from the scene model the window already has; nothing is rendered.
6. **Taking a remembered picture.** Only while at least one Grid view is open in any window (Standby/Active, P13), the host takes one picture:
   - when a scene becomes the program (in studio mode: the program or the preview), after its transition has ended and a fixed number of composed frames has passed (counted in ticks, so a source that starts slowly is in the picture; no wall-clock wait, rule 14),
   - after an edit to a shown scene's items (box, visibility, filters, order), at most once per settle period after the last edit, never per frame.
   The grab is the `screenshot.take` grab behind the program or preview compositor, with a GPU scale pass to the stored size (480 px wide at the canvas aspect) before its one readback, removed again when taken. While no Grid view is open, nothing is grabbed, scaled or kept in GPU memory; switching scenes does no extra work.
7. **Where pictures are kept.** In memory as Slint images for the open collection, and on disk as a cache: one PNG per scene in a per-collection folder under the user data cache (exact path in the user-data spec), written on a worker thread, deleted with the scene or the collection. A cache file is disposable: missing, unreadable or of another size means the sketch is shown until the scene is shown again. It is not part of the scene document, has no format version and is never synced or exported.
8. **Interaction (same as a row).** Click, Return or Space does what clicking the row does (puts the scene on air; in studio mode, into preview). Double-click and F2 rename in place on the name line. Delete and Backspace ask first, on the name line, with the same trash and close icons. Hover or focus shows the row's buttons (power for active/inactive, more) on a `surface.raised` plate at the picture's top right; an inactive tile keeps its power button shown and is dimmed with a new scrim token over the picture plus `text.disabled` for the name. Arrow keys move the focus between tiles in two dimensions; the Menu key and Shift+F10 open the scene menu. A tile can be dragged onto another and takes its place, with an `accent` bar along the target tile's leading edge.
9. **No control API change.** The view is window state; a remembered picture is not offered to API clients in this ADR (a later `scene.thumbnail` for control surfaces such as Stream Deck may build on decision 7).

### B. Live pictures (a Settings option, off by default)

10. **The option.** Settings gets **Live scene pictures** (Toggle, off) with a frame rate (1, 5 or 10 fps, default 5) and a hint that names the cost in words: "Every scene in the grid is drawn all the time. Cameras and captures used only in other scenes start running." While off, decision A applies alone and decision B creates nothing (no node, no texture, no layer, no thread).
11. **How live tiles are drawn.** While the option is on and a Grid view is visible, one multiview compositor draws each visible tile's scene at tile size into one atlas texture at the chosen rate; the program and preview tiles copy the existing compositors' output instead of composing the scene again. The atlas is shown as one native layer (Core Animation on macOS, DirectComposition on Windows, ADR-0034/0036) over the grid, clipped to the grid's visible area. Tiles scrolled out of view are not drawn. At most 16 tiles are live; the rest stay static.
12. **Visibility and activity.** The layer follows its Slint host's visibility, not only its position and clip: a closed or collapsed panel, another tab in the stack, a minimised window or a scrolled-away tile removes it, and the multiview compositor leaves the graph (ADR-0223), with a test that folds the panel around it (rule 13). The scenes a live grid shows count as shown for source activity (ADR-0152), so their sources open; when the grid closes they return to standby by the existing rule.
13. **Hot path.** The multiview compositor runs on the render thread (a [hot path](../architecture/hot-paths.md)): its change needs before/after measurements (idle with the option off must equal main), the `hot-path-review` checklist and a human maintainer's approval (rule 12). Linux has no preview layer, so the option is not offered there; static pictures work on every platform ([platform parity](../platform-parity.md)).

### C. Order of work

Phase 1 is decision A (grid, sketch, remembered pictures, cache). Phase 2 is decision B and starts only after phase 1 is approved on a device.

## Consequences

- The Scenes panel becomes a usable multiview at no per-frame cost: the operator sees every scene's last picture; only the opt-in live mode spends GPU and opens devices.
- A remembered picture can be stale (a camera framed differently since); it is refreshed whenever the scene is shown or edited. This is stated in the glossary entry.
- Code: `rbs-app` (`studio.slint` Scenes panel, `ScenesGrid` and `SceneTile` built from library components; command registry entry), `rbs-studio-host` (a `scene_pictures` module next to `screenshot.rs`: grab, scale, cache, an `Update` carrying the picture), `rbs-record` (a scaled grab variant of `add_program_grab`, and one for the preview compositor), the workspace layout format (view per panel). Phase 2 adds a multiview node in `rbs-nodes` and the native layer in the shell adapters.
- New tokens: `size.scene-tile.sm`, `.md`, `.lg`, `size.scene-tile.mark`, `size.scene-tile.sketch-line`, and a dim scrim colour for inactive tiles, in `tokens.toml` and every built-in theme (rule 15).
- Specs updated with the implementation: studio-panels (Grid view), panel-model (view per panel), user-data (cache folder), settings (phase 2 option), glossary (Grid view, remembered picture, layout sketch), hot-paths (phase 2).
- Tests: columns from width; tile order and filter equal the list; marks for shown, program, preview and live states; sketch boxes from a scene's items; no grab while no Grid view is open and none when switching scenes in List view; one grab per show and a settled grab after edits (tick-driven, `TestClock`); cache round trip and a bad cache file falling back to the sketch; scene and collection deletion removing files; keyboard navigation in two dimensions. Phase 2: no node or layer while off; layer hidden when the panel folds, tabs away or minimises.
- Dark-theme screenshots for the owner before merge (rule 16); the proposal shots are in the PR.

## Alternatives considered

- **A separate Multiview window or projector (as OBS).** A second place to manage scenes, and OBS's version composes every scene live the whole time; the owner asked for a view of the existing panel instead.
- **Live pictures by default.** Opens every device of every scene and composes them all; breaks P13.
- **Rendering a hidden scene once, off screen, to make its picture.** Would open its sources (cameras switch on, captures prompt) just for a thumbnail; the sketch gives the layout without that.
- **Grabbing pictures in List view too, so the grid is ready.** A small cost, but work for a feature the user is not using (P13); the disk cache covers most of the gap.
- **Pictures in the scene document.** Large binary data in a text document, in undo and in every export; they are a cache.
- **Red and green program and preview frames, as hardware switchers.** Clear at a glance, but the studio panels decided against a screen full of the live colour (U12, studio-panels "Scenes"); kept calm, same as the rows.

## Review

Pending: independent review per ADR-0014 (a human maintainer or a fresh AI session given only this ADR, the specs and the code).
