# ADR-0204: One visible area for the source region and the item crop

- Status: Accepted (2026-11-28)
- Date: 2026-11-28
- Deciders: Salih (owner)
- Builds on: ADR-0058 (item crop), ADR-0103 (source region), ADR-0104 (display chrome), ADR-0178 (a region keeps the item in place), ADR-0189 (Proposed: addressed placements; `source.set_region {item?}` is already written in the specs), ADR-0202 (pointer zoom), ADR-0006 (plugin model), ADR-0162 (extension-ready registries)
- Touches when built: `scene-model.md`, `control-api.md` (one read, one write, protocol number from the coordinator; 1.126 is assigned by the coordinator (1.122 to 1.125 went to other work)), `ui-design-system.md` (one editor), `docs/ui/glossary.md` (one term), `video-filters.md` (the lent visible part). No scene file format change.

## Context

A picture can be cut to a part in two places today:

| | Source region (ADR-0103) | Item crop (ADR-0058) |
| --- | --- | --- |
| Belongs to | the source, so every scene and canvas | one scene item |
| Edited in | Source settings, Region section (preview and drag frame) | Properties, Crop section; Alt-drag on the picture panel |
| Stored as | `Source::region`, edge insets in full-picture pixels | `Layout::crop`, the same insets |
| Undo kind, API | `EditKind::Region`, `source.set_region`, `source.get_region` | `EditKind::Crop`, `item.set_crop` |
| Attribute group | `Region` | `Crop` |
| Presets | Source settings buttons | `item.set_shown_region {item, region, canvas?}` (Show buttons: full, canvas_centred, left_half, right_half; writes crop and box) |
| Seen by filters | no, filters run on the whole picture | no |

Both are edge insets of the same full picture, and the render path already treats them as one thing: `flatten` takes the wider inset on each edge and hands the compositor one crop (ADR-0103 decision 3). The duplication is everywhere else:

- **Two editors.** A user who wants "this part of the monitor" must know which of two places to use. The owner asked on 2026-11-28 that they become one section.
- **Two merge rules written by hand.** Fit, recrop and the scale-keeping size use `SourceRegion::size` and `crop_inside` (`rbs-scene` `crop.rs`). The pointer feature wrote a third: `Studio::refresh_regions` (`rbs-record`) merges the region with the crop of the first visible item in the program scene (ADR-0202, third fix). Every later feature that needs "what part of the picture is shown" (a spotlight, a blur outside, automation, a plugin filter) would write a fourth.
- **A real bug from it.** Pointer zoom first read neither (it saw the whole 3440x1440 monitor while the owner's item showed 1920x1080 of it), then the region only, then both. Each step was found by the owner on a device.
- **No single answer to "what is shown".** The API reports `region` and `crop` separately; `picture_size` is the whole picture.

What cannot be unified: the region is before the filters and the same everywhere; the crop is per item and after the filters. A source placed in two scenes can have two crops, and filters are per source (owner rule, 2026-11-24). So there is no single stored rectangle that is both.

## Decision

One concept, **visible area**: the part of a source's picture an item shows, in full-picture pixels. It has two scopes the user can choose, and one place in the code and the UI for everything about it. Storage does not change.

1. **One geometry type, one resolver.** In `rbs-scene` (`crop.rs`, renamed `area.rs`) a `VisibleArea` is the pure value `region ∩ crop` for a picture size. It offers the insets (what `flatten` hands the compositor), the rectangle `[x, y, w, h]`, the size, and the two scale-keeping steps now spread over `recrop_keeping`, `visible_size` and `place_chrome`. Those functions keep their names and callers; their bodies call `VisibleArea`. `Collection::shown_area(source, canvas)` returns the area of a source for filters. Its rule is defined by `flatten`, so the two cannot drift: it is the insets of the **first layer `flatten` emits for that source on that canvas's program scene** (nested scenes, the global scene, items shown or cued, and z-order are whatever `flatten` does) (a Review-record note: scenes in scenes are not supported today, `NestingUnsupported`, so the nested case is moot; the global scene and the canvas's own layout count), implemented by calling `flatten` for that canvas and taking the first layer of the source (option b: no change to `flatten_into`, which also drops layers with `alpha <= 0` unless `keep_clear`, so an opacity-0 first item is skipped, as it is not drawn). Cost: `refresh_regions` flattens once per canvas and builds a first-layer-per-source map (not once per source), one `Vec` on the control thread; `refresh_regions` runs on collection updates and when entries are created (`studio.rs`), never per frame, and the step measures it on a large collection (a visitor refactor of `flatten_into` would be a render-path change and is not part of this decision). Falls back to the region alone when `flatten` emits no layer for the source (hidden everywhere, not in the program scene), and to the whole picture when there is no region. The Studio-mode preview scene and canvases other than the one asked are not read. Insets are clamped to the picture, so a filter is never lent a rectangle outside it; an empty result is the whole picture's empty-crop case (`None`).
   - **Step 1 keeps today's behaviour exactly.** `refresh_regions` today scans only top-level visible items of the main canvas's program scene (ADR-0202). Step 1 only moves that code behind `shown_area` and the geometry type, with the same tests. Widening it to the `flatten` traversal (nested, global, cued, vertical canvas) is its own change in step 1b, with its own tests (nested, global, hidden first item, cued, vertical) and is called out as a behaviour change; it also fixes a source that sits only in a nested scene and gets its region alone today. The per-source pointer entry stays fed from the main canvas.
   - `SourceRegion::intersect_crop` and `crop_inside` become `pub(crate)` in `rbs-scene` (a public API change inside the crate, listed in the change). "Nothing outside `rbs-scene` merges a region and a crop by hand" is checked by `cargo xtask check-layers` (a text rule for those two names added beside the existing text checks in `xtask`), not by a unit test. Its only caller outside the crate is `rbs-record` `pointer.rs` (`rbs-studio-host` calls neither), so step 1 deletes that merge; both functions live in `model.rs` and stay there as private building blocks of `VisibleArea`.
2. **Same behaviour.** No stored value, no scale rule and no compositor input changes. `flatten` calls `VisibleArea::insets` where it calls `intersect_crop` now: a pre-frame edit of the existing crop field (ADR-0103 decision 3), so no hot-path review is triggered and `Compositor::render` is untouched. The equivalence is exact only after clamping: `SourceRegion::size` clamps insets to the picture, while `intersect_crop` and `crop_inside` do not, and `visible_size` clamps then uses an unclamped `crop_inside`. `VisibleArea` states one rule: stored insets are never rewritten; `insets()` is the unclamped wider-inset merge `flatten` hands the compositor (so the empty-crop skip behaves as before), and `rect()` / `size()` / `area.get`'s `visible` are clamped to the picture, `null` when no pixel is left. A property test generates regions and crops larger than the picture and zero-size pictures, and says `VisibleArea` gives the same insets as the previous inline merge, that `rect()` is `None` exactly when the compositor skips the layer, and that the pointer lend, `flatten` and fit agree. A `flatten` bench or a note in the commit message shows no cost change (`flatten` is not a listed hot path).
3. **One API read and one write**, additive, protocol 1.126 (number from the coordinator):
   - `area.get {item}` answers `{picture_size, region, crop, visible: [x, y, w, h]}` (`region` null when absent; `picture_size` absent before the source ran).
   - `area.set {item, scope: "source" | "scene", insets: [l, t, r, b] | null, preset?, keep_scale?, canvas?, gesture?}` (the single-scope shorthand) and `area.set {item, source_part: {insets | preset}, scene_part: {insets, keep_scale?, canvas?}}` (the **both-scopes form**, one atomic call, used by the window's Apply) are a **thin dispatcher** to the existing host functions, with no logic of its own:
     - `scope: "scene"` calls `item.set_crop` (item, `canvas`, `gesture`, `keep_scale` as there) or, with `preset`, `item.set_shown_region`.
     - `scope: "source"` calls `source.set_region` for the item's source, **re-fitting the named item's box** (a refinement of ADR-0178: today `set_capture_region` takes a source and re-fits the first item of the edited scene, else the global scene; with an `item` the named one moves, and the editor always names one). Without an item context (Source settings opens from a source) the ADR-0178 rule stays. `keep_scale`, `canvas` and `gesture` are refused for this scope (`invalid_params`), as `source.set_region` has none. A `preset` with this scope sets the region to that part of the picture, a new small host function (`region_preset`), reused by the Source settings buttons.
     - `null` clears. Refusals, undo kinds (`EditKind::Region` or `EditKind::Crop`, so history, Reset and Paste groups and the `gesture` rules are unchanged) and locked-item, nested-scene and global-on-vertical answers are those of the method called.
     - **On-air class follows the scope:** `scene` is checked by its item like `item.set_crop`; `source` changes every scene that places the source, so it is classed like `source.set_region` (by target, below). A test per scope asserts the result, undo step, refusals and on-air answer equal the existing method's.
   - `area.get {item, canvas?}` follows `crop_target_on`: a nested-scene item is refused as there and a global source on the vertical canvas is `conflict`. `region` and `crop` are the stored values, unclamped; `visible` is clamped (decision 2) and `null` while `picture_size` is absent; and relative to the whole picture.
   - **Both-scopes form.** The host validates both parts first (every refusal of either method), then writes **region first, then crop**: the crop is applied against the layout after the region's ADR-0178 re-fit and with the new region, so the box result is defined (*This scene* keeps the picture's scale on top of the re-fit). One history step with a new `EditKind::VisibleArea` (a step with only one part keeps its own kind, `Region` or `Crop`). The on-air rule of the stricter part wins. A `preset` is not accepted in `scene_part` of the both-scopes form (it writes the box itself); the window sends insets there, and presets use the single-scope shorthand. The names `source_part` and `scene_part` avoid the id keys `source` and `scene` that on-air targeting reads. A test covers the combined case, the order, one undo and all-or-nothing on a refused part.
   - **Parameter rules.** Exactly one of `insets` (array or `null`) or `preset` is given, else `invalid_params`. The method always names an `item` (the Source settings window calls `source.set_region` through its own path with the ADR-0178 first-item rule). `canvas`, `keep_scale` and `gesture` are scene-scope only, on purpose (a region is shared by every canvas); `area.get {item, canvas?}` takes `canvas` like `item.set_crop` so the vertical panel can read its own crop.
   - **ADR-0189.** `item?` on `source.set_region` is specified in `control-api.md` and `scene-model.md` under the Proposed ADR-0189, while the code has none. Step 2 of this ADR depends on that ADR being accepted and built first, or on the two being reconciled in one change; `area.set scope: "source"` calls that `item?` path. `source.reset` and paste of the `region` group follow the same re-fit rule as the spec says there and are not changed here.
   - **Registration and on-air.** `area.set` is `control` / edit, `area.get` is `read`. `changes_on_air` (`on_air.rs`) classes by method name, so it gets a params-aware branch for `area.set`: it resolves the targets itself instead of reading `Targets::of`'s id keys: `scope: "source"` gets `source.set_region`'s by-target check on the item's source (allowed while that source is not on air), `scope: "scene"` the item check of `item.set_crop`, and the both-scopes form the stricter of the two.
   - The new `EditKind::VisibleArea` needs an arm in every exhaustive match (undo labels in `step_view.rs`, history grouping, Reset and Paste).
   - New methods need rows in `rbs-api` (`methods.rs`, `wire.rs`, `schema.rs`), the `rbs-mcp` catalogue, the on-air tables and `command_path.rs` (ADR-0163); the window sends them as `studio_host::Command::Api`.
   - `source.set_region`, `source.get_region`, `item.set_crop` and `item.set_shown_region` stay and answer as before. Older servers answer `method_not_found` for the two new methods; clients check for 1.126.
   - Stream Deck, MCP and plugins use the same two methods, so a plugin or a script has one call for "show this part" and one for "what is shown".
4. **One editor, in Source settings only** (owner decision 2026-11-28; the owner approved the dark mockup in `/mnt/project-files/visible-area/` the same day and answered that Alt-drag crop stays). A single UI component, `AreaEditor`, in the Source settings Region section is the only place where a visible area is edited: the preview of the running source with the drag frame and eight handles (as today), the four number fields and the presets (Whole picture, Canvas size, Left half, Right half). It has a two-way scope switch, ***Everywhere*** (the source region) and ***This scene*** (the crop of one item).
   - **The window knows its item.** `Command::OpenSourceSettings(SourceId)` gains an optional `item` (`OpenSourceSettings { source, item?, canvas }`; the view and the `Update::SourceSettings` row carry it; `command_path.rs` and the specs get the row, ADR-0163). Properties' "Visible area..." button, a placement's context menu and the preview's Alt-drag pass the item they already have, and the canvas the Properties panel targets (the vertical canvas included: the editor shows a "Vertical canvas" caption for *This scene* and writes with that `canvas`, so cropping a vertical item stays possible, and `area.get`'s `canvas` serves it). The window opened from the Sources list or from Add source with no placement in mind has no item and offers *Everywhere* only; the user then selects a placement to get *This scene*. With an item, the window follows it: if the item is deleted or is no longer a source item while the window is open, the switch drops to *Everywhere* with a one-line note (switching the edited scene does not drop it: the item is found in any scene, as `crop_target_on` does). Pending state is per window (one item, one source); opening the window again from another placement or source while edits are pending asks to apply or discard them first. A source placed several times is edited through the item passed in, never "the first".
   - **Add source** creates its item first (ADR-0103 decision 5, fitted to the region), then opens the window with that item, so both scopes are offered; its Confirm writes the scope the user left selected, default *Everywhere* there.
   - **One apply rule per scope, one visible-area step per Apply** (settings changes the window also applies stay their own `SourceSettings` step, as today; OK is Apply plus close, Cancel drops pending values). Edits stay pending in the window and the Apply button commits them, as the Region section does today. Apply with only one scope changed is one step of that scope's kind (`EditKind::Region` or `EditKind::Crop`). With both scopes changed it sends the both-scopes form of `area.set` (decision 3): one `EditKind::VisibleArea` step, all or nothing, the refusal shown in the window. The window sends it as `Command::Api` (ADR-0163). Switching scope keeps the pending values of both; Cancel and closing drop them. The box rule is per scope, stated in the hint: *Everywhere* keeps the item in place (ADR-0178); *This scene* keeps the picture's scale (`keep_scale`, as Crop does today). `area.set`'s `gesture` and `keep_scale` stay for API clients and for Alt-drag; the batched editor sends neither.
   - **Crop against region.** The effective area is the wider inset per edge, so a *This scene* inset smaller than the region's has no effect. The number fields show the stored values and a field that is inside the region's inset shows "within the source area" beside it; the frame handles for *This scene* clamp to the region's frame, and the outline of the other scope is drawn on the same preview (both are full-picture insets). The frame of the selected scope carries the handles and is drawn above the other.
   - **Alt-drag stays** (owner). It writes *This scene* of the dragged item with its `gesture` steps, as today. An open window reads the live crop of its item from the Sources model by `item-id` (the region values are re-sent with a view update when a region changes elsewhere) and shows an external change to its scope; a pending, un-applied edit of the same scope is kept and the window shows that the stored value changed, and Apply then overwrites it.
   - **Properties.** Unchanged (owner decision 2026-11-30: no "Visible area" row in Properties). Its Crop fields and Show presets stay as they are and keep calling `item.set_crop` and `item.set_shown_region`; the window's *This scene* writes the same crop through `area.set`. The `Crop` and `Region` attribute groups are unchanged. Properties' "Visible area..." button and the group-selection rule that went with it are dropped.
   - **Hint text.** *Everywhere: the same in every scene, and filters such as Pointer zoom follow it. This scene: only this placement; filters follow the first placement drawn in the main canvas's program scene (not the Studio-mode preview, not an item at 0 % opacity).*
   - **No new live feed and no new per-frame cost** (rule 10): the existing Region grab and `CaptureRegionHandle` are reused. The order list's step 2 is blocked until ADR-0189's `item?` re-fit is accepted and built, or this ADR's step 2 carries that change itself. Step 3 reads the `sized_picture` capability through the view, not `is_audio`.
   - **Prerequisite:** the blank snapshot in the Region preview (owner report 2026-11-28: the blue frame is empty, it worked before; a separate thread) is fixed first; this ADR does not touch the grab.
   - **Rule 18:** `AreaEditor` is declared once in the library (`components.slint`), `CaptureRegionHandle` moves there under its existing name, and `CropFields` is removed, so no component name is declared twice; counts should only fall (`check-ui --lower`), and a rise stops and asks the owner.
   Visual change: needs rule 16 screenshots of the built result; the mockup is approved.
5. **Offered by capability.** The editor and both new methods are offered for a source whose type has the capability **`sized_picture`** (it delivers video frames with a size of their own), carried in the source type registry entry beside the other type facts and set by built-in and plugin types alike. Today the host decides with `SourceKind::of(&type_id).is_audio()` (`source_settings.rs`), `DISPLAY_SOURCE_TYPE` for chrome (ADR-0104, unchanged: chrome stays display-only) and the UI's `data.picture`; the first and last are replaced by the capability in step 2, so any non-audio source behaves as now and a plugin type with a picture gets the same section and API. The home is a default `NodeTypes::sized_picture(type_id)` method (false by default, like `live_settings`), answered by `rbs-sources` for its picture types and by plugin types. Step 2 replaces the `SourceKind::of(..).is_audio()` decisions about pictures in `source_settings.rs`, `items.rs`, `attributes.rs`, `api_collection.rs`, `sources.rs`, `api_convert.rs`, `studio_host.rs` and `studio_ui.rs`; the uses in `filters.rs` concern filter domains and are out of scope; a plugin type today is not `is_audio` unless its kind says so, which is what the default keeps. No new match on built-in types (rule 19).
6. **One word.** The glossary gets **Visible area** (the part of the picture an item shows) with the scopes **Everywhere** and **This scene**. "Capture region" and "Crop" stay as the names of the stored values and of the two attribute groups (Reset and Paste), and as the API's field names.
7. **Migration.** None. Region and crop stay where they are, so the scene file format number does not change and older builds open newer files as before. An OBS import still maps its crop to the item crop.

## Consequences

- Cropping is one section; a later feature asks `shown_area` or `area.get` once. Pointer zoom's "first visible item" rule moves into one function with one test and is documented in `scene-model.md`.
- The two stored values stay, so the filter rule stays explicit and honest: filters see the whole picture; features that follow the visible part use `shown_area`. The hint in decision 4 states it, which is what confused the owner.
- Implementation order (separate changes): 0. the Region preview snapshot fix (separate thread); 1. `VisibleArea` and `shown_area` with today's behaviour, consumers switched, tests; 1b. `shown_area` widened to `flatten`'s traversal, with its tests; 2. `area.get` and `area.set` with the spec; 3. `AreaEditor` after the owner approves mockups; 4. glossary and `ui-design-system` entries.
- `rbs-scene` gains no dependency. `check-ui` counts: the new component replaces `CropFields` and the Region section's body, so counts should only fall (`--lower`); a rise stops and asks the owner (rule 18).
- Tests: a property test for decision 2; `area.set` per scope against `source.set_region` and `item.set_crop` (same result, same undo step, same refusals); a host test that a pointer filter lends `shown_area` after each of the two scopes changes; an `AreaEditor` conformance test through the UI model for both scopes.

## Alternatives considered

- **A. Share only the geometry and the API, keep two editors.** Safest and cheapest, and decisions 1 to 3 are exactly this. It does not answer the owner's request for one section, so it is the first step and not the whole decision.
- **B. Everything in decision 1 to 7 (chosen).**
- **C. One stored area per item, with the source's value as a default the item may replace.** Cleanest model, but it needs a scene format bump and a migration, changes what an item can do (an item could then widen the source's region, today it can only narrow), and still leaves filters without one answer when a source is placed twice. Not worth the risk for the same user-visible result as B.
- **D. Drop the item crop and keep only the source region.** Per-scene crops (two scenes showing different parts of one monitor, OBS-imported crops) would be lost or need a second capture of the source. Rejected.
- **E. Drop the source region and let filters read the item crop.** Filters are per source and a source may have several items with different crops; "the" crop is undefined. Rejected.
- **F. Capture the region in the adapters (ADR-0058 decision 8).** Saves bandwidth and would make filters see only the region, but needs three adapter changes and does not remove the per-item crop. Still deferred; it would sit behind `VisibleArea` without changing this decision.

## Review

Reviewer: independent AI session (given only the ADR, specs and code)
Date: 2026-11-28
Verdict: changes requested (round 1); the direction (one resolver, both stored values kept, one editor) confirmed, `flatten`'s merge, the no-format-change and no-hot-path claims and layering confirmed
Concerns:
1. Blocking: `shown_area` is not what `refresh_regions` does (top-level only; `flatten` walks nested scenes, global, cued, vertical) -> defined as the first layer `flatten` emits, step 1 keeps today's behaviour, step 1b widens it with tests.
2. Blocking: `area.set` source scope is not exactly `source.set_region` (which item moves, canvas, gesture, keep_scale, on-air class) -> parameter rules, thin dispatcher, which item re-fits, on-air class per scope, equality tests.
3. Blocking: `item.set_shown_region` is a third writer -> in the table, kept, and `preset` in `area.set` with a `region_preset` for the source scope.
4. Blocking: rule 19, no capability named -> `sized_picture` in the type registry replacing `is_audio` and `data.picture` checks.
5. Nit: clamped versus unclamped equivalence -> `insets()` unclamped, `rect()` and `visible` clamped, property test with oversize and zero pictures.
6. Nit: UI work under-stated, blank preview prerequisite, two interaction models, rule 18 declaration site -> written into decision 4 and the order.
7. Nit: `intersect_crop`/`crop_inside` `pub(crate)`, rule enforced in `check-layers` -> done.
8. Nit: catalogue rows (`methods.rs`, `wire.rs`, `schema.rs`, `rbs-mcp`, on-air tables, `command_path.rs`) -> listed.
9. Nit: `area.get` for nested and global-on-vertical items, stored versus clamped values -> written.
10. Nit: stale doc comment on `set_capture_region` (says Cover) -> fixed when step 2 touches it.
11. Nit: decisions 1-3 said "same behaviour" while widening `shown_area` -> split into step 1 and 1b.

Reviewer: independent AI session (fresh, round 2)
Date: 2026-11-28
Verdict: changes requested (round 2); round-1 resolutions found in the text, facts re-checked against code
Concerns:
1. Blocking: on-air class is not a table row (`on_air.rs` classes by name) -> params-aware branch, registration, per-scope test.
2. Blocking: `shown_area` as an iterator over `flatten` does not match the recursive `flatten_into` -> option (b), call `flatten` and take the first layer, cost stated, alpha 0 caveat.
3. Blocking: capability home unnamed -> `NodeTypes::sized_picture`, all `is_audio` sites listed.
4. Blocking: overlap with Proposed ADR-0189 (`source.set_region {item?}`) -> cited, dependency stated.
5. Nit: `area.set` parameter combinations, `canvas`, no item -> written.
6. Nit: Properties preview pixels and P13 -> written; prerequisite thread to be linked when step 3 is planned.
7. Nit: `check-layers` module and forced callers -> written.
8. Nit: review state -> a round 3 on this revision is needed before the owner is asked to accept.

Reviewer: independent AI session (fresh, round 3)
Date: 2026-11-28
Verdict: changes requested (round 3); decisions 1-3 and 5-7 and the round 1-2 resolutions confirmed against the code; decision 4 (editor only in Source settings) was not implementable as written
Concerns:
1. Blocking: the window had no item -> `OpenSourceSettings` gains `item?`, behaviour for zero, several and vanished items.
2. Blocking: apply and undo model of the *This scene* scope -> pending edits, one step per Apply, both scopes all or nothing, box rule per scope, Cancel.
3. Blocking: Add source -> its item exists, so both scopes are offered.
4. Blocking: crop wider than the region, handles, outline -> stated.
5. Blocking: group Properties and the Crop attribute group -> kept as API and menus, row disabled for groups, loss flagged.
6. Blocking: round 3 record and the Alt-drag answer -> this entry; owner: Alt-drag stays.
7-10. Nits (live updates of Alt-drag, hint wording for the main canvas's program scene, Studio-mode preview, capability read through the view) -> written.

Owner approval of the UI (mockup, one editor in Source settings only, no Properties preview, Alt-drag stays): Salih, 2026-11-28. The ADR stays Proposed until a round-4 check of these resolutions is recorded and the owner accepts it.

Reviewer: independent AI session (fresh, round 4)
Date: 2026-11-28
Verdict: changes requested (round 4); decisions 1-3 and 5-7 confirmed against `source_settings.rs`, `items.rs`, `command.rs`, `edit_history.rs`, `on_air.rs`, `studio.slint`; no layering, hot-path or format problem
Concerns:
1. Blocking: one history step for both scopes had no wire path or `EditKind` -> both-scopes form of `area.set`, `EditKind::VisibleArea`, all or nothing, `Command::Api`.
2. Blocking: order and box maths for both scopes -> region first, then crop against the re-fitted layout; test.
3. Blocking: *This scene* had no canvas -> `OpenSourceSettings` carries `canvas`, vertical caption, written with it.
4-10. Nits: "one step" wording and OK, group crop "loss" reworded (none existed), re-open with pending edits, the item-moved drop rule limited to deleted items, live update source (Sources model by `item-id`), ADR-0189 dependency in the order, `check-ui` counts to be checked before the owner step -> written.



Reviewer: independent AI session (fresh, round 5)
Date: 2026-11-28
Verdict: changes requested (round 5), approve once the one blocking item is in the text; rounds 1-4 resolutions confirmed applied; no layering, hot-path or format problem
Concerns:
1. Blocking: the on-air rule for `area.set` source scope contradicted itself and `source.set_region` (by target, not always refused), and the both-scopes keys collided with `Targets::of` -> by-target resolution in the `area.set` branch, stricter part wins, keys renamed `source_part` and `scene_part`.
2-8. Nits: one flatten per canvas, the `pub(crate)` caller sentence, the `is_audio` site list, pending state per window, `area.get` signature and `visible` null, no `preset` in `scene_part`, `EditKind::VisibleArea` match arms -> written.

Round 5 resolutions are in the text.

Owner acceptance: Salih, 2026-11-28 ("kabul ediyorum"), after the round-5 resolutions.

Protocol number (author, 2026-11-29): the coordinator first reserved 1.122; by the time step 2 merged, main was at 1.125, so the methods are protocol 1.126. Nothing else changed.

Owner scope change, 2026-11-30 (Salih): the Properties row "Visible area" is cancelled; only Source settings gets the editor. Decision 4's Properties bullet is rewritten in place (a UI detail not yet built, decision unchanged otherwise). Step 3 therefore adds the scope switch to the Source settings window and leaves Properties as it is.
