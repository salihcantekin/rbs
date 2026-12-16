# ADR-0260: Removing a scene deletes the sources it leaves placed nowhere

- Status: Proposed
- Date: 2026-12-16
- Deciders: Salih (owner), proposed by an AI session
- Spec: [scene-model](../specs/scene-model.md), [control API scenes](../specs/control-api/scenes.md)
- Builds on: [ADR-0059](0059-scenes-lock-and-source-audio-in-the-studio.md) (scene edits, Existing source), [ADR-0065](0065-global-sources-and-safe-source-removal.md) decision 7 and [ADR-0142](0142-companion-sound-leaves-the-scene-with-its-picture.md) (a source loses its last placement: it is deleted), [ADR-0096](0096-capture-audio-companions-and-camera-microphone.md) decision 2 (deleting a picture deletes its companions), [ADR-0140](0140-stinger-transition.md) (the stinger video is a source that may be placed nowhere)

## Context

Remove from scene deletes a source when it removes the source's last placement (ADR-0065 decision 7, ADR-0142). Removing a whole scene does not: `SceneCollection::remove_scene` removes the scene and the items that nest it, and every source the scene placed stays in the collection, placed nowhere (scene-model spec, rule 9). Nothing in an accepted ADR chose this; the two paths simply differ.

On 2026-12-16 the owner found many such sources in his collection: windows, a camera and others that no scene had, left behind by removed scenes (sample scenes, duplicated scenes, test scenes). "Add existing source" listed them, and placing one showed "Window closed", because the window it pointed at was long gone. The list now hides sources placed nowhere (PR #47), but the sources still pile up in the saved collection, in `scene.list` and in every walk over the collection's sources.

The owner chose (decision card, 2026-12-16 15:44Z) that removing a scene also deletes the sources it leaves placed nowhere, with Undo bringing them back.

## Decision

Words: a source is **placed** when some scene of the collection, on any canvas, global and hold scenes included, has an item of it directly (`SceneCollection::placements_of`). A nested scene's item places no source of its own.

1. **Scene removal deletes what it orphans.** When a scene is removed, every source that had at least one item in that scene and has no item in any other scene must be deleted in the same undo record, with its filters, fader and own-level entries (`Op::RemoveSource`, as `delete_source`).
2. **Only what this removal orphans.** A source that was already placed nowhere before the removal (an older leftover, or one placed nowhere on purpose) must not be deleted by it. Collections that already hold leftovers keep them; "Add existing source" does not list them (PR #47). A cleanup of old leftovers is out of scope.
3. **The stinger stays.** A source that the collection's transition names as its stinger video (`transition.stinger.source`) must never be deleted by scene removal, even when the removed scene held its only item. It stays, placed nowhere, as a stinger chosen with "Choose…" is (ADR-0140).
4. **Companions follow ADR-0142.** A picture deleted under decision 1 takes its companions with every item they still have, as ADR-0096 decision 2 and ADR-0142 decision 4 already say. A companion whose only items were in the removed scene is deleted under decision 1 even when its picture stays, as ADR-0142 decision 3 does for Remove from scene.
5. **Nesting.** Items that nest the removed scene in other scenes are removed as today. They place no source, so they add nothing to decision 1. A source the removed scene drew only through a scene it nested is untouched: that nested scene still places it.
6. **One method in the model.** `SceneCollection::remove_scene` (or a new method beside it that the host, UI and control API all call) must own decisions 1 to 5 and return the deleted sources with one undo record, built as one `Op::Batch` (as `remove_from_scene`). Undo must restore the scene, its nesting items, the deleted sources and every entry they had, exactly. The host keeps the history label `RemoveScene` with the scene's name.
7. **Control API 1.153.** `scene.remove {scene}` keeps its parameters. Its answer adds `deleted_sources: [source]`, the sources decision 1 deleted (an additive field, empty when none). This changes what the call removes, so it takes protocol 1.153, and `control-api/scenes.md` states the new meaning under that minor. `scene.changed` already carries the new source list, so older clients stay correct.
8. **On-air check.** The removed scene is first switched off air as today (ADR-0059 decision 4). A source deleted under decision 1 had items only in that scene, so after the switch it is on air only through a running output's hold scene or a transition still running out of the removed scene. The existing `scene.remove` on-air rules apply to the whole call; this ADR adds no new check.
9. **No confirmation dialog.** The removal stays one step with Undo (U4), as Remove from scene's last-placement delete is. No UI change.
10. **Zero cost (P13).** The work is one walk over the scenes inside the remove call, on the control thread. Nothing is added to the render loop, the audio thread or `Node::process`; no hot path is touched. No scene format change.

## Consequences

- Removing a scene and then removing its last item by hand now end the same way, and collections stop growing stale sources that point at closed windows or unplugged devices.
- A user who removes a scene and later wants one of its sources back must use Undo (or add the source again); "Add existing source" never offered sources placed nowhere after PR #47 anyway.
- Work: the model method and its unit tests (orphans deleted, sources placed elsewhere kept, older leftovers kept, stinger kept, companions, nesting, exact undo); the host path; `scene.remove` answer and protocol 1.153 with the schema snapshot (`add-api-method` skill); scene-model spec rule 9 and `control-api/scenes.md`; an end-to-end test on the owner-shaped fixture (`crates/rbs-studio-host/tests/fixtures/owner-setup.toml`).

## Alternatives considered

- **Only hide sources placed nowhere** (PR #47 alone). Keeps the behaviour, but leftovers still pile up in the saved file, `scene.list` and the binder's walks. The owner chose to delete them.
- **A "Remove unused sources" command.** Lets the user clean up on demand, but adds a command and leaves the mismatch with Remove from scene in place. Can still come later for old leftovers (decision 2).
- **Ask before deleting** ("Also delete 3 sources?"). Undo already makes the step safe, and Remove from scene's last-placement delete does not ask either.
- **Delete every source placed nowhere on each scene removal** (not only what that removal orphans). Would also delete older leftovers and sources placed nowhere on purpose without the user seeing it.

## Review

Pending: independent review per ADR-0014.
