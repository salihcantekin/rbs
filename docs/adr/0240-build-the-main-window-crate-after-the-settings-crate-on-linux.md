# ADR-0240: Build the main window crate after the settings crate on Linux

- Status: Accepted
- Date: 2026-12-11
- Deciders: Salih (owner)
- Supersedes: [ADR-0138](0138-split-the-generated-ui-crate.md) in part: decision 1's "Only this facade names the split crates", and the `check-layers` rule from its Consequences that a UI crate depends on another only from the facade or on the base. Both now have one exception (decision 1 here). The rest of ADR-0138, decision 8 included, is unchanged

## Context

Cloud sessions build in a 4-core, 15 GB container with `CARGO_BUILD_JOBS=2` (CLAUDE.md, "Worktrees and `target/`"). The development bottleneck analysis of 2026-12-11 saw about one cold `cargo test --workspace --no-run` in four killed for lack of memory (its own runs, not logged here), and a killed build costs the whole build again.

Measured on 2026-12-11 (main dc0d297, cloud container, cooked third-party crates, a 1 s sampler of each `rustc` process's resident memory and of the container's used memory; logs kept with the thread):

| Crate | Peak memory | Compile time |
| --- | --- | --- |
| `rbs-app-ui-settings` | 8.2 to 8.3 GB | 170 to 180 s |
| `rbs-app-ui-main` | 7.5 GB | 150 to 170 s |
| `rbs-app-ui-probes` | 5.0 GB | about 100 s |
| `rbs-app-ui-dialogs` | 4.5 to 4.6 GB | about 85 s |
| any other workspace crate | 1.5 GB or less | |

`-Z time-passes` on the settings crate shows why: its 46 MB of generated Rust holds about 6.5 GB through type checking, borrow checking and metadata, and code generation adds about 2.3 GB on top, near the end of the compile. 16 codegen units took about 1 GB off in isolation but not in a real build, and 4 units cost more; the front end sets the floor.

With two jobs only two `rustc` processes run at once. ADR-0138 made the window crates independent so they compile in parallel, so Cargo's order among them is not fixed. Whether a build survives depends on whether the two largest crates reach their late peaks together:

- Both crates made ready at the same moment (`cargo build -p rbs-app-ui-settings -p rbs-app-ui-main` after touching both) reproduced the failure: the settings crate was killed at 14.4 GB used.
- A `cargo build --workspace` in which they overlapped for about 66 s, one early and one late in its compile, passed at 11.8 GB.
- Cold test builds in which Cargo happened to run them one after the other peaked at 12.5 GB (513 s). The settings and probes crates overlapped there too.

ADR-0138 decision 8 already says a window group is split further once one crate compiles for over 150 s or peaks over 6 GB, and both crates are now over it. That split is a larger change (new crates, roots, check rules and Slint library imports) and needs its own design and measurements.

## Decision

1. Until the settings or the main window group is split under ADR-0138 decision 8, on Linux `rbs-app-ui-main` must list `rbs-app-ui-settings` as a normal dependency under `[target.'cfg(target_os = "linux")'.dependencies]` only, with a comment that says it is there for build order only. The main crate's code must not name `rbs_app_ui_settings`.
2. `cargo xtask check-layers` must allow exactly this one edge between window crates, and must fail when the edge is in any other dependency table or when a file under `crates/rbs-app-ui-main/src` names `rbs_app_ui_settings` (`xtask/src/build_order.rs`, with tests). No other window crate depends on another, and macOS and Windows keep the parallel build of ADR-0138.
3. The split under ADR-0138 decision 8 removes this edge and `xtask/src/build_order.rs` in the same change. Until then, if the container's used memory, measured with the method above, goes over 13.5 GB in a cold `cargo test --workspace --no-run` with two jobs (the container has 15 GB; the forced failure was killed at 14.4 GB used), or a build is killed again, the next fix is that split, not a second order edge and not a lower job count.

## Consequences

- The two largest crates no longer reach their peaks together in the cloud. Measured on 2026-12-11 with the edge (same container and method):
  - Three cold `cargo test --workspace --no-run` builds: 485 to 520 s, peaks 12.1 to 12.5 GB, none killed (before: 513 s, 12.5 GB). The first two also had 16 codegen units on the UI crates, which this change does not keep; the third, like for like, took 485 s at 12.5 GB. Cargo started the main crate as soon as the settings crate had finished, at no cost in time against the lucky order.
  - The forced case of the Context finished in 272 s at 10.5 GB. There, with nothing else to do, Cargo started the main crate once the settings crate's metadata was written (at 125 s), so the main crate's front end overlapped only the settings crate's code generation.
  - Three passing builds cannot show the failure rate by themselves; the forced case is the evidence that the edge removes the failing order.
- Risk that remains: the edge removes only the settings and main pair. The settings crate still compiles beside the probes or dialogs crate in every logged build; if the settings and probes peaks met, with the 0.4 to 0.9 GB the rest of the container used at those moments, the total would be about 14.1 GB, close to where the forced failure was killed. No logged build came near it (12.5 GB at most), but the edge lowers the risk without removing it; decision 3 names the next step.
- Costs on Linux: the main crate rebuilds when the settings crate changes (about 165 s more for a change to a settings page alone; most UI changes rebuild both anyway), and a `cargo check` or clippy run checks the two one after the other. Release and devrel builds on Linux get the same order; they were not measured, and no Linux release is planned.
- `Cargo.lock` has no platform field, so `cargo xtask affected` selects the main crate on every platform when only the settings crate changes. The main crate has no tests of its own, and the facade and `rbs-app` are selected through the settings crate anyway, so the selection runs the same tests.
- Checked and unaffected: the settings crate declares no `links`, so the main crate's build script sees no new `DEP_*` variables; it has no features and the same Slint features, so feature unification does not change; under `SLINT_LIVE_PREVIEW` both compile nothing, so `rbs-app-ui-single` and `cargo xtask ui-dev` are unchanged; the workspace has no unused-dependency lint.
- macOS and Windows device builds are unchanged.

## Alternatives considered

- **One job (`CARGO_BUILD_JOBS=1`).** Never runs out of memory, but makes every cloud build about twice as slow.
- **Fewer codegen units for the UI crates.** Measured: no gain in a real build (8.17 GB instead of 8.30 GB).
- **A `rustc` wrapper with a file lock in the cloud setup script.** Works without touching the crate graph, but a waiting `rustc` holds one of the two job slots idle, it protects only sessions whose environment snapshot has the wrapper, and it lives outside the repository.
- **The edge on every platform.** Simpler, but costs the Mac and Windows the parallel UI build ADR-0138 was made for (about 110 s per cold or components build on the Mac).
- **The split under ADR-0138 decision 8 now.** The lasting fix and kept as the next step (decision 3), but a larger design than the cloud's failing builds can wait for; the edge is one line and removed by that split.

## Review

Round 1: independent AI session, 2026-12-11. Verdict: changes requested.

1. `check-layers` (`deny_app_ui`) rejects the edge, target tables included, while the ADR said no code changes (blocking). Resolved: decision 2 and `xtask/src/build_order.rs` with tests.
2. ADR-0138 decision 8 already asks for a split; the edge was not framed against it (should fix). Resolved: decision 1 makes the edge a stopgap until that split, decision 3 makes the split the next step.
3. The threshold was a sum of crate peaks (should fix). Resolved in round 2: a measured container total (decision 3).
4. The passing overlap run and the unlogged failure rate were left out (should fix). Resolved: Context and Consequences.
5. Linux check and clippy order, `affected` selection through `Cargo.lock`, unmeasured Linux release builds (should fix). Resolved: Consequences.
6. "Code must not name the settings crate" was unchecked (should fix). Resolved: decision 2.
7. `links`, features and the live preview unaffected (nit). Resolved: Consequences.
8. The build order was described only as the forced case showed it (nit). Resolved: Consequences.

Round 2: independent AI session, 2026-12-11. Verdict: changes requested, nothing blocking; round-1 items resolved, numbers checked against the logs and the `build_order` tests run.

1. Remaining risk of the settings crate beside the probes crate (about 14.1 GB by logged peaks) not stated (should fix). Resolved: Consequences, "Risk that remains".
2. Decision 3's limit had no number (should fix). Resolved: 13.5 GB used, against 15 GB and the 14.4 GB kill.
3. Two of the three runs also had 16 codegen units (should fix). Resolved: stated, with the like-for-like run.
4. `docs/specs/testing-strategy.md` still advised only a rerun (should fix). Resolved in the same change.
5. The edge is built while the ADR is Proposed (should fix). Resolved: it reaches `main` only after the owner accepts the ADR, with `implementation.toml` then set to done.
6. A renamed (`package =`) dependency passed the new check (nit). Resolved: matched and tested. The general layer check has the same gap; not changed here.
7. Nothing forced removing the check with the split (nit). Resolved: decision 3 and the module comment.

Owner approval: Salih accepted ADR-0240 on 2026-12-11.
