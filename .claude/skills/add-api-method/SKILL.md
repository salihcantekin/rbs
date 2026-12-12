---
name: add-api-method
description: Add or change a control API method, parameter, result field or event topic in RBS (rbs-api). Use for any new request a window, Stream Deck, MCP or remote client sends, and for every protocol version bump.
---

# Add a control API method

Reference change: `automation.field_options` (protocol 1.132, commit `02e2d8e`): `git show 02e2d8e --stat`. Spec: `docs/specs/control-api.md`. Decisions: ADR-0044 (protocol and schema), ADR-0163 (one command path for the window and the API), ADR-0196 (schemas in parts). The control API is a public contract: a new method needs no ADR when it follows an accepted one, but a changed meaning of an existing method does (rule 11).

## Before any code

1. **Protocol number.** Ask the coordinator for the next free protocol version (shared counter, CLAUDE.md "Numbers you do not pick yourself"). One version per change; never reuse one another branch took.
2. **Spec first** (rule 2): write the `### Protocol 1.NNN: <what>` section at the top of the protocol list in `control-api.md`, newest first: method, scope (`read`, `control`, `admin`) and effect, parameters, result, errors (`invalid_params`, `not_found`, `conflict`, `failed`, `not_permitted`), zero-cost note (what runs only while asked) and **Older clients and servers** (an older server answers `method_not_found`; what an older client loses). Add the row to the scope table when it is a new namespace.

## Files, in order

1. **Request type** (`crates/rbs-api/src/request/<namespace>.rs`): the `...Command` variant with a doc line `` /// `ns.method` (protocol 1.NNN). ``, its name in `method()`, and the parameter struct with `#[serde(deny_unknown_fields)]` and `#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]`. Optional fields use `#[serde(default, skip_serializing_if = ...)]` so older clients keep working.
   A parameter or row field that names a source or transition type carries its type id beside any short name (`type_id` for sources, `kind_id` for transitions, ADR-0221): resolve the pair with `NamedType::of` or `TransitionKind::named`, refuse disagreeing forms and unknown ids with `invalid_params`, and never add a type-specific enum where an id will do.
2. **Result type** (`crates/rbs-api/src/request.rs` `Response`, or `crates/rbs-api/src/types/`): reuse an existing result shape when one fits (`FieldOptionList`).
3. **Catalog** (`crates/rbs-api/src/request/methods.rs` `METHODS`): `m("ns.method", Some(Scope::...), Effect::...)`. The effect decides undo, on-air and token checks; pick the narrowest true one.
4. **Wire** (`crates/rbs-api/src/request/wire.rs`): the `WireRequest` variant with `#[serde(rename = "ns.method")]` and both directions in `wire_conversions!`.
5. **Schema** (`crates/rbs-api/src/schema.rs`): the `pair::<Params, Result>(WireRequest::...)` entry, then regenerate the checked-in shards: `cargo run -p rbs-api --example generate-schemas --features schema` (writes `crates/rbs-api/schemas/<namespace>.json`). Never edit those JSON files by hand.
6. **Version** (`crates/rbs-api/src/session.rs`): `PROTOCOL_VERSION`, with one comment line for the new version.
7. **Server** (`crates/rbs-studio-host/src/studio_host/...`): the handler beside its namespace (`automation.rs`, `control_api/api_*.rs`); typed `ApiError`s with the spec's texts, no panic, no I/O on the control thread beyond what the spec says. Keep `control_api/family.rs` within its size limit: a new family of methods gets its own file.
8. **Window path** (ADR-0163): the window sends the new operation as `studio_host::Command::Api`, not a new `Command` variant. A window-only variant needs a reason row in `crates/rbs-studio-host/src/studio_host/command_path.rs`, whose counts may only fall.
9. **Other clients**: `rbs-mcp` tools and the Stream Deck plugin (`integrations/stream-deck/`) only when the spec says they expose it; `ui.*` client-scoped methods go in `UI_METHODS` and are routed, not in the schema.
10. **Diagnostics** (rule 20): log at the level `diagnostics-log.md` gives the area; never a token, key or setting payload in a line.

## Tests (only the ones you add or change)

- **JSON round trip and schema** (`crates/rbs-api/tests/json/<namespace>.rs`): add the request to the namespace's request list, so it round-trips and validates against its generated input schema (`validate_requests`). A version with several items may get `tests/protocol_1_NNN.rs`.
- **Schema snapshot**: `cargo test -p rbs-api --features schema --test catalog generated_schemas_match_the_checked_in_snapshot`.
- **Server** (`crates/rbs-studio-host/tests/studio/<namespace>.rs`): the answer, each error kind, and the scope a token needs.
- Run only these: `cargo test -p rbs-api --test json`, the catalog test above and `cargo test -p rbs-studio-host --test studio <namespace>`.

## Finish

`docs/status.md` row when a capability changed, then `finish-and-merge`. Commit title names the protocol: `feat(<area>): <what> (protocol 1.NNN)`.

Done when: the method is in `METHODS`, the wire enum, the regenerated schema and the spec section with the same number, its round trip and server tests pass, and no window-only `Command` was added without a reason.
