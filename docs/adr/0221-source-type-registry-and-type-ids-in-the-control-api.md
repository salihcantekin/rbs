# ADR-0221: Source type registry, type ids in the control API, and transitions that survive a missing kind

- Status: Accepted
- Date: 2026-12-04
- Deciders: Salih (owner)
- Builds on: ADR-0162 (extension-ready registries, step 2 of decision 9), ADR-0152 (activity traits), ADR-0195 (source categories), ADR-0128, ADR-0135, ADR-0153 (transitions)

## Context

ADR-0162 step 1 turned the video and audio filter catalogues into registries (`FilterRegistry`, `AudioFilterRegistry`). Step 2 asks for three more things, and says the API and scene format parts are contract changes with their own review (P14):

1. **Source types.** Behaviour still comes from the closed enum `rbs_sources::SourceClass` through `class_of(type_id)`: about 90 match arms in `rbs-sources` (`registry.rs` 48, `schema.rs` 13, `activity.rs`, `permissions.rs`, `lib.rs`), and outside it in `rbs-studio-host` (`recording.rs`, `text_resize.rs`, `history.rs`, `source_settings.rs`), `rbs-record` (`iso.rs`, `recording.rs`, `studio.rs`, `studio/text.rs`) and `rbs-cli` (`permissions.rs`). `NodeTypeTable::live_settings`, `live_keys` and `activity` match `class_of` too, and `types::source_category` (ADR-0195) is a second closed list. `SourceTypes::installed()` walks the fixed array `types::ALL`.
2. **The control API names a source by `rbs_api::SourceKind`**, a closed enum of 14 built-ins. A source of any other type is `kind: null`, and a client cannot add or list one.
3. **Transitions.** `rbs-user-data` refuses the whole scene collection when a stored transition kind is unknown (`scenes.rs`, `CollectionTransition` `kind` and `direct`, a scene's `transition_in.kind`). ADR-0162 decision 5 says a document naming a missing type must load, keep it, show it as missing and save it back unchanged; for transitions `null` already means "the collection's kind" in `SceneTransition.kind`, so the missing form must be something else.

No plugin loader exists yet (ADR-0162 step 3). So this step makes the lists open and keeps unknown ids. It does not add a way for a plugin to supply a source or a transition implementation. None of these paths is per frame: the binder reads source traits when it binds, and a transition's kind is read when a scene change starts.

## Decision

### A. Source type registry (`rbs-sources`, internal API)

1. **One record per source type.** `rbs_sources::SourceType` is a data record. What the host and engine decide from comes from these fields:
   - `id` (`NodeTypeId`) and `name` (the English type name `source.types` and the add-source list show, today `studio_host::SourceKind::label`);
   - `category` (the ADR-0195 filter id, `other` when none fits);
   - `schema` (its ADR-0213 `TypeSchema`: fields, outside keys, rules). This is `&'static` for the built-ins; step 3 makes it owned for a schema read at run time, as for `ActivityTraits`;
   - `port` (`SourcePort::Capture(TargetKind) | Audio(EndpointKind) | None`: the adapter port its targets and OS permission come from);
   - `tracks` (`Tracks { picture, sound }`: the feeds a separate recording can write; Media and Guest both, Audio sound, every other built-in picture);
   - `still` (`Stillness::Always | Never | BySettings`, ADR-0129 decision 1);
   - `live_settings: bool`, `live_keys` (`LiveKeys::Static | Owned`), `activity: ActivityTraits` (moved from `NodeTypeTable`'s matches).

   It also holds a crate-private backend. **Exception to ADR-0162 decision 4, stated as its decision 8 asks:** for the built-ins the backend is the closed family enum (today's `SourceClass`, now `pub(crate)`). It is matched only by the code that *runs* a type: `is_installed` (probing adapters), `targets`, `pickers`, `node_types` (descriptors), `instantiate` and validation. Moving these 14 implementations behind a trait now would move working capture, media, browser, text and guest code for no user until a plugin backend exists. The ADR that defines a plugin source (step 3 or 4) adds a plugin backend beside the family. Behaviour that the host or engine *decides* from never reads the family. The `check-code` `SourceClass` arm count (ratchet, only falls) holds the family matches to the ones left.
2. **`SourceTypeRegistry`**, shaped like the filter registries: `with_builtins()` (the 14 built-ins in today's `types::ALL` order), `find(id)`, `types()`, and one session registry through `install(reg)` / `registry()` (OnceLock; read-only built-ins until something is installed).
   - There is no public `register` in this step: a type without a backend could never be added. Step 3 adds it. That step must also refuse `org.rbs.*` for non-built-ins, as `video-filters.md` notes for filters; neither registry refuses it today.
   - `ActivityTraits` holds `&'static` slices of `Run` and `OnReturn`, the fixed host policies. A type built at run time picks from fixed combinations; step 3 says how.
3. **`SourceClass` and `class_of` stop being public.** Every caller outside `rbs-sources` asks the record:
   - `tracks` for picture-only and sound-only checks (`rbs-record` `iso.rs` and `recording.rs`, the studio host's `set_record_separately` and the 1.46 `record_separately` alias in `api_convert.rs`, which today uses the host's `SourceKind`). The alias now names the picture only for a picture-only type, so a guest's main feed is its sound. That is what `set_record_separately` already does; today the two disagree for a guest. The 1.137 line in `control-api.md` records this as a fix.
   - `still` for stillness (`is_still`, and the "a text's mark follows its stillness" rule in `iso.rs`, which becomes "a type whose settings decide");
   - `port` for permissions (`rbs-cli` `permissions.rs`, `PermissionKind::of_type`);
   - `id == TEXT_SOURCE` for features of the text type itself (timers, crisp text resize, recorded text boxes). That is one type's own feature, not a list of types.

   These public helpers also read the session registry: `activity_traits`, `source_category`, `NodeTypeTable`'s answers (a `NodeTypeTable::default()` in a test included), `type_schema`, and `SourceTypes::installed()`, which walks the registry instead of `types::ALL`. `types::ALL` stays as the built-in id list; the OBS import's "is this a known type" checks (`rbs-cli` `obs_import.rs`, `rbs-import-obs` tests) use `registry().find` instead.
4. **`NodeTypes::live_keys` becomes `is_live_key(type_id, key) -> bool`** (`rbs-scene` binder trait, default false). A predicate needs no `'static` key list, so a type read at run time fits. The binder keeps a source's nodes when every changed key is live, as before.

### B. Type ids for sources in the control API (protocol 1.137)

5. **Read side.** Only fields are added; no field changes type.
   - `SourceInfo` and `SourceEntry` gain `type_id: String`, the stored type id, written for every source (`#[serde(default)]`: `""` from an older server). They also gain `type_missing: bool`, absent when false: the type is not in the registry, or it is registered but not installed on this computer (a built-in with no adapter, such as a text source with no text renderer). That is the same test the binder uses when it reports an unknown type. `kind` stays the built-in short name or `null`. From 1.137, `null` means "a type without a short name", and `type_missing` is the missing form. The sentence a client shows is in `control-api.md`: "This source's type is not installed. Its settings are kept."
   - `source.types` (1.130) already lists the addable types with `type` and an optional `kind`. Its `name` now comes from the record, and its order is the registry's order.
   - `TargetList` keeps `kind` required and gains `type_id`. In this step every type that lists targets is a built-in; step 3 decides the plugin form.
6. **Requests.**
   - `source.add` (`AddSource`) and `TargetsParams` take `kind` or `type_id`. `TargetsParams` is the parameter of `source.targets`, `settings.recent_targets` and `settings.clear_recent_targets`. With both, they must name the same type; with neither, the answer is `invalid_params`. A `type_id` the session registry does not hold answers `invalid_params` ("There is no source type …"). On the Rust side, `kind` becomes `Option<SourceKind>` in both; the wire form for existing clients is unchanged.
   - `AddSource` and `TargetsParams` do not deny unknown fields. An older server ignores `type_id`, so a request that carries only `type_id` fails there because `kind` is missing. A client checks for protocol 1.137 first (ADR-0111).
7. **`rbs_api::SourceKind` stays** as the built-ins' short names. A new built-in type adds an id first, and a `SourceKind` variant only if older clients need the short name.

### C. Transitions keep a missing kind (scene model, user data, protocol 1.137)

8. **Ids.** Each built-in transition kind has an id, `org.rbs.transition.<name>` (`cut`, `fade`, `move`, `swipe`, `slide`, `stinger`). The scene file keeps the short names for built-ins, so no new key is written. Any other stored value is a missing kind.
9. **Loading.**
   - The loader no longer refuses an unknown kind in the collection's `kind` or `direct`, or in a scene's `transition_in.kind`.
   - That slot gets `TransitionKind::Cut` as its stand-in. A Cut has no settings and no duration, so the host does not guess at an effect it cannot draw.
   - The stored id is kept in `SceneCollection`'s missing-transition table, keyed by slot (`Collection`, `Direct`, `Scene(SceneId)`).
   - Each missing id gets one `warn!(Area::UserData, …)` line: "transition kind `…` is not installed; it plays as Cut".
   - `rbs_scene::TransitionKind`, `CollectionTransition` and `SceneTransition` stay `Copy` and unchanged.
   - Collection import (`later.rs`) goes through the same loader, so it keeps the ids. The OBS import maps no transition kinds, so it never makes a missing one.
10. **Saving and editing.**
    - Saving writes the kept id in place of the stand-in. The stand-in counts as a Cut when `write_format` picks the format version.
    - A build older than this change still refuses such a file with "unknown transition kind". That is the behaviour today and is acceptable.
    - `set_transition` and `set_scene_transition` take an explicit `missing` choice: keep the slot's id or drop it. The host keeps it when a request names the short kind `cut`, which is what an older client sends back. It drops it when a request names any other kind, or names any id with `kind_id`, `org.rbs.transition.cut` included. That is how a user replaces a missing kind with a real Cut.
    - A slot that a request does not name keeps its id. Examples: `collection.set_transition` with only fade settings, or `kind` without `direct_kind`.
    - `scene.set_transition` with `transition: null` and a `kind_id` is `invalid_params`.
    - The window's transition picker must send `kind_id` when the user picks Cut on a missing slot. Otherwise the window can never replace a missing kind. This ships with the visible part (decision 12).
    - The host's "nothing changed" checks also compare the missing-transition table.
    - The edit records carry the dropped ids, so undo puts them back.
    - `duplicate_scene` and `duplicate_scene_with_copies` copy a scene's missing id. `remove_scene` drops it, and the undo of `Op::RemoveScene` restores it.
11. **API missing form and id form.** `api::SceneTransition` is unchanged: it is both a response type and `deny_unknown_fields`, so a field there would break older clients reading `scene.list`.
    - `SceneInfo` gains `transition_in_kind_id: Option<String>` and `transition_in_missing: bool` (absent when false).
    - `Transition` gains `kind_id: String`, `kind_missing: bool` (absent when false), `direct_kind_id` and `direct_kind_missing`.
    - `TransitionStateChanged` gains `kind_id` and `kind_missing`. For a missing kind, `kind_id` is the stored id and `kind` is `cut`.
    - In every row, `kind` keeps naming what plays (`cut` for a missing kind), so an older client stays correct. `null` keeps meaning "the collection's kind".
    - Requests: `collection.set_transition` gains `kind_id` and `direct_kind_id`. `canvas.transition` (`TransitionOnce`), `scene.switch` and `scene.set_transition` (`SetSceneTransition`, beside its `transition`) gain `kind_id`. The rule is as in decision 6: if both forms are given they must agree, and an id that names no transition is `invalid_params`.
    - A client cannot create a missing kind. The rule about older servers in decision 6 applies here too.
    - The sentence a client shows for a missing transition is in `control-api.md`: "This transition is not installed. It plays as a Cut."
12. **What stays out.**
    - A transition registry (ADR-0162 step 5).
    - Where a plugin transition's own settings are stored (step 5).
    - The window's own `studio_host::SourceKind`, whose `is_audio` and `picks_path` still decide what the add-source flow does. It becomes an open follow-up for the plugin UI step.
    - Showing a missing source or transition in the window. That is a visible change, so it gets its own proposal and the owner's dark-theme approval.

### Rule 19

This step is the registry that rule 19 (a) waits for. New source types register here from now on, and the rule and P16 stop naming `SourceClass` as a list to extend. New transition kinds still extend `TransitionKind` until step 5.

## Consequences

- No `SourceClass` match is left in the studio host, `rbs-record` or `rbs-cli`. In `rbs-sources` the family is matched only by the code that runs a built-in (decision 1's stated exception), and the ratchet keeps that count from rising. The window's `studio_host::SourceKind` remains a closed list (decision 12).
- A scene collection that names a removed plugin transition now loads, plays the change as a Cut, and keeps the id through save and reload. Before, it refused to open.
- The API only gains fields. Older clients see the same `kind` values, and `SceneTransition` keeps its shape. `TransitionOnce` and `SwitchScene` lose `Copy` on the Rust side, and `AddSource.kind` and `TargetsParams.kind` become `Option`. All of these have internal callers in `rbs-app`, `rbs-mcp`, `rbs-cli`, the studio host and tests.
- No hot path changes. The binder, the flattening and the transition start run on the control thread, and the stand-in is the existing Cut.
- Follow-ups in the same change:
  - Specs: `control-api.md` (fields, requests, the two sentences, the 1.137 line) and its schema snapshot test; `scene-model.md` and `scene-model/flattening-and-binding.md` (the missing-type rule, the missing-transition table, `is_live_key`); `scene-sources.md`, `scene-sources/text.md` and `scene-sources/media.md` (the registry instead of `SourceClass`); `recording/files.md` (stillness from the record); the `plugin-sdk.md` Registries rows for node types, source types and transitions.
  - The note that the code waits for this ADR: none of it merges before the owner accepts it.
  - Principle P16 and CLAUDE.md rule 19 (`SourceClass` no longer a list to extend).
  - The `add-source-type`, `add-graph-node` and `add-api-method` skills.
  - `where-things-live.md`, `docs/status.md`, and the `implementation.toml` lines for 0162 and 0221.
- Tests:
  - The registry lists today's `ALL` in order, and its records agree with what the old `class_of` answers gave.
  - A type nobody registered keeps today's permissive answers: no track check, placed activity, category `other`.
  - An unknown collection kind, `direct` and scene kind load, play as Cut, and come back with the same key holding the same id after save and reload.
  - Choosing `cut` keeps the id, and `kind_id` drops it. Undo of a kind change, a scene removal and a duplicate restore or copy the id.
  - API rows carry `type_id`, `type_missing`, `kind_id`, `kind_missing` and the scene fields. Older-client fixtures still parse.

## Alternatives considered

- **A `SourceType` trait object for every built-in now.** This would move `instantiate`, `targets` and the descriptors into 14 impls that reach `SourceTypes`' private adapter registries. It is a large move of working code with no plugin to use it yet. The opaque `Backend` lets step 3 add a plugin backend without changing the record.
- **One `kind` field that takes a short name or an id (untagged).** That is one field instead of two, but every client must parse both forms, the schema gets less precise, and `null` would still be ambiguous for transitions.
- **Keeping the missing id inside `CollectionTransition`.** That type would lose `Copy`, and every caller that copies it would change. A side table keyed by slot touches only the loader, saver and the edits that change a kind.
- **Play a missing transition as the default Move, or as Fade.** Either guesses at an effect the plugin may not resemble, and Move is the most expensive kind. Cut is honest and cheap.
- **Refuse unknown ids at load, as today.** This breaks ADR-0162 decision 5.

## Review

Reviewer: independent AI session (given only the ADR, specs, principles and code)
Date: 2026-12-04
Verdict: changes requested (round 1)

Concerns:
1. **Blocking:** `api::SceneTransition` is both a response type and `deny_unknown_fields`, so new fields would break older clients reading `scene.list`.
   Resolution: the type is unchanged. The fields go on `SceneInfo` and `SetSceneTransition`.
2. A missing kind could not be replaced by a real Cut, and the host's no-op check ignored the table.
   Resolution: `cut` keeps the id and `kind_id` drops it. The no-op check compares the table.
3. The family match in `rbs-sources` (engine class) is still a closed match, and the record lacked `name` and `schema`.
   Resolution: both are added. The exception is stated under ADR-0162 decision 8 and bounded by the ratchet.
4. The host's `SourceKind` decides behaviour, including the `record_separately` alias.
   Resolution: the alias moves to `tracks`. The host's `SourceKind` is named as an open item.
5. `TargetList.kind` would have become nullable, and the `settings.*_recent_targets` methods were not covered.
   Resolution: `kind` stays required, and both methods are covered.
6. `kind: null` no longer means "missing".
   Resolution: `type_missing` and the sentence clients show are added.
7. Callers that bypass the record were not named.
   Resolution: each is named, and each reads the session registry.
8. The missing-transition table was not followed through every edit.
   Resolution: duplicate, the copies path, remove and its undo, and both imports are covered.
9. A byte-for-byte save cannot hold, because `write_format` rewrites the document.
   Resolution: the test checks the same key and the same id after save and reload. The version note is added.
10. Some types lose `Copy`, and servers that deny unknown fields refuse the new fields.
    Resolution: both are listed in Consequences, with the check for protocol 1.137.
11. `TransitionStateChanged.kind_id` was undefined for a missing kind.
    Resolution: it is the stored id, plus `kind_missing`.
12. Three small fact errors.
    Resolution: all three are fixed.
13. Follow-ups were missing.
    Resolution: they are listed.

Reviewer: the same independent AI session (round 2)
Date: 2026-12-04
Verdict: approve once A and B are fixed in the text. All round-1 concerns are resolved, and no hot path is touched.

Concerns (all fixed in the text):
- A. `type_missing` now also covers a registered type that is not installed. This is the same test the binder uses.
- B. The claim about `deny_unknown_fields` is corrected for `AddSource` and `TargetsParams`.
- C. The text now covers three cases: a slot a request does not name keeps its id; `null` with a `kind_id` is `invalid_params`; and the window's picker must send `kind_id`.
- D. The guest alias change is recorded as a fix in the 1.137 line.
- E. `schema` is `&'static` for the built-ins, and owned from step 3.
- Process: no code for this ADR merges before the owner accepts it.

Owner approval: Salih, 2026-12-04 (decision card in the project thread, "Accept ADR-0221"). Accepted.

Implementation note (2026-12-04, while building part C; the decision is unchanged otherwise): `TransitionStateChanged` gains `kind_id` only, the type id of what ran, which for a missing kind is the Cut stand-in's id. The `kind_missing` flag of decision 11 is left out, because the engine's transition event does not say whether a Cut came from a one-off request, the scene's override or the collection's slot, and guessing would mislabel a one-off `cut`. The stored id stays visible on the collection's and the scene's rows. Adding the flag needs the slot on the engine event (`rbs-record`) and is a follow-up; the owner was told in the thread.
