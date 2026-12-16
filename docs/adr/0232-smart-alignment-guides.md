# ADR-0232: Smart alignment guides while dragging in the preview

- Status: Accepted (2026-12-16)
- Date: 2026-12-08
- Deciders: Salih (owner)
- Builds on: ADR-0048, ADR-0054, ADR-0058, ADR-0226
- Review: independent review 2026-12-16 ([review 2026-12-16](../reviews/2026-12-16-proposed-adrs-on-main.md)), accept with changes; the changes are made below. Direction approved by the owner on 2026-12-08, checked by the owner on SC-PC, accepted on 2026-12-16.

## Context

Dragging or resizing a source in the preview snaps only to the canvas's edges and centre (`rbs-ui` `transform.rs`, 8 screen pixels, Ctrl/Cmd disables). Nothing aligns to other sources. The owner asked (2026-12-08) for the helpers other editors have: near another source's edge, centre or size, the box is pulled into line and a guide line shows. A cloud micro-benchmark of the candidate search gives 0.05 µs (5 sources), 0.46 µs (50), 1.8 µs (200) and 9 µs (1000) per pointer event, linear in the source count. The search runs on the UI thread during a drag, which is not a row of `hot-paths.md`, so these cloud numbers are the measurement (P15 does not apply).

## Decision

1. **Candidates.** While a drag runs, the dragged box's left, centre and right (and top, centre and bottom) lines are matched against the same lines of every other visible source and of the canvas. The nearest match within the snap distance (8 screen pixels, as now) wins per axis. The canvas snap becomes one entry of the same candidate list; its behaviour does not change.
2. **Resize.** A moved edge matches edges and centres the same way. A box's width or height also matches another source's width or height ("same size"); on a corner that keeps the aspect ratio, only one axis matches.
3. **Selections.** A multi-selection or group is matched as its covering box; its members are not candidates. Hidden sources and placeholders are not candidates; locked ones are.
4. **Rotation.** A rotated source takes part with the axis-aligned bounding box of its rotated frame, both as a target and as the dragged box. In the first version a rotated box that is resized does not align; moving it does.
5. **Off switch.** Ctrl (Cmd on macOS) turns all snapping off as now. A checked entry "Align to other sources" in the Preview menu's Guides submenu (on by default, not saved, like the other guides) turns the feature off; when off, no candidate list is built. A saved Settings toggle is left for later.
6. **Drawing.** Matching lines are drawn only while the drag runs and a match exists, as `MarkKind::Align` marks on the preview's native layer (ADR-0048), one pixel wide in a new token `color.guide.align` (added to every built-in theme). They cover the span between the two matched boxes and are clipped to the preview picture. The marks follow the Slint host's visibility, clip and scroll like all marks (rule 13): hidden or collapsed preview, no marks, and a test folds the sections around it. The marks fit in the layer's 48-mark budget (at most two lines per axis plus size hints; the budget is raised if a count needs it). They are never in the output.
7. **Cost.** Nothing runs outside a drag. The candidate boxes are copied once when the drag starts and are reused for each pointer event, which only loops over them. No thread, timer or per-frame work.
8. **Not now.** Equal-spacing (distribute) guides; guides for the vertical canvas picture and projectors beyond what the preview marks already reach.

## Consequences

One snap mechanism replaces the canvas-only one; `Drag::update` takes the candidate list and reports the matches for drawing. It lands after the rotated selection frame (same file, `transform.rs`). A new token and one setting are added. Public contracts (control API, scene format) do not change.
