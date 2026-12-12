---
name: risky-review
description: Fresh-eyes checklist for RBS changes touching unsafe code, FFI, GPU interop, real-time threads, cross-thread state, the plugin ABI or public contracts. Run before finishing such a change.
---

# Risky change review

Read the diff as a reviewer who did not write it. Report each item as OK / Issue / N/A with a one-line reason.

## unsafe and FFI
- `unsafe` appears only in adapter crates or marked low-level modules (CLAUDE.md rule 7).
- Every `unsafe` block has a `// SAFETY:` comment stating the invariant and why it holds.
- Pointer lifetimes: nothing outlives the foreign object; no use after the vendor `release`/`destroy` call.
- Ownership across FFI is explicit (who frees what); `Drop` releases every handle exactly once.
- No panics unwind across `extern "C"`: every function or block an OS or vendor library calls wraps its body in `catch_unwind` and returns a neutral value (silence, no frame, an error status). Since Rust 1.81 a panic there aborts the process (ADR-0055 decision 7).
- Thread affinity of the vendor API is respected (COM apartments, Metal command queues, CUDA contexts).

## GPU interop
- Synchronisation between producer and consumer (fences, keyed mutexes, semaphores) is correct on both sides.
- Texture formats and colour spaces match the negotiated link format.
- Pooled textures are not reused while an encoder still reads them.

## Real-time threads
- No allocation, locking, I/O, logging or unbounded loops in audio callbacks or `Node::process`.
- Queues are bounded; full-queue behaviour is defined and counted.

## Crash resilience (ADR-0055)
- Closures handed to Slint go through `rbs-app/src/entry.rs` (clippy enforces it for the Slint functions); a generated `on_*` callback goes through `on!` or starts with `entry::guard` (`tests/entry_points.rs` checks it).
- A new stream secret or URL is passed to `rbs_crash::add_secret` before use.
- Nothing on the UI thread runs a nested event loop or blocks (modal dialogs, `sleep`, `recv`, `join`).
- A new control thread calls `rbs_crash::report_panics_on_this_thread()`; a real-time thread never does.
- A step on the studio's control thread that can panic half-way leaves state `Host::recover` can reconcile.
- Library code has no `unwrap()`/`expect()` except for a proven invariant with a comment; port and plugin calls return typed errors (rule 8).

## Diagnostics log (ADR-0158)
- New behaviour is reported with `rbs_core::{error,warn,info,debug,trace}!(Area::X, ...)` at the level the diagnostics-log spec gives for the area; no `println!`, `eprintln!`, `dbg!` or `log`/`tracing` macro in library code.
- No log line on a real-time thread or hot path; no secret, stream key, token, URL query, command or setting payload, or text source content in any line.

## Concurrency
- Shared state uses the narrowest primitive; no lock held across an await or a callback into user code.
- Atomic orderings are justified.

## Contracts
- Public API, port traits, plugin ABI, control API or scene format changed? Spec updated, semver impact stated, compatibility tested, and an independent review recorded (rule 11).
- A control API change takes the next protocol number from the coordinator (never picked by the thread), updates the generated schema snapshot test and has a JSON round-trip test. A window operation with an API method goes through `studio_host::Command::Api` (ADR-0163); the counts in `command_path.rs` may only fall.
- A scene or settings format change takes its format number from the coordinator, adds an upgrade function and a fixture test that the previous version still loads.
- New settings of a source, filter or other extensible type are declared in its `rbs-params` schema (ADR-0213); no new closed list or `match` on built-in types (rule 19, ADR-0162).

## Tests
- Miri or sanitizer run for new `unsafe` where the platform allows.
- Code behind `#[cfg(windows)]` or `#[cfg(target_os = "macos")]` was checked on that OS (`cargo xtask device-check lint` / `adapters`, a short run in the slot the coordinator gives), or the PR says it was not.
- Conformance suite still passes; new failure modes have tests.

Finish by listing remaining risks for the human reviewer.
