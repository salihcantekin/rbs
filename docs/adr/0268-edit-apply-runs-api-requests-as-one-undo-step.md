# ADR-0268: `edit.apply` runs existing edit requests as one undo step

- Status: Accepted
- Date: 2026-12-18
- Deciders: Salih (owner)
- Amends: ADR-0052 decision 7 (how `edit.apply` takes and checks its operations), ADR-0196 decision 3 (the default MCP tool list holds the task tools)

## Context

[ADR-0052](0052-ai-agent-control-through-mcp.md) decision 7 gives `rbs-mcp` a few task tools, each one undo step. `scene_build` (create or fill a scene with its sources) is one of them. It needs `edit.apply {label, operations}`, which "validates the list as a whole, applies all or none, and records one undo step named `label`". It "depends on the serialisable scene operation type (ADR-0044 decision 14), which comes with the scene document format (ADR-0051)". That type was never made. The scene collection's undo records (`rbs_scene::Undo`) are private and hold whole model values. Every edit the API offers is already a typed request with its own validation, refusals and undo record in the studio host. On 2026-12-18 the owner asked for `scene_build` to be added.

A second operation type would mean a second way to edit the scene. Its validation, on-air, network and location checks would all have to be kept equal to the requests', which ADR-0052's API parity rule forbids drifting from. Calling the existing requests one by one cannot give one undo step: a gesture joins only edits of the same kind, and a refused call halfway leaves a half-built scene.

## Decision

1. **Operations are existing requests.** An operation is `{method, params?}` in the wire form of a single call. Only methods on a fixed allow-list may be used: undoable scene edits with scope `control` and effect `edit`. The list starts as `scene.add`, `scene.rename`, `source.add`, `source.rename`, `source.set_settings`, `item.add`, `item.set_box` and `item.set_visible`. It grows only with a spec change, and a test keeps every entry `control`/`edit`. `edit.apply` cannot nest. The list has at most 64 operations, and the label is 1 to 100 characters.
2. **References to earlier answers.** The id parameters `scene`, `source` and `item` may be `{"$from": n, "field": "name"}`. Such a value becomes the whole number at `field` of the answer of the earlier operation `n`. No other parameter is read as a reference, so no settings value can be mistaken for one.
3. **Each operation is checked as the single call.** Each operation first goes through the API thread's admission check for the caller (`rbs_api::ui::authorize_engine`: scope, the irreversible-actions permission, network and location values). Then it goes through the host's `handle_as` checks (on-air, text file, local-only), and only then is it answered. The gestures in operations are cleared.
4. **Checked by applying, all or none.** "Validates the list as a whole" means this: the list is applied in order to the collection. While it runs:
   - the studio does not apply the collection (`Host::apply` waits);
   - nothing is autosaved or published;
   - the operations record into a history of their own that drops no step.

   On success, the collection runs once, and every record joins one undo step of the user's history named `label` (edit kind `Apply`). On the first refusal, or a panic, the collection and the history are put back as they were (a new collection epoch), the studio runs once, and the answer is that operation's error with `data.operation` (its index). Outside the collection and the history, nothing is put back. Today the only such effect is a capture target remembered in recent targets, as for a single `source.add`.
5. **`item.set_box` gains `scene?`.** It names the scene whose item of `source` is placed: only an item in that scene, never a global one. Without it, the scene being edited is used, as before. A vertical-canvas box still needs the vertical canvas to show that scene (`conflict` otherwise, as today).
6. **The MCP task tools are always listed.** `studio_summary`, and `scene_build` when the session may call `scene.list` and `edit.apply`, are listed in every tool mode, beside ADR-0196's fixed tools or the generated ones. Their names are reserved in the catalog check.
7. **`scene_build`** sends `scene.list` to find a scene by name, then one `edit.apply` labelled with the scene's name. The list is: `scene.add` if no scene has that name, then for each source `source.add`, plus `source.set_settings` and `item.set_box` when the source asks for them. At most 21 sources, so the list stays within 64 operations.

Protocol 1.163 (reserved as 1.156; moved past the numbers main took before the merge). Specs: `control-api/scenes.md` (Protocol 1.163), `control-api/items.md`, `control-api.md`, `mcp-server.md`.

## Consequences

- An agent builds a scene in one call: one undo step, and nothing changes if any part is refused. The window's Undo shows the label.
- Every rule a single call has also holds inside the list, because the list runs the same code. A new rule on a listed method applies to `edit.apply` without further work.
- The contract is tied to the wire forms of the listed methods. Those are already public and versioned, so a change to them is a protocol change either way.
- The host gains one flag (`deferring_apply`), checked once per `apply`. It is not on a per-frame path, and nothing runs while the method is not called (P13).
- The serialisable scene operation type of ADR-0044 decision 14 is no longer needed for `edit.apply`. Whether it is needed for anything else is left to the scene document format work.
- Tests: rbs-api round trip and reference resolution; studio host tests for one undo step, rollback, the network check with a restricted token, the next edit after a rollback, and `item.set_box {scene}`; rbs-mcp tests for listing, the one `edit.apply`, and refusals naming the operation.

## Alternatives considered

- **A serialisable scene operation type (ADR-0052 as written).** This would duplicate every edit's validation and checks in a second model, against the API parity rule. It also waits on a format decision that is not planned.
- **`scene_build` as single calls in `rbs-mcp`.** This makes several undo steps, and a refusal leaves a half-built scene. ADR-0052 decision 7 rules it out.
- **Apply after each operation and undo on refusal.** This was the first version. The review found that the studio opened devices and pages, autosaved and published states that were never kept, and that undo-based rollback was not simpler. Deferring the apply avoids all of that.
- **Read references anywhere in the parameters.** This is ambiguous with settings values, so references are limited to the id parameters.

## Review

- Independent AI session, 2026-12-18, round 1 (on the first implementation, before this ADR): changes requested. Concerns and resolutions:
  1. Operations skipped the API thread's network and location check. Resolved: decision 3, and a restricted-token test.
  2. The mechanism changes ADR-0052 decision 7. Resolved: this ADR.
  3. Rollback did not bump the collection epoch. Resolved: decision 4, and a test.
  4. Gestures could arm a later step. Resolved: they are cleared.
  5. Intermediate applies, saves and events were not put back. Resolved: deferred apply.
  6. A panic could lose the history. Resolved: the list runs contained and is put back.
  7. The 100-step cap. Resolved: the batch history is unbounded.
  8. The vertical canvas with `scene`. Documented in decision 5.
  9. Fallback to a global item. Resolved: decision 5.
  10. Reference ambiguity. Resolved: decision 2.
  11. The on-air skip failed open. Resolved: removed.
  12. The audit names only `edit.apply`, with the operation in `data`. Left as is: the refusal is audited with its reason.
  13. Spec facts. Resolved: `--tools all` wording, CHANGELOG line, answer round trip.
- Owner (Salih), 2026-12-18 12:49 UTC: accepted.
- Fact fix, 2026-12-18 (decision unchanged): the protocol number moved from 1.156 to 1.163, because main and other branches took 1.156 to 1.162 before this merged (`cargo xtask next protocol`).
