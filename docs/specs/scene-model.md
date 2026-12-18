# Spec: Scene model

- Status: Draft
- Owner crate(s): `rbs-scene`
- Related ADRs: [0013](../adr/0013-zero-cost-when-unused.md), [0015](../adr/0015-ui-design-rules.md), [0021](../adr/0021-scene-collection-model.md), [0039](../adr/0039-scene-source-types.md), [0051](../adr/0051-user-data-profiles-and-scene-collections.md), [0110](../adr/0110-canvas-layout-space.md)

## Purpose

The scene collection is the document the user edits: canvases, sources, scenes and the items that place sources in scenes (glossary: Scene collection). This spec defines its model, the invariants every edit keeps, undo, and how a scene becomes the flat layer list the compositor draws. The UI, the control API, scripts and remote panels all edit it through the same operations (vision, "Declarative scenes").

## Scope

In scope: the in-memory model, validated edits with undo, scene scopes and per-canvas layout (UI rule U15), flattening, which sources must be Active, and binding a collection to a media graph description. Nested scene items are unsupported (ADR-0188).

Out of scope, later changes:

- Applying the bound description through `rbs_graph::runtime::Controller` and delivering layer lists to running compositor nodes (engine wiring in `rbs-app`).
- The control API command schema; it maps one-to-one onto the operations here. The on-disk document format and its versioning are in the [user data spec](user-data.md) (ADR-0051); this crate provides the validating loader.
- Audio filters, per-source monitoring and mixer buses, transitions, groups, animation, keep-warm policy. Which node type a built-in source is and how instances are built: [scene sources](scene-sources.md).

## Contract

### Model (`rbs_scene::model`)

| Type | Contract |
| --- | --- |
| `CanvasId`, `SourceId`, `SceneId`, `ItemId`, `FilterId`, `GroupId` | Issued in increasing order per kind, never reused, so an undo restores an object under its old id. `from_raw` / `get` convert for documents and commands; the document must also store the id counters, or ids could be reused after a reload |
| `Canvas` | Name, `Size`, `layout_size` (ADR-0110: the pixel space stored layouts are written in; equal to `Size` until the picture size changes; `set_canvas_format` does not change it or the layouts), `FrameRate`, `program` scene, `preview` scene (studio mode when set), `master` volume and mute (ADR-0081; `MasterAudio`, linear `0..=1` like a source volume, default 1.0 and not muted; shared by preview and program, not held with the program copy), `globals` scene (ADR-0065: the canvas's global scene, whose items are drawn above and heard with every scene the canvas shows; `None` when it has none), `buses` and `sends` (ADR-0097 decision 9, ADR-0170: see `Bus`) |
| `Bus` | A named mix of a canvas besides its master (ADR-0097 decision 9, ADR-0170). `BusId` (never reused in the collection; `BusId::MAIN` = 0 is the canvas master, called `MAIN_BUS_NAME` = `"main"`, never stored as a `Bus`), unique `name` that is not `main`, `level` (`MasterAudio`: volume and mute), `filters` (ADR-0082 `Filter`, ids unique across the collection). `Canvas::master_filters` (scene format 38, ADR-0092 decision 6a) is `main`'s chain, run after the master volume and mute; the buses' and `main`'s chains are run as in the recording spec ("Bus filter chains"). A canvas has at most `MAX_BUSES` (6) buses with `main`. `Canvas::sends` maps a source to its `Sends`: linear send level per bus in `0..=1`, post-fader; only levels that differ from the default are stored (`main` 1.0, any other bus 0). The buses of the main canvas are the studio's; a canvas with `audio_from = main` keeps its own, ignored for audio. |
| `Source` | Name, node `type_id`, `Settings`, ordered `filters`, `audio: SourceAudio { volume, muted, sync_offset_ms, mixer_hidden, monitor }` (ADR-0059: `volume` a linear amplitude factor in `0.0..=MAX_SOURCE_VOLUME` (1.0), default 1.0 and not muted; ADR-0062: `sync_offset_ms` in `-MAX_SYNC_OFFSET_MS..=MAX_SYNC_OFFSET_MS` (200), default 0, positive delays the sound; ADR-0080: `mixer_hidden`, default false, keeps the source out of the Mixer and never changes the mix; ADR-0097: `monitor: SourceMonitor` `Off` (default), `Only` or `Also`, whether the source is heard on the monitor output). `glide: Option<SourceGlide { duration_ms, easing }>` (ADR-0100: optional override of the collection glide for this source's slide when it is in both the old and the new program scene; `None` uses the collection; same bounds and `GlideEasing` as the collection; a fade-in never uses it). `hints: BTreeMap<String, String>` (ADR-0077: `target_app`, `target_title`, what the source was pointed at, for finding it again; not settings, so the binder never compares them and changing them never restarts a source; ADR-0096: the hint `companion_of` (`COMPANION_OF_HINT`, a source id in decimal) marks an audio source as the "Capture audio too" companion of a picture source, so no scene format change; `visible_sources` leaves a companion out while its picture is not visible in the same result, and `delete_source` deletes the companions of the picture in the same undo record); `set_source_settings_and_hints` replaces settings and hints in one undo step). `record_separately: RecordSeparately { video, audio, video_as }` (ADR-0086: both false by default; the source's picture and its sound can each be marked for a file of their own; `video_as: VideoAs` is `Auto` (default), `Video` or `Image`, the picture file's form, ADR-0117 decision 1, kept only while `video` is set; the binder does not read the flag, so setting it adds no node). One source can be placed in many scenes and canvases; it runs as one instance, so it has one volume |
| `CollectionGlide` | Collection-wide morph on a program-scene change (ADR-0100): `duration_ms` in `0..=MAX_GLIDE_MS` (5000), default 400; `easing: GlideEasing` (`Linear` or `EaseInOut`, default `EaseInOut`). `0` jumps. **Duration** applies to slides without an override and to every fade-in; **easing** applies only to slides (fade-ins stay linear) |
| `CollectionTransition` | What a program-scene change looks like (ADR-0128): `kind: TransitionKind` (`Cut`, `Fade`, `Move` (default), `Swipe`, `Slide`, `Stinger` (ADR-0140); `#[non_exhaustive]`), the kind used in studio mode (the Transition rail's), `direct: TransitionKind` (ADR-0153; default `Move`), the kind used outside studio mode (`kind_for(studio_mode)` picks one), and each kind's own settings, shared by both, `fade: FadeSettings { duration_ms (300), easing (`Linear`), via: Option<[u8; 3]> (an opaque sRGB colour to fade through; `None` a crossfade) }`, `swipe` and `slide: SwipeSettings { duration_ms (500), easing (`EaseInOut`), direction: SwipeDirection (`Left` default, `Right`, `Up`, `Down`) }`, `stinger: StingerSettings { source: Option<SourceId>, cut_ms: Option<u32> }` (ADR-0140 decision 1: the media-file source played over the change, placed in no scene; `None` runs a Stinger change as a Cut; `cut_ms` from the start of the source's play range, `None` the found point). Move's settings are the collection glide, not a copy. Durations in `0..=MAX_GLIDE_MS`; 0 is a cut for every kind. `duration_ms(glide)` gives the selected kind's duration (0 for Cut, the glide's for Move, 0 for Stinger, whose duration is its file's play range); `from_legacy(glide)` is what a document of format 18 or older means: `kind` Move, or Cut when its glide is 0 ms, and `direct` Move. Implementation status: the model and format 19 are built; the studio runs Cut and Fade (binder `sync_transition`, [recording](recording/studio.md#transitions-adr-0128)); `via`, the sound ramps, Swipe, Slide and Move's fade-outs are not yet |
| `SceneCollection` | Canvases, sources, scenes, id counters, `glide: CollectionGlide` (ADR-0100; default 400 ms / `EaseInOut`) and `transition: CollectionTransition` (ADR-0128; default Move). `from_parts` takes the glide (or the default when a document omits it), `from_parts_with_transition` the glide and the transition; equality includes both. `missing_transitions() -> &MissingTransitions { kind, direct }` (ADR-0221 decision 9): the stored ids of collection slots whose kind is not installed; such a slot holds the `Cut` stand-in. `with_missing_transitions(m)` sets them on a loaded collection (`InvalidTransition` for an id on a slot that is not `Cut`); equality includes them |
| `Filter` | Node `type_id`, `enabled`, `Settings` (built-in filter types and their settings: [video-filters.md](video-filters.md)) |
| `SceneScope` | `Canvas(id)`: only that canvas shows it. `Shared`: every canvas may show it (U15) |
| `Scene` | Name, `scope`, `items` bottom first, `audio: Option<SceneAudio>` (ADR-0091: `None` is Shared levels; `Some` is Own levels, a map from `SourceId` to `SceneLevel { volume: Option<f32>, muted: Option<bool> }`, an absent entry or field using the source's own value; every key names an existing source; a canvas's global scene never has it); `transition_in: Option<SceneTransition>` (ADR-0135 decision 8: the transition into this scene, `SceneTransition { kind: Option<TransitionKind>, duration_ms: Option<u32> }`, an absent part taking the collection's; `None` when empty); `transition_in_missing: Option<String>` (ADR-0221: the stored id of a kind that is not installed; `transition_in.kind` is then the `Cut` stand-in) |
| `SceneItem` | `content` (`Source` in valid collections; the retained compatibility variant `ItemContent::Scene` is rejected by ADR-0188), `visible`, `show_for_ms: Option<u32>` (ADR-0105: absent, or `1..=MAX_SHOW_FOR_MS` (600000); document state, one undo step via `set_item_show_for`; the eye stays `visible`; setting a duration never sets a show style, ADR-0261), `show_style: Option<ShowStyle { enter, exit }>` (ADR-0252: how the item appears and disappears for timed show and the eye; each `ShowMotion { kind, duration_ms, easing, direction }` has a type id `kind` (`SHOW_MOTION_KINDS`: `cut`, `fade`, `slide`, `zoom`; another id is kept and drawn as a cut, `is_cut`), `duration_ms` in `0..=MAX_GLIDE_MS`, `GlideEasing` and `SwipeDirection` (read only by `slide`); `None` cuts; one undo step via `set_item_show_style`, `InvalidShowStyle` out of range; a member of a group with group Scroll may not use `slide` or `zoom`, checked with the group invariants, so `set_group_scroll` is refused too while a member does), `locked` (ADR-0059: the item cannot be selected, moved, resized or cropped with the pointer on the picture panel; Properties, the control API, undo and layer order still change it; no effect on flattening, binding or the engine), default `layout`, `overrides: BTreeMap<CanvasId, Layout>`; `layout_on(canvas)` picks the override or the default |
| `Layout` | Box at `position` (top-left, canvas pixels) of `size` (negative flips), rotated clockwise by `rotation` degrees about its centre; `crop` in source pixels; `opacity` 0..=1; `style: ItemStyle` (ADR-0053): `shape` (`Shape::Rectangle { radius }`, `Circle`: the largest circle centred in the box, `Ellipse`: fills the box, `Triangle`: tip on the top edge and base along the bottom, `Arrow`: pointing toward the right edge), `border: Option<Border { width, color, gradient: Option<BorderGradient { color2, angle, motion: Option<GradientMotion { kind: Slide | Rotate, speed }> }> }>` (ADR-0214: a linear gradient from `color` to `color2` across the item's box, `angle` -360..=360 degrees, 0 top to bottom; `Border::with_gradient`; scene format 34 only when a border has one, 35 when it moves: `BorderGradient::with_motion`, slide 0.05 to 4 cycles per second, rotate 5 to 360 degrees per second, `GradientMotion::is_valid`), `shadow: Option<Shadow { offset, blur, color }>` (saved, not drawn yet); lengths in the item's box units (those of `size`), colours sRGB `[u8; 4]` with straight alpha; `ItemStyle::is_valid` (finite, radius and blur not negative, border width above 0), `is_plain` (the default); `scroll: Option<Scroll>` (ADR-0150, `None` from `Layout::new`): `direction` (`ScrollDirection::Left`, `Right`, `Up`, `Down`, in the box's own frame), `speed` (layout units per second, `MIN_SCROLL_SPEED..=MAX_SCROLL_SPEED`, 1 to 4000), `gap` (layout units between copies, `0..=MAX_SCROLL_GAP`, 16384), `repeat` (`ScrollRepeat::Loop` or `Once`), `start` (`ScrollStart::Inside` or `Outside`), `fade` (layout units at both ends of the window, `0..=MAX_SCROLL_FADE`, 2048) and `ramp_ms` (`0..=MAX_SCROLL_RAMP_MS`, 5000; `DEFAULT_SCROLL_RAMP_MS` 300 from `Scroll::new`), `on_return` (`OnReturn::Restart` from `Scroll::new`, or `Continue`; `Resume` is not valid; ADR-0152 decision 6, part of the `ScrollKey`, `ScrollKey::continues`); `Scroll::is_valid` checks the ranges, `scaled(factor)` multiplies speed, gap and fade, `clamped()` brings them into range. `placed_in` and `stored_in` (ADR-0110) scale the scroll with the box; `stored_in` clamps it. `Layout::fit(box_w, box_h, source_w, source_h)` is the largest centred box with the source's aspect ratio (letterbox or pillarbox). `Layout::flipped_horizontally`/`flipped_vertically`/`turned`/`fitted`/`centred`/`transform_reset`/`normalised`/`flip_state` (ADR-0084, `rbs-scene` `arrange.rs`): flips mirror as seen on the canvas (width or height negated, rotation negated) and return the normal form (height not negative, a vertical flip is a negative width with the rotation turned 180°, rotation in `0..360`); `fitted(canvas, picture, Fit|Fill|Stretch)` uses the rotated bounding box and keeps flips. `Layout::recrop(source, crop)` (ADR-0058) is the same layout with a new crop on a `source` (width, height) picture, the box changed so a source pixel keeps its size on the canvas and the part that stays keeps its place (rotation and flips included); `None` for a crop that leaves less than one pixel (`Crop::fits`), an empty source or values that are not finite; when the current crop does not fit the source, the scale comes from the whole picture and the box keeps its centre |
| `Settings` | `BTreeMap<String, SettingValue>`; values `Bool`, `Int`, `Float` (finite), `Text`. Schemas come with the plugin SDK |

`Canvas::new`, `Source::new`, `Filter::new`, `Scene::new` and `SceneItem::new` build model values for documents (edits issue ids themselves).

`Scene.groups` stores its ordered group records (`GroupId`, name); each
`SceneItem.group` is an optional id of a group in that same scene (ADR-0182).
The group counter is persisted and never reused.

### Loading (`SceneCollection::from_parts`)

`from_parts(canvases, sources, scenes, IdCounters) -> Result<SceneCollection, SceneError>` is the validating loader for documents. It trims names, refuses duplicate canvas, source, scene or item ids (`DuplicateId`; items are unique across all scenes), raises each counter above the highest id in use (`IdsExhausted` when no id is left), and checks every invariant below on the result. `id_counters()` returns the counters a document stores. A test rebuilds collections from their parts and checks equality and counters.

**ADR-0188 contract.** Before all other model invariants,
`from_parts`, `from_parts_with_glide` and `from_parts_with_transition` reject
any `ItemContent::Scene` with `SceneError::NestingUnsupported`, displayed as
"Scenes cannot be placed inside other scenes." Scope, cycles, nesting depth,
layer limits and other model invariants must not mask this error. The retained
enum variant is for source compatibility, not a valid placement.

### Edits (`SceneCollection`)

Canvases: `add_canvas`, `remove_canvas`, `rename_canvas`, `set_canvas_format`, `set_program`, `set_preview`, `set_canvas_master_volume`, `set_canvas_master_muted` (ADR-0081: live controls with a record of their own that expects and replaces only `master`; `ReplaceCanvas` and every other canvas record ignore `master` when they check what they expect and keep the current one, so a fader move never makes an earlier rename conflict or come back; removing a canvas removes its master and undoing the removal restores it), `set_canvas_follow(canvas, follow, fallback)` (ADR-0093: the canvas shows the program scene of `follow`; `InvalidFollow` when it follows itself, an unknown canvas or another follower, when the followed canvas follows, or when a `Fallback::Scene` is not one the canvas may show or the canvas follows nothing; `followed_programs(last)` gives the scene each follower shows now: the followed program scene when the follower may show it (U15), else its `fallback`, `KeepLast` taking `last` then the canvas's own program; `Canvas` also holds `audio_from`, `Main` only for now), `auto_layout(canvas, scene, mode, picture, focus)` (ADR-0093 decision 4: gives each visible source item of the scene a layout for the canvas, in one undo step; `picture` is the source's uncropped size, `None` keeps the item; modes `Fit` letterboxes, `Fill` covers the canvas and cuts the picture (crop) around the item's `focus`, `Stack` puts the visible items in equal bands from top to bottom, the lowest layer first; rotation and flips of the old layout are dropped; the pure arrangement is `rbs_scene::auto_layout`), `set_globals` (ADR-0065; `globals_of(canvas)` and `is_global_scene(scene)` read it; `showable_scenes(canvas)` is `scenes_for(canvas)` without the global scene, for scene lists, switching and program fallbacks). Buses (ADR-0097 decision 9, ADR-0170): `add_bus(canvas, name)` (at the end, full volume, no sends or filters; `DuplicateName` for a name in use or `main`, `TooManyBuses` past `MAX_BUSES`), `remove_bus` (with its filters and every send to it, in one record restored by its undo; whether an output uses it is the host's check, ADR-0097 decision 12), `rename_bus`, `set_bus_volume`, `set_bus_muted` (live controls like the canvas master: `ReplaceCanvas` and `rename_bus` keep the current level and every canvas record keeps the current buses and sends), `set_send(canvas, source, bus, level)` (`main` included; `UnknownBus`, `UnknownSource`, `InvalidVolume`), bus filters (ADR-0097 decision 6, ADR-0092 decision 6a; `main` is `BusId::MAIN`, whose chain is `Canvas::master_filters`): `add_bus_filter(canvas, bus, type, settings)` (at the end, enabled; answers the new `FilterId`), `remove_bus_filter`, `set_bus_filter_enabled`, `move_bus_filter`, `set_bus_filter_settings`, `set_bus_filter_live` (a field edit like `set_filter_live`), each one undo step whose record (`BusOp::SetFilters { canvas, bus, expected, new }`, for a bus and for `main`) expects and replaces only that chain's filter list, so a bus level edit, a rename or a canvas record never conflicts with it; `rename_bus`'s record (`BusOp::Replace`) keeps the bus's current level and filters like the level, so undoing a rename after a filter edit keeps the filters (`UnknownBus`, `UnknownFilter`, `IndexOutOfRange`); `ReplaceCanvas` and every other canvas record keep the current `master_filters` like the buses; `filter_owner(id)` answers `FilterOwner::Source(id)` or `FilterOwner::Bus(canvas, bus)`; and the queries `buses(canvas)`, `bus_by_name(canvas, name)` (outputs store names), `bus_name`, `sends(canvas, source)`. Bus level and send records are field edits and count in `LevelEdits::master` with the canvas master. `delete_source` removes the source's sends on every canvas in its record; its undo puts back the sends to buses that still exist. Collection: `set_glide(glide)` (ADR-0100: replaces `CollectionGlide`; one undo step; `InvalidGlide` for `duration_ms` above `MAX_GLIDE_MS`), `set_transition(transition)` (ADR-0128: replaces `CollectionTransition`; one undo step; `InvalidTransition` when a duration is above `MAX_GLIDE_MS`; `UnknownSource` for an unknown stinger source; a slot keeps its missing id while it stays `Cut`), `set_transition_with(transition, missing)` (ADR-0221 decision 10: `missing` may only drop the collection's own ids; the ids change in the same undo step). The stinger source is never placed (ADR-0140 decision 1): an edit after which `placed_stinger()` names it while it did not before (an `add_item`, a paste, a duplicate or making a placed source the stinger) is refused with `StingerPlaced`; a loaded document that already breaks the rule stays editable. `delete_source` of the stinger source clears `stinger.source` in the same undo step. Sources: `add_source`, `delete_source` (removes it from every scene), `rename_source`, `set_source_settings`, `add_filter`, `remove_filter`, `set_filter_enabled`, `move_filter`, `set_filter_settings` (ADR-0062), `set_source_volume`, `set_source_muted` (ADR-0059), `set_source_sync_offset` (ADR-0062), `set_source_mixer_hidden` (ADR-0080), `set_source_monitor` (ADR-0097), `set_source_glide` (ADR-0100: sets or clears `Source.glide`; one undo step; same bounds as the collection), `set_source_record_separately` (ADR-0086: sets `Source.record_separately`; one undo step; both false is the default and the binder does not read it). Scenes: `add_scene`, `duplicate_scene` (new scene and item ids, the same sources, layouts and levels; refused for a canvas's global scene), `set_scene_own_levels(scene, audio)` and `set_scene_shared_levels(scene)` (ADR-0091: one undo step each, with a record that checks only the mode and keeps the entries current when applied, so live level edits never make it conflict; `GlobalScene` for a global scene), `set_scene_level(scene, source, level)` (ADR-0091: sets or, with `None`, removes one entry; `SharedLevels` while the scene is in Shared levels, `InvalidVolume` out of range; its record covers only that entry; the app keeps it for `reset_source` and drops it for live edits), `placed_sources(canvas, scene)` (every source the scene places, global included, hidden items too), `heard_levels(canvas, scene)` (the sources' own levels for those sources: what Own levels start with), `program_levels(canvas)` and `heard_audio(canvas, source)` (the program scene's entry over the source's own volume and mute: what the canvas's mixer gives the source). `delete_source` removes the source's entries in the same record and its undo puts them back into scenes still in Own levels; every other scene record ignores `audio` except the removal of a scene, whose undo restores the scene with it. `remove_scene`, `rename_scene`, `set_scene_scope`, `set_scene_transition(scene, transition)` (ADR-0135: sets or clears `transition_in` as one undo step; an empty override is stored as `None`; `InvalidTransition` for a duration above `MAX_GLIDE_MS`; `duplicate_scene` and scene copies keep it, with its missing id), `set_scene_transition_with(scene, transition, missing)` (ADR-0221: keeps the scene's missing id only when `missing` is that id and the kind stays `Cut`; one undo step). Items: `add_item` (at an index or on top), `remove_item` (one item, from this scene only; used to move items), `remove_from_scene(item)` (ADR-0065 decision 7, ADR-0142: Remove from scene, one undo record answering `Removed { source_deleted, deleted_sources, removed_items }`: at the source's last placement in any scene, global scenes included, it is `delete_source` with its companions; otherwise the item goes, and when its scene no longer draws the source (no other item of it in the scene, whatever the items' visibility) the companions' items placed directly in that scene go too, a companion left placed nowhere being deleted; other scenes never change; the host labels the history entry from the result), `move_item`, `set_item_visible`, `set_item_locked`, `set_item_layout` (default or for one canvas), `clear_item_layout`, `resize_text(item, settings, layout)` (ADR-0129 decision 12: the item's source settings and its default layout as one undo step, an `Op::Batch` of `ReplaceSource` and `ReplaceItem`), `set_scene_items(scene, items)` (ADR-0151: replaces every item of the scene, in order, as one undo record that expects the scene's whole item list; an item that stays keeps its content, an item not in the scene now keeps its id only when the collection issued it and no other item uses it, and no id appears twice; otherwise `UndoConflict` and nothing changes; the invariants are checked as for every edit).

**ADR-0188 edit preflight.** `add_item`, `set_scene_items`,
clipboard/paste, `duplicate_scene`, `duplicate_scene_with_copies`, and every
other item replacement, copy path, user edit or batch reject any would-be
`ItemContent::Scene` with `NestingUnsupported` before publishing a change,
issuing an id, recording history or performing side effects. Undo and redo
from valid state cannot introduce a scene item; a refused record leaves the
collection unchanged. Hold, transition and replay snapshots are built only
from valid state and cannot introduce one. Copies, paste, undo and redo
continue to work for supported state.

Every edit returns an `Undo`. `SceneCollection::undo(record)` applies it and returns the record that redoes it. `generation()` increases by one on each committed edit, a field edit included, and never on a refused one. It is the collection's revision: a reader that kept the value it last saw (the control thread's source rows, audit F-10) can tell that nothing changed without comparing content. It is not stored in the file and it is not part of equality. `level_edits()` counts, among those edits, the field edits whose records only set sources' audio (`source_audio`) and those that only set canvas masters (`master`); a batch of both kinds counts in neither. `LevelEdits::others(generation)` is then a revision of everything else, so a reader can tell that a fader step moved only levels and patch the rows it shows instead of rebuilding them (audit F-10). An item is found through an id-to-scene index kept beside the scenes, and a scene list sorts through an index of that canvas's order. Neither index is stored in the file. Records form a stack: applied in reverse order they restore every earlier state exactly. Every record carries the state it expects to find (for replacements, the whole current canvas, source, scene header or item; for moves, the current index), so a record used out of order is refused with `UndoConflict` instead of reverting later changes, never applied half-way. `Undo` is opaque for now; a serialisable operation type comes with the control API schema.

Names are trimmed of surrounding whitespace on input.

`set_program` and `set_preview` change the document (which scene a canvas shows is saved) and return an `Undo` like any edit, but they are live actions: the control API does not put them on the user's undo stack, so undoing a layout change can never cut the program (ADR-0021).

Volume, mute (ADR-0059) and the sync offset (ADR-0062) are live controls too: `set_source_volume`, `set_source_muted`, `set_source_mixer_hidden`, `set_source_monitor` and `set_source_sync_offset` (`InvalidSyncOffset` out of range) return an `Undo` with a record of their own that expects and replaces only the source's `audio`, and the application keeps them off the user's undo stack. Every other source record (rename, settings, filters, the whole-source replacement) ignores `audio` when it checks the state it expects and keeps the current `audio` when it applies, so a fader move or mute between an edit and its undo neither makes the undo conflict nor brings the old volume back. The binder ignores `audio` (no new source node); the application sends it to the mixer strip of the source (recording spec, `Studio::set_mix`).

`Filter::live` (ADR-0202, default empty) holds the values of a filter type's live toggles beside `settings`; it wins over a key of the same name there (`Filter::effective_settings()` is what the binder compares and the node gets). It is not part of any undo record: `replace_source` and the apply of `Op::ReplaceSource` copy each filter's current `live` into `expected` and `new` by `FilterId` (as `audio` is copied per source), and a filter the slot no longer has keeps the value in the record, so undoing a remove brings its value back. `set_filter_live(source, filter, key, value)` is a field edit (`Op::SetFilterLive`, no copy of the collection) whose record the host drops; the scene file stores it as `live` per filter (format 33, written only when a filter has a live value).

`Scene::active` (ADR-0195, default true) takes a scene out of next, previous and slot navigation; it never changes the picture. `set_scene_active(id, active)` is one undo step. `next_active(canvas, anchor, step)` wraps over `showable_scenes`, skips inactive scenes and accepts an inactive or absent anchor (`NoOtherActiveScene` when none is left); `scene_at_slot(canvas, n)` counts the full list and answers `SceneInactive` for an inactive scene. `Undo::deactivates()` lists the scenes an undo record would make inactive, so the host can refuse one that takes an on-air scene off the air. The model does not know what is on air; the host refuses.

Equality of collections compares content and ignores id counters (undo does not wind them back).

### Invariants

Checked after every edit on the would-be result; a refused edit leaves the collection unchanged. Each is covered by a test in `crates/rbs-scene/tests/collection.rs`.

1. Names are non-blank and unique among canvases, among sources and among scenes.
2. Node type ids are reverse-DNS; float settings are finite. A source's volume and a canvas's master volume are finite and in `0..=1` (`InvalidVolume`).
3. Canvases are at least 1x1, at most `MAX_CANVAS_SIDE` (16384) pixels on a side and at most `MAX_FRAME_RATE` (1000) frames per second (`CanvasTooLarge`, `FrameRateTooHigh`).
4. Every item refers to an existing source; every override and canvas scope refers to an existing canvas.
5. Layouts are finite with opacity in 0..=1 and a valid style. A scroll is valid (`Scroll::is_valid`) or the layout is refused (`InvalidLayout`), on the default layout and on every per-canvas override. A canvas `layout_size` has the same bounds as its picture size (not empty, at most `MAX_CANVAS_SIDE`). Stored boxes may lie outside the layout space. Per-canvas overrides are in their canvas's layout space; the default layout is read in the space of whichever canvas draws it, and an edit to it is stored in the space of the canvas it was made on (ADR-0110).
6. A scene contains only source items; a scene item is `NestingUnsupported` (ADR-0188). No scene flattens to more than `MAX_LAYERS` (4096) layers, counting hidden items (so showing an item never fails). The layer bound is checked on every edit. `MAX_NESTING_DEPTH` does not govern valid collections.
7. Scope (U15): a canvas shows only its own and shared scenes as program or preview.
8. Per-canvas layouts exist only for canvases that may show the scene (a scene scoped to canvas C has overrides for C only). Filter ids are unique across the collection.
9. Removing a canvas is refused while scenes are scoped to it; its per-canvas layouts are dropped (and restored by undo). Removing a scene clears it from program and preview (restored by undo), and deletes every source it leaves placed nowhere, with its companions, except the stinger video and the sources the caller keeps (ADR-0260; `remove_scene(scene, keep)` returns them; restored by undo). Deleting a source removes all its items (restored in their original positions by undo). Removing a global scene clears the canvas's `globals` (restored by undo, refused with `UndoConflict` when the canvas has another global scene by then). Removing a canvas removes its global scene with it (restored by undo); other scenes scoped to it still block the removal.
10. Global scenes (ADR-0065): the global scene of canvas C is scoped `Canvas(C)` and is not the program or preview scene of any canvas (`GlobalScene`). A scene the canvas may show and the global scene together flatten to at most `MAX_LAYERS` layers (`TooManyLayers`). The global scene's name is left out of the scene-name check (rule 1), since it is never listed.
11. Buses (ADR-0170): at most `MAX_BUSES` per canvas with `main`; ids issued, unique and not `main`; names non-blank, unique on the canvas and not `main`; levels and send levels in `0..=1`; sends only from existing sources to existing buses of that canvas (`TooManyBuses`, `DuplicateId`, `DuplicateName`, `InvalidVolume`, `UnknownSource`, `UnknownBus`). Covered in `crates/rbs-scene/tests/buses.rs`; bus edits are not yet in the property test or the out-of-order record test below.
12. Groups (ADR-0182): a scene's `groups` have unique, issued ids and non-blank names unique in the scene; every item's `group` names a group of its own scene; a group has at least two members and its members are contiguous in layer order (`UnknownGroup`, `GroupTooSmall`, `GroupNotContiguous`, `GroupScope`, `DuplicateName`). A group left with one member after an edit is dissolved in the same step; `add_item` and copies never land inside a block and a copy never carries the original's `group`; `duplicate_scene` gives the copy fresh group ids. Group edits are `SceneCollection::group_items`, `ungroup` and `rename_group` (records `SetSceneItems` and `SetGroups`). Covered in `crates/rbs-scene/tests/groups.rs`; groups are not yet in the property test below.

A property test applies random sequences of every edit kind, checks that refused edits change nothing and every reachable state flattens on every canvas, then undoes everything back to the start and redoes it to the end, comparing every intermediate state. Another test checks that each kind of record is refused when used out of order.

`crates/rbs-scene/tests/nesting_refusal.rs` covers the loader entry points,
refused add and replacement without consuming ids, and valid undo and redo.
Further conformance coverage is needed for every paste, duplication and batch
path and for held, transition and replay snapshots. Undo, redo, held,
transition and replay snapshots must preserve the invariant for supported state.

### Group Properties and Scroll (ADR-0184, ADR-0185)

**Implemented; independently reviewed 2026-11-25** (ADR-0185 decision 6).
The scene model stores and validates group Scroll, applies group duration edits,
and refuses regrouping. The binder marks the drawn members of a group with group
Scroll on a bound compositor (`BoundLayer::group`: window, scaled Scroll, or the
`SpanRefusal` that draws it transparent, also in `BindProblem::GroupSpanRefused`)
under `SceneBinder::with_span_limits`; the studio composes them (gpu-compositor
spec); the host edits them through `group.get` and `group.apply` (protocol 1.111).
A `Group`
adds an optional saved Scroll per `CanvasId`, with no default layout and no
inheritance between canvases. Its settings use the Scroll fields and validation
of `Layout`, except that group Scroll has no `on_return` field: its run ends
when no rendered snapshot uses it. A key must name an existing canvas allowed
to show the scene. Removing a canvas removes its entries in the same undo
record; undo restores them. Duplicating a scene copies the settings under the
new group ids; ungrouping or dissolving a group removes them, and undo restores
them. A newly created group with no previously grouped members starts without
Scroll. ADR-0186 refuses regrouping any already-grouped item rather than
merging groups.
ADR-0187 adds a session-only settings generation for run identity, issued on
every effective saved settings change, Undo and Redo but not a no-op. It is
not stored in the scene document or undo record. The studio host's allocator
never reuses generations in its lifetime, including across collection
switches; restored and duplicated groups get fresh generations. Held and
outgoing snapshots retain their captured settings and generation.
Settings and membership are part of the relevant expected
values in undo records, so out-of-order undo refuses without a partial edit.

`group.apply` validates the complete expected membership and operation on the
control thread and commits a batch as one model edit, or changes nothing. A
duration edit sets the individual members' `show_for_ms` in one record; Show
uses the existing host cue map instead and never changes the document. Group
layout edits start from each member's `layout_on(canvas)`, write an override
only on that canvas and preserve every other layout. They refuse a member that
cannot take the requested operation rather than skipping it. Group Scroll is
group state, not a bulk edit of its members' layout Scroll.

The render plan replaces a scrolling group's contiguous source-item block with
one composite layer at that block's stack position. It keeps a separate snapshot
for every rendered occurrence, since program, preview, held and outgoing
occurrences can have different transforms or member state. It includes exactly
those members the existing `visible || cued` rules draw, in bottom-first
order; hidden members still contribute to the window bounds. Nested scene
composition is not supported (ADR-0188). The compositor contract defines
the rectangle, rendering, resource limits and failure handling. Non-scrolling
groups retain the existing flattening path and add no scheduled work.

[Flattening and graph binding](scene-model/flattening-and-binding.md) describes flattening and the graph binding (`rbs_scene::binder`).

### Copies, resets and attribute groups (ADR-0133)

- `SceneCollection::duplicate_source(item, copies, source_fields)` copies the sources in `copies` (`SourceCopy { from, name, standby, muted }`, chosen by the host): the first is the item's source, placed directly above it with the same layout, overrides, visibility, lock and timed show; the rest must be its companions, each placed above its original's item in that scene, else above the first copy. Copies get new source and filter ids; `companion_of` points at the copied picture or is dropped; key links (`source_fields`: the filter setting keys of kind source, from the host's catalogue) that name a copied source are rewritten. A scene in Own levels gives each copy its original's entry. One undo record.
- `SceneCollection::duplicate_scene_with_copies(scene, name, copies, source_fields)` is a scene copy whose items point at the copies; its own levels are re-keyed to them. One undo record; refused for a global scene.
- `AttributeGroup` names the groups of Reset source and Paste attributes. Item groups (`Transform`, `Crop`, `Opacity`, `Style`, `Scroll` (ADR-0150; UI name "Scroll", default none)) write the item's layout on one canvas (its override when it has one). Source groups: `VideoFilters`, `AudioFilters`, `Options` (only `rbs_sources::option_keys`; the other keys are identity), `Region` (region, and Display chrome for a display), `Glide`, `RecordSeparately` (the feeds the target has). `Sound` (volume, mute, monitor) and `SyncOffset` are live: written outside the undo step and never chosen by default. `mixer_hidden`, hints, name, ids, `visible`, `locked`, `show_for_ms` and scene levels are in no group; a unit test destructures the structs so a new field must be classified.
- Reset and paste are compositions made by the application, as looks are: checked per target, applied all or nothing as one undo step, then the live writes.

### Looks (`rbs_scene::look`, ADR-0075)

A `Look` is a preset: an `id` (`builtin:<slug>` for built-in ones), a `name`, a `LookGroup` (`Color`, `Effect`, `Shape`), an optional `ItemStyle` and a list of `LookFilter { type_id, settings }`. `look::built_in()` returns the built-in looks (Warm, Cool, Vivid, Muted, Black and white, Soft contrast, Soft blur, Sharpen, Green screen, Circle, Circle with border, Rounded corners, Rounded with frame, No shape) and `look::find(id)` finds one by id.

Applying a look is a composition of ordinary edits, made by the application, not a new `SceneCollection` method: the style replaces the item's style on the edited canvas; a filter of a named type already on the source has its settings replaced and is enabled, otherwise the filter is appended; filters not named are untouched. Nothing refers to the look afterwards, so the saved collection and the control API do not change. The application validates all values first, rolls back on failure, and records one undo step. `rbs-scene` does not depend on the filter catalogue; a test in `rbs-sources` checks every built-in look against it.

### Proposed placement-address contract (ADR-0189; not implemented)

The scene model already separates a shared `SourceId` from a placement
`ItemId`; this proposal changes no model type, invariant, document field or
format. Control requests and UI state must preserve the selected `ItemId`
where an operation has an item effect. A repeated placement is independently
selectable and highlighted. A group selection remains identified by its scene,
group and complete member item-id set (ADR-0184); it is not reduced to one
member's source id.

Source-owned data remains shared across every placement: settings, filters,
audio/playback state, capture region, chrome and other `Source` attributes.
Placement-owned data remains local to one `SceneItem`: layout, crop, style,
visibility, lock and item attribute groups. Thus applying a Look with an item
selector changes the selected item's style and the shared source's filters;
reset/copy operations use the selected item for item groups and the source for
source groups. `item.fit_text_box` retains its existing source-wide box fit
effect, while `item.set_filled` retains shared fill and item-specific border
effects.

An explicit item selector resolves exactly one existing source placement. It
must not fall back to another placement. The source named by the request must
match the item's content, and an explicitly named scene must own that item.
An unknown item is `not_found`; a source/item or explicit-scene mismatch is
`invalid_params`. When the selector is omitted, callers retain existing
source-addressed resolution. For legacy `Host::item_of` lookup, this is the
first matching item in the edited scene (preview in studio mode, otherwise
program), falling back to the canvas's global scene only when there is no
edited-scene match; if both contain the source, the edited-scene item wins.
Explicit `scene` behavior remains method-specific and unchanged. An item in the
canvas's global scene is selected by item id without exposing that internal
scene as a showable scene. Existing method-specific canvas, gesture, sequence,
undo and response semantics stay intact.

All affected source and item state is validated before publishing the edit.
Authorization and on-air checks cover every source and placement effect;
mixed operations cover both. Item locks continue to block pointer selection,
movement, resizing and cropping on the preview panel, not Properties, control
API, undo or layer-order edits.
Group move/resize retain ADR-0184's explicit locked-member rule. A refusal
leaves the collection, clipboard, history and emitted events unchanged.

**Capture-region behavior (owner decision, 2026-11-25).** When a shared source
region changes, only the selected placement's box is re-aspected, following
ADR-0178: it keeps its centre, area, rotation and flips and takes the visible
picture's aspect. The source pixels and region remain shared; other placements
are not re-aspected. `source.reset` of the `region` group follows the same
selected-placement behavior. This contract remains proposed with ADR-0189.

`source.paste_attributes` keeps its existing multi-target `items` contract:
item groups apply to each listed placement, while a source group such as
`region` applies once per source. Legacy region paste changes shared source
state without re-aspecting any item. Requests without a new opt-in must retain
this behavior. Owner input is needed on whether to keep all paste requests
unchanged, add an opt-in to re-aspect every listed placement of each affected
source, or add an opt-in naming one item from the list per affected source and
re-aspect only that item. The opt-in request shape is unresolved.

This contract is proposed, not implemented. It must be independently reviewed
with ADR-0189 and the control API and UI contracts before implementation. No
scene-format change is proposed.

## Errors and failure behaviour

`SceneError` (non-exhaustive): unknown ids, `DuplicateName`, `DuplicateId`, `CanvasTooLarge`, `FrameRateTooHigh`, `EmptyName`, `BadTypeId`, `EmptyCanvas`, `InvalidLayout`, `InvalidSetting`, `NestingUnsupported` (ADR-0188), `TooManyLayers`, `DuplicateFilter`, `ScopeViolation`, `IndexOutOfRange`, `CanvasHasScenes`, `GlobalScene` (ADR-0065), `UndoConflict`, `IdsExhausted`. Legacy nesting-specific variants may remain for source compatibility but do not replace `NestingUnsupported` for a scene item. Edits never panic.

## Performance requirements

Control thread only, user-paced. An edit clones the collection, applies the change and validates the result, which is O(size of the collection); collections hold hundreds of objects. A field edit (the source `audio` and canvas `master` records, alone or in a batch of them, with a new value already in range) is applied in place instead, with no copy and no walk: it cannot break an invariant, a single record is refused before it writes, and a batch refused part-way performs the inverses it already has, so it is still all or nothing (audit F-09; `benches/edit.rs`: a volume edit on 300 sources went from about 105 µs to about 60 ns). Nothing here runs per frame: the graph binder recomputes layer lists only when the collection or the shown scenes change.

## Implementation status

What is built, as the status page summarised it on 2026-12-04.

- **Source transform commands** (from the status page, 2026-12-04): ADR-0084 Accepted 2026-11-10. Transform, Arrange (incl. front/back, protocol 1.36), Visibility, Source and Remove as menu submenus; Properties icon row is 90° only (180° is two clicks). Locked sources disable transform UI. Multi-selection still deferred
- **Group Properties and group Scroll** (from the status page, 2026-12-04): ADR-0184 to ADR-0188 and ADR-0193 Accepted. Protocol 1.109 `group.get` / `group.apply`, compositor group spans, binder marks, studio runs and failure reports, Properties group view (specs: scene-model, gpu-compositor, ui-design-system, user-data format 31). Still to do: ADR-0193's before/after measurements, hot-path review and human approval

## Open questions

- Per-canvas visibility of an item in a shared scene (U15): the override could become `{layout, visible}`.
- How layer lists reach running compositor nodes (a control message at the swap, or node settings), and when compositor `reserve_layers` runs for a larger list.
- Descriptors are looked up once per bound node; replacing an installed node type needs a rebind policy (for example remove and re-add the affected nodes).
- Audio: per-source monitoring, mixer buses, keeping preview audio warm, audio filters.
- Transitions between program scenes and "keep warm" for preview scenes.
