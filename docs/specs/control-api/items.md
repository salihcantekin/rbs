# Control API: Items, groups and looks

Part of the [control API spec](../control-api.md): `item.*`, `area.*`, `group.*`, `global.*` and `look.*`: where a source sits on a canvas and how it looks there. The wire protocol, scopes, errors and versioning are in the main file; what is built is in [Implementation status](../control-api/implementation-status.md).

## Methods

| Method | Scope | Purpose |
| --- | --- | --- |
| `item.set_style {item, style}` | `control` | Shape, border and shadow of a source item (protocol 1.3, ADR-0053) |
| `item.set_crop {item, crop, keep_scale?}` | `control` | Source pixels cut from each edge of a source item's picture (protocol 1.5, ADR-0058) |
| `item.set_shown_region {item, region, canvas?}` | `control` | Crop and box of a source item so a part of its picture fills as much of the canvas as fits: `region` is `full`, `canvas_centred`, `left_half` or `right_half` (protocol 1.100, ADR-0058 Show buttons). One undo step. A source whose picture the studio has not seen is `conflict` |
| `area.get {item, canvas?}` | `read` | The visible area of a source item: `{item, picture_size, region, crop, visible}`. `region` and `crop` are the stored `[left, top, right, bottom]` (region `null` when absent); `visible` is `[x, y, w, h]` of the part of the whole picture they leave, clamped to it, `null` while `picture_size` is `null` or no pixel is left (protocol 1.126, ADR-0204). Refusals as `item.set_crop`'s |
| `area.set {item, ...}` | `control` | One write over the source region and the item crop (protocol 1.126, ADR-0204): the shorthand `{item, scope: "source" or "scene", insets: [l, t, r, b] or null, keep_scale?, canvas?, gesture?}` or `{item, scope, preset}` (`preset` as `item.set_shown_region`'s `region`), or the both-scopes form `{item, source_part: {insets, preset or zoom}, scene_part: {insets}, canvas?}`. Since 1.145 (ADR-0242) the shorthand can also be `{item, scope, zoom: {factor, centre: [x, y]}}` |
| `item.fit_text_box {item, canvas?}` | `control` | Fit a text source's box to its text (protocol 1.100, ADR-0129). Every item that places the source keeps its centre and its scale. One undo step. Another kind is `invalid_params` |
| `item.set_filled {item, on, canvas?}` | `control` | Whether a colour source draws its fill (protocol 1.100). The fill is the source's setting, shared by every scene that places it. Off adds a border to this item's style on `canvas` when it has none. One undo step. Another kind is `invalid_params` |
| `item.flip {item, axis}`, `item.rotate {item, degrees}`, `item.fit {item, mode}`, `item.align {item, axis?}`, `item.reset_transform {item}` | `control` | Transform commands on the item's layout on the studio's canvas, one undo step each (protocol 1.18, ADR-0084). `axis` is `horizontal` or `vertical` for a flip (mirrored as seen on the canvas, whatever the rotation; the layout is kept in the normal form: height not negative, rotation in `0..360`) and `both`, `horizontal` or `vertical` for `align` (default `both`); `degrees` is a non-zero multiple of 90 from -360 to 360 (clockwise); `mode` is `fit`, `fill` or `stretch` and needs the picture size (`invalid_params` before the source has shown a picture, like `item.reset_transform`, which resets a Library shape or plain frame to its stored `box_width` x `box_height` without one, scene-sources spec). A locked item is refused with `conflict`, an unknown item with `not_found`. A 1.17 server answers `method_not_found` |
| `item.set_rotation {item, degrees, canvas?, gesture?}` | `control` | The item's clockwise rotation about its box's centre (protocol 1.100, ADR-0166). `degrees` is a number from -360 to 360 inclusive, else `invalid_params`; it is stored wrapped into `0..360`, and 0 resets the rotation. The box, flips and crop stay. One undo step, or part of `gesture`'s, as for the other transform methods. A locked item is `conflict`, an unknown item `not_found`; an angle equal to the stored one after the wrap answers `{}` |
| `item.set_opacity {item, opacity, canvas?, gesture?}` | `control` | How opaque the item is drawn on the canvas (protocol 1.155): the layout's `opacity`, which `source.list` already shows. `opacity` is a number from 0 (not seen) to 1 (fully opaque) inclusive, else `invalid_params`. The box, crop, rotation, style and scroll stay. One undo step, or part of `gesture`'s. A locked item may change (the lock is for the pointer, ADR-0059). An unknown item is `not_found`, a global source on the vertical canvas `conflict`; a value equal to the stored one answers `{}` |
| `item.align_items {items, edge, to?, canvas?, gesture?}`, `item.distribute {items, axis, canvas?, gesture?}` | `control` | Several items at once (protocol 1.106, ADR-0182), see Protocol 1.106 |
| `item.add {source}` | `control` | Place an existing source in the program scene again (protocol 1.6) |
| `item.set_visible {item, visible}`, `item.set_locked {item, locked}` | `control` | Show or hide, lock or unlock an item (protocol 1.6) |
| `item.set_show_for {item, show_for_ms}` | `control` | How long Show draws a hidden item, `1..=600000` ms, or `null` to clear. One undo step (ADR-0105). No protocol minor. `invalid_params` outside that range |
| `item.show {item}` | `control` | Live cue: draw a hidden item until now + `show_for_ms`. Does not change `visible`, does not push undo, and is not restored by undo. Does nothing when the item is visible or has no duration. While the cue runs, a second Show ends it early with the item's Disappear (ADR-0252 decision 13). Session only: a reload has no cue until Show is pressed again (ADR-0105). No protocol minor |
| `item.set_show_style {item, show_style}` | `control` | How the item appears and disappears for timed show and the eye, or `null` to cut (protocol 1.151, ADR-0252); see Protocol 1.151 |
| `item.set_scroll {item, scroll, canvas?}` | `control` | Sets the saved scroll of a source item's layout on `canvas` (`"main"` default, `"vertical"`, the canvas rule of the other item edits), or clears it with `scroll: null`. One undo step, `source.changed` (protocol 1.94, ADR-0150). `scroll` is `{speed, direction?, gap?, repeat?, start?, fade?, ramp_ms?}`: `speed` 1 to 4000 units per second, `direction` `"left"` (default), `"right"`, `"up"`, `"down"`, `gap` 0 to 16384 (0), `repeat` `"loop"` (default) or `"once"`, `start` `"inside"` (default) or `"outside"`, `fade` 0 to 2048 (0), `ramp_ms` 0 to 5000 (300), `on_return` `"restart"` (default) or `"continue"` (protocol 1.99, ADR-0152 decision 6: the run goes on while the item's source stays placed, so shown again it is where it would be); units are the item's box units. `not_found` for an unknown item; `invalid_params` for a value out of range, unknown keys or a nested-scene item; `conflict` by the canvas rules |
| `item.scroll_pause {item, canvas?}`, `item.scroll_resume {item, canvas?}`, `item.scroll_restart {item, canvas?}`, `item.scroll_speed {item, speed, canvas?}` | `control` | Live, not saved, not undoable (protocol 1.94, ADR-0150 decision 11). They act on the item's scroll run on that canvas, easing over the scroll's `ramp_ms`: pause eases to a stop, resume back to the run's speed, restart starts again from the start at the saved speed, `scroll_speed` eases to `speed` (1 to 4000, the saved speed's units; 0 is `invalid_params`, pause is the call for it) and lasts as long as the run (until a scroll edit, a restart or the run's end; a speed set while paused waits for the resume). A run is shared by every item of the same source with the same scroll and the same box size across the direction on that canvas, including the program's copy of an item named in the studio-mode preview, so they all move. `not_found` unknown item; `invalid_params` an item without a scroll on that canvas or a nested-scene item; `conflict` by the canvas rules, or when no shown scene draws the item, so it has no run |
| `group.create {scene, items, name?}`, `group.remove {scene, group}`, `group.rename {scene, group, name}` | `control` | Source groups, one undo step each (protocol 1.104, ADR-0182) |
| `group.list {scene}` | `read` | The scene's groups with their members (protocol 1.104) |
| `item.remove {item}` | `control` | Remove from scene: one item; the source too when it was its last placement (protocol 1.10, ADR-0065); a picture's companion sound items in that scene go with it, answering `removed_items` and `deleted_sources` (protocol 1.88, ADR-0142); the studio window shows its undo toast, as for its own Remove from scene (ADR-0163, owner 2026-11-21) |
| `item.move {item, direction?, to_item?}` | `control` | Move that item among sources with a picture; sound-only items are skipped. One undo step. `direction` is `up` or `down` (one step; protocol 1.32), or `front` / `back` to an end (protocol 1.36, ADR-0084 Arrange). `to_item` (protocol 1.100) is a picture layer in the same scene whose place the item takes; the ones between shift by one toward its old place. Exactly one of `direction` and `to_item`, else `invalid_params`. Doing nothing (already at that end or place, or the item is not a source) answers `{}` |
| `look.list` | `read` | The built-in looks: `{looks: [{id, name, group}]}` in Library order. `group` is `color`, `effect` or `shape`. No user-saved looks (protocol 1.34, ADR-0075) |
| `look.apply {source, look}` | `control` | Copy a built-in look onto a source and its item on the studio's canvas, one undo step. A filter of the same type is replaced and enabled; the rest are added at the end. A style is set when the look has one. Nothing is written if a filter type or setting is refused, and a later refusal rolls the step back. The same look again answers `{}` and changes nothing. `not_found` for an unknown source or look; `invalid_params` for a source with no picture. A 1.33 server answers `method_not_found` (protocol 1.34) |
| `item.set_box {source, position, size, gesture?, seq?, scene?}` | `control` | The source's picture box on the layout the canvas shows, in `scene` (protocol 1.164; absent: the scene being edited): top-left `position` and `size` in the current canvas's pixels (as every layout a read returns, ADR-0110 decision 6) (ADR-0110: the document stores the box in the canvas layout space, and a size change does not rewrite it). Rotation, crop and opacity stay. `gesture` other than 0 joins the previous box of that gesture into one undo step (one drag); 0, the default, is a step of its own. The same box changes nothing. Answers `{seq, ok}` with `ok` true (`seq` is the request's, 0 when omitted). `invalid_params` for a size of zero or a value that is not finite; `not_found` for an unknown source or scene, or a `scene` without an item of the source. A 1.33 server answers `method_not_found` (protocol 1.34) |
| `global.list` | `read` | Global sources of the studio's canvas, as `source.list` rows (protocol 1.10) |
| `global.add {source}`, `global.remove {source, keep?}` | `control` | Make a source global (it leaves the canvas's scenes), or take it out of the global sources (removed, or with `keep` moved into the program scene); one undo step each (protocol 1.10) |

## Details

### Item styles (protocol 1.3)

`source.list` rows, and the rows of `source.changed`, carry `item` (the source's item id in the program scene) and, for video sources, `layout`: `{position, size, rotation, crop: [left, top, right, bottom], opacity, style}`, the layout the studio's canvas shows, in the current canvas's pixels (ADR-0110). `style` is `{shape: "rectangle" | "circle" | "ellipse" | "triangle" | "arrow", radius, border?: {width, color}, shadow?: {offset, blur, color}}`; lengths are in the item's box units (canvas pixels for an item on the canvas), colours `#rrggbb` or `#rrggbbaa` (answers use `#rrggbbaa`), and `{}` is the plain picture. A 1.2 client ignores the new fields.

`item.set_style {item, style}` replaces the whole style of the item's layout on the studio's canvas: its override for that canvas when it has one, else its default layout, which every canvas without an override shows (as the app's Properties panel does). Refusals: `not_found` for an unknown item; `invalid_params` for an item that places a scene, a radius on a circle or ellipse, a colour in another form, a negative radius or blur, a border width of 0 or less, numbers that are not finite, a border gradient angle outside -360..360 or without `color2` (protocol 1.133), a border motion outside its speed range (1.134), or unknown keys. Each call is one undo step on the shared stack and publishes `source.changed`; setting the style an item already has changes nothing. The shadow is saved and returned but not drawn yet.

### Crop (protocol 1.5)

`source.list` rows, and the rows of `source.changed`, carry `picture_size: [width, height]` for a video source whose picture the studio has seen in this run (ADR-0058; absent before it ran, and for sound-only sources). `item.set_crop {item, crop: [left, top, right, bottom], keep_scale?}` sets the crop of the item's layout on the studio's canvas, with the `item.set_style` rule (its override for that canvas when it has one, else its default layout). With `keep_scale` (default `true`) the box changes too, so a source pixel keeps its size on the canvas and the part that stays keeps its place; `false` sets only the crop and what stays fills the box. Refusals: `not_found` for an unknown item; `invalid_params` for an item that places a scene, a crop that leaves less than one pixel of the known picture, or unknown keys; `failed` for `keep_scale` while the picture size was never seen. Each call is one undo step and publishes `source.changed`; the crop the item already has changes nothing. A 1.4 server answers `method_not_found`.

### Global sources and Remove from scene (protocol 1.10)

ADR-0065. A global source is drawn above and heard with every scene of its canvas; it is an item of the canvas's global scene, which no method lists: methods that take a scene id answer `not_found` for it. Nothing that 1.9 clients read changes shape or meaning (`session.hello` cannot tell them apart): `source.list`, `source.changed` and `scene.sources` keep their rows (items of the program or named scene only). `scene.list`'s and `scene.changed`'s `sources` rows gain `global: true` (absent when false), so a client knows which sources `item.add` refuses. `global.list` answers `{sources}`: one row per global source of the studio's canvas, top first, in the `source.list` row form.

`item.remove {item}` removes one item from its scene (Remove from scene); when that was the source's last placement in any scene, global sources included, the source is deleted in the same undo step; it answers `{source_deleted}`. `source.delete` keeps its meaning (Delete source: from every scene and the global sources). `global.add {source}` makes an existing source global: one item for it in the global scene, whose default layout is the source's layout on the canvas in the program scene (in studio mode the preview scene), else its first placement on the canvas, else the layout a new source of its kind gets, with no per-canvas overrides; its items are removed from the scenes the canvas may show; it answers `{item}`. `source.add` takes an optional `global: true`, which adds the new source as a global source in one undo step. `global.remove {source, keep?}` removes the global item (the last-placement rule applies; answers `{source_deleted}`) or, with `keep: true`, moves it into the program scene (in studio mode the preview scene) and answers `{item}`. Each of these is one undo step on the shared stack and publishes `scene.changed`, and `source.changed` when the program scene's rows change.

Refusals: `not_found` for an unknown source or item, and for the global scene's id as a scene; `conflict` for `global.add` of a source that is already global or whose scenes another canvas shows, and for `item.add` of a global source into a scene of its canvas; `invalid_params` for `global.remove` of a source that is not global, and unknown keys. A model `GlobalScene` refusal is `conflict`. Effects (ADR-0052 decision 4, when effects join the schema): `global.list` `read`; `item.remove`, `global.add`, `global.remove` and `source.add` with `global` `edit` with the on-air check (global items are on air while the canvas has a program; `item.remove` when the item is reachable from the program scene). The planned MCP server takes them from the same method table. A 1.9 server answers `method_not_found` and ignores `global` in `source.add` (adding to the program scene), so a client checks for protocol 1.10 first.

## Protocol notes

### Protocol 1.155: item opacity

- **`item.set_opacity`** (row above, effect `edit`) sets `Layout.opacity`, which the scene model, the saved collection, `source.list` and the compositor already had (scene-model spec; gpu-compositor spec). Properties shows it as the Opacity slider under Position and size; Reset source and Paste attributes already have its Opacity group. While an output runs it is checked like the other item edits (`on_air`, by target).
- **Undo.** Its own step kind (`EditKind::Opacity`); a slider drag with one `gesture` is one step.
- **Cost.** Nothing new runs per frame: an item below 1 is blended as before and, as before, does not count as an opaque cover for culling (gpu-compositor spec, R-06).
- **Older clients and servers.** A 1.154 server answers `method_not_found`. Nothing changes for older clients.
- **Rust crate.** `Command::ItemSetOpacity` and `request::SetItemOpacity`.

### Protocol 1.34: looks, samples and source boxes (ADR-0075)

`look.list`, `look.apply`, `source.add_sample` and `item.set_box` are what the Library and the picture-panel drag run. `look.list` returns only the built-in looks (`id`, `name`, `group`). `look.apply` is one undo step: the item's style when the look has one, and each of the look's filters replacing the source's filter of that type or added at the end, enabled, with the look's values. The step is checked before anything is written, and a refusal rolls back what was written. `source.add_sample` adds one image source over the whole canvas, stretched. A background is placed below the other items and a frame above them. The new source and its item are one undo step. `item.set_box` is the picture drag: the same source, position, size and gesture the window sends, answered with the request's `seq`. Calls with the same `gesture` other than 0 that follow each other are one undo step; `gesture` 0 is a step of its own. The window and a remote client call the same host functions.

Source rows carry `kind` `image` and `color` for those picture sources. A client treats a `kind` or a look `group` it does not know the way it treats a missing kind. A 1.33 server answers `method_not_found` to all four methods and leaves `kind` null for an image or colour source.

### Protocol 1.151: Appear and Disappear (ADR-0252)

- **`item.set_show_style {item, show_style}`** (`control`, edit, one undo step): `show_style` is `{enter, exit}` or `null` (cut in and out). Each motion is `{kind, duration_ms, easing?, direction?}`: `kind` a type id (`cut`, `fade`, `slide`, `zoom`; another id is stored and drawn as a cut), `duration_ms` 0 to 5000, `easing` `linear` or `ease-in-out` (default), `direction` `left` (default), `right`, `up` or `down` for `slide`. `invalid_params` past 5000 ms, for a blank id, or for `slide` or `zoom` on a member of a group with group Scroll; `not_found` for an unknown item. The same style again answers `{}` and records nothing. It changes nothing on air by itself, so it is allowed while an output runs.
- **Source rows** (`source.list`, `scene.sources`, `source.changed`) carry `show_style` when the item has one.
- **`item.set_show_for`**: sets only the duration; the item's show style is left as it is (a cut until `item.set_show_style` sets one, ADR-0261).
- **`item.show`**: a second Show while the cue runs ends it early with Disappear (decision 13); the eye (`item.set_visible`) plays Appear and Disappear on a shown scene (decision 5). Neither changes its effect class.
- **Older clients and servers:** an older server answers `method_not_found` and ignores nothing else; an older client ignores the new row field.

### Protocol 1.134: moving gradient border (ADR-0214 phase 2)

- **`item.set_style`** and the style that `item.get` and `source.changed` return: a `border` with `color2` may carry `anim` (`"slide"` or `"rotate"`) and `anim_speed` (slide: cycles per second, 0.05 to 4; rotate: degrees per second, 5 to 360; absent means 0.25 for slide and 45 for rotate). Slide runs the colours along the gradient axis and back; rotate turns the angle. The motion is a function of the engine clock, so program, preview and transitions show the same phase, and a change of speed jumps the phase once. `invalid_params` for an `anim` that is not one of the two, an `anim` or `anim_speed` without `color2`, an `anim_speed` without `anim` or outside the range; nothing is applied. The conversion is in `api_convert.rs`. A 1.133 server refuses the keys as unknown. The scene document writes format 35 only when a border moves. While a moving border is drawn the canvas renders every tick (render on change, ADR-0117, is lost for that scene only).

### Protocol 1.133: gradient item border (ADR-0214)

- **`item.set_style`** and the style that `item.get` and `source.changed` return: a `border` may carry `color2` (`#rrggbb` or `#rrggbbaa`) and `angle` (degrees, -360 to 360, default 0). With `color2` the border is a linear gradient from `color` to `color2` across the item's whole box (0 runs top to bottom, 90 left to right, interpolated in sRGB with straight alpha like the colour source); without it the border is solid, as before. Replace-all applies: a call that omits `color2` removes a gradient. `invalid_params` for a bad `color2`, an `angle` that is not finite or outside -360..360, and an `angle` without `color2`; nothing is applied. The conversion is `api_style` and `scene_style` in `rbs-studio-host` (`api_convert.rs`). A 1.132 server refuses the keys as unknown. The scene document writes format 34 only when a border has a gradient.

### Protocol 1.126: the visible area (ADR-0204)

- **`area.get {item, canvas?}`** (`read`) and **`area.set`** (`control`, `edit`), one read and one write over the two stored values, the source's region and the item's crop. Nothing stored changes, so the scene file format number does not.
- **`area.set` shorthand** `{item, scope, insets | preset, keep_scale?, canvas?, gesture?}` calls the host function of the existing method: `scope: "scene"` is `item.set_crop` (`keep_scale`, `canvas`, `gesture` as there; a `preset` is `item.set_shown_region`), `scope: "source"` is `source.set_region` for the item's source, and the **named item** is the one whose box keeps its place and takes the visible picture's aspect (ADR-0178; the first item of the source in the edited scene when `source.set_region` is called without an item). `canvas`, `keep_scale` and `gesture` are `invalid_params` for `scope: "source"`, since a region is shared by every canvas. `insets: null` clears. Exactly one of `insets`, `preset` and `zoom` is given.
- **`area.set` zoom** (protocol 1.145, ADR-0242): `zoom: {factor, centre}` shows a part of the scope's base rectangle (the whole picture for `scope: "source"`, the region's rectangle, else the picture, for `scope: "scene"`): `factor` 1 to 8 (1 is the largest rectangle of the scope's current aspect that fits the base), `centre` in 0..1 of the base, moved the least needed to keep the part inside. The host turns it into insets (`rbs_scene::zoom_rect`) and writes them as `source.set_region` or `item.set_crop` would; the scene scope is written with `keep_scale: false`, so the item's box does not change. A zoom is refused with `failed` while the picture size is unknown, and with `invalid_params` in `scene_part` of the both-scopes form or with a `gesture` on the source scope. `area.get` adds `source_zoom` and `scene_zoom` (`{factor, centre}`, each against its own base), absent while `picture_size` is `null`; the applied factor and centre are read with it (the `area.set` answer stays empty).
- **Both-scopes form** `{item, source_part, scene_part, canvas?}`: each part has `insets` (`null` clears) or, for `source_part`, a `preset`; a `preset` in `scene_part` is `invalid_params`. Both parts are checked first, then the region is written (with the item's re-fit) and then the crop with its scale kept, against the re-fitted layout and the new region: one undo step of its own kind (`EditKind::VisibleArea`), all or nothing (a failing crop takes the region back). The part names differ from the ids `source` and `scene` so on-air targeting does not read them as ids. Mixing the shorthand keys with parts is `invalid_params`.
- **On air.** `scope: "scene"` is checked by its item like `item.set_crop`; a call that writes the region (`scope: "source"` or a `source_part`) is also refused while the item's source is on air without the irreversible-actions permission, like `source.set_region`.
- `source.set_region`, `source.get_region`, `item.set_crop` and `item.set_shown_region` stay and answer as before. A 1.125 server answers `method_not_found` for the two new methods.

### Planned protocol 1.115: address source placements (ADR-0189)

**Proposed; not implemented.** ADR-0189 remains Proposed. The owner has
approved independent placement selection and the `global.add` conflict below,
but not the full contract. On 2026-11-25, the owner decided that a shared
capture-region change re-aspects only the selected placement while source
pixels and region remain shared. 1.115 is the next minor after 1.114 in
this tree; recheck it before implementation. Do not advertise 1.115 until its
contract is implemented.

- **Placement selector.** The following requests gain optional `item` (an
  `ItemId`) while retaining their existing required fields, other optional
  fields, response shapes and effects:

  | Method | 1.111 request shape |
  | --- | --- |
  | `item.set_box` | `{source, item?, position, size, gesture?, seq?, canvas?}` |
  | `source.duplicate` | `{source, scene?, item?}` |
  | `source.copy_attributes` | `{source, scene?, canvas?, item?}` |
  | `source.reset` | `{source, scene?, canvas?, groups?, item?}` |
  | `look.apply` | `{source, look, item?}` |
  | `source.set_region` | `{source, region, item?}` |
  | `source.fit_chrome` | `{source, item?}` |

  `source.set_chrome`, `source.reset_chrome`, `source.get_region` and
  `source.get_chrome` remain source-only: they do not choose or change an item
  layout. No other request shape changes.

- **Resolution.** With `item`, the server targets exactly that placement, and
  it must place the named `source`. When `scene` is supplied, it must be the
  item's scene; a global-scene item uses `item` with `scene` absent. The
  applicable scene is otherwise the item's owning scene. `canvas` continues to
  select only the canvas already supported by that method. No `item` preserves
  each method's old contract. For legacy `Host::item_of` lookup, this means the
  first matching item in the edited scene (preview in studio mode, otherwise
  program), falling back to the canvas's global scene only if the edited scene
  has no match. If both contain the source, the edited-scene item wins.
  Explicit `scene` handling remains method-specific; for example, existing
  methods that reject `scene` for a global source keep doing so.
  `source.reset` can still apply source-only groups without an item.
  There is no source-id fallback after an explicit `item`.

- **Per-method effects.** Source settings, filters, audio, playback, capture
  region and display chrome remain shared source state. Item layout and style
  remain placement state.
  - `item.set_box` changes the selected item's layout on the requested canvas.
    Its `position`, `size`, `gesture`, `seq` and `canvas` semantics and
    `{seq, ok}` answer are unchanged.
  - `source.duplicate` copies the named source and creates its new item
    directly above the selected item. Existing companion, standby, undo and
    answer rules remain. `source.copy_attributes` snapshots source groups from
    the source and item groups from the selected item; its clipboard and answer
    are unchanged. `source.reset` applies source groups to the source and item
    groups to the selected item on `canvas`, preserving its existing
    `{targets: [...]}` answer and one-step undo.
  - `look.apply` applies its optional style to the selected item and its
    filters to the shared source, as before; all validation precedes mutation,
    a change is one undo step, and no change answers `{}`.
  - `source.set_region` changes the shared region; its placement-layout
    adjustment applies only to the addressed item, following ADR-0178. A known
    picture size keeps that item's centre, area, rotation and flips and takes
    the visible aspect after region and item crop. An unknown picture size
    stores the region without changing the box. The region and item layout are
    one undo step. `source.reset` of the `region` group follows the same rule.
    This selected-placement behavior records the owner's decision of
    2026-11-25; source pixels and region remain shared.
  - `source.paste_attributes` is not given the single-item selector: its
    existing `items` list names a multi-target set. Under ADR-0133, item groups
    apply to every listed item and each source group applies once per source.
    Pasting the `region` group changes the shared region without re-aspecting
    item boxes. Requests without a new opt-in retain this behavior. Owner input
    is needed on whether to keep all paste requests unchanged, add an opt-in to
    re-aspect every listed placement of each affected source, or add an opt-in
    naming one item from the list per affected source and re-aspect only that
    item. The opt-in request shape is unresolved.
  - `source.fit_chrome` fits only the selected item's box with the source's
    stored chrome fill (`cover` fills the canvas, `fit` letterboxes) and
    existing region-size rule. It is a separate undo step and does not change
    the shared region or chrome. `source.set_chrome` continues to write shared
    chrome and region without moving any item.
  - `item.fit_text_box` remains source-wide: every placement keeps its centre
    and scale. `item.set_filled` keeps its shared source fill and selected-item
    border behavior.

- **`item.move`.** `item.move {item, direction?, to_item?}` already names an
  item. The `direction` form must move that exact item within its scene, not
  resolve its source and move another placement. The `to_item` form and window
  callers also preserve the requested item id. No request or answer shape
  changes.

- **Authorization, locks and atomicity.** Scope and effect classifications do
  not change (`source.reset` remains `destructive`). For an edit, the on-air
  check must include the complete effects: source-owned changes check the
  shared source, placement changes check the selected item, and mixed changes
  check both; `global.add` checks the source and every placement it removes.
  Existing item-lock semantics remain: locking blocks pointer selection, move,
  resize and crop on the preview panel, not Properties, control API, undo or
  layer-order edits.
  Existing group move/resize lock rules remain specific to group operations.
  Validate the selector and affected state again on the serialized control
  thread immediately before mutation. A refused operation changes no scene,
  clipboard, history, gesture state or event. Existing undo granularity is
  preserved: `source.set_region` is one region-plus-layout step; `look.apply`,
  `source.reset` and `source.duplicate` are one step; `source.copy_attributes`
  only updates the shared attribute clipboard; `item.set_box` retains its
  gesture and sequence semantics. Live writes remain outside undo.

- **Errors and precedence.** Malformed request shapes, unknown fields and
  invalid field encodings remain `invalid_params` at decode time. For a
  well-formed request, existing scope and irreversible/on-air authorization
  gates run before method-level selector lookup. Then an unknown source or item
  is `not_found`; an existing item with the wrong source, or an explicit scene
  that does not own it, is `invalid_params`; then existing method-specific
  type/range validation runs with its existing error kind. The server must
  never substitute another placement after an explicit selector. Refusals
  leave the entire operation unchanged.

- **Global conversion.** `global.add {source}` keeps its request and response
  shape. If the operation would remove more than one placement of that source
  from any one showable scene on the canvas, it answers `conflict` before any
  mutation, undo record or event, explaining that the extra placements in
  that scene must first be removed. One placement in each of multiple scenes
  retains ADR-0065 behavior. The refusal applies to clients of every version,
  as the owner's explicit exception to the major-version compatibility rule.

- **Older servers.** A server before 1.111 does not support these selectors.
  A client checks `api.describe` before sending them. If unsupported, the UI
  disables or refuses the placement-scoped action with a clear reason and
  never retries it without `item`; it may continue to use an older request only
  for a genuinely source-scoped action. Existing clients that omit `item` keep
  their prior behavior, except for the approved `global.add` refusal.
  `method_not_found` remains the response to a new method not known by a
  server, but 1.111 adds no methods.

> The group Properties and nested-scene removal work was drafted as protocol 1.108 and 1.109 (the numbers the ADRs use). It shipped together as **1.111**, because 1.108 to 1.110 went to the typed catalog (ADR-0196).

### Protocol 1.111: group Properties (ADR-0184, ADR-0185)

Independent contract review, 2026-11-25: approved (ADR-0185 decision 6; covers
the group API, scene, document, compositor and UI contracts). The group
Properties operations do not change `item.*`. The ADR-0186 exceptions below
also change existing group and companion-add commands for older clients.
ADR-0187 changes run identity; its session-only settings generation is not a
public run id. The nested-scene removal (ADR-0188) replaces the nested-scene portions of
this contract.
**As built (2026-11-25).** The studio, not the host, issues settings
generations and run ids; a collection switch retires them and a failed switch
restores them. `run` and `render_failures` come from the studio; an occurrence
id is its role and its place among that role's failures (`"program-1"`). The live
Scroll variants are `invalid_params` without a saved Scroll on that canvas and
`conflict` when no list draws the edited scene's group. Each `group.changed`
and `group.render_state` key `(scene, group, canvas)` has an opaque object id
the server issues while the key lives (`seq` maps name `group.changed:N`);
clients read the scene, group and canvas from the payload. `group.changed` is
compared on each control round while a client or the window subscribes; the
first round after a subscription publishes every key once. A
`group.scroll_finished` key is retired with its event, so it never appears in
a `seq` map. A countdown alone (`remaining_ms`) publishes nothing; a cue start,
restart or end does.

- **Read.** `group.get {scene, group, canvas?}` needs `read` and answers
  `{scene, group, name, items, members, canvas, bounds, scroll_bounds, scroll, run, render_failures}`. `items` is the
  current member item ids, top first as in `group.list`; `canvas` is `"main"` or
  `"vertical"`, default `"main"`. `members` is in the same order and has one
  `{item, visible, locked, show_for_ms, cued, remaining_ms, has_picture}` for each source
  placement. `show_for_ms` is an integer or `null`; `has_picture`
  says whether the direct member can supply a picture. `cued` and
  `remaining_ms` describe the edited scene's live cue, not a held or outgoing
  copy; `remaining_ms` is an integer at the read instant, or `null` when not
  cued. Clients may count it down locally without polling. `bounds` is the selected
  canvas's finite, positive group-transform box `{x, y, width, height}` in
  canvas pixels, or `null` when no valid picture bounds exist. It uses the
  existing position-and-size union, without expanding rotations; Properties
  displays it and resize maps it. `scroll_bounds` has the same shape but is
  the rotated and flipped direct-picture union defined by
  the compositor for the Scroll window, or `null` when that window is
  invalid. The two boxes can differ. Both include hidden members and are
  calculated from member layouts, not source rows. `render_failures` is the
  current failures array defined under Runtime health, including an empty
  array when none are failing. `scroll` is the selected canvas's saved group
  Scroll object or `null`; `run` is `null` without a matching live run, else
  `{id, paused, speed}`. `speed` is the run's current target speed in group
  layout units per second, including the speed queued while paused, not its
  instantaneous ramp speed. `id` is a monotonically issued unsigned 64-bit
  run-incarnation identifier, distinct from the settings generation,
  unique for the lifetime of the API server. A live `scroll_restart` or later
  reappearance issues a new id; a studio restart that continues the run keeps
  its id while the API server remains running. The host owns the id allocator,
  and handover transfers snapshot identities, keys, generations, incarnations,
  run state and public ids. A newly started API server instance starts a new id
  lifetime; restarting or reattaching only a transport of the same instance
  does not. The control thread assigns fresh ids to active runs before the
  new server exposes queries or events. Id exhaustion is an error; never wrap
  or reuse an id in one lifetime. A successful collection switch retires old
  runs and ids but does not reset this allocator; a failed switch restores
  the old mappings, runs and ids. The
  number is distinct from a scene, group or canvas id and is not saved. This is
  the edited scene's state, never a held program copy.
  An unknown scene or group is `not_found`; the existing canvas editing rules
  apply. The window derives mixed values from `members`, never an arbitrary
  primary member.
- **Atomic request.** `group.apply {scene, group, items, canvas?, operation,
  gesture?}` needs `control`. `items` is the complete expected set of item ids
  from `group.get` or `group.list`, without duplicates; order does not matter.
  The tagged `operation` object has exactly one of these shapes:
  - `{type: "set_show_for", show_for_ms: N|null}` sets or clears every member's
    duration. `N` is an integer in `1..=600000`.
  - `{type: "show"}` starts or restarts every hidden member's cue at the same
    control-clock instant, using each member's own duration. A visible member is
    unchanged as in `item.show`; every hidden member must have a duration before
    any cue starts. If all members are visible, Show succeeds without a change
    or an event. Cue state is live, not undoable.
    It runs on the control thread in one step
    ([ADR-0193](../../adr/0193-simple-group-show-and-scroll-resources.md)
    decision 1): preflight compares the expected membership, checks scopes and
    checks every hidden member's duration; a refusal changes nothing. Then all
    cues start or restart with one `now` in one control-state change and the
    studio reconciles as for `item.show`. Only the edited scene is cued: a held
    program copy and an outgoing transition keep their captured cues. A source
    that later fails to start or render is runtime health; nothing is rolled
    back. `item.show` is unchanged.
  - `{type: "set_visible", visible}` and `{type: "set_locked", locked}` set
    the lasting value on every member. `{type: "remove_members"}` removes the
    entire group from its scene, not merely its group tag; it applies the
    existing `item.remove` last-placement and companion rules to the complete
    set. Deduplicate removals and their dependent companions before validating
    and applying the union as one model edit and undo record. The on-air
    check covers all indirectly affected sources and placements too.
    `group.remove` still means Ungroup.
  - `{type: "move", dx, dy}` translates every member by finite canvas-pixel
    offsets. `{type: "resize", x, y, width, height}` maps their current group
    covering box to that finite, positive target rectangle in canvas pixels,
    retaining member flips and rotations and using the existing multi-selection
    resize rules. `{type: "flip", axis}` mirrors the arrangement and each member
    about the covering box's centre; `axis` is `"horizontal"` or `"vertical"`.
    Each operation changes only the named canvas's overrides.
  - `{type: "set_scroll", scroll: S|null}` sets or clears group Scroll on that
    canvas. `S` has `speed`, `direction`, `gap`, `repeat`, `start`, `fade` and
    `ramp_ms` with `item.set_scroll`'s ranges and defaults. Group runs end when
    no rendered snapshot uses them (ADR-0185 decision 3), so `on_return` is not
    a group Scroll field. Unknown fields, including `on_return`, are refused.
  - `{type: "scroll_pause"}`, `{type: "scroll_resume"}`,
    `{type: "scroll_restart"}` and `{type: "scroll_speed", speed}` change only
    the selected group's live run; `speed` is 1 to 4000, as for
    `item.scroll_speed`. They never mutate a member's run or saved settings.
- **Preflight and result.** On the control thread, resolve the scene, canvas,
  group and current members, compare the complete expected set, check the
  caller's on-air permission against every affected member, then validate the
  operation and all members before changing any state. Group move, nudge and
  resize refuse the whole operation if any member is locked. A transform takes
  its covering box from picture members but applies the same mapping to every
  member's stored layout, including an audio-only member. It is unavailable
  when the group has no picture bounds. Scroll is unavailable if any direct
  member has no picture. Scroll
  set also refuses a window over 8,388,608 pixels or `MAX_CANVAS_SIDE` on a
  side (ADR-0193 decision 4); ordinary item edits are not preflighted against
  it. A live Scroll call without saved Scroll or without
  a run is refused. No refusal changes a layout, cue, run, history or event.
  Success answers `{}`, including an unchanged edit. A changed saved edit is
  one undo record; a non-zero `gesture` coalesces successive saved edits of the
  same kind as in protocol 1.100. Live actions never add undo records and
  reject a non-zero `gesture`.
- **Effect and permission.** `group.apply` is exposed as `edit` in the method
  registry and schema, matching the existing item Show and Scroll controls,
  even though its live variants do not enter undo history. Every variant is
  checked for `control` and uses the existing edit on-air permission before
  execution, consistent with the existing `edit` classification of
  `item.show` and `item.scroll_*` (owner choice); resolve the actual scene and
  members rather than trusting supplied
  ids. The check is conservative for an ADR-0063 held program: when that scene
  or member is on air, a caller without the irreversible-actions permission is
  refused even if the particular saved edit would only change Preview. A
  permitted live Scroll action targets the run selected by the edited scene's
  saved settings and may also move equal-key held Program and outgoing
  transition occurrences.
  The request answers after the change or refusal. As for other
  dispatched commands, client disconnect does not cancel it; the server
  completes it and publishes any resulting state even if the answer cannot be
  delivered.
- **Errors.** Unknown scene or group: `not_found`; unknown fields, duplicate or
  empty `items`, invalid operation, values or absent saved Scroll:
  `invalid_params`; stale membership, locked member, unavailable picture,
  invalid or oversized group bounds, canvas conflict or no live run: `conflict`
  with a plain-language reason. On-air permission is `not_permitted` with the
  existing `on_air` reason. The on-air check resolves the actual group and
  members on the control thread: a caller cannot bypass it with stale or
  incomplete `items`. A later render failure does not
  undo a committed edit; it is reported through runtime health.
- **Observing.** Group rename and changes to the returned member state or bounds, including cue
  start, restart, cancellation and expiry, saved group Scroll or membership,
  run creation or
  retirement, pause, resume, speed and restart publish
  `group.changed`, a `read` state topic keyed by `(scene, group, canvas)` whose
  payload is the corresponding `group.get` answer for the edited scene's
  matching run. Publish after the control-thread state change, including
  speed changes while paused; no per-frame events are emitted for a ramp.
  A subscriber obtains the initial state from `group.get` and uses the
  existing state-key sequence rules. Held-only runs do not masquerade as
  the edited scene's run; their completion uses `run_id` below. Removal publishes the same
  key with `{scene, group, canvas, removed: true}`. A group `Once` run ending
  publishes `group.scroll_finished` (`read`, keyed by
  `(scene, group, canvas, run_id)`) with `{scene, group, canvas, run_id}` once
  per run; held copies use the originating scene and group ids. The state key
  is retired with the run, so it cannot grow with past generations. An event
  means all occurrences rendered at that instant have exited, not that a later
  bounds or membership change cannot make another occurrence visible. Restart,
  a settings edit, or a later new run has a new id and can report another end.
  Existing item Scroll events remain unchanged.
- **Runtime health.** `group.render_state` (`read`, state keyed by
  `(scene, group, canvas)`) carries `{scene, group, canvas, failures}`.
  `failures` is the complete array of currently failing occurrences, each
  `{occurrence, role, reason}`: an opaque occurrence id, role `"program"`,
  `"preview"`, `"incoming"`, `"outgoing"` or `"hold"`, and reason `"invalid_bounds"`,
  `"too_large"`, `"budget"`, `"allocation"` or `"render"`. An empty array
  reports recovery. `group.get.render_failures` reads this same current array,
  so a subscriber can establish initial state even when no failure changed
  after subscription. Retiring the last occurrence clears the state key. The
  control side publishes changes and logs one warning per failure transition
  and recovery, not once per failed frame; the window shows the group and a
  plain-language reason. Device loss follows the separate graph-level device
  recovery and is not misreported as a recoverable group failure.
- **Compatibility.** A server before 1.111 answers `method_not_found` for the
  new methods and refuses the new topics. Clients check the negotiated version
  and disable group Properties actions with a reason; they must not simulate
  atomic edits by sending a sequence of item requests. Older clients ignore the
  new topics; their existing item methods are unchanged. The
  `group.create` exception below applies to older clients too.
- **`group.create` change (ADR-0186).** 1.108 refuses any explicitly selected or
  implicitly included already-grouped item with `conflict`; it never merges
  groups. It adds a same-scene companion item for a selected picture only when
  picture and companion placements are each unique in that scene; ambiguous
  placements refuse without a change. Explicit unknown item ids remain
  `not_found`. After decoding, validation checks the scene, blank name,
  explicit item ids and their scene in request order, the minimum of two
  distinct explicit items, expansion ambiguity, existing membership, and
  duplicate group name, in that order. Expansion does not satisfy the minimum.
  An unknown scene or item is `not_found`; blank name, wrong-scene item or
  too few distinct explicit items is `invalid_params`; ambiguity, grouped
  membership or duplicate name is `conflict`. This changes existing 1.104
  clients' behavior too: they remain
  connected but may receive the refusal or see an additional companion member.
  The answer remains `{group, name}`; clients use `group.list` or scene rows
  to discover the resulting membership. The owner approved this limited
  exception to the major-version rule for both the refusal and companion
  expansion.
- **Companion-add change (ADR-0186).** Adding a new companion with
  `source.set_companion_audio` refuses with `conflict` when the picture has
  multiple item placements across scenes or within one scene. With exactly
  one, the companion is placed directly above it in layer order and inherits
  its group when present, in the same atomic undoable add. Refusal or failure
  after staging changes no source, item, id or history. Failure as part of
  `source.add` with audio leaves that entire request unchanged. Existing
  companions remain valid. Existing clients receive the same refusal; the
  owner approved the limited 1.108 exception to the major-version rule for
  this change too.

### Protocol 1.106: align and distribute several items (ADR-0182, follow-up)

- **`item.align_items {items, edge, to?, canvas?, gesture?}`** lines up the items' boxes on `edge`: `left`, `center` (horizontal centres), `right`, `top`, `middle` (vertical centres) or `bottom`. `to` is `selection` (the default: the edge or centre line of the area all the named items cover together) or `canvas` (the canvas's edge or centre line; one item is enough). Items move along one axis only; sizes, flips, crop and rotation stay, and a box is measured by the area it draws: the axis-aligned bounds of the rotated rectangle.
- **`item.distribute {items, axis, canvas?, gesture?}`** spreads three or more items so the gaps between neighbours along `axis` (`horizontal` or `vertical`) are equal; the two outermost stay, the others are ordered by position.
- **Both** are one undo step (kind: Place), or part of `gesture`'s, all or nothing: the answer is `{}`, also when no item moves. The items are source items of the scene the canvas edits (on the main canvas also its global sources), named once each, at most 1000. `invalid_params`: no item, fewer than two items for `to: "selection"`, fewer than three to distribute, more than 1000, an item named twice, an item of another scene, a nested-scene item or an item without a picture; `not_found`: an unknown item; `conflict`: a locked item (nothing moves), or the vertical canvas is not editable (as `item.align`). Both are `edit` methods that act on the items they name for the on-air check (ADR-0052 decision 4): the `items` array is read like `item`.
- **Independent review:** 2026-11-24, changes requested, all taken.
- **Not in 1.106.** Moving a group by naming one member: the window names every member (a group is a set of items), the server does not expand groups. A 1.105 server answers `method_not_found`.

### Protocol 1.105: one undo step for a group's eye, lock and removal (ADR-0182 decision 8)

- **`gesture`.** `item.set_visible`, `item.set_locked` and `item.remove` take the optional `gesture` the other item edits have (ADR-0164 decision 2): calls with the same non-zero gesture and edit kind that follow each other are one undo step; 0, the default, is a step of its own, and a gesture never refuses a call. The Sources list uses it so a group's Show/Hide, Lock and Delete are one step (removals that mix Delete and Remove from scene are two steps, as their kinds differ). A 1.104 server answers `invalid_params` to the field.

### Protocol 1.104: source groups (ADR-0182 decision 10)

- **Methods** (`control`, edit class, one undo step each): `group.create {scene, items, name?}` groups at least two distinct items of one scene and answers `{group, name}`; any group among the items merges into the new one with all its members, and the members move next to the topmost one keeping their order (ADR-0182 decision 5). `name` defaults to the first free "Group N"; it must be unique in the scene. `group.remove {scene, group}` ungroups: the members stay where they are, and the answer is `{}`. `group.rename {scene, group, name}` answers `{}` (also when the name is unchanged, without an undo step).
- **`group.list {scene}`** (`read`) answers `{scene, groups: [{id, name, items}]}`: the groups in creation order, each with its members' item ids, top first as in `scene.sources`.
- **Rows.** `scene.sources`, `source.list` and `source.changed` rows add `group`, the id of the group the row's item is in within that scene; omitted when it is in none. An older client ignores it.
- **Errors.** `invalid_params`: fewer than two distinct items, an item of another scene, a blank name. `conflict`: a name another group of the scene has. `not_found`: no such scene, item or group. An edit that would split a group's block of items (for example `item.move` of one member away from the others) is `invalid_params`. A 1.103 server answers the methods `method_not_found` and its rows have no `group`.
- **Not in 1.104.** The group edits the window makes (moving, scaling, hiding and locking a group, drawn as one batch of member edits) and `item.group` / `item.ungroup` shortcuts come with the Sources list's group row; align and distribute are a separate change.
- **Later exception.** From 1.108 (ADR-0186), `group.create` refuses grouped
  items instead of merging and expands uniquely placed companion sounds, also
  for older clients; see "Protocol 1.108".

### Protocol 1.100: the window's remaining commands (ADR-0164)

Protocol 1.100 adds everything [ADR-0164](../../adr/0164-protocol-minor-for-the-window-commands-left.md) lists. The parts land in steps, and each step's section below says what it added.

- **Version.** The minor is an integer: 1.100 comes after 1.99. Compare it as a number, never as a string or a decimal.
- **Gestures (step 1).** `item.set_crop`, `item.set_style`, `item.set_scroll`, `source.set_settings`, `item.flip`, `item.rotate`, `item.fit`, `item.align` and `item.reset_transform` take an optional `gesture`.
  - It works as `item.set_box`'s does: calls with the same non-zero gesture and the same kind of edit that follow each other are one undo step (one drag). 0, the default, is a step of its own.
  - A gesture never refuses a call.
  - Bit 63 marks the desktop app's own drags. The server clears it from every client's gesture, including `item.set_box`'s, so a client's drag never joins one of the window's steps.
  - Use values below 2^53. Larger values are accepted, but JSON clients lose precision.
  - Two clients that reuse a number on the same kind of edit can join one step.
- **The text-file rule is a caller check.** `source.set_settings` still refuses a text source's `file` with `forbidden` for every API caller. The check now runs with the other caller checks, so the desktop app's own calls pass (ADR-0164 decision 7).
- **Item methods (step 2).** `item.move` takes `to_item` and `scene.move` takes `to_scene`; `item.set_shown_region`, `item.fit_text_box` and `item.set_filled` are new (rows above). `item.set_shown_region` is checked on air by its item; the other two change every placement of the source and are refused on air without the irreversible-actions permission. A 1.99 server answers `invalid_params` for `to_item` / `to_scene` and `method_not_found` for the new methods.
- **Additions (step 3).** `filter.add_voice_chain` and `collection.set_stinger_file` are new (rows above). A 1.99 server answers `method_not_found`.
- **Free angle (ADR-0166).** `item.set_rotation` is new (row above). A 1.99 server, and a 1.100 development build from before it, answers `method_not_found`.
- **`source.add` without a target (step 3).** `source.add` takes one of three new fields, each for its kind only; on any other kind, or two of them, it is `invalid_params`, as `text` is.
  - `stamp` with kind `color`: `circle`, `square`, `rectangle`, `rounded_rectangle`, `ellipse`, `triangle` or `arrow`, centred, with the box and radius of the window's Add source › Shape.
  - `path` with kind `image` or `media`: the file, instead of `adapter` / `target` (giving both is `invalid_params`). A relative path is `invalid_params`, and a path that is not local needs the irreversible-actions permission (`Command::reaches_network`). An image's box is sized from the picture, half the canvas at most; a file that does not decode is `invalid_params`, and the text never names the path (ADR-0074 decision 9).
  - `url` with kind `browser`: the page's address; `""` adds a page that waits for one. It needs the irreversible-actions permission whatever the address, as kind `browser` does. Without the browser engine add-on it is `failed` with `data.reason: "needs_addon"` and `data.addon`, the add-on's id; the desktop app opens Settings › Add-ons on it.
  - `name` and `scene` work as for a target; `global` and `with_audio` are `invalid_params`. A 1.99 server answers `invalid_params` for the new fields.
- **Undo delete, rehearse, add-on update (step 4).**
  - `edit.undo_delete {}` (`control`): undoes the newest step if it is a delete or a remove from scene, else `conflict`. The desktop app's undo toast sends it and is quiet on `conflict`.
  - `canvas.rehearse {canvas?}` (`control`, ADR-0135 decision 11): plays the transition a `canvas.transition` would run now on the Preview picture only; nothing on air changes, so it is allowed on air. Refused with `conflict` and `data.reason`: `not_studio_mode`, `rehearsing`, `transition_running` (a transition runs or holds) or `no_duration` (a Cut or 0 s). A studio without a Preview picture, or a rehearsal that could not start, is `failed`. `canvas: "vertical"` is `invalid_params`. The `ui.transition.rehearse` registry entry sends it.
  - `addon.update {id}` (`plugins`, destructive): installs the catalog's version, then cleans the older ones from the install's done event. A failed or cancelled install keeps the old version. It reaches the network as `addon.install` does. When the app quit between the install and the clean, the next start cleans once (add-ons spec, "Clean").
  - A 1.99 server answers `method_not_found` for all three.
- **Output settings in `settings.*` (step 5, ADR-0164 decision 5).** `settings.get`, `settings.set` and `settings.changed` carry five more fields; a 1.99 server omits them and ignores them in `settings.set`, so a client checks for 1.100 first.
  - `swap_after_transition` (bool): Settings › General's Swap after transition. Never refused.
  - `separate_files` `{enabled, on_hardware_limit}`: Settings › Recording › Separate files. `on_hardware_limit` is `ask` or `skip` (`cpu` is `invalid_params` until the CPU encoder for separate files exists; a value a later build saved reads as `ask`). `conflict` while a recording runs and it would change.
  - `replay` `{arm_on_start, length_secs, memory_mib, audio, folder}`: the replay buffer, with the bounds of Settings › Replay buffer (`length_secs` 10 to 1800, `memory_mib` 64 to 16384, else `invalid_params`). `folder` `null` or absent is the recording profile's folder; a relative folder is `invalid_params`, and one that is not local needs the irreversible-actions permission. Never refused while armed: a change applies at the next arm, and a running buffer keeps its settings.
  - `vertical_profile`: one recording profile with the `profiles` rules (its id, an absolute folder, the checks of Settings › Recording, an output size that fits the vertical canvas), or `null` when the vertical recording uses the main settings. Setting `null` removes the saved vertical settings. `conflict` while a vertical recording runs and it would change. Its folder joins the network check.
  - `vertical_stream`: the `stream` object of the vertical stream, `null` in `settings.get` when it is not set up. In `settings.set` it takes the `stream` patch shape; no server and no key are written or erased. `null` is `invalid_params` (removing it would erase the server the local user entered), a patch before the vertical stream is set up in the app is `conflict`, and so is a change while the vertical stream runs.
  - The patch is checked whole before anything is applied. Each change goes to the desktop app, which shows it and saves the file it owns (Settings › General, the profile's `recording.iso`, `recording-vertical` and `stream-vertical` sections, the replay settings file), and publishes `settings.changed`. A change made in the app publishes it too.
  - Stream destinations get no field: `stream.destination.set_enabled` (1.77) switches one on or off, and the app's Use on Go live switch now sends it. Their servers, keys and other settings stay the local user's.
- **Output starts, the virtual camera and crop (step 6, ADR-0164 decisions 3 and 4).** No new fields; the desktop app's Record, Go live, Start virtual camera and crop handles now send the methods a client sends.
  - Record sends `record.start {profile: "default", canvas}` with `iso` absent, and Go live sends `stream.start {canvas}`. `iso` absent or `null` follows Settings › Recording › Separate files; the earlier text that it meant `true` was wrong (it has followed the setting since the `recording.iso` section).
  - Refusals of `record.start`, `record.start_to_file` and `stream.start` that are the app's own checks stay `failed` and carry `data.reason`: `recording_blocked` (this computer cannot record or stream now, the text says why), `profile_problem` (the saved recording settings cannot be used), `streaming_off` (no destination of the canvas is on) and `vertical_not_set_up` (the vertical stream has no settings yet; only when a vertical canvas exists, else the answer stays `not_found`). A 1.99 server sends the same errors without `data.reason`.
  - Start virtual camera sends plain `vcam.start` after the app gave the host its camera settings; the size and frame rate stay the local user's (Settings › Virtual camera). A crop handle sends `item.set_crop` with its `gesture`.
  - The app shows each refusal as before: its own start shows Not started with the text, a stream key that is missing opens the key prompt, and a crop that is refused shows its text and puts the handles back.
- **Retarget (ADR-0164 decision 6).** `source.retarget` takes no new fields. For every caller the host looks the target up in its own list for the source's kind and takes the name, the app and the sound from there (the recent list and the source's hints use them); a target it does not list, an OS picker entry and a source with no target list are `not_found`. The desktop app's Source tab sends it with the ids of the row picked. A 1.99 server accepts an unlisted target.
- **Older servers.** A 1.99 server answers `invalid_params` for `gesture` on `item.set_crop`, `item.set_scroll`, `source.set_settings` and the transform methods, and ignores it on `item.set_style`. Check for 1.100 first.
- **As built (step 1).**
  - `rbs-api` `request.rs`: the `gesture` fields.
  - `rbs-studio-host` `control_api.rs`: `clear_window_gesture`, and `WINDOW_GESTURE` in `command.rs`.
  - `rbs-app`: `ui_gesture`, `preview_edit.rs`.
  - Tests: `crates/rbs-studio-host/tests/studio/scenes/part_two.rs` (`a_client_gesture_never_joins_a_window_step`), `rbs-api/tests/session.rs` (`the_protocol_minor_compares_as_a_number`).
- **As built (step 5).** `rbs-api` `types/output_settings.rs`, `SettingsPatch`; `rbs-studio-host` `control_api/api_output_settings.rs`, `Update::{SwapAfterTransition, SeparateFiles, ReplaySetup, VerticalProfile, VerticalStreamProfile}`, `UserSession::remove_section`; `rbs-app` `studio_ui/settings_mirror.rs`, `swap_setting.rs`, `replay_page.rs`, `destinations.rs` `dest_set_enabled`. Tests: `tests/studio/stream/output_settings.rs`, `settings_mirror` tests, `rbs-api/tests/json.rs`.
- **As built (step 6).** `rbs-studio-host` `api_convert.rs` `failed_because`, `control_api.rs` `record`, `api_answers.rs` `stream_to`, `api_vcam.rs` `vcam_start`, `failures.rs` `start_refused` (a refused or panicked window start still answers the window); `rbs-app` `studio_ui/output_calls.rs`, `crop_calls.rs`, `vcam_page.rs`. Tests: `tests/studio/record.rs`, `stream.rs`, `vcam.rs`, `scenes/part_two.rs`.
- **As built (step 2).** `rbs-api` `request/item_edits.rs`; `rbs-studio-host` `control_api/api_item3.rs`, `move_item_to`, `set_item_filled`, `set_shown_region`; `rbs-app` `studio_ui/item_calls.rs`, `scene_calls.rs`. Tests: `tests/studio/scenes/item_edits.rs`, `rbs-api/tests/json/transforms.rs`.

### Protocol 1.94: scrolling (ADR-0150)

- **Methods** (`control`): `item.set_scroll` (one undo step) and the live `item.scroll_pause`, `item.scroll_resume`, `item.scroll_restart`, `item.scroll_speed` (rows above).
- **Layout.** An item's `layout` in `source.list` and `source.changed` adds `scroll` (the same object as `item.set_scroll` takes; absent when the item does not scroll).
- **Topic `item.scroll_finished`** (`read`, state, one key per canvas): `{canvas, items}`, published once per run when a `repeat: "once"` scroll's picture has left its box, with every item that used the run, in id order. A restart or a scroll edit starts a new run that is reported again.
- **Older clients and servers.** A 1.93 client ignores `scroll` and the topic. A 1.93 server answers the methods `method_not_found`, omits `scroll`, and refuses the topic name.
- **As built.** `rbs-scene` `Layout::scroll`, `Scroll`; `rbs-sources` `scroll::{ScrollRuns, once_distance}`; `rbs-record` `Studio::scroll_control`, `ScrollControl`, `ScrollRefused`, `Studio::take_scroll_finished`, `ScrollFinished` (the studio wakes its control loop when a `Once` picture will have left); `rbs-api` `types::{ItemScroll, ScrollDirection, ScrollRepeat, ScrollStart, ScrollFinished}`, `request::{SetItemScroll, ScrollItem, SetScrollSpeed}`; `rbs-app` `Host::set_item_scroll`, `Host::api_scroll_control`, `EditKind::Scroll`. Tests: `rbs-sources/src/scroll.rs`, `rbs-record/tests/all/scroll.rs`, `rbs-record/tests/all/scroll_live.rs` (`live_calls_move_the_run_and_a_once_scroll_reports_its_end_once`), `rbs-api/tests/json.rs` (`scrolls_are_a_minor_addition_with_short_defaults`), `rbs-studio-host/tests/studio/api.rs` (`a_control_api_client_drives_the_studio`, the scrolling part).

### Protocol 1.38: open shadows

A recording profile and a stream `encoding` may carry `open_shadows`: a boolean. Absent means false, and the server omits it then, so a 1.37 client still reads the object. True lifts only the darkest tones of a Video encode; the file or stream stays Rec. 709 limited range, at 8-bit and at 10-bit. It does nothing while `delivery` is `"screen"`, and the value is still stored. Changing it does not restart an output that is already running.

### Protocol 1.36: layer ends (ADR-0084 Arrange)

`item.move` and `scene.move` accept `direction` values `front` and `back` in addition to `up` and `down`. For an item, `front` / `back` move it to the top or bottom among sources with a picture. For a scene, they move it to the start or end of the canvas's scene list. Already at that end answers `{}`. A 1.35 server that only knows `up` / `down` answers `invalid_params` for `front` / `back`.
