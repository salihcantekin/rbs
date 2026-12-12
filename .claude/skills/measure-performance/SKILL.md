---
name: measure-performance
description: Measure the CPU, GPU, memory and allocation impact of an RBS change against main. Use when touching a hot path or making any performance claim.
---

# Measure performance

Budgets: `docs/specs/performance-budgets.md`. Decision: ADR-0009. Hot paths: `docs/architecture/hot-paths.md`.

## Build profile

- Numbers come only from optimised builds: `cargo bench` (bench profile) or `--release`. Never from a debug build, and never from `devrel` (`tools/dev/build.sh --fast`): it has no cross-crate LTO and 16 codegen units, so it is for trying a build on a device, not for numbers (CLAUDE.md "Device builds").
- Memory (RSS, peak memory) is measured on a release build only; debug and `devrel` numbers are not reported.
- A release build on the Mac or SC-PC is made only for this purpose and only when the measurement is asked for (project rule 5).

## Steps

1. **Identify the affected benchmarks**: the criterion micro-benchmarks under `crates/<crate>/benches/` of the touched crates, and the scenario examples if the change is on the frame or audio path (`crates/rbs-app/examples/*_cost.rs`: `canvas_cost`, `iso_cost`, `projector_cost`, `track_cost`, `transition_cost`; each prints process CPU, peak memory, frames and drops, and its header gives the command). UI responsiveness uses the measure mode (`RBS_MEASURE_UI`, or `cargo xtask device-check app --release`; performance-budgets "Responsiveness").
2. **Baseline on main, in the same checkout.** Do not make a separate worktree or a second `target/` (on the Mac this is forbidden; in the cloud it doubles disk use). Stash or commit your change, check out `main` (or `git merge-base HEAD origin/main`), and run `cargo bench -p <crate> --bench <name> -- --save-baseline main`; then return to the branch.
3. **Run on the branch:** `cargo bench -p <crate> --bench <name> -- --baseline main`. For a scenario example, run main and the branch alternately on the same machine a few times each and compare the medians.
4. **Allocation check:** run the crate's allocation-count tests (a counting `GlobalAlloc` in the test binary, named `alloc*.rs` under `tests/`, for example `crates/rbs-codec-opus/tests/alloc.rs`, `crates/rbs-mux-fmp4/tests/alloc_per_packet.rs`). If the changed function has none, add one in the same change.
5. **Report** in the commit message, PR or ADR as a table: benchmark, main, branch, change %, verdict against budget. Include machine, OS, build profile and commit. Reference machines: Mac M4 Pro, Windows RTX 4090 + Ryzen 9 7950X (SC-PC), and the cloud container (about 4 vCPUs; set `CARGO_BUILD_JOBS=2`, noisy, good for relative micro-benchmarks only).
6. A regression over 5 % on a micro-benchmark is not acceptable without a written reason and the owner's agreement.
7. Never claim "faster" or "more efficient" without these numbers.

Device runs are short (minutes), one thread per machine with the slot the coordinator hands out, and never a GPU stress loop on SC-PC without the owner's OK.

If a benchmark does not exist for the hot path you touched, add one in the same change.
