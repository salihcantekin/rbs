# ADR-0226: Small view touches: projector window sizes, preview view guides and a clearer status bar

- Status: Accepted (2026-12-16)
- Date: 2026-12-06
- Deciders: Salih (owner)
- Builds on: ADR-0125 (decisions 6, 8 and 10), ADR-0048, ADR-0054, ADR-0090
- Review: independent review 2026-12-06 (`/mnt/project-files/preview-zoom/adr-0228-review.md`), approve with changes; the changes are made below. Accepted only when the owner approves.

## Context

The owner asked for a few small touches (2026-12-06): fixed window sizes in the projector menu, status bar pickers that read as controls without a hover, and tools to judge framing on the preview. He does not want crowded menus, wants no extra cost while a feature is off, and said protocol and file-format numbers may break freely while nobody uses the app.

## Decision

1. **Projector sizes.** The projector menu's size choices are one submenu, "Window size": Window, Exact pixels, 720p, 1080p, 4K, Canvas size, Fill screen and full screen per display. The fixed sizes keep the canvas's aspect and are cut down to the display's visible area. Their names follow the canvas size picker (`SizeNest`): 720p, 1080p and 4K are the long sides 1280, 1920 and 3840 at the canvas's own shape, so a vertical canvas gets 720 × 1280 for 720p. ADR-0125 decision 8 applies to them as to Exact pixels: a resize by hand turns the projector back to Window, and a change of display or scale computes the size again. They are stored in the content string as `size=long:<side>`, `size=canvas` and `size=fill`; an unknown value still reads as Window and is kept.
2. **View guides.** The Preview menu has a "Guides" submenu: safe areas (95 % and 90 %), a 3 × 3 grid and centre lines. The registry commands are `ui.projector.size` and `ui.preview.guide`; the control API names are `ui.projector.set_size` and `ui.preview.toggle_guide`. Guides show over the picture that carries the selection marks: Program, or in studio mode the Preview scene's picture, on the main canvas only (not the vertical picture, not a projector). They are marks on the preview's native layer, the mechanism of the selection handles (ADR-0048), so they are never in the output, and while all are off nothing is built, sent or counted. A layer takes a fixed number of marks (`rbs-gpu` `share/geometry.rs` `MAX_MARKS`, 56 since ADR-0232). Not saved.
3. **Status bar.** The Output profile and Scene collection pickers are dense ghost buttons with an icon and the menu chevron (a filled pill was too strong in Dark and touched the bar's edges, owner 2026-12-06; rules 16 and 18 were followed with screenshots of the running app); While a recording runs, the bar shows the disk time left from the protection guard's once-a-minute reading.
4. **Window-only commands.** `ui.preview.toggle_guide` and the new `ui.projector.set_size` values are `ui.*` client methods: not in the schema, no protocol bump.
5. **Not now.** Zoom of the preview picture (Fit, 50 %, 100 %, 200 %, pan) changes how the native layer places and clips the picture on two platforms and needs its own ADR, an off-state that adds no control or per-frame work, and before/after numbers (P15).

## Consequences

Submenus keep the Preview and projector menus short. Guides cost nothing when off. A third-party client sees two more `ui.*` values and one more `ui.*` method.

## Review

Second independent review 2026-12-16 ([review 2026-12-16](../reviews/2026-12-16-proposed-adrs-on-main.md)): accept. The code matches decisions 1 to 4. Fixed in place at acceptance: the mark budget is `MAX_MARKS` (56 since ADR-0232), no longer 48. Cmd/Ctrl+K from every window shipped in the same batch belongs to ADR-0069 and the shortcuts spec. The owner accepted on 2026-12-16.
