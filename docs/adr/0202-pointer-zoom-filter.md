# ADR-0202: Pointer zoom, a filter that zooms in and follows the pointer

- Status: Accepted (2026-11-28)
- Date: 2026-11-28
- Deciders: Salih (owner)
- Builds on: ADR-0165 (pointer host service, picture mapping), ADR-0013 (zero cost when unused), ADR-0060 (shortcuts), ADR-0062 (filter API), ADR-0162 (extension-ready registries)
- Touches when built: `video-filters.md` (a new pointer type, three small host-service rules), `rbs-params` (a live toggle), `control-api.md` (one live method), `shortcuts.md` (one command), `scene-model.md` and the scene file format (`FilterDoc.live`)

## Context

Tutorials and demos on a Screen capture or Window capture often need a close-up of where the presenter works: the picture zooms in and the view glides after the mouse, then zooms out again. The owner asked for it on 2026-11-28.

How OBS users do it: the *zoom-to-mouse* Lua script polls the cursor through FFI every tick and rewrites the scene item's crop and transform. It edits the item itself (so undo, other scenes and saved layouts see a changing crop), it has no dead zone or real easing, it needs per-monitor setup, and it breaks on window captures that move. Desktop tools (Screen Studio, macOS Zoom) zoom the real screen, so the presenter sees it too, or they only work on a recording after the fact.

RBS already has what this needs (ADR-0165): the pointer position in the picture's own pixels for display and window captures (window moves and covering windows handled), timestamped and aligned with the frames, served to filter types that declare `Needs::POINTER`, with a pass-through when they draw nothing.

## Decision

1. **A pointer filter type `org.rbs.filter.pointer-zoom` ("Pointer zoom")** in `rbs_filters::pointer_types`, built like Click rings and Pointer halo, with `Needs::POINTER`. It is offered and refused exactly as they are (`video-filters.md`, "Pointer types"). Fields (`rbs-params` schema, 5 of 8):

   | Key | Label | Kind, range, default |
   | --- | --- | --- |
   | `zoomed` | Zoomed in | live toggle (decision 5), off (adding the filter does not zoom at once) |
   | `zoom` | Zoom | number 1.25..4 ×, 2 |
   | `follow_time` | Follow delay | number 0.05..2 s, 0.35 (longer is calmer) |
   | `dead_zone` | Free area | number 0..80 %, 30 (part of the view where the pointer moves without moving the view) |
   | `zoom_time` | Zoom in/out time | number 0..2 s, 0.4 |

2. **Motion, in picture pixels, pure maths on the render thread.** The host gives the step `dt` (decision 4a), clamped to 0..100 ms so a stalled tick never jumps.
   - **Zoom level.** A progress `p` in 0..1 moves towards 1 while `zoomed` is on and towards 0 while it is off, at `dt / zoom_time` per tick (at once when `zoom_time` is 0); a flip mid-ease reverses from the current `p`. `s = 1 + (zoom - 1) * smoothstep(p)`, so a change of `zoom` while zoomed takes effect at once, scaled by `p`. When `p` reaches 0 or 1 it is set exactly, so `s` is exactly 1 or `zoom`.
   - **Target.** The view is the picture divided by `s`, centred on `c`. When `p` leaves 0, `c` and the target `t` are set to the pointer, or to the picture's centre when the pointer is unknown. The free area is a box of `dead_zone` of the view's size around `t`; while the pointer is inside it `t` stays, and when it leaves `t` moves only as far as needed to bring the pointer back to the box edge. `t` is clamped to the centres whose view at the current `s` lies inside the picture (no wind-up at the edges). An unknown pointer (outside the picture, over a covering window) leaves `t` where it is.
   - **Follow.** `c` follows `t` with a critically damped spring, `ω = 1 / follow_time`, stepped with the exact closed form (no Euler, stable for any `dt`); no overshoot and no jitter from a hand at rest. When `|c - t|` is under 1/64 px and the speed under 1/64 px/s, `c` is set to `t` and the speed to 0, so a still pointer ends in bytes that no longer change (decision 4b). `c` is clamped like `t`.
   - **No view.** `effects` runs only while the node has a pointer view (a feed and a mapping); without one `p`, `c` and `t` stay as they are and the next tick goes on from there with `dt` at most 0.1 s.
   - **Idle.** While `s` is 1 the type pushes no effect, so the node passes its input through (host-service rule 3): no pass. The pooled output targets a scheduled filter keeps (below) stay.

3. **Drawing.** One effect carries the view rectangle; the one full-size pass samples it with Catmull-Rom (9 bilinear taps), so text stays sharper than bilinear when enlarged. Each pixel is clamped to 0..alpha (premultiplied) after the filter, since Catmull-Rom's negative lobes can ring (conformance check 5). Output is the filter contract's linear `Rgba16Float` at the input size (conformance check 4 unchanged). Whatever is drawn into the picture before the filter (the captured cursor, click rings, a halo) is zoomed with it, so rings and halo grow by `s`.

4. **Three small host-service additions (filter contract, `video-filters.md`):**
   - **a. Effect state and step.** `FilterType::effects_with_state(&self, values, view, state: &mut EffectState, out)`, default calling `effects`; `EffectState` is `[f32; 16]` owned by the node, zeroed in `prepare` and `cool`. On an input size change (a resized window) the state is kept and the type clamps `c` and `t` to the new size, so the zoom does not snap out. `PointerView` gains `dt: f32` and becomes `#[non_exhaustive]` in the same minor change (a type outside `rbs-filters` that built one with a struct literal must use its constructor; none exists today), the seconds since the node's previous tick, clamped to 0..0.1 (0 on the first tick), so no `Timestamp` is kept in an `f32`. No allocation, no lock. The forwarding `impl FilterType for &'static dyn FilterType` forwards the new methods, with a test that a catalogue entry does not fall back to the defaults.
   - **b. Unchanged effects keep the output.** Inside the drawing branch of `FilterNode::process`, the node skips the `write_buffer` and the pass when the values did not change, the input frame is the one last published, and the packed effect bytes equal `last_drawn` (528 bytes in the node's pointer state, set only after a successful publish, cleared in `prepare`, `cool` and on a size change). A zoomed view with a still pointer then costs one compare per tick, not a 4K pass; Pointer halo on a still pointer gains the same. Click rings still animate on a still screen (rule 4), because their bytes change every tick. A test checks that a still pointer reaches zero passes within a bounded number of ticks.
   - **c. Order.** `FilterType::moves_pixels() -> bool`, default false, true for Pointer zoom. Rule 6 gets a third part, from that property, never a type id: pointer types that draw, then at most one pointer type that moves pixels, then the rest. `filter.add` of a drawing pointer type goes after the last drawing one (before the zoom); `filter.add` of a second pixel-moving pointer type is refused with "A source can have one Pointer zoom." (the type's name); `filter.move` keeps each filter in its part with the refusals of rule 6 plus "Pointer zoom stays after the other pointer filters."; a paste puts each pasted filter in its part, and a second pixel-moving one is dropped with the same message.

5. **Shortcut, live and not undoable.** A field may be a *live toggle* (`Field::toggle(..).live()`, `rbs-params`; `filter.types` shows `live: true`). It is shown like any toggle, but its value is stored beside the settings, in `rbs_scene::Filter::live: Settings` (serde default, so older documents load), and is not part of the shared undo stack. `replace_source` and the apply of `Op::ReplaceSource` (`collection.rs`) copy, for each filter in `expected` and `new`, the slot's current `live` of the filter with the same `FilterId` (as `audio` is copied per source); a filter missing from the slot keeps the value in the record, so undoing a remove brings its stored value back. No undo record therefore sees a live value, and an unrelated undo neither flips the zoom nor meets `undo_conflict`. `filter.flip_live` uses its own scene op, `SetFilterLive`, a field edit (`field.rs` `field_edit`, `level_kind`) that pushes no undo step and does not copy or re-check the collection. `live` wins over `settings`: `filter.set_settings` refuses a live key with `invalid_params`, and every other writer (`filter.add {settings}`, `edit.apply`, `look.apply`, paste, OBS import) strips live keys from `settings`. A paste or duplicate does not copy `live` (the new filter starts off, not zoomed). The values sent to the node are `settings` merged with `live`, built owned on the control thread: the binder (`binder.rs`) caches and compares the merged values, so a live change reaches the node as any settings change does, and `rbs-record` passes them on create and on change (`filter_of`), with a binder test. In the scene file `FilterDoc` gains `live` (`default`, left out when empty) and `FORMAT` goes from 32 to 33 (written only when a filter has a live value, as `write_format` does for other features), so an older build refuses a newer file with its usual message instead of an unknown field. It changes through a new control API method `filter.flip_live {filter, key, value?}`: without `value` it flips the current value, so a key press maps one to one to `studio_host::Command::Api` (ADR-0163, no new `Translates` entry); like `source.set_volume` it is not an undo step, is saved with the collection and publishes `source.changed`. The command registry offers `filter.flip_live?filter=<id>&key=<key>` per live field of each filter of the current collection, in the Source category (`Category::of` already maps `filter.` to Source), as rows of a picker (`shortcuts.md`, like "Scene: Game": "Pointer zoom: Display 1"); a binding to a filter that is gone stays and shows as missing, as a scene's does. It may be bound in app or global scope, since the presenter is usually in another app. No default chord. A plugin type's live toggle gets the same command (rule 19); Stream Deck uses the same method. Protocol number from the coordinator.

6. **Sharpness hint (UI only).** Under Zoom the panel shows "Stays sharp up to N× here." where N is the source's picture size over the largest size the source is drawn at in the current scene; computed by the app on the control thread when the panel opens or the item changes, never per frame.

7. **Measurements before merge (P15).** `cargo bench -p rbs-filters --bench filters`: pointer-zoom idle (`zoomed` off), zoomed and still (decision 4b), zoomed and moving at 1080p and 4K; halo still, before and after 4b; the allocation test for the new type. Mac and SC-PC numbers for the moving case.

## Hot path cost (estimate, to be measured)

Render loop, `FilterNode::process` of the one source that has the filter; nothing for any other source or when the filter is not added (P13).

| State | Per tick | GPU |
| --- | --- | --- |
| Zoomed out, settled | existing pointer idle (323-361 ns on llvmpipe) + motion maths (< 50 ns) | none, input passed through |
| Zoomed in, pointer still | + 528-byte compare (< 50 ns) | none, output kept (4b) |
| Zoomed in, moving or easing | one `write_buffer` + one full pass | 1080p: about 0.03 ms on RTX 4090, 0.1 ms on M4 Pro; 4K: about 0.1 ms / 0.3 ms |
| Memory while the filter is scheduled | `OUTPUT_RING` = 2 pooled `Rgba16Float` targets at source size, kept by `warm` zoomed in or out, as for every filter | 33 MB at 1080p, 133 MB at 4K |

## Consequences

- A zoom that follows the pointer on a display or window capture, smooth and without jitter, that the presenter does not see on their own screen, does not touch the item's crop or transform, and works the same in every scene that shows the source. Zoomed out or still it does no GPU work; the per-tick step and the pooled output memory of any scheduled filter remain.
- Three filter contract changes (effect state and step, kept output, order part) and one control API method: each needs the independent review of ADR-0014; the hot-path review of P15 for `FilterNode::process`.
- Zoom is in source pixels, so a filter cannot add detail: past the hint of decision 6 the picture gets softer. A 4K screen in a 1080p scene stays sharp up to 2×.
- Linux has no pointer feed (ADR-0165 phase 1), so the filter is not offered there.
- Later, not in this decision: zoom in on a click and out after a quiet time (an automatic mode, as Screen Studio does after the fact), and a zoom of the whole program picture. Each would be a new choice in the same schema.

## Alternatives considered

- **Change the item's crop and transform each tick (as the OBS script does).** No extra pass and one resampling, but it rewrites the stored scene item, fights the user's own edits and undo, and differs per scene.
- **A compositor UV rectangle per layer (ADR-0165 shape C).** Cheapest (no pass, one resampling), but per-layer work in `Compositor::render` for one feature and a `VideoFrame` side channel that a plugin could not reach (rule 19).
- **Keep state in the node for this type only.** A match on the type id in the node; refused by rule 19.
- **Flip `zoomed` with `filter.set_settings`.** Every key press would be an undo step on the shared stack, and an undo would flip the zoom.

## Review

Reviewer: independent AI session (given only the ADR, specs, ADRs and code)
Date: 2026-11-28
Verdict: changes requested (round 1); rule 19 and P13 fine, GPU timings plausible
Concerns:
1. Blocking: the spring never settles, so 4b never fires -> snap to the target under 1/64 px and 1/64 px/s, `p` set exactly at its ends, a test.
2. Blocking: 4b's skip is in the drawing branch -> conditions, `last_drawn` kept after a successful publish and cleared in `prepare`, `cool` and on a size change; rings still animate.
3. Blocking: `EffectState` cannot hold time -> the host passes a clamped `dt` in `PointerView`; state zeroed in `cool` too; the `&'static dyn FilterType` impl forwards the new methods, with a test.
4. Blocking: motion underspecified -> free area around `t`, `t` clamped to the reachable centres, reversal mid-ease, `zoom` change, no pointer at start, ω and the exact closed form written down.
5. Blocking: live toggle and undo -> live fields left out of patches and undo snapshots; `filter.flip_live` flips without a value (no `Translates` entry); `live: true` in `filter.types`; picker rows in Shortcuts.
6. Nit: rule 6 with three parts -> add, move and paste written, a second pixel-moving pointer filter refused; rings and halo grow by `s`.
7. Nit: memory row -> two pooled outputs while scheduled, 33 / 133 MB; wording fixed.
8. Nit: Catmull-Rom ringing -> clamped to 0..alpha.
9. Nit: `zoomed` on by default -> off.

Reviewer: independent AI session (fresh, round 2)
Date: 2026-11-28
Verdict: changes requested (round 2); round-1 resolutions 1-4 and 6-9 confirmed against `node.rs`, `pointer.rs` and `types.rs`
Concerns:
1. Blocking: live values inside `Settings` cannot be kept out of `ReplaceSource` undo records (`rbs-scene` knows no schema) -> `Filter::live` beside the settings, copied into `expected` and `new` like `audio`, its own `SetFilterLive` op, `filter.set_settings` refuses live keys, a removed filter comes back with its live value.
2. Nit: `Category::of` for `filter.*` -> already mapped to Source (`command.rs`), written down.
3. Nit: a resized window would snap out of the zoom -> state kept, `c` and `t` clamped to the new size.
4. Nit: `dt` breaks struct literals of `PointerView` -> `#[non_exhaustive]` in the same change.
5. Nit: no view, no motion -> one line in decision 2.

Reviewer: independent AI session (fresh, round 3)
Date: 2026-11-28
Verdict: changes requested (round 3); the round-2 design is buildable, three places it depends on were not named
Concerns:
1. Blocking: the binder compares only `settings`, so a live change reaches no node -> the binder caches and compares the merged values; `rbs-record` passes them on create and change; a binder test.
2. Blocking: the scene file -> `FilterDoc.live`, `FORMAT` 33, scene-format spec listed under Touches.
3. Nit: `live` is per filter, not per source -> copied per `FilterId`; a removed filter keeps its value in the record.
4. Nit: which wins, other writers, paste -> `live` wins, other writers strip live keys, paste and duplicate start off.
5. Nit: `SetFilterLive` as a field edit -> written down.

Reviewer: independent AI session (fresh, round 4)
Date: 2026-11-28
Verdict: approve; round-3 resolutions confirmed against `binder.rs`, `studio.rs` (`filter_of` can return owned merged values), `model.rs` (`Filter` is `#[non_exhaustive]`), `collection.rs` (`ReplaceSource` apply) and `field.rs`. Optional: write format 33 only when a filter has a live value, as `write_format` does for other features.

Owner approval: Salih, 2026-11-28, in the project thread, after the round-4 review: the UI proposal (dark and light mockups) is approved ("Görünüm okey"), and zoom in on a click stays for later ("tıklayınca zoom sonraya kalsın"). Accepted.

### Owner test, 2026-11-28 (fix in place)

Owner found that the zoomed view stopped following once the pointer left the captured picture (a second monitor, outside a window). Decision 2 says an unknown pointer leaves the target where it is, and "outside the picture" was counted as unknown. Intent was that the view keeps going to the edge the pointer left through. `PointerView` gains `nearest` (the pointer held onto the picture's edge when outside; `None` when unknown or covered); Pointer zoom reads it, Pointer halo and click rings still read `pointer` and draw nothing outside. Covered or unknown still leaves the target. Test: `pointer_zoom_keeps_following_to_the_edge_while_the_pointer_is_off_the_picture`.

### Owner test, 2026-11-28 (second fix in place: the source's region)

Owner's source shows a 1920x1080 region of a larger monitor (ADR-0103); the filter chain runs on the whole monitor picture and only the compositor crops to the region. Zoom and follow therefore worked on the monitor, so the pointer at the region's left edge still counted as inside the view. Pointer zoom now treats the source's region as the picture: `PointerView.visible` (`[x, y, w, h]`, from the source entry's `RegionCell`, set by the studio from the collection, whole picture without a region); the pointer, the view and the free area are relative to it, `nearest` is held onto it, and the shader maps the area's pixels to the view (effect half 1 is `[scale, area x, area y, 0]`). Pointer halo and click rings still draw in whole-picture pixels. Tests: `pointer_zoom_works_on_the_sources_region_not_the_whole_picture`, `a_pointer_filters_source_region_follows_the_collection`.

### Owner test, 2026-11-28 (third fix in place: the item's crop)

The owner's 1920x1080 part of a 3440x1440 monitor is set with the item's crop (Transform tab), not a source region, so the second fix still saw the whole monitor, and the saved region was also not lent at start. The visible part the studio lends a pointer filter is now `region` merged with the crop of the **first visible item of the source in the main canvas's program scene** (the wider inset on each edge wins, as `flatten` does), refreshed on every collection update and when entries are created. Filters stay per source (owner rule); one rule picks the item when a source is placed several times: the program scene's first visible item, else the source's own region. The preview scene of Studio mode and other canvases are not read. Tests: `pointer_zoom_only_shows_pixels_from_inside_the_crop_wherever_the_pointer_is` (filter node, 40x20 picture, crop of the left 20 columns, pointer left of it, off the picture and at the right edge: output columns of the crop rectangle only come from inside it; fails without the lent insets), `a_pointer_filters_visible_part_includes_the_crop_of_the_drawn_item` (studio, the owner's `[1520, 0, 0, 360]`), `a_region_saved_in_the_collection_reaches_the_filter_at_start`.
