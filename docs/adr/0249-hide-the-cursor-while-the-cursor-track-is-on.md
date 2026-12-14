# ADR-0249: Hide the cursor while the cursor track is on

- Status: Accepted
- Date: 2026-12-14
- Deciders: Salih (owner)
- Supersedes: ADR-0247 decision 4 (how and when the OS cursor is hidden); every other decision of ADR-0247 stands
- Touches when built: `rbs-sources` (`InstanceContext` gets a cursor override, read where a capture request is built), `rbs-record` (`Studio` keeps the override for its instantiate calls and replaces the affected sources when it changes, as a changed setting does), the studio host (sets the override from the active profile's `recording.cursor.enabled`; refuses a cursor change and a switch change while it must; the record-start skipped entry and notice), the Source settings card (the existing *Show the cursor* row shown off and not changeable, with one line of explanation), the ADR-0247 confirmation text, the `rbs_ui::text` catalogue (the new lines), `capture-port.md` (the host no longer calls `reconfigure(CaptureChange::Cursor)` for this feature), `control-api.md` (two refusals)

## Context

ADR-0247 decision 4 hides the OS cursor only while a main-canvas recording runs, with the capture session's existing `reconfigure(CaptureChange::Cursor(false))`, and restores each source's own setting at stop. While building it (2026-12-14) we found that the host cannot make that call: the capture session is owned by the capture node, which runs on the render thread, and its `reconfigure` takes locks and calls into the OS (ScreenCaptureKit `updateConfiguration`, WGC `SetIsCursorCaptureEnabled`), so it can be called neither from the control thread nor from `Node::process`. Reaching it needs either a new capture-port switch (a contract change, a callback per adapter) or restarting the screen sources at every record start and stop (a visible freeze or blink in the take and any live stream each time).

The owner proposed (2026-12-14) to lock *Show the cursor* while the feature is on, so the cursor cannot be shown or hidden mid-stream or mid-take; and chose the variant below: the cursor is off for the whole time the feature is on, not only during takes.

## Decision

1. **While `recording.cursor.enabled` is on, every capture source with a cursor field runs with the cursor off.** `rbs_sources::InstanceContext`, which the caller already fills for every `instantiate` (clock, budgets, canvas size, mapping), gets `cursor_override: Option<bool>`: `Some(false)` while the feature is on, `None` otherwise. Where a capture request is built from a source's settings (today `v.toggle(keys::CURSOR).unwrap_or(true)` in `registry.rs`), the override wins over the saved value. The affected sources are those whose type's `rbs-params` schema has the `cursor` key (P16), not a list of built-in types; a plugin capture source with that key gets the same context and is overridden the same way. Cameras and other sources are untouched. The override is not shared state on `SourceTypes`: `Studio` holds the current value and puts it into each `InstanceContext` it builds. The saved *Show the cursor* value is **never written**, so turning the feature off, a crash or a quit leaves every source exactly as the user set it; nothing needs restoring after a panic (ADR-0055), because the override exists only in memory, derived from the profile.
2. **The override follows the active profile, and a change replaces the affected sources once.** At start-up the sources are instantiated with it, so nothing reloads. When it changes (the Settings switch, a profile switch, or `settings.set` from the API), `Studio` replaces every running source whose schema has the `cursor` key the way a changed source setting is applied today in `Studio::update`: the source is instantiated again with the new context and the node swapped in one apply. It does **not** use `reload_source` (`Engine::retry` re-prepares the same node, which keeps the old `CaptureRequest`, and can retarget a window source to a same-titled window, ADR-0077 decision 3b). The screen picture may stop for a moment then; this happens only when the setting changes, never at record start or stop. If a stream, replay buffer or the virtual camera is live when the switch is turned on, the confirmation dialog of ADR-0247 decision 2 says the picture pauses briefly; turning off needs no dialog (ADR-0247), and the pause is accepted there. A profile switch is already refused while any output runs (`conflict`), so it never meets a running take.
3. **The switch cannot change while a main-canvas recording runs.** Turned on mid-take, the take would lose the cursor with no track to hold it; turned off mid-take, the cursor would come back into a take whose track runs. So while a main-canvas recording runs, the Settings switch is disabled with the reason "Stop the recording to change this", and `settings.set` of `recording.cursor.enabled` is refused with `conflict` and the same reason. A change is possible again when the take ends. (The Settings card is new UI of ADR-0247, so this needs no rule 16 approval.)
4. **The cursor is off in every output the whole time the feature is on**, also when nothing records: preview, program, stream, virtual camera, projectors, replay, separate files, and the vertical canvas's sources (the vertical canvas gets no cursor track in v1; ADR-0247 records the main canvas only). The ADR-0247 confirmation text says so ("While this is on, the mouse pointer is not shown in the picture, in the preview, a stream or the virtual camera; its movements are recorded with each recording"). The record-start notice of ADR-0247 decision 4 is dropped: there is no change at record start. The feature stays on in the profile across restarts, so a user who forgets it may wonder later why no cursor appears in a stream; the locked row (5) is where they look and it explains why. A further hint where outputs start is left to the owner and not part of this decision.
5. **Show the cursor is locked while the feature is on.** In the Source settings card the existing *Show the cursor* row shows off and cannot be changed, with one line under it: "The pointer is recorded as a separate track (Settings › Recording)". The row returns to the saved value when the feature is turned off. Only a request that **changes** `cursor` explicitly is refused while the feature is on: `source.set_settings` whose `cursor` differs from the saved value, and the Source settings row; the refusal names the feature. The bulk paths (paste attributes, reset to defaults ADR-0133, duplicate, OBS import, a settings patch that carries `cursor` unchanged) keep writing the saved value as they do today; that is harmless, because the override wins while the feature is on. The locked row is a change to an existing card (rule 16): it is proposed with dark screenshots and merged after the owner's approval. Both new lines go into the `rbs_ui::text` catalogue (ADR-0215).
6. **Turning on needs the input monitor; a later failure is recorded, not hidden.** When the input monitor cannot start (Input Monitoring denied on macOS, or unsupported), turning the feature on is refused with the permission step of ADR-0247 decision 4 (asked just in time), from the window and from `settings.set` alike. Permission can still be revoked later, or the monitor can fail at record start. Then ADR-0247's record-start rule holds: the take is recorded without a cursor track, its manifest gets `[[skipped]] role = "cursor"` with the reason, and a one-line notice says this take has no cursor track. The override stays as it is (lifting it would replace sources at record start, which this ADR avoids); the user turns the feature off or restores the permission.
7. **The cursor track is unchanged otherwise.** Each main-canvas recording still opens its own subscription and writer (ADR-0247 decision 6); the mapping switch predicate, the placement snapshot, the cursor file and the layer are as decided.

## Consequences

- No capture-port change, no new adapter code and no hot-path change: the override is read once where a capture request is built, on the control thread.
- No freeze at record start or stop; one brief pause only when the setting changes, never during a main-canvas take.
- While the feature is on the user never sees the OS cursor in the picture, also outside takes. The confirmation dialog and the locked row say why; turning the feature off brings it back.
- A source added while the feature is on starts with the cursor off; its saved value stays the type's default (on).
- Tests: the override in `InstanceContext` wins over a saved `cursor = true` and leaves a source without the `cursor` key alone; turning the feature on makes a running display source's next `CaptureRequest` have `cursor == false`, and turning it off makes it `true` again, with the saved settings unchanged (also after a simulated crash: a fresh studio has no override); only sources with the `cursor` key are replaced; a source added while on starts without the cursor; the switch and `settings.set` are refused while a main-canvas recording runs and accepted after it stops; `source.set_settings` changing `cursor` is refused while on and accepted after, while a patch carrying the same value and paste attributes still pass; denied input permission refuses turning the feature on; a monitor that fails at record start gives `[[skipped]] role = "cursor"` and the notice; the locked row's state follows the switch (UI test).

## Alternatives considered

- **A cursor switch on the capture request** (like the mapping switch; adapters apply it on their own thread). Hides the cursor only during takes and keeps it visible otherwise, but it is a capture-port contract change with an adapter callback in ScreenCaptureKit, WGC and PipeWire, and about a day more work with its own review. Kept as a later option if users want the cursor visible between takes.
- **Restart the screen sources at every record start and stop.** No port change, but every take and live stream freezes or blinks at start and stop.
- **Leave hiding to the user** (they turn *Show the cursor* off themselves). Simplest, but the owner asked that the feature handle it and that the user's own setting always stays as it was.
- **Write *Show the cursor* off while the feature is on.** Rejected in ADR-0247 already: a crash or a turned-off feature could leave the user's setting changed.

## Review

### Owner choice, 2026-12-14

Salih, 16:04 and 16:06 (in the cursor track thread): proposed locking *Show the cursor* while the feature is on; chose the variant where the cursor is off the whole time the feature is on ("Tamam bu ara yol mantıklı bunu yapalım").

### Independent review, round 1 (2026-12-14, 16c5597)

Reviewer: independent AI session (architecture-review skill; read only the ADR, ADR-0247, specs and code). Verdict: changes requested. Full text: `/mnt/project-files/cursor-track/adr-0249-review.md` (project files).

- (1) `reload_source` re-prepares the same node and keeps the old `CaptureRequest`, and can retarget windows. Resolved: decision 2 replaces the sources as a changed setting does; test of the next `CaptureRequest` added.
- (2) Override as shared state on `SourceTypes`. Resolved: decision 1 puts it in `InstanceContext`; affected sources are those with the `cursor` schema key, plugins included.
- (3) Switch changed mid-take. Resolved: decision 3 disables it while a main-canvas recording runs.
- (4) Permission lost later or the monitor failing at record start. Resolved: decision 6 keeps the skipped entry and notice; the override stays.
- (5) Profile, start-up and the API. Resolved: decision 2 (active profile; a profile switch is refused while outputs run), decision 6 (the same permission check for `settings.set`).
- (6) Bulk writes of `cursor`. Resolved: decision 5 refuses only an explicit change.
- (7) Scope. Resolved: decision 4 adds separate files, the vertical canvas and discoverability (a further hint left to the owner).
- (8) Touches, tests, text catalogue. Resolved in the header, Consequences and decision 5.

### Independent review, round 2 (2026-12-14, 77d0329)

Reviewer: independent AI session (architecture-review skill). Verdict: approve. All eight round-1 concerns are resolved in the text; the reviewer checked that a profile switch is refused while any output runs (`control-api/recording.md`, `streaming.md`). No open concerns. Non-blocking implementation note: when `settings.set` carries several keys and only `recording.cursor.enabled` is refused (decision 3 or 6), the whole patch is refused, as `settings.set` does for its other refusals, so a request is never half applied. The ADR becomes Accepted with the owner's approval.

### Owner approval, 2026-12-14

Salih accepted the ADR as reviewed (decision card, 16:16).
