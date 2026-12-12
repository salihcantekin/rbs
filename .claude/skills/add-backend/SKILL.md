---
name: add-backend
description: Add a new adapter (backend) for an RBS port such as capture, audio I/O, codec, mux or transport. Use for any new encoder, capture API, protocol or replacement of an existing library like FFmpeg.
---

# Add a backend adapter

Follow these steps in order. Spec: `docs/specs/backend-ports.md`. Decisions: `docs/adr/0003-ports-and-adapters.md`, ADR-0160 (one adapter list in `rbs-platform`), ADR-0162 (registries).

1. **Identify the port.** Capture, audio I/O, codec, mux or transport (the Ports table of the spec), or one of the later ports: media-file decoders (`rbs-media-decode`, ADR-0108), text renderers (ADR-0129), guest peer (`rbs-peer`, ADR-0139), echo canceller (`rbs-aec`, ADR-0207), virtual camera (`rbs-vcam`), input (`rbs-input`). If the technology does not fit any port, stop and propose a spec change instead of bending a port.
2. **Check the port supports what you need.** If the adapter needs a capability key or trait method that does not exist, change the port first (separate PR, spec updated, semver respected).
3. **Create the crate** `crates/rbs-<port>-<name>` (for example `rbs-codec-nvenc`). Dependencies allowed: its port crate, `rbs-core`, format helpers, the adapter support crate of its port (`rbs-codec-hw` for hardware video encoders), vendor/binding crates. Never another adapter, never `rbs-graph`, `rbs-scene`, an engine crate or UI crates. Give it a layer class: add its name to the `Class::Adapter` arm of `class()` in `xtask/src/main.rs` and to the Adapters row of the layer table in `docs/architecture/overview.md` (`cargo xtask check-layers`).
4. **Platform gating.** Use `#[cfg(target_os = ...)]` at the crate level so the crate builds (as an empty adapter that probes to nothing) on unsupported platforms.
5. **Implement `AdapterFactory`.**
   - `id()`: reverse-DNS, stable forever (`org.rbs.codec.nvenc`).
   - `probe()`: fast (< 50 ms), never panics, returns an empty set when hardware or libraries are missing. Declare only capabilities you will actually honour.
6. **Implement the port traits.** Typed errors, `is_recoverable()` correct, no panics. Real-time-marked methods do not allocate or block. Report what the adapter does through `rbs_core::{error,warn,info,debug}!(Area::X, ...)` at the level `docs/specs/diagnostics-log.md` ("What is logged") gives for its area (ADR-0158): device opened or closed at `info`, a fallback at `warn`, never a line per frame, packet or block (count it and summarise it on a cold thread), never a stream key, token or URL query. No `println!`, `eprintln!` or `log`/`tracing` macros.
7. **Run the conformance suite** from the port crate in the adapter's tests (`tests/conformance.rs`). Hardware cases must skip cleanly without hardware.
8. **Register** the adapter in `crates/rbs-platform` (ADR-0160), the one list both composition roots (`rbs-app`, `rbs-cli`) use. Do not add it to `rbs-app` or `rbs-cli` directly, and never to `rbs-mcp`.
   - Add the dependency to `crates/rbs-platform/Cargo.toml`, under the right `[target.'cfg(...)'.dependencies]` table for a platform adapter.
   - Add one `register` line in the per-platform function of `crates/rbs-platform/src/lib.rs` (common, platform I/O, video encoders, demo, media decoders). Registration order is the preference order within a registry: put it where it should be tried, and only before an existing adapter if it should be preferred.
   - The factory's constructor must not probe, load a library or open a device (ADR-0160 decision 1, P13); probing stays in `probe()`.
   - Update the golden order test in `crates/rbs-platform/src/tests.rs` (`every_registry_lists_its_adapters_in_order`) for each platform the adapter registers on. Run `cargo test -p rbs-platform`.
9. **Docs.** Crate-level docs: what it wraps, platforms, licence of the vendor dependency, known limitations.
10. **Measure** with the `measure-performance` skill if it is on the frame path.
11. **Review** with the `risky-review` skill if there is any `unsafe` or FFI.

Done when: fmt, `check-layers`, clippy, the adapter's tests and conformance, and `rbs-platform`'s tests pass; no engine crate was changed; the commit or PR lists the capabilities declared. Code that builds only on Windows or macOS is checked on that machine with `cargo xtask device-check lint` and `adapters` (one short run, slot from the coordinator); a cloud container checks the Linux side only.
