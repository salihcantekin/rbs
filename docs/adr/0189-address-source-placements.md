# ADR-0189: Address source placements independently

- Status: Proposed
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
   item id, not the source id: the Sources rows, the picture panel's hit test
   and marks (`Placed`), multi-selection, the group target anchor, Properties,
   context menus, keyboard nudges and the Remove from scene confirmation all
   carry the item id. A repeated placement is selected and highlighted on its
   own. A call that edits the source (settings, filters, audio, region,
   chrome, rename, delete) takes the source id from the selected item's row.
   A call that edits the placement names that item. `StudioUi::row_item`
   (first row of a source) must not be used for a selection; it may remain
   only where a source id comes from outside the selection, such as an Add
   source that selects its new item.

3. **Optional `item` on six requests (protocol 1.160).** These requests gain
   an optional `item` (the item's numeric id). Every other field and every
   answer stays as it is.

   | Method | Request at 1.160 |
   | --- | --- |
   | `item.set_box` | `{source, item?, position, size, gesture?, seq?, canvas?}` |
   | `look.apply` | `{source, look, item?}` |
   | `source.duplicate` | `{source, item?, scene?}` |
   | `source.copy_attributes` | `{source, item?, scene?, canvas?}` |
   | `source.reset` | `{source, item?, scene?, canvas?, groups?}` |
   | `source.fit_chrome` | `{source, item?}` |

   With `item`, the placement part of the request acts on exactly that item:
   the box (`item.set_box`, on `canvas`), the look's style (`look.apply`; its
   filters still go to the shared source), the item groups read or written
   (`source.copy_attributes`, `source.reset`; source groups still act on the
   source), the place of the new item (`source.duplicate`: directly above the
   named item, as today above the resolved one), and the fitted box
   (`source.fit_chrome`). An unknown `item` is `not_found`. An item that does
   not place `source`, or that is not in `scene` when `scene` is given, is
   `invalid_params`. A refusal changes nothing; there is never a fallback to
   another placement. Without `item`, each method resolves its item exactly as
   today (`Host::item_of`). A global source's item is named by its id with
   `scene` absent, as today.

   The window does not need `item?` on `source.set_region`: it sends a region
   change as `area.set {item, scope: "source", ...}`, which already names the
   item whose box keeps its place and takes the visible aspect (ADR-0178,
   ADR-0204). Other placements of the source keep their boxes.
   `source.set_region`, `source.paste_attributes`, `item.fit_text_box` and
   `item.set_filled` do not change.

4. **`item.move` moves the named item.** `item.move {item, direction}` must
   move that item within its scene; it must not resolve the item's source and
   move its first placement. The request shape does not change.

5. **Checks, undo and cost stay as they are.** On-air checks already read the
   `source` and `item` ids of a request; a request with `item` is checked
   against both. Undo steps, gestures, `seq` answers and lock rules are
   unchanged (an item lock still only stops the picture panel's pointer,
   ADR-0059). All of this runs on the control thread at edit time; nothing is
   added to a render or audio path, and nothing runs while no edit is made
   (rule 10).

6. **Older peers.** A 1.159 server refuses the unknown `item` field with
   `invalid_params` (`deny_unknown_fields`), so a new client never edits the
   wrong placement by accident; the window and the host always ship together.
   A client that omits `item` behaves as before.

7. **Out of scope.** No paste opt-in (`source.paste_attributes` keeps its
   `items` list and does not re-aspect boxes when it pastes the region group).
   No change to `global.add`: making a source global that has two placements
   in one scene keeps today's behaviour, and the explicit refusal the owner
   approved on 2026-11-25 can come back as its own change if it is needed. No
   per-placement settings, filters or audio.

## Consequences

- A second placement of a source can be moved, cropped, styled, faded,
  rotated, locked, hidden, reordered and removed on its own, from the window
  and from remote clients.
- The window change is wide but mechanical: the selection key moves from
  source id to item id in `studio.slint`, `base/sources.slint`, `studio_ui`,
  `preview_edit`, `multi_select` and `properties_target`. Source calls look up
  the row's source instead.
- Specs to update in the build change: `control-api/items.md` and
  `control-api/sources.md` (the six request shapes, protocol 1.160 note,
  `item.move`), `scene-model.md` and `ui-design-system.md` (the "Proposed
  placement-address" sections are replaced by the decisions above). The
  control API schema snapshot changes.
- Tests: host tests with two placements of one source in one scene for each
  of the six methods (with `item`, without `item`, mismatched source/item,
  item in another scene, unknown item), `item.move` of the second placement,
  and an `rbs-app` test that selecting the second row or picture and editing
  Position, Crop and Opacity changes only that item.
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
region paste open. This 2026-12-18 rewrite replaces it after the need check;
it needs a new independent review and the owner's acceptance.
