# ADR-0258: Build the UI crates in order on macOS CI

- Status: Accepted
- Date: 2026-12-16
- Deciders: Salih (owner)
- Supersedes: [ADR-0240](0240-build-the-main-window-crate-after-the-settings-crate-on-linux.md) in part: decision 1's table (the edge now sits in `[target.'cfg(any(target_os = "linux", rbs_ui_order))'.dependencies]`), and decision 2's "exactly this one edge" and "No other window crate depends on another, and macOS and Windows keep the parallel build of ADR-0138". [ADR-0241](0241-keep-inlined-slint-components-small.md) in part: decision 5's "not a second edge", for the ordered build of decision 1 only. The rest of both ADRs is unchanged

## Context

The macOS test job of `ci.yml` took about 38 minutes per pull request, the longest job of the PR check. The step times and logs of 11 pull requests on 2026-12-15 show that the tests themselves take about 6 of those minutes. Building the test binaries takes 25 to 42 minutes, against 5m42 on Linux for the same build.

The run of PR #35 (run 49674292382, 2026-12-15) measured it. It used `--timings` and sampled swap and memory pressure every 15 s:

- Runner: `macos-latest` (image `macos-26-arm64`), Apple M1 (Virtual), 3 cores, 7.5 GB.
- Building the test binaries took 1760 s (29 min, timings page; the step took 29m35).
- Cargo started `rbs-app-ui-settings`, `rbs-app-ui-main` and `rbs-app-ui-probes` within 5 s of each other. They took 1126 s, 1365 s and 811 s, and `rbs-app-ui-dialogs` took 446 s after them. The UI crates ran from 105 s to 1471 s into the build: about 23 minutes. On the Linux runner (4 cores, 16 GB, the ADR-0240 edge) the same crates took 172 s, 179 s, 136 s and 105 s.
- Swap in use rose from 0 to about 1.9 GB while those crates compiled (23:35 to 23:51), and fell to 0.15 GB afterwards.
- Summed unit time of the UI crates: 3825 s on macOS against 645 s on Linux. The rest of the workspace: 1445 s against 838 s.

Each of the two largest crates needs about 5.3 to 7.2 GB of compiler memory (ADR-0241's numbers), so two or three of them at once cannot fit in 7.5 GB.

ADR-0241 found that Slint 1.18 cannot share components between crates, so a further split of the window crates waits for a Slint upgrade (ADR-0241 decision 5).

A developer's Mac has the memory for the parallel build (ADR-0240: about 110 s saved per cold build), so it must keep it.

## Decision

1. The UI window crates get a build order only in builds that pass `--cfg rbs_ui_order` in `RUSTFLAGS`. Cargo then builds them in the chain settings → main → dialogs → probes. Each crate depends on the previous one for build order only, so Cargo starts it once the previous crate's metadata is written:
   - `rbs-app-ui-main` → `rbs-app-ui-settings` in `[target.'cfg(any(target_os = "linux", rbs_ui_order))'.dependencies]` (the ADR-0240 edge, also on in an ordered build);
   - `rbs-app-ui-dialogs` → `rbs-app-ui-main` in `[target.'cfg(rbs_ui_order)'.dependencies]`;
   - `rbs-app-ui-probes` → `rbs-app-ui-dialogs` in `[target.'cfg(rbs_ui_order)'.dependencies]`.

   No code names a crate it waits for.
2. Only the macOS test job of `ci.yml` sets `--cfg rbs_ui_order`. It is in the job's `RUSTFLAGS` for every step, so all its steps share one build and one cache key. Local builds, device builds (`tools/dev`), releases and the other CI jobs do not set it. Linux keeps exactly the ADR-0240 edge, and Windows and a developer's Mac keep the parallel build of ADR-0138.
3. `cargo xtask check-layers` (`xtask/src/build_order.rs`, with tests) allows exactly these three edges, each only in its own table. It fails when an edge is in any other table or when the waiting crate's code names the crate it waits for.
4. The split that ADR-0241 decision 5 leaves to a Slint upgrade (its own ADR) removes all three edges and `xtask/src/build_order.rs` in the same change.

## Consequences

- On macOS CI at most one UI crate's front end runs beside the previous crate's code generation, instead of three whole compiles at once. That overlap is not free: code generation adds about 2.3 GB (ADR-0240) and the main crate alone peaks at about 7.2 GiB (ADR-0241), so some swapping is likely to remain. The window crates' build scripts (the Slint compile, 8 to 10 s each) still run side by side; they declare no `links`, so Cargo does not order them. Expected: the UI crates take roughly 8 to 12 minutes instead of 23, and the test build roughly 13 to 17 minutes instead of 29. These are estimates from the numbers above. The first run of this change measures it with the same `--timings` artifact and memory log, and the measured result is recorded here before acceptance. If swap stays high, a lower job count for the macOS CI job is the next candidate. ADR-0241 decision 5 rules that out today, so it would need its own decision.
- The macOS job's `RUSTFLAGS` change gives its cache a new key. Pull requests build the third-party crates cold, about 20 minutes more, until the next nightly run on `main` saves the new cache. Until GitHub evicts the old macOS cache, both count toward the repository's 10 GB cache limit, which can evict a Linux or Windows cache for about a day. Linux and Windows keep the same `RUSTFLAGS` and the same keys.
- In an ordered build a change to the settings crate also rebuilds main, dialogs and probes, and a change to main also rebuilds dialogs and probes. Most UI changes rebuild all of them anyway, and only macOS CI pays this.
- `Cargo.lock` has no platform field, so it lists the two new edges for every platform. `cargo xtask affected` therefore selects dialogs and probes when main changes, and main, dialogs and probes when settings changes. None of these crates has tests of its own, and the facade and `rbs-app` are selected through any UI crate anyway, so the same tests run.
- Unchanged: no window crate declares `links`, so no build script sees new `DEP_*` variables. They share the Slint pin and features, so feature unification does not change. Under `SLINT_LIVE_PREVIEW` they compile nothing.
- `--cfg rbs_ui_order` raises no `unexpected_cfgs` warning: the cfg appears only in `Cargo.toml` target tables. This was checked with `-D warnings` on a two-crate workspace.

## Alternatives considered

- **The chain on every platform.** Costs a developer's Mac and Windows the parallel UI build.
- **Run the macOS tests only in the nightly run.** No ADR is needed, but macOS-only breaks would reach `main` and show up the next morning. The owner chose the build order (decision card, 2026-12-16).
- **Pre-build the UI crates with one job in a separate CI step.** Building them by `-p` resolves features for that package set alone. That makes a second variant of Slint and its dependencies, which the test build cannot reuse (checked on Linux, 2026-12-16).
- **Fewer build jobs on macOS (`--build-jobs 1` or 2).** One job serialises the whole workspace. Two still let the two largest crates meet, about 12.5 GB on a 7.5 GB machine.
- **A larger macOS runner.** Larger runners are paid. The standard runners are free for the public repository.

## Measured

The PR run of this change (run 49763548055, 2026-12-16, same runner type) had no cache for the new key, so it also built every third-party crate (604 units). The UI crates now ran one after another: settings 78 s, main 112 s, dialogs 46 s, probes 58 s, from 164 s to 404 s into the build (about 4 minutes, against about 23). The whole test build took 449 s (7.5 minutes, against 29 with a warm cache). Swap stayed at 0 for the whole job, against up to 1.9 GB before. The ordered chain avoided the swap that Consequences expected might remain.

A second run (run 49777335593, 2026-12-16, also with no cache) landed on a slower runner: every unit took 2.3 to 3 times as long as in the first run (`str0m` 13 s to 32 s, `rbs-api` 12 s to 35 s, `i-slint-compiler` 104 s to 192 s). The UI crates, still one after another, took settings 449 s, main 555 s, dialogs 243 s and probes 126 s, about 4.7 times the first run; swap peaked at 376 MB and free memory fell to 35% while settings and main ran beside the rest of the build. The test build took 1542 s (26 minutes). The ordered UI crates still finished faster than the crates running side by side before (1126 to 1365 s each), but on a slow runner the order alone does not bring the build under 10 minutes. Both runs are cold; a warm cache on `main` skips the third-party crates.

## Implementation

Done in the change that added this ADR: the two `cfg(rbs_ui_order)` edges and the widened main edge, the `xtask/src/build_order.rs` check, and the macOS `RUSTFLAGS` in `ci.yml`.

## Review

Round 1: independent AI session, 2026-12-16. Verdict: changes requested, nothing blocking. It checked by running `cargo test -p xtask build_order`, `cargo tree --target aarch64-apple-darwin` with and without the cfg, and `rustc -D warnings --cfg rbs_ui_order` with the workspace's check-cfg list.

1. The supersede line missed ADR-0241 decision 5's "not a second edge", the text in force (should fix). Resolved: supersede line and README row.
2. Decision 4 and the module comment cited ADR-0138 decision 8, which ADR-0241 superseded (should fix). Resolved: both point to ADR-0241 decision 5.
3. The chain still overlaps one front end with the previous crate's code generation, and the build scripts still run side by side (should fix). Resolved: Consequences, with the next candidate named.
4. "21 minutes" did not match the timings, and "about 29" was untraced (should fix). Resolved: 105 s to 1471 s (about 23 minutes) and the 1760 s build in the Context, and in the `ci.yml` comment.
5. `-D warnings` is written twice in `ci.yml` (nit). Resolved: a keep-in-sync comment.
6. Both macOS caches count toward the 10 GB limit for a while (nit). Resolved: Consequences.
7. `implementation.toml` says "not started" with the code on the branch (nit). Resolved: Implementation section.
8. The memory-watch comment said 7 GB (nit). Resolved: 7.5 GB.

Accepted by the owner (Salih) on 2026-12-16, after both measured runs.
