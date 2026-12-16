# ADR-0260: Removing a scene deletes the sources it leaves placed nowhere

- Status: Accepted
- Date: 2026-12-16
- Deciders: Salih (owner), proposed by an AI session
- Spec: [scene-model](../specs/scene-model.md), [control API scenes](../specs/control-api/scenes.md)
- Builds on: [ADR-0059](0059-scenes-lock-and-source-audio-in-the-studio.md) (scene edits, Existing source), [ADR-0065](0065-global-sources-and-safe-source-removal.md) decision 7 and [ADR-0142](0142-companion-sound-leaves-the-scene-with-its-picture.md) (a source loses its last placement: it is deleted), [ADR-0096](0096-capture-audio-companions-and-camera-microphone.md) decision 2 (deleting a picture deletes its companions), [ADR-0140](0140-stinger-transition.md) (the stinger video is a source that may be placed nowhere)

## Context

Remove from scene deletes a source when it removes the source's last placement (ADR-0065 decision 7, ADR-0142). Removing a whole scene does not: `SceneCollection::remove_scene` removes the scene and the items that nest it, and every source the scene placed stays in the collection, placed nowhere. The scene-model spec (rule 9) says nothing about those sources; only the code keeps them, and no accepted ADR chose it. The two paths simply differ.

On 2026-12-16 the owner found many such sources in his collection: windows, a camera and others that no scene had, left behind by removed scenes (sample scenes, duplicated scenes, test scenes). "Add existing source" listed them, and placing one showed "Window closed", because the window it pointed at was long gone. The list now hides sources placed nowhere (PR #47), but the sources still pile up in the saved collection, in `scene.list` and in every walk over the collection's sources.

The owner chose (decision card, 2026-12-16 15:44Z) that removing a scene also deletes the sources it leaves placed nowhere, with Undo bringing them back.

## Decision

Words: a source is **placed** when some scene of the collection, on any canvas, global and hold scenes included, has an item of it directly (`SceneCollection::placements_of`). A nested scene's item places no source of its own.

1. **Scene removal deletes what it orphans.** When a scene R is removed, every source that had at least one item in R and has no item in any other scene must be deleted in the same undo record, with its filters, fader and own-level entries (`Op::RemoveSource`, as `delete_source`), unless decision 3 keeps it.
2. **Only what this removal orphans.** A source that was already placed nowhere before the removal (an older leftover, or one placed nowhere on purpose) must not be deleted by it, except as a companion under decision 4. Collections that already hold leftovers keep them; "Add existing source" does not list them (PR #47). A cleanup of old leftovers is out of scope.
3. **What is kept.** A source decision 1 would delete stays, placed nowhere, when:
   - the collection's transition names it as its stinger video (`transition.stinger.source`; ADR-0140). `apply_with` already refuses to place the stinger (`StingerPlaced`), so this only matters for an older document that has it placed;
   - the host says so through a `keep` set it passes to the model method (decision 6). The host must put in it every source the held program copy still has an item of (drawn or only heard, such as a microphone or a companion) in studio mode (ADR-0063, `held.rs`: the copy lives in the host, so `placements_of` does not see it), and every source with runtime state that undo cannot bring back, such as a running guest pairing (guest-source spec: undo never brings back a pairing). The second is asked as a property of the running source (it holds a live session), never as a `match` on its type (P16).
4. **Companions follow ADR-0142.** A picture deleted under decision 1 takes all its companions with every item they still have, in any scene, as `delete_source` does (ADR-0096 decision 2, ADR-0142 decision 4). This wins over decision 2: a companion that was already placed nowhere is deleted with its picture, so no companion is left without its picture. A companion whose only items were in R is deleted under decision 1 even when its picture stays, as ADR-0142 decision 3 does for Remove from scene. A companion in the `keep` set is kept, and so is its picture.
5. **Nesting.** Items that nest R in other scenes are removed as today. They place no source, so they add nothing to decision 1. A source R drew only through a scene it nested is untouched: that nested scene still places it.
6. **One method in the model.** `SceneCollection::remove_scene` itself changes: it takes the `keep` set and returns the deleted sources (a named result, or `Removed` reused) with the `Undo`, so no caller can take the old path. `Op::RemoveScene` stays the raw operation undo uses. The record is one `Op::Batch` in this order: `RemoveScene(R)` first, then the `RemoveSource`s, companions before their pictures (as `delete_ops`). R's snapshot then keeps its items, item order, groups and own-level entries unchanged (`settle_groups` never sees R lose members), and the inverse, applied in reverse, brings the sources back before R's items need them. Undo must restore the collection exactly; redo must give the same state as the first removal. The host keeps the history label `RemoveScene` with the scene's name.
7. **Control API 1.153.** `scene.remove {scene}` keeps its parameters. Its answer changes from empty to `{deleted_sources: [source]}`: every source deleted, companions included, in ascending id order, empty when none (as `item.remove`'s field). A 1.152 client that calls `scene.remove` now deletes sources too. That is a change of meaning, not only an added field; it is accepted because RBS has no outside clients yet (owner, 2026-12-06: breaking changes are fine). The answer type in `schema.rs` changes from `Empty` to a struct, so the schema snapshot changes, and the `scene_remove` tool text in `rbs-mcp` says what it deletes. `scene.changed` already carries the new source list.
8. **On air.** R is first switched off air as today (ADR-0059 decision 4). A source deleted under decision 1 had items only in R, and the held program copy is covered by decision 3. Companions deleted under decision 4 can still have items in other scenes, the program and global scenes included, so the removal can change what is on air there, as Remove from scene's last-placement delete already can (ADR-0142 decision 8). This ADR keeps today's `scene.remove` on-air rules and adds no new check.
9. **Confirmation stays as it is.** The Scenes panel's list row and grid tile already ask "Remove {name}?" before removing a scene (`ask_remove_scene`); control surfaces and the API remove at once. The existing inline confirm stays as it is, with the same text. No UI change.
10. **Zero cost (P13).** The work is one walk over the scenes inside the remove call, on the control thread. Nothing is added to the render loop, the audio thread or `Node::process`; no hot path is touched. No scene format change.

## Consequences

- Removing a scene and then removing its last item by hand now end the same way, and collections stop growing stale sources that point at closed windows or unplugged devices.
- Undo is the only way back. Undo history is cleared on a collection switch, on `canvas.remove_vertical` and on a restart; after that the deletion is final, and with PR #47 the UI offers no way back to a source placed nowhere. The owner accepted this trade-off with the decision card of 2026-12-16 15:44Z.
- Settings that name a source by id, such as the Ducker's and Compressor's `key_source` (`FieldKind::Source`) and an automation audio-level trigger's `source`, can name a source this deletes. The binder then leaves the key unlinked and the rule becomes not runnable (`NotRunnable::SourceGone`), as after Delete source today. A source placed nowhere does not run, so the sound does not change, and undo puts the id back.
- Work: the model method and its unit tests (orphans deleted; sources placed elsewhere kept; older leftovers kept; companions under decision 4, including one already placed nowhere; the `keep` set; an older document with the stinger placed; nesting; `assert_eq!` of the whole collection after undo against before the removal, covering items, groups, layouts, own levels, sends, filters, scene order, program and preview; redo equal to the first removal; a ducker key and an automation trigger work again after undo). The host's `keep` set (held copy, live sessions) and its tests. `scene.remove` answer and protocol 1.153 with the schema snapshot and the `rbs-mcp` tool text (`add-api-method` skill). Scene-model spec rule 9 and `control-api/scenes.md`. An end-to-end test on the owner-shaped fixture (`crates/rbs-studio-host/tests/fixtures/owner-setup.toml`).

## Alternatives considered

- **Only hide sources placed nowhere** (PR #47 alone). Keeps the behaviour, but leftovers still pile up in the saved file, `scene.list` and the binder's walks. The owner chose to delete them.
- **A "Remove unused sources" command.** Lets the user clean up on demand, but adds a command and leaves the mismatch with Remove from scene in place. Can still come later for old leftovers (decision 2).
- **Ask with a second question** ("Also delete 3 sources?"). The scene removal already asks once in the panel, Undo makes the step safe, and Remove from scene's last-placement delete does not ask either.
- **Delete every source placed nowhere on each scene removal** (not only what that removal orphans). Would also delete older leftovers and sources placed nowhere on purpose without the user seeing it.
- **Take the on-air check instead of a `keep` set** for the held program copy. Would refuse or warn on a removal that the user expects to be harmless, and would still end a guest call that is not on air.

## Review

### Round 1

Reviewer: independent AI session (no part in writing the proposal)
Date: 2026-12-16
Inputs: ADR-0260 at a14bbfc (branch `claude/project-thread-s3qkqo`, PR #47); `docs/specs/scene-model.md` rule 9; `docs/specs/control-api/scenes.md`; ADR-0059, 0065, 0096, 0140, 0142; `crates/rbs-scene/src/collection.rs` (`remove_scene`, `placements_of`, `placed_stinger`, `apply_with`), `collection/removal.rs`, `collection/ops.rs` (`perform_remove_scene`, `perform_remove_source`), `collection/merge.rs` (`delete_ops`); the host's `remove_scene`, `held.rs` and `guest-source.md`.
Verdict: **changes requested** (the decision is sound; the list below is small and mostly wording, plus two runtime cases that undo cannot restore)

Concerns:

1. **Held program in studio mode (ADR-0063) is not counted.** The held copy lives in the host (`studio_host/held.rs`), not in the collection, so `placements_of` does not see it. Case: source X is in program scene P and in scene R. The user edits P in Preview and removes X from P (not the last placement, so X stays). The held copy still draws X on air. Removing R then makes X placed nowhere, decision 1 deletes it, and `next_held` drops the held items "whose source ... is gone", so X leaves the air. Decision 8 says such a source can be on air only through an output's hold scene or a running transition; that is not true here. -> Open. Suggested fix: the model method takes a `keep` set from the host, and the host puts in it every source the held copy draws. Alternative: state that `scene.remove` takes the on-air check in this case.

2. **A live guest pairing cannot be brought back by undo.** If a guest source's only placement is in R, decision 1 deletes it and its running pairing ends. `guest-source.md` says "Undo never brings back an old pairing, only a Standby source". That breaks decision 6 ("Undo must restore ... exactly") and ends a live call. -> Open. Suggested fix: keep (do not delete) a source whose runtime state undo cannot restore, through the same host `keep` set as in concern 1. Name it as a property (for example a source with a session that runs), not a `match` on the guest type, to keep P16. Or the owner accepts it explicitly.

3. **Decision 8 is wrong for companions.** Under decision 4, deleting a picture also deletes its companions, "with every item they still have", and those items can be in other scenes, including the program scene or the global scene. So scene removal can change what is on air. ADR-0142 decision 8 already says this for Remove from scene. -> Open. Reword decision 8 to say this, and say whether the on-air check applies (as ADR-0142 decision 8 does: today's behaviour, no new check).

4. **Decisions 2 and 4 conflict.** A picture deleted under decision 1 can have a companion that was already placed nowhere before the removal. Decision 2 says to keep it; decision 4 (and `delete_ops`, which always takes the companions) says to delete it. -> Open. Say which decision wins. Recommended: decision 4 wins, so it matches `delete_source` and no companion is left without its picture.

5. **Decision 9 has the facts wrong.** The Scenes panel already asks before it removes a scene: `SceneRowView` in `studio.slint` and the row in `scenes_grid.slint` ask "Remove {name}?" (`main.rs` `ask_remove_scene`). Only control surfaces and the API (`confirm` false) remove at once. -> Open. Reword: "The existing inline confirm stays as it is, with the same text. No UI change."

6. **Settings that name a source.** The Ducker's and Compressor's `key_source` (`FieldKind::Source`) and the automation audio-level trigger's `source` can name a source this change deletes. Afterwards the binder leaves the key unlinked, and the rule becomes not runnable (`NotRunnable::SourceGone`). A source placed nowhere does not run, so nothing changes in the sound, and undo puts the id back. Delete source works the same way today. -> Open. Say this in Consequences, and add a unit test: an undo after the removal makes the reference work again.

7. **Order of the undo record and how to test "exact".** -> Open. State the order inside the `Op::Batch`: `RemoveScene(R)` first, then the `RemoveSource`s, companions before their pictures (as `delete_ops` does). Then R's snapshot keeps its items, item order, groups (`settle_groups` never sees R lose members) and own-level entries unchanged. The inverse is applied in reverse, so the sources come back before R's items need them. The tests should check with `assert_eq!` that the collection after undo equals the collection before the removal (items, groups, layouts, own levels, sends, filters, scene order, program and preview), and that redo gives the same state as the first removal.

8. **One method, no way around it.** Decision 6 allows "`remove_scene` or a new method beside it". -> Open. Recommended: change `SceneCollection::remove_scene` itself, so that it returns the deleted sources (a named result type, or `Removed` reused) with the `Undo`. Then no caller can take the old path. `Op::RemoveScene` stays the raw op that undo uses.

9. **Control API 1.153.** I checked that 1.153 is free: main is at 1.152, and no pushed `claude/*` branch sets `PROTOCOL_VERSION` to 1.153. A 1.152 client that calls `scene.remove` will now delete sources too. That is a change of meaning, not an additive change in the sense of ADR-0065 decision 9. -> Open. Say that this is accepted because RBS has no outside clients yet (owner, 2026-12-06: breaking changes are fine). Define `deleted_sources`: ascending source id, companions included, the same as `item.remove`'s field. Note that the answer type in `schema.rs` changes from `Empty` to a struct (the schema snapshot changes), and update the `scene_remove` tool text in `rbs-mcp`.

10. **Small fact points.** -> Open.
    - Scene-model rule 9 does not say that a removed scene's sources stay. It says nothing about them, and only the code keeps them. Reword the Context.
    - Add to Consequences: undo history is cleared on a collection switch, on `canvas.remove_vertical` and on a restart. After that the deletion is final, and with PR #47 there is no way back to such a source from the UI. The owner accepted this trade-off with the card of 15:44Z; say so.

Checked and fine:
- **Global sources.** A global source is placed by its item in the global scene, so removing a scene the canvas may show never orphans it. `scene.remove` cannot name the global scene (ADR-0065 decision 4, `not_found`).
- **Vertical canvas.** Items and their order are per scene, and only layouts are per canvas, so a placement is the same on both canvases.
- **Stinger.** `apply_with` refuses any edit that would place the stinger (`StingerPlaced`), so decision 3 only matters for an old document that already has the stinger placed. Add a test that loads such a document.
- **Hold scene (ADR-0124).** A removed hold scene already falls back with `SceneGone`, and its sources are not needed after that.
- **Safe scene, automation scene targets, per-scene transitions.** These name scenes, not sources; nothing changes. Only the collection-level stinger names a source.
- **Nesting.** Decision 5 matches `placements_of` and `placed_stinger`: a nested scene's item places no source.
- **Principles.** P1: the change stays in `rbs-scene` and the host, with no new dependency. P13: one walk over the scenes inside the call, on the control thread, with no hot path. P16: no new closed list, if concern 2 is handled as a property and not a type match. The cost of the walk (sources of R times all items) is negligible.
- **Problem and alternatives.** The problem is real and has evidence (the owner's collection, the "Window closed" placeholders). The alternatives are weighed fairly; "Remove unused sources" stays available later for older leftovers.

Resolution (author, 2026-12-16): 1 and 2: decision 3 adds the host's `keep` set (held program copy, sources with a live session asked as a property). 3: decision 8 reworded for companions, no new check. 4: decision 4 wins over decision 2, stated. 5: decision 9 reworded to the existing confirm. 6: Consequences and the test list. 7: op order and the exact-undo tests in decision 6 and Consequences. 8: decision 6 changes `remove_scene` itself. 9: decision 7 states the change of meaning, the field's order, the schema and `rbs-mcp` text. 10: Context and Consequences reworded.

### Round 2

Reviewer: independent AI session (same reviewer as round 1, no part in writing the proposal)
Date: 2026-12-16
Inputs: ADR-0260 at 5f7a85b (branch `claude/project-thread-s3qkqo`, PR #47) with the author's resolution notes, checked against the round 1 code reading.
Verdict: **approve**

Concerns from round 1:
1. Held program copy -> resolved by decision 3 (host `keep` set) and decision 8.
2. Live guest pairing -> resolved by decision 3: the source is kept, and the check is a property of the running source, not its type (P16).
3. Companions on air -> resolved by decision 8: it now says this like ADR-0142 decision 8, with no new check.
4. Decision 2 against decision 4 -> resolved: decision 4 wins, as `delete_ops` does.
5. Confirmation -> resolved: decision 9 now matches `ask_remove_scene` and the row and tile confirm.
6. Settings that name a source -> resolved in Consequences and the test list.
7. Order of the undo record -> resolved in decision 6 (`RemoveScene` first, companions before pictures). The `assert_eq!` exact-undo and redo tests are in the work list.
8. One method -> resolved: `remove_scene` itself changes and `Op::RemoveScene` stays the raw operation.
9. Control API 1.153 -> resolved in decision 7: the change of meaning, the owner's basis for accepting it, the field's order and contents, the schema snapshot and the `rbs-mcp` text. 1.153 should be checked again with `cargo xtask next protocol` before the code is merged.
10. Fact points -> resolved in Context and Consequences.

Notes for the implementation (not concerns; they change no decision):
- Decision 3 says the held copy "draws". The `keep` set should take every source item of the held copy, the ones that are only heard too (a microphone, a companion), not only the drawn ones. Otherwise a sound heard on air through the held copy could still be deleted.
- Decision 4 keeps a picture when its companion is in `keep`. The reverse case follows from decisions 1 and 3: a kept picture's companion that had items only in R is deleted, unless the companion is in `keep` itself. With the note above, a companion the held copy still hears is in `keep`. Add one test for this pair.

This approval does not accept the ADR. Its status becomes Accepted only when the owner approves (ADR-0014).

### Owner

Salih accepted ADR-0260 on 2026-12-16 (decision card, 15:59Z), after the round 2 approval.
