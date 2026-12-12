# ADR-0242: Zoom is a control of the Visible area

- Status: Accepted (owner, 2026-12-12)
- Supersedes in part: ADR-0204 decision 4 (see decision 5)
- Date: 2026-12-12
- Deciders: Salih (owner)
- Builds on: ADR-0204 (one visible area), ADR-0058 (item crop), ADR-0103 (source region), ADR-0202 (pointer zoom), ADR-0228 (preview zoom), ADR-0213 (rbs-params)
- Touches when built: `control-api` (one additive protocol number from `cargo xtask next protocol`), `scene-model.md` (the zoom/centre view of an area), `ui-design-system.md` (one row), `docs/ui/glossary.md` (Zoom).

## Context

The owner asked (2026-12-11) whether a camera or display source can be zoomed as far as the user wants, from Properties. Today (checked in the code):

- **Visible area** (ADR-0204): Properties > Crop has left/right/top/bottom insets in pixels and Show presets; Source settings has the Region editor with a preview and a drag frame. Cutting a part of the picture and letting the box keep its scale already zooms, but the user must think in edge insets, not "2x around this point".
- **Pointer zoom filter** (ADR-0202): 1.25 to 4x, follows the pointer, a live toggle. Not a static zoom.
- **Preview zoom** (ADR-0228): changes only how the editor looks.
- Item size and scale (Position and size): can exceed the canvas, but it moves the item box, not the picture inside it, and has no centre.

So there is no "zoom factor and centre" control. The stored model is right (edge insets, two scopes); what is missing is the way to edit it.

## Decision

1. **Zoom is a view of one scope's area, not new storage.** A scope has a **base rectangle**: for Everywhere (the source region) the whole picture; for This scene (the item crop) the region's rectangle (the picture when there is no region). Inside a base, a **zoom** `z >= 1` and a **centre** `c` (0..1 of the base) describe a rectangle: the largest rectangle of the chosen aspect that fits the base is **1x**, and the rectangle at `z` is that one divided by `z`, centred on `c`. The aspect is the base's own unless the scope already holds a crop of another aspect, which is then kept (read once when a gesture starts, never re-derived from the rounded result, so it cannot drift). Two pure free functions in `rbs-scene` `crop.rs`, beside `VisibleArea`: `zoom_rect(base, aspect, z, c) -> Rect` (clamped to the base, whole pixels, the centre moved the least needed near an edge; the applied `z` and `c` are returned) and `zoom_of(base, rect) -> (z, c)`. A This-scene result is written back as insets of the full picture. Insets are cleared only when the rectangle equals the base. No stored key, no scene format change, no migration.
2. **Per scope, through `area.set`.** `area.set` gains `zoom: {factor, centre: [x, y]}` next to `insets` and `preset`: **exactly one of the three** is given, else `invalid_params`. A zoom is turned into insets by decision 1 and then written by the same host functions, with the same refusals, undo kinds (`Region`, `Crop`, `VisibleArea` by scope), on-air class by scope, and locked-item and nested-scene answers. `zoom` is refused with `failed` while `picture_size` is unknown. In the both-scopes form (`source_part`, `scene_part`) the source part accepts `zoom` and the scene part does not (as with `preset`: a scene zoom there would depend on the region the same call writes). `gesture` goes with a zoom only for scope `scene` (as for `item.set_crop`); the source scope has no gesture. **A zoom never changes the item's box:** it is written with `keep_scale: false` (the box keeps its size and the kept part fills it); for the source scope the ADR-0178 re-fit keeps the box size. A host test asserts the box is unchanged after a zoom. The answer carries the applied `factor` and `centre`. `area.get` adds `zoom` and `centre` **per scope** (`source`, `scene`), each against its own base. Additive protocol minor 1.145 (1.143 and 1.144 are taken by other work; re-check with `cargo xtask next protocol` before building). Stream Deck, MCP and plugins get "zoom to 2x here" from the same method; relative steps are computed by the client from `area.get`.
3. **Range.** 1x to 8x. A hint under the control says "Stays sharp up to N x here." with N computed as for Pointer zoom's note (picture size over the largest size the source is drawn at), on the control thread when the panel opens or the item changes, never per frame. Above N the picture is upscaled, which is allowed.
4. **UI (visual proposal approved by the owner on 2026-12-12 in dark: `/mnt/project-files/zoom/zoom-row-dark.png`).**
   - *Properties > Crop*: one new row **Zoom** at the top of the section: a slider (1x to 8x, logarithmic position mapping computed in the row, not a new `Slider` property), a value readout and a reset button. It writes **This scene** and keeps the scope's current centre; a slider drag is shown live and committed on release as one undo step, as the filter sliders are. The four insets and Show presets stay and show the result. The row is offered by the source type's `sized_picture` capability (ADR-0204 decision 5).
   - *Source settings > Visible area*: the same Zoom control on the scope selected there. Its edits stay pending until Apply (ADR-0204 decision 4), so there is no live commit; **dragging the frame on the preview moves the centre**, the slider resizes the frame around the centre. This is the place where "drag to choose" lives, as it is the only one with a preview of the whole picture.
   - Alt-drag on the picture panel stays as in ADR-0204. Library components and tokens only.
5. **Supersedes in part ADR-0204 decision 4** ("Properties unchanged; Source settings is the only editor"): Properties gains this one Zoom row (owner request, 2026-12-11), and Source settings stays the editor with the preview. The rest of ADR-0204 stands. ADR-0204's line in `implementation.toml` names this.
6. **No live motion.** A zoom is applied like any crop edit. A glide is Pointer zoom's job. The two stack: Pointer zoom reads `shown_area`, so it zooms inside a zoomed area.
7. **Cost and layers (P1, P10, P6).** A pre-frame edit of the existing crop or region value; `flatten` and the compositor are untouched. No new node, thread, timer or per-frame work, nothing when unused. Not a new source or filter type, so rule 19's registries do not apply.
8. **Words.** The glossary gets **Zoom (visible area)**: the factor of the visible area of a scope, to be told apart from **Pointer zoom** (a filter that follows the pointer) and **Preview zoom** (how the editor looks, ADR-0228).

## Consequences

- One simple control answers "zoom my camera or display". The model, undo, copy/paste groups (Crop, Region) and the file format do not change.
- A zoom read back from insets typed by hand is approximate (whole pixels); `zoom_of` is for display.
- Tests: property tests of `zoom_rect` and `zoom_of` (round trip within one pixel, always inside the base, aspect kept without drift over repeated commits, edge clamping, with a region and a crop together, 1x clears only at the base); host tests that `area.set {zoom}` equals the matching `insets` call (result, undo step, refusals, on-air answer) per scope and leaves the box unchanged; a UI-model test of the Properties row; the schema snapshot, the `rbs-mcp` catalogue, `control-api` and `scene-model.md` rows, glossary.
- Needs the owner's approval of this ADR after the review below.

## Alternatives considered

- **A. A Zoom filter** (a new `rbs-params` filter type). Reuses the filter registry, but filters see the whole picture and sit after the crop, so it would zoom the already cropped picture, would be a second place to zoom, and per-source instead of per-scene. Rejected.
- **B. A stored zoom and centre per item** instead of insets. Needs a format bump and two sources of truth with the crop. Rejected.
- **C. Only the Source settings editor.** Matches ADR-0204's single editor, but the owner asked for Properties, where the Crop fields already are. Kept as the place for drag-to-centre.

## Review

Reviewer: independent AI session (given the ADR, specs and code), 2026-12-12. Verdict round 1: changes requested; the direction (a view over the existing insets, no stored key, no format change) and the layering, zero-cost and hot-path claims confirmed.
Concerns and how each was resolved in this text:
1. Blocking: the default `keep_scale` would shrink the box and cancel the zoom -> decision 2 writes with `keep_scale: false`, source scope re-fit keeps the box, host test.
2. Blocking: which scope is read and written -> decision 1 and 2: a base rectangle per scope, `area.get` per scope.
3. Blocking: aspect, 1x and rounding -> decision 1: 1x is the largest rectangle of the aspect in the base, aspect read once per gesture, the applied factor and centre returned, refusal while the size is unknown.
4. Blocking: parameter rules -> decision 2: exactly one of three, source part only in the both-scopes form, `gesture` scene only, undo and on-air by scope; decision 4: live commit in Properties, pending-until-Apply in Source settings.
5. Blocking: conflict with ADR-0204 decision 4 -> header "Supersedes in part" and decision 5.
6. Nit: `sized_picture` -> decision 4. 7. Nit: file is `crop.rs`, free functions, no new `Slider` property -> decision 1 and 4. 8. Nit: sharp hint -> decision 3. 9. Nit: glossary -> decision 8. 10. Nit: tests, catalogue rows, protocol number, relative steps -> Consequences and decision 2.
