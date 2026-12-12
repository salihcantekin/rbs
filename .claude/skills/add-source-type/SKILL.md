---
name: add-source-type
description: Add a new source type to RBS (a kind of capture, device, file, page or generated picture or sound a user can add to a scene). Use for any new entry in Add source, before writing its node or adapter.
---

# Add a source type

Reference change: the Application source (ADR-0212, protocol 1.128) on top of the `rbs-params` source schemas (ADR-0213). Follow it with `git grep -n APPLICATION_SOURCE` and `git grep -n "SourceKind::Application"`: every hit is a place a new type may need. Specs: `docs/specs/scene-sources.md`, `docs/specs/params.md`, the port spec of the adapter (`capture-port.md`, `audio-io-port.md`, `media-decode-port.md`, ...), `docs/specs/control-api.md`.

## Before any code

1. **Decision.** A type that needs a new port, a new OS API or a new kind of stored setting gets an ADR (`write-adr`, number from the coordinator; an independent review and the owner's approval before it is built, rule 11). A type that only combines what exists may go without one: say why in the commit.
2. **Visual proposal.** The type appears in Add source, the picker and Source settings, so propose to the owner what the user will see before building it (rule 16). Picture lists use the shared `PickerItem` row; Source settings come from the schema, not new hand-made rows.
3. **Extension-ready (rule 19, ADR-0162).** The type is addressed by its id (`org.rbs.source.<name>`), declares its settings as an `rbs-params` schema and reaches the engine only through what a plugin could be given. It registers a `SourceType` record in `rbs_sources::SourceTypeRegistry` (ADR-0221): callers outside `rbs-sources` ask the record (`port`, `tracks`, `still`, `live_keys`, `activity`, `schema`, `name`, `category`), never the type's family. `SourceClass` is crate-private and is matched only by the code that runs a built-in; the `check-code` ratchet keeps that count from rising. Add no new closed list and no new `match` on built-in types in the engine or the studio host.

## Files, in order

1. **Type id and record** (`crates/rbs-sources/src/types.rs`, `type_registry.rs`): the `*_SOURCE` constant and its place in `types::ALL` (Add source's order); its `SourceType` in `SourceTypeRegistry::with_builtins`, in the same order, with its English name, its ADR-0195 category id from `SOURCE_CATEGORIES` (a new category only with the owner's approval) and its family, from which `SourceType::builtin` derives port, tracks, stillness, live keys and activity. Change a derived field on the record when the family's default does not fit.
2. **Settings schema** (`crates/rbs-sources/src/schema.rs`): a `&[DocField]` list in display order, a `TypeSchema` (identity keys, `outside` keys stored as text), and its row in `builtin_schema` (the record's `schema` points at it). Option lists the window shows come from `option_lists` or a `suggest` list (`source.field_options`), never a list written in `.slint` (ADR-0213). Every setting goes through `rbs-params`: no settings struct beside it.
3. **Registry and node** (`crates/rbs-sources/src/registry.rs`): how the type opens its node, the default target (none for a user's choice such as a window), permissions in `permissions.rs`. The node follows `add-graph-node`; the OS part is an adapter behind a port (`add-backend`), registered in `rbs-platform`.
4. **Capabilities.** Offer the type only where an adapter reports it can (the capture adapter lists the target kind); never branch on OS or vendor names in engine code (rule 4).
5. **Control API** (`crates/rbs-api/src/types/source_kind.rs` and the `studio.info.kinds` name): the `SourceKind` variant, its wire name, its `type_id()` arm and entry in `SourceKind::ALL`, and its doc line with the protocol version. Rows carry `type_id` from the stored id on their own (protocol 1.137), and `source.add`/`source.targets` accept the id without a new variant. That is an API change: follow `add-api-method` for the number, schema snapshot and spec section.
6. **Studio host** (`crates/rbs-studio-host/src/studio_host/`): `sources.rs`, `targets.rs`, `pickers.rs`, `source_settings.rs`, `api_convert.rs`, `attributes.rs` (Paste and Reset, ADR-0133) as the grep shows. No new `match` arm on the kind where a schema or capability answers the question.
7. **Window** (`crates/rbs-app/src/studio_ui/add_picker.rs`, `settings_choices.rs`, `source_look.rs`, `activity_choice.rs`, `silence.rs`): the Add source entry, picker badges, icon (`rbs-ui` `icon.rs`) and label (`rbs-ui` `command/labels.rs`). Theme tokens only (rule 15), library components only, glossary terms (`docs/ui/glossary.md`, add the new term there). Run `ui-review`.
8. **Specs in the same change:** `scene-sources.md` (the type, its settings and identity), the port spec, `control-api.md` (protocol section), `ui-design-system.md` if a component changed, `docs/status.md` row.

## Tests (only the ones you add or change)

- `rbs-sources`: the schema accepts its defaults and refuses out-of-range values; the record's category, port and tracks (like `application_options_are_its_own_bool_keys`); `builtins_follow_the_id_list_once_each` covers the order.
- `rbs-api`: JSON round trip of the new `SourceKind` (`tests/json.rs`, a `protocol_1_NNN.rs` file when the version brings more than one item).
- `rbs-studio-host` `tests/studio/`: `source.types` lists it with its fields (`source_types.rs`), `source.add` and `source.set_settings` check against the schema; a flow test for what the type does that others do not (as `app_return.rs`).
- Adapter conformance tests where a new adapter came with it; hardware tests skip themselves without the device.
- Screenshot test for the owner (dark theme only), ignored and run by hand: a module `crates/rbs-app/tests/shots/<name>_shots.rs` declared in `shots/main.rs`, run with `RBS_SHOTS_DIR=... cargo test -p rbs-app --test shots <name>_shots:: -- --ignored`.

Run only these, with `cargo xtask affected test -- -E 'test(/^<module>::/)'` (or `cargo nextest run --workspace -E 'package(<crate>) & test(...)'`; never `-p` for `rbs-app` or a crate below it, CLAUDE.md gate). Then `device-test` for the OS part and `finish-and-merge`.

Done when: the type is in `source.types` with its schema, Add source offers it only where an adapter can, the specs and status row say what is built, and the owner approved the dark screenshots.
