# ADR-0189: Address source placements independently

- Status: Accepted
- Date: 2026-12-18
- Deciders: Salih (owner)

## Context

A source can be placed more than once in one scene (Add existing source into
the scene that already has it, `item.add`, Duplicate scene with shared sources).
The scene model already separates the shared `Source` (settings, audio,
filters, region, chrome) from each placement, a `SceneItem` with its own
`ItemId` and layout ([scene-model spec](../specs/scene-model.md)). The Sources
panel already shows one row per placement (`SourceRow` carries `item`).

The window does not use that. Its selection is the source id
(`Sources.selected-source` in `ui/base/sources.slint`, `StudioUi::selected`),
the picture panel's `Placed.id` is the source id, and every placement edit
finds its item with `StudioUi::row_item(source)`, the first row of that source.
So with two placements of one source in a scene:

- clicking either row or picture selects and highlights both;
- Position and size, Crop, Rotation, Opacity, Shape and border, Scroll, Timed
  show, Lock, Remove from scene and layer order edit the first placement, even
  when the user picked the second;
- a drag on the second picture moves the first.

The control API has the same gap where a request names a source but changes a
placement: `item.set_box {source}`, `look.apply {source}` (its style),
`source.duplicate`, `source.copy_attributes` and `source.reset` (their item
groups) and `source.fit_chrome` resolve the item with `Host::item_of`, the
first item of the source in the edited scene, else its global item.
`item.move {item, direction}` turns the item into its source and moves that
source's first item. Every other placement edit (`item.set_style`,
`item.set_crop`, `item.set_rotation`, `item.set_opacity`, `area.set`, ...)
already names the item.

The 2026-11-25 version of this ADR covered every source-addressed method, a
paste opt-in for region re-aspecting and a `global.add` refusal, and its
protocol numbers are long taken (main speaks 1.155). The need check of
2026-12-18 (rule 21) gave **build smaller**, and the owner approved that scope
on 2026-12-18: the window carries the item id so each placement edits itself;
`item?` goes only on the methods the window uses; no paste opt-in.

## Decision

1. **What belongs to a placement.** Position and size, crop, rotation and
   flips, opacity, style (shape, border, shadow), scroll, timed show and show
   style, visibility, lock, layer order and group membership are the item's:
   an edit from the window changes only the selected placement. Settings,
   audio (volume, mute, sync, sends, monitoring), filters, region, display
   chrome, name, activity, glide, text and colour fill are the source's and
   stay shared by every placement, as today. This restates the scene model; no
   model type, document field or scene format changes.

2. **The window selects placements.** The window's selection key must be the
   item id, not the source id: the Sources rows (`SourceData` already has
   `item-id`), the picture panel's hit test and marks (`Placed`),
   multi-selection, the group target anchor, Properties, context menus, the
   command palette's selected-source commands, keyboard nudges, the Remove
   from scene confirmation, Show properties from any window, and the "select
   what was just added" step (so Add existing source into the same scene
   selects the new placement). A repeated placement is selected and
   highlighted on its own. A call that edits the source (settings, filters,
   audio, region, chrome, rename, delete) takes the source id from the
   selected item's row; a call that edits the placement names that item.
   `StudioUi::row_item` (first row of a source) must not be used to resolve a
   selection. Two window-only `studio_host::Command`s that today resolve the
   first placement carry the selected item too: `ApplyLook` (sent on as
   `look.apply {item}`) and `OpenAttributes` (its `AttributesView` is built
   for that item and the Reset source dialog sends `source.reset {item}`).
   They keep their `command_path.rs` classes; no command variant is added.
   The Source settings window keeps the item and the canvas it was opened
   for. Both are held in the app (`StudioUi`) when the window opens;
   `Command::OpenSourceSettings` and the host's source settings view stay
   keyed by source. That item's crop on that canvas fills the crop fields,
   and every write of the window names them, whatever is selected meanwhile:
   a region write, a manual region (including a Crop to window choice) or a
   clear (`insets: null`), is `area.set {item, source_part, scene_part}` with
   the window's crop as `scene_part`, one undo step, so only that item's box
   is re-fitted (on its main-canvas layout, as `area.set` does today); a
   crop write without a region write sends `item.set_crop` for the kept item
   and canvas (its own path, not Properties' `set-source-crop`, which
   follows the selection). Display chrome writes stay source-wide
   (`source.set_chrome`) and move no box; for a display source, turning
   chrome off already clears a manual region, so the region clear that
   follows changes nothing and re-fits no box. The "Show it and take a
   picture" button keeps the kept item and canvas. An opener
   that names only a source (`Run::OpenSourceSettings` from the menu, the
   command palette or a control surface, and Help on a source problem) uses
   the selected item if it places that source, else the source's first item
   in the edited scene, else no item. When a row refresh no longer has the
   kept item (it was removed while the window is open), the window's data
   drops it. Without an item the window shows no crop fields and Apply
   writes only the region with `source.set_region`, which, as today,
   re-fits the source's first item in the edited scene (ADR-0178).

3. **Optional `item` on six requests (protocol 1.165).** These requests gain
   an optional `item` (the item's numeric id). Every other field and every
   answer stays as it is.

   | Method | Request at 1.165 |
   | --- | --- |
   | `item.set_box` | `{source, item?, position, size, gesture?, seq?, canvas?}` |
   | `look.apply` | `{source, look, item?}` |
   | `source.duplicate` | `{source, item?, scene?}` |
   | `source.copy_attributes` | `{source, item?, scene?, canvas?}` |
   | `source.reset` | `{source, item?, scene?, canvas?, groups?}` |
   | `source.fit_chrome` | `{source, item?}` |

   `source.fit_chrome` gets its own request type with unknown fields refused;
   `SourceRef`, which six other methods share, does not change.
   `source.duplicate` keeps sharing `SourceInScene` and keeps ignoring its
   `canvas`.

   With `item`, the placement part of the request acts on exactly that item:
   the box (`item.set_box`, on `canvas`), the look's style (`look.apply`; its
   filters still go to the shared source), the item groups read or written
   (`source.copy_attributes`, `source.reset`; source groups still act on the
   source), the place of the new item (`source.duplicate`: directly above the
   named item, as today above the resolved one), and the fitted box
   (`source.fit_chrome`).

   Which item is valid: it must place `source`. When `scene` is given it must
   be in that scene; when `scene` is absent (always, for the three methods
   that have no `scene`) it must be in the edited scene (the preview scene in
   studio mode, else the program scene) or the studio canvas's global scene,
   the two places `Host::item_of` searches today. For `item.set_box` with
   `canvas: "vertical"`, today's refusals stay: no vertical canvas is
   `not_found`, a vertical canvas that shows another scene or a global item is
   `conflict`. There is never a fallback to another placement. Without
   `item`, each method resolves its item exactly as today (`Host::item_of`).

   **Error order** for a request with `item`: unknown field `invalid_params`
   (decoding); then the on-air check (`not_permitted`), as for every edit
   today; then an unknown source or item `not_found`; then a source/item
   mismatch, an item outside the allowed scenes or a `scene` given for a
   global source `invalid_params`; then the method's existing refusals
   (`conflict`, `failed`, ...). A refusal changes nothing.

   The window's region edits already name the item: Source settings' Apply
   sends `area.set {item, source_part, ...}` for a region set or clear, which
   re-fits only that item's box (ADR-0178, ADR-0204). Only a region write
   while the window has no item (decision 2) stays `source.set_region`, which
   re-fits the source's first item in the edited scene, as today. `source.set_region`, `source.paste_attributes`,
   `item.fit_text_box` and `item.set_filled` do not change.

4. **`item.move` moves the named item.** `item.move {item, direction}` must
   move that item within its own scene, using its own index there; it must
   not resolve the item's source and move its first placement in the edited
   scene. The request shape does not change. For a remote client that names
   an item in a scene other than the edited one, this is a behaviour change
   (today the edited scene's placement moves); the 1.165 note says so.

5. **Checks, undo and cost stay as they are.** The on-air classes do not
   change: `item.set_box`, `source.duplicate` and `source.fit_chrome` are
   checked by target, and their target ids already include `item`, so a
   request with `item` is checked against both the source and that item;
   `look.apply` and `source.reset` stay refused while any output runs without
   the permission; `source.copy_attributes` stays off-air (clipboard only).
   Undo steps, gestures, `seq` answers and lock rules are unchanged (an item
   lock still only stops the picture panel's pointer, ADR-0059). All of this
   runs on the control thread at edit time; nothing is added to a render or
   audio path, and nothing runs while no edit is made (rule 10).

6. **Older peers.** A server before 1.165 refuses `item` with
   `invalid_params` on five of the methods (their request types refuse
   unknown fields) but ignores it on `source.fit_chrome`. So a remote client
   sends `item` only after `session.hello` reports protocol 1.165 or later.
   The window and the host always ship together. A client that omits `item`
   behaves as before.

7. **Out of scope.** No paste opt-in: `source.paste_attributes` keeps its
   `items` list and does not re-fit boxes when it pastes the region group.
   No change to `global.add`: for a source with two placements in one scene it
   keeps doing what the items spec says, the global item takes the layout of
   the source's first item in the program scene (the preview scene in studio
   mode) and every placement in the canvas's scenes is removed; the explicit
   refusal the owner approved on 2026-11-25 can come back as its own change.
   No per-placement settings, filters or audio.

## Consequences

- A second placement of a source can be moved, cropped, styled, faded,
  rotated, locked, hidden, reordered, reset, given a look and removed on its
  own, from the window and from remote clients.
- The window change is wide but mechanical. Paths to change: `ui/base/sources.slint`
  (`selected-source`), `ui/studio.slint` (row selection, group and global
  section visibility, Properties), `ui/app_menu.slint` (palette commands),
  `studio_ui.rs` (selection, added-source selection, `apply_look`),
  `studio_ui/item_calls.rs`, `source_calls.rs`, `crop_calls.rs`,
  `attributes.rs`, `multi_select.rs`, `properties_target.rs`,
  `studio_ui/updates.rs` (`source_settings_changed` reads the kept item and
  canvas on every view, also a re-sent one), `tool_windows.rs`,
  `ui/source_settings.slint` and `ui/base/sources.slint`'s
  `open-source-settings` and `set-source-area` callbacks,
  `set-source-crop` (Source settings' own crop path),
  `studio_calls/source_settings.rs`, `problem_ui.rs`, `menu_bar/dispatch.rs`, `studio_calls/items.rs`
  and the other `studio_calls` taking a source `id`,
  `preview_edit.rs`, `main.rs` (Show properties in every window, and the `Run::OpenSourceSettings`
  arm that sets the selection to a source id),
  `menu_bar.rs` (`Run::OpenSourceSettings`, `Run::OpenAttributes`), and in the host
  `studio_host/command.rs` (`ApplyLook`, `OpenAttributes`),
  `attributes.rs`, `items.rs`,
  `outputs.rs`, `sources.rs` (`move_source`) and `control_api/api_item*.rs`.
- Specs to update in the build change: `control-api/items.md` and
  `control-api/sources.md` (the six request shapes, the 1.165 note,
  `item.move`), `scene-model.md` and `ui-design-system.md` (the "Proposed
  placement" sections become the built behaviour). The control API schema
  snapshot changes.
- Tests: host tests with two placements of one source in one scene for each
  of the six methods (with `item`, without `item`, mismatched source/item,
  item in a scene that is not edited, unknown item, vertical canvas,
  `source.fit_chrome` refusing an unknown field); `item.move` of the second
  placement and of an item in a non-edited scene; Reset source dialog and
  Source settings Apply (region plus crop, and crop only) for the second
  placement, with the selection moved elsewhere and with the canvas switched
  after opening, and after its kept item is removed (crop fields hidden,
  region-only Apply); an
  unknown item with `scene` on a global source answering `not_found`; and `rbs-app` tests that
  selecting the second row or picture and editing Position, Crop and Opacity
  changes only that item, and that Add existing source into the same scene
  selects the new placement.
- UI: no new token, component or layout. The visible change is that only the
  picked placement is highlighted. It is a change to existing UI behaviour, so
  dark screenshots of two placements of one source, one selected, go to the
  owner before merge (rule 16).
- ADR-0204 step 2's dependency on this ADR is met by `area.set {item}`.

## Alternatives considered

- **Keep source-id selection.** Rejected: repeated placements cannot be told
  apart and the wrong one is edited.
- **`item?` on every source-addressed method (the 2026-11-25 version).**
  Rejected by the need check: only six methods change a placement from the
  window; the rest are source-wide by meaning.
- **Make `source` optional when `item` is given.** Rejected: keeps one shape
  for old and new clients and lets the server catch a stale pair.
- **Per-placement settings or filters.** Rejected by the owner: settings,
  audio and filters stay shared.

## Review

The 2026-11-25 version had one independent review round (legacy
`Host::item_of` resolution and the ADR-0065 references clarified) and left
region paste open. This 2026-12-18 rewrite replaces it after the need check.

- Independent AI session, 2026-12-18, round 1: changes requested. Blocking:
  (1) `source.fit_chrome` uses `SourceRef`, which is shared and does not refuse
  unknown fields, so old servers ignore `item`; resolved with its own request
  type and a corrected decision 6. (2) Which item is valid without `scene` was
  undefined; resolved: edited scene or the canvas's global scene, vertical
  canvas refusals kept. (3) The window-only `ApplyLook`, `OpenAttributes`
  (Reset dialog) commands still resolved the first placement; resolved in
  decision 2. Non-blocking, all taken: on-air classes stated per method and an
  error order added; region wording fixed (`source_part` form) and the
  region path carries the item; `item.move` uses the item's own
  index and its remote behaviour change is noted; the window file list
  completed (palette, Show properties, added-source selection); `global.add`
  behaviour written down and `source.duplicate`'s ignored `canvas` stated.
- Independent AI session, 2026-12-18, round 2: changes requested. Blocking:
  `ListWindowAreas` only lists windows and writes nothing; the real gap is
  the Source settings window taking its crop fields and Apply's item from the
  source's first row. Resolved: decision 2 now has that window keep the item
  it was opened for; `ListWindowAreas` dropped. Non-blocking, all taken:
  "a server before 1.165" wording, `scene` named in the without-`item` rule,
  the error-order reorder named in Tests, `Run::OpenAttributes` listed.
- Independent AI session, 2026-12-18, round 3: changes requested. Blocking:
  where the Source settings window keeps its item was not said; resolved:
  held in `StudioUi` at open, host command and view stay keyed by source,
  missing files listed. Non-blocking, all taken: rule for openers that name
  only a source, behaviour when the kept item is removed, fallback wording,
  canvas taken from the kept item.
- Independent AI session, 2026-12-18, round 4: changes requested. Blocking:
  a crop-only Apply in Source settings goes through `set-source-crop` and
  `row_item`, not covered; resolved: every write of the window names its kept
  item and canvas, crop-only Apply sends `item.set_crop` on its own path.
  Non-blocking, all taken: the real source-only openers named
  (`Run::OpenSourceSettings`, Help on a problem; "Show it and take a picture"
  keeps the item), the row refresh drops a removed item, the window keeps
  its canvas too.
- Independent AI session, 2026-12-18, round 5: changes requested. Blocking:
  the window's region clear and chrome writes do not go through `area.set`;
  resolved: they stay source-wide and re-fit no box, only a manual region is
  `area.set`. Non-blocking, all taken: every other crop write of the window
  is `item.set_crop` for the kept item; `main.rs`'s menu opener and
  `source_settings_changed` named.
- Independent AI session, 2026-12-18, round 6: changes requested. Blocking:
  `source.set_region` does re-fit a box (the edited scene's first item,
  `fit_item_to_visible(id, None)`), so the round 5 claim was wrong and a
  region clear would still move the first placement; resolved: every region
  write of the window with a kept item, set or clear, is `area.set {item}`;
  `source.set_region` only without an item, re-fitting as today. Spec
  wording aligned.
- Independent AI session, 2026-12-18, round 7: **approve**. The round 6
  change matches the code (`area.set` with `insets: null` clears and re-fits
  only the named item; `source.set_region` re-fits the edited scene's first
  item). Non-blocking notes taken: a display source's clear re-fits nothing;
  a region write with the crop is one `area.set` both-parts step; the re-fit
  uses the item's main-canvas layout; wording of the Show button line.
- Owner (Salih), 2026-12-18: **accepted** (decision card, "Kabul, kodlamaya başla").
