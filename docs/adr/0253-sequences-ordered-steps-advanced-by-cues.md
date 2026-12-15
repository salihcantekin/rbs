# ADR-0253: Sequences: ordered steps of a scene, advanced by cues

- Status: Proposed
- Date: 2026-12-15
- Deciders: Salih (owner)
- Parked: 2026-12-15 by the owner: RBS is new; gather what users ask for first, then revisit (possibly with a different design). Do not implement.
- Builds on: [ADR-0100](0100-configurable-glide-duration-and-easing.md) (glide), [ADR-0105](0105-timed-show.md) (timed show: live state off the undo stack), [ADR-0108](0108-media-file-source.md) (media source and its control handle), [ADR-0200](0200-automation-rules-and-scene-switcher.md) (automation), [ADR-0162](0162-extension-ready-registries-and-plugin-order.md) (registries), [ADR-0213](0213-source-settings-schemas-and-one-source-for-option-lists.md) (`rbs-params`), [ADR-0013](0013-zero-cost-when-unused.md) (zero cost when unused)

## Context

From the vMix comparison (2026-12-15) the owner asked for playlists, but not as a standalone media list: "if we do this, the foundation must be designed well; later we may build something like keyframes on it, where triggers in a scene move sources to their next frame". Two needs share one shape:

- **Playlist.** Play files in order in one place on the canvas, loop or stop at the end, do something when the list ends. Today a media source plays one file (ADR-0108), a slide show plays a folder of stills (ADR-0171), and nothing plays a list of clips.
- **Item states ("keyframes").** A scene has a few arrangements (camera large, camera small in the corner with the screen large, logo shown) and the operator steps through them with a key, a timer or an automation rule; each step glides there. Today this needs one scene per arrangement: switching scenes already glides shared sources (ADR-0100), but the scene list fills with near-copies and every copy must be edited when one item changes.

The owner parked "per-item saved positions" on 2026-12-03 as too complex. This ADR is close to that, so it keeps the first version small and names what it leaves out.

Constraints: an unused feature costs nothing (P13); nothing new in audio callbacks, `Node::process` or the render tick beyond a bounded lookup (P6, P15); stepping must not fill the undo stack (the ADR-0105 lesson); new kinds register by type id with an `rbs-params` schema (rule 19); one command path (ADR-0163), so the window, Stream Deck, MCP and automation drive it with the same control API methods.

## Decision

1. **A sequence is an ordered list of steps that belongs to one scene.** `Sequence { id, name, scene, steps, at_end }`. A scene may have several sequences. `at_end` is `Stop` (default), `Loop` or `Hold` (stay on the last step until stopped). At most 64 steps per sequence and 32 sequences per collection.

2. **A step is a registered step type plus how it advances.** `Step { type_id, settings, advance }`. The step type registry (`rbs-sequence`, ADR-0162 pattern) maps a type id to an `rbs-params` document schema and a pure function that turns the step into effects. Built-in types in v1:
   - `org.rbs.step.pose`: the states of some items of the scene: for each named item `visible` and its `Layout` (default and per-canvas overrides, the same shape as `SceneItem`). Items the step does not name keep their current state. A pose step has an optional glide (`duration_ms`, `easing`, ADR-0100 bounds); absent uses the collection glide.
   - `org.rbs.step.media`: play one local file in a named media source (the playlist entry), with optional `start_ms` and `end_ms`.
   A later step type (control API actions, a plugin type) is added by registering, not by a new `match`.
   `advance` is `Manual` (default; `sequence.next`), `After { ms }` (1..=3 600 000 from the step's start) or `MediaEnded` (allowed only on a media step: when its file reaches the end). Every step can also be advanced manually.

3. **Running is live session state, never a document edit.** Starting, stepping and stopping a sequence do not change the scene document, do not push an undo record and are not saved; after a reload nothing runs until started again (ADR-0105 decision 2). A running pose step is held by the host as a **pose overlay**: `ItemId -> (visible, Layout)` for the items that step names. `flatten` takes the overlay as a field `poses` of the host-supplied `LiveDraw` argument that already carries the timed-show `cued` and `carried` sets (ADR-0252 decision 4), looked up only while non-empty: an overlaid item is drawn with the overlay's visibility and layout instead of its stored ones. When the sequence stops, or its scene is no longer shown on any canvas (program, or preview when set), its overlay entries are dropped and the stored states come back, with a glide. A user edit of an item's layout or eye while it is overlaid is a normal undoable edit and drops that item's overlay entry, so the edit is what the user sees. If two running sequences name the same item, the step applied last wins for that item.

4. **Moving between steps glides with the existing scene-change glide.** Applying a pose step hands the program layers drawn before the step to the same path a program change uses (`note_scene_change` generalised to "the layers of a shown scene changed", `glide_layers`, `Slide`, `Fade`): shared items slide to their new box, items that become visible or hidden use the item's show motion when ADR-0252 is built (`ShowMotion`, no second motion type), and until then fade in and cut out as today. The compositor gets no new pass. The overlay lookup in `flatten` is bounded by the overlaid items; with no running sequence it is an empty map and nothing is read (P13). The implementation runs `hot-path-review` with before/after numbers and needs a human maintainer's approval (P15).

5. **A media step changes the file of an existing media source.** The playlist is a sequence of media steps on one media source item; the source keeps its place, size, filters and audio settings. Changing the file reuses the media source's own path change (probe, then the first picture). v1 shows the last picture of the previous file until the next file's first picture arrives (no black flash; the gap is the probe and open time, logged). Gapless playback (opening the next file before the current one ends) is a later step with its own measurement. `MediaEnded` reads the `ended` play state the media control handle already publishes (ADR-0108 decision 10); the media source's own `loop` is ignored while a media step plays it.

6. **No thread and no timer while nothing runs.** `rbs-sequence` is a pure state machine like `rbs-automation`: `handle(input, now) -> Vec<Effect>` and `next_deadline()`, tested with `TestClock`. The control thread owns it and wakes for the soonest `After` deadline (one deadline for all running sequences) and on media state events. With no running sequence it has no deadline and receives no events.

7. **Stored per scene collection, outside the scene document.** Sequences live in `sequences/<collection id>.toml` in `rbs-user-data` (`format = 1`, `kind = "sequences"`), removed with the collection, so the scene format does not change (as automation rules, ADR-0200 decision 10). Editing a sequence is not on the scene undo stack. Steps name items and sources by id. A step whose type is not registered, or whose item or source no longer exists, loads, is shown as not runnable, is skipped at run time and is saved back unchanged (ADR-0162 decision 5). Duplicating a scene does not copy its sequences in v1.

8. **Control API.** Next free protocol minor at implementation. Document methods (`control`, not undoable): `sequence.list`, `sequence.set` (create or replace one), `sequence.remove`, `sequence.capture_pose { scene, items? }` (returns a pose step built from the items' current states, for the editor). Live methods (`control`): `sequence.start { id, step? }`, `sequence.stop`, `sequence.next`, `sequence.previous`, `sequence.go { id, step }`. Event topic `sequence.state` (running sequences and their current step) and `sequence.changed`. Automation rules call these as actions, so a trigger of ADR-0200 advances a sequence; a "sequence reached step" trigger is a later trigger type. Shortcuts and Stream Deck use the same methods through the command registry (ADR-0060).

9. **UI is a new Sequences panel.** A dockable panel (new UI under ADR-0239, built from library components and tokens) lists the selected scene's sequences; a sequence opens as a list of step rows with Start, Next, Previous and Stop. "Add step from scene" captures the current pose of the scene's items; "Add files" adds media steps. No timeline and no curves in v1. The panel content exists only while it is shown (P13). Glossary terms: Sequence, Step.

10. **Out of scope for v1:** per-property keyframes and curves on a timeline, easing beyond Linear and Ease in-out, poses of filters or source settings, sequences that span scenes, gapless playlists, shuffle, sequences inside sequences.

## Consequences

- One near-duplicate scene per arrangement is no longer needed; a playlist is a sequence of media steps, and later step kinds (actions, filter states, plugin steps) fit the same model.
- New crate `rbs-sequence` (pure, depends on `rbs-scene` ids and `rbs-params`); new user-data document kind; new protocol minor; host pose overlay merged into `flatten` beside the timed-show cue set; `note_scene_change` generalised. Specs to add or update with the implementation: a new `docs/specs/sequences.md`, scene-model (overlay in `flatten`), control-api, user-data, ui glossary, where-things-live.
- `rbs-params` has no list-of-paths kind; the media step's `path` is a host-owned path row checked like the media source's path (ADR-0171 decision 4), not a schema field.
- Negative: an overlaid item shows a layout that is not the saved one; the panel must show that a sequence is running and which item it holds. Stepping a playlist has a short hold on the last picture until gapless playback exists.
- The timed-show upgrade (ADR-0252) and this ADR both add live state to `flatten`; they share one host-supplied live-state argument, and a pose step that shows or hides an item reuses ADR-0252's `ShowMotion`.

## Alternatives considered

- **Steps write the document (one undo step per step).** Ctrl+Z after a show would replay arrangements and saving mid-show stores a random step. Rejected, as in ADR-0105.
- **One scene per arrangement (today's way) plus a "scene playlist".** Works for poses but duplicates every item edit across scenes and fills the scene list. Kept as what users can do now; not the foundation.
- **A playlist setting on the media source (list of files).** Simplest playlist, but a second model next to item states, which the owner asked to avoid. Rejected.
- **Per-item tracks (each item has its own list of states).** Closer to keyframes, but a step that moves camera and screen together then needs two tracks kept in step. A sequence that names one item gives the per-item case. Rejected for v1.
- **A full timeline with keyframes per property.** Much larger editor and per-frame interpolation work; can be built later on the same step model. Rejected for v1.

## Open questions for the owner

1. Steps per scene (one step moves several items together), or per item? Recommendation: per scene (decision 1).
2. When a sequence stops or its scene leaves the program, items go back to their saved places (recommended, decision 3), or stay where the last step left them (that would need a document edit)?
3. Playlist v1 with a short hold of the last picture between files, gapless later (recommended, decision 5), or gapless in v1?
4. Stored beside the collection like automation rules, outside undo (recommended, decision 7)?
5. A new Sequences panel (recommended), or inside Properties of the scene?

## Review

Independent review per ADR-0014: not yet done. Parked by the owner on 2026-12-15 before review; the open questions above are unanswered.
