# ADR-0249: Hide the cursor while the cursor track is on

- Status: Proposed
- Date: 2026-12-14
- Deciders: Salih (owner)
- Supersedes: ADR-0247 decision 4 (how and when the OS cursor is hidden); every other decision of ADR-0247 stands
- Touches when built: `rbs-sources` (a runtime cursor override on the source registry, read where a capture request is built), the studio host (sets the override from the profile's `recording.cursor.enabled` and reloads the affected sources; refuses a cursor change while it is on), the Source settings card (the existing *Show the cursor* row shown off and not changeable, with one line of explanation), the ADR-0247 confirmation text, `capture-port.md` (the host no longer calls `reconfigure(CaptureChange::Cursor)` for this feature), `control-api.md` (one refusal)

## Context

ADR-0247 decision 4 hides the OS cursor only while a main-canvas recording runs, with the capture session's existing `reconfigure(CaptureChange::Cursor(false))`, and restores each source's own setting at stop. While building it (2026-12-14) we found that the host cannot make that call: the capture session is owned by the capture node, which runs on the render thread, and its `reconfigure` takes locks and calls into the OS (ScreenCaptureKit `updateConfiguration`, WGC `SetIsCursorCaptureEnabled`), so it can be called neither from the control thread nor from `Node::process`. Reaching it needs either a new capture-port switch (a contract change, a callback per adapter) or restarting the screen sources at every record start and stop (a visible freeze or blink in the take and any live stream each time).

The owner proposed (2026-12-14) to lock *Show the cursor* while the feature is on, so the cursor cannot be shown or hidden mid-stream or mid-take; and chose the variant below: the cursor is off for the whole time the feature is on, not only during takes.

## Decision

1. **While `recording.cursor.enabled` is on, every capture source runs with the cursor off.** The source registry (`rbs_sources::SourceTypes`) gets a runtime cursor override, `Option<bool>`, set by the host from the profile: `Some(false)` while the feature is on, `None` otherwise. Where a capture request is built from a source's settings (today `v.toggle(keys::CURSOR).unwrap_or(true)`), the override wins over the saved value. Only sources whose type has the *Show the cursor* field are affected; cameras and other sources are untouched. The saved *Show the cursor* value is **never written**, so turning the feature off, a crash or a quit leaves every source exactly as the user set it; nothing needs restoring after a panic (ADR-0055), because the override is not stored anywhere but the profile switch.
2. **Turning the feature on or off reloads the affected sources once.** After the override changes, the host reloads each running capture source with the cursor field (its existing `reload_source` path, as a permission grant does) in one apply. The screen picture may stop for a moment then; this happens only when the user changes the switch, never at record start or stop. If a recording, stream, replay buffer or the virtual camera is live when the switch changes, the confirmation dialog of ADR-0247 decision 2 (turning on) says the picture pauses briefly; turning off needs no dialog (ADR-0247), and the pause is accepted there.
3. **The cursor is off in every output, the whole time the feature is on**, also when nothing records: preview, program, stream, virtual camera, projectors, replay. The ADR-0247 confirmation text says so ("While this is on, the mouse pointer is not shown in the picture, in the preview, a stream or the virtual camera; its movements are recorded with each recording"). The record-start notice of ADR-0247 decision 4 is dropped: there is no change at record start.
4. **Show the cursor is locked while the feature is on.** In the Source settings card the existing *Show the cursor* row shows off and cannot be changed, with one line under it: "The pointer is recorded as a separate track (Settings › Recording)". The row returns to the saved value when the feature is turned off. The control API refuses a change of a source's `cursor` setting while the feature is on, with a message that names the feature. This is a change to an existing card (rule 16): it is proposed with dark screenshots and merged after the owner's approval.
5. **The cursor track is unchanged otherwise.** Each main-canvas recording still opens its own subscription and writer (ADR-0247 decision 6); the mapping switch predicate, the placement snapshot, the cursor file and the layer are as decided. When the input monitor cannot start (Input Monitoring denied on macOS, or unsupported), turning the feature on is refused with the permission step of ADR-0247 decision 4 (asked just in time), so the cursor is never hidden while nothing records its movements.

## Consequences

- No capture-port change, no new adapter code and no hot-path change: the override is read once where a capture request is built, on the control thread.
- No freeze at record start or stop; one brief pause only when the user flips the switch.
- While the feature is on the user never sees the OS cursor in the picture, also outside takes. The confirmation dialog and the locked row say why; turning the feature off brings it back.
- A source added while the feature is on starts with the cursor off; its saved value stays the type's default (on).
- Tests: the override wins over a saved `cursor = true` and leaves cameras alone; turning the feature on and off reloads only cursor-capable capture sources and leaves the saved settings unchanged (also after a simulated crash: a fresh registry has no override); a source added while on starts without the cursor; the API refuses a cursor change while on and accepts it after; the locked row's state follows the switch (UI test); denied input permission refuses turning the feature on.

## Alternatives considered

- **A cursor switch on the capture request** (like the mapping switch; adapters apply it on their own thread). Hides the cursor only during takes and keeps it visible otherwise, but it is a capture-port contract change with an adapter callback in ScreenCaptureKit, WGC and PipeWire, and about a day more work with its own review. Kept as a later option if users want the cursor visible between takes.
- **Restart the screen sources at every record start and stop.** No port change, but every take and live stream freezes or blinks at start and stop.
- **Leave hiding to the user** (they turn *Show the cursor* off themselves). Simplest, but the owner asked that the feature handle it and that the user's own setting always stays as it was.
- **Write *Show the cursor* off while the feature is on.** Rejected in ADR-0247 already: a crash or a turned-off feature could leave the user's setting changed.

## Review

### Owner choice, 2026-12-14

Salih, 16:04 and 16:06 (in the cursor track thread): proposed locking *Show the cursor* while the feature is on; chose the variant where the cursor is off the whole time the feature is on ("Tamam bu ara yol mantıklı bunu yapalım").

### Independent review

Pending.
