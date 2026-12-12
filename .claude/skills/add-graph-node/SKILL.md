---
name: add-graph-node
description: Add a new media graph node type to RBS (source, video/audio filter, transition, mixer). Use when implementing any new effect, source or processing step.
---

# Add a media graph node

Specs: `docs/specs/media-graph.md`, `docs/specs/params.md`, and the one for the kind (`scene-sources.md`, `video-filters.md`, `audio-filters.md`, `io-nodes.md`). Decisions: ADR-0162 (extension-ready registries, CLAUDE.md rule 19, P16), ADR-0213 (source settings schemas), ADR-0158 (diagnostics log), ADR-0013 (zero cost when unused).

1. **Decide the kind** (Source, VideoFilter, AudioFilter, Transition, AudioMixer). If it needs external technology (OS API, vendor SDK), that part is an adapter behind a port (`add-backend` skill); the node only uses the port.
2. **Give it a type id and register it, extension-ready (rule 19, ADR-0162 decisions 4 and 8).**
   - The type id is a stable reverse-DNS string (`org.rbs.*` is reserved for built-ins). Scene files, looks and API payloads name the type by that id, and a document naming a type nobody registered must still load and save it back unchanged (decision 5).
   - Register through the registry for its kind: video filters in `rbs_filters::FilterRegistry` (`FilterType`; built-ins in `FilterRegistry::with_builtins`, a type of another engine crate through the composition root's `register` before `rbs_filters::install`), audio filters in `rbs_audio_filters::AudioFilterRegistry` (`AudioFilterType`, listed or hidden). Sources register a `SourceType` record in `rbs_sources::SourceTypeRegistry` (ADR-0221; see `add-source-type`). Where no registry exists yet, extend the existing closed list and nothing else: transitions in `TransitionKind` (rbs-scene and `rbs_api::TransitionKind`, with its `org.rbs.transition.<name>` id). Never add a new closed list or a new `match` on built-in types in the engine or the studio host.
   - The node reaches the rest of RBS only through what a plugin could also be given: ports and the adapter registry, the `rbs-params` schema and parameter channels, frames and buffers lent for a call, host services (decision 8(d)). If it cannot, say why in its ADR.
3. **Declare the settings as an `rbs-params` schema** (ADR-0162 decision 6, ADR-0213). One schema per type, listing every stored key with kind, range, default, help and disclosure level.
   - Sources: a `DocField` list in `crates/rbs-sources/src/schema.rs`, chosen by type id inside the existing `class_of` mapping (ADR-0213 decision 2), with the option flag for option keys and the named rules for checks a schema cannot state. Keys outside the schema (`adapter`, `target`, ...) are listed beside it. Run-time lists (modes, fonts, profiles) are `host_choice` fields. Do not add a `known_keys`-style list beside the schema.
   - Filters: the type's `fields` (`rbs_params::Field`) and the values reach `process` through the parameter channel; `rbs_params::Values` must not change shape (ADR-0023).
   - Option lists a screen shows come from the schema or the Rust definition (`rbs-app` `option_lists`), never written again in `.slint` (ADR-0213 decisions 6 and 7).
   - A type without a hand-made screen gets the generic form (the shared `SettingFieldView`, `crates/rbs-app/ui/setting_fields.slint`); a new hand-made screen is a visual change under CLAUDE.md rule 16 and goes through `ui-review`.
4. **Write the descriptor:** kind, input/output links with formats, and the schema from step 3.
5. **`prepare`** may allocate: create GPU pipelines, buffers, pools sized for the negotiated format.
6. **`process`** is real-time: no allocation, no blocking, no I/O, no log call (count events and summarise them on a cold thread, ADR-0158 "Hot-path rule"). Video filters work on GPU textures with WGSL; never read back to the CPU. A new per-frame branch that tests whether an inactive feature is enabled is a P13 failure: keep that node out of the scheduled graph. The default encode path's CPU readback is `YuvDownload` (ADR-0038); do not add another one beside it.
7. **Zero cost when unused (rule 10).** An installed but unused type adds no thread, timer, polling, GPU resource or device handle; those are created when an instance becomes Active and released when it leaves.
8. **Timestamps** pass through unchanged unless the node is a source (sources convert to master-clock time at the edge, ADR-0004).
9. **Failure:** return typed errors; the graph handles bypass and restart. Never panic. Cold-path events (opened, fell back, failed) are logged with `rbs_core::{error,warn,info,debug}!(Area::X, ...)` at the level `docs/specs/diagnostics-log.md` gives for the area; never a setting payload or text source content.
10. **Tests** (`test-reliability` skill; each runs in milliseconds):
    - Schema and settings validation, including a missing type id that round-trips unchanged.
    - Golden image test (video) or sample-exact test (audio) with the test clock.
    - Allocation-count test around `process` (a counting `GlobalAlloc` in the test binary, as in `crates/rbs-codec-opus/tests/alloc.rs`).
    - For a filter, the filter conformance suite of `rbs-filters`.
11. **Control API.** A new source kind or filter type shows in `source.types` / `filter.types` from its schema; if the API enum changes (`rbs_api::SourceKind`), that is a contract change: protocol number from the coordinator, spec updated, schema snapshot test (P14 review).
12. **Metrics:** make sure processing time is reported by the graph wrapper; add node-specific counters only if useful.
13. If the node is on a hot path for common scenes (`docs/architecture/hot-paths.md`), run `measure-performance` and `hot-path-review`; a human maintainer approves (rule 12).

Done when: the type's tests pass, golden/sample tests are committed, the spec for its kind lists it (filter catalogue, source types table), and `docs/status.md` is in sync.
