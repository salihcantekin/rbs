# ADR-0245: Download builds compile the guest feature off

- Status: Accepted
- Date: 2026-12-12
- Deciders: Salih (owner)
- Supersedes: ADR-0209 decision 1 in part (the sentence "One build serves testers and developers; no cargo feature"). ADR-0209 decisions 1 to 4 otherwise stay as they are.

## Context

RBS gets its first public download (owner, 2026-12-12). Guest sharing (ADR-0139, 0201 to 0208, 0233, 0234, 0243, 0244) has not had a long two-machine trial, and the owner wants it off in every version that is published. Under ADR-0209 the feature is off by default but a run-time switch turns it on: anyone who sets `RBS_GUESTS=1` or writes `guests = true` in `experimental.toml` gets it, and both are easy to find in a public repository. The owner wants it off in download builds, not only hidden.

The switch has one reader: `rbs_app::guest_feature` resolves it once per run, and every guest page, menu item, search hit, the echo canceller and the studio host's `HostConfig::guests` follow that answer (ADR-0209 decisions 2 and 3). So one compile-time gate at that reader covers the whole feature.

## Decision

1. **A cargo feature.** `rbs-app` has a feature `guests = []`, on by default. It adds no dependency, so turning it off rebuilds only `rbs-app`. Developer, test and device builds (`cargo build`, `cargo nextest run --workspace`, `tools/dev/build.*`) keep it, so ADR-0209's run-time switch works there unchanged.
2. **Off at compile time.** `guest_feature` resolves the answer with a pure `resolve(compiled_in, env, config)`; `from(env, config)` becomes `resolve(cfg!(feature = "guests"), env, config)`, and `init` and `enabled` go through it; the existing unit test calls `resolve(true, ..)`. With `compiled_in` false it must answer `false` and must not read `RBS_GUESTS` or `experimental.toml`. Everything ADR-0209 decision 3 lists then follows: no pairing adapter, every `guest.*` method refused with `conflict`, no Guests page, menu items, search hits or echo canceller.
3. **Download builds leave it out.** `tools/dev/build.sh` and `build.ps1` gain `--no-guests` / `-NoGuests`, which build `rbs-app` with `--no-default-features`. The package scripts (`tools/package/package.sh`, `package.ps1`), which every published zip comes from, locally or in the release workflow, always pass it. The build scripts write a stamp `build-features.txt` (`guests = off` or `on`) beside the binaries; with `--no-build` / `-NoBuild` the package scripts must refuse a tree whose stamp is missing or says `on`.
4. **Checks.** This decision lands in the same change as the release workflow and the PR check of the public repository, where the owner turned CI on (owner, 2026-12-12: PR CI on in the public repository); gate step 3 of CLAUDE.md changes in the same change. **A test proves it** in the normal workspace run, with no second build: `resolve(false, Some("1"), dir)` with `guests = true` in `experimental.toml` is `false`. The no-guests compile itself is checked by the release workflow's package build and by the PR check, which runs `cargo check -p rbs-app --no-default-features` on a GitHub runner (the cloud container rule against `-p` builds of `rbs-app` is about memory there, not on runners).
5. **The code stays, inert.** Guest crates (`rbs-peer`, `rbs-peer-str0m`), the share and return transports, the guest decoders and the studio host's guest code still compile and register; without a pairing adapter they open nothing, start no thread and do no per-frame work (ADR-0013). Removing them from the link is not part of this decision.
6. **Turning it on later** for downloads is one change: the package scripts stop passing `--no-guests`, decided in a new ADR or a change here.

## Consequences

- Published builds cannot turn guests on; testers who need it build from source or use a device build.
- `--no-default-features` applies to every package in the same `cargo build` command (`rbs-mcp`, `rbs-ndi-runner`, `rbs-browser-runner`, `rbs-vcam-mf-source` today, none of which has features). Any later default feature of a package in that command must be listed in the build scripts with `--features`.
- The protocol, scene format and control API method list are unchanged (as in ADR-0209).

## Alternatives considered

- **Keep the run-time switch only (ADR-0209 as is).** Rejected: the owner wants the feature off in published builds, and the switch is public knowledge.
- **A compile-time environment variable read with `option_env!`.** Works, but is invisible in `Cargo.toml` and easy to forget on one platform; a cargo feature is listed, documented and visible to `cargo` tooling.
- **Gate every guest call site and drop the guest crates from the link.** Touches `rbs-platform`, `rbs-studio-host` and `rbs-sources` in many places shortly before a release, for a few hundred kilobytes; the single reader already makes the code unreachable.
- **A negative feature (`no-guests`).** Features should add, not remove; `--all-features` in docs or lint runs would then turn guests off.

## Review

Reviewer: independent AI session
Date: 2026-12-12
Verdict: changes requested
Concerns:
1. Single reader (checked, holds). All eight callers outside the module go through `rbs_app::guest_feature`; `HostConfig::guests` is set only in `crates/rbs-app/src/platform.rs:73` (otherwise only in `rbs-studio-host` tests); `rbs-cli` and `rbs-mcp` build no `HostConfig`; `guest.*` is refused in `control_api/api_guest.rs:24`; `GuestHost::new` drops the peer factory and return link when off. The rest is inert rather than unreachable: `rbs_platform::peer_factory()` is still created in `host_seams`, and `rbs-platform` always registers the share and return transports and the guest decoders. -> Say "inert, opens nothing without a pairing" in decision 5. Also confirm that a plain `source.add` with kind `guest` is refused when the feature is off (I did not trace it).
2. Factual: the package scripts do not call cargo. They call `tools/dev/build.sh --release` / `build.ps1 -Release`, and `--no-build` / `-NoBuild` packages whatever is already in `target/release`, which may be a build with guests. -> The package scripts pass `--no-guests` / `-NoGuests` to `build.*`. With `--no-build`, either refuse or check that the binary was built without guests before zipping.
3. Factual: no release workflow exists (`.github/workflows` has only `ci.yml` and `pages.yml`, and neither calls the package scripts), and GitHub CI is off (CLAUDE.md, the gate, step 3). Running `cargo check -p rbs-app` is also forbidden in the cloud (gate step 1). So the checks in decision 4 and in Consequences would never run. -> Make the test independent of the feature: add a pure `resolve(compiled_in, env, config)`, with `from` = `resolve(cfg!(feature = "guests"), ..)`, and test `resolve(false, Some("1"), dir-with-guests=true)` == false in the normal workspace run. The existing test then uses `resolve(true, ..)`. The no-guests compile is then checked by the package build itself.
4. `--no-default-features` applies to every `-p` package in that command. It is safe today: `rbs-mcp`, `rbs-ndi-runner`, `rbs-vcam-mf-source` and `rbs-browser-runner` declare no features, and no crate depends on `rbs-app`, so feature unification cannot turn guests back on. But it is fragile. -> State `guests = []` (no dependency changes, so only `rbs-app` rebuilds), and widen the Consequences rule to every package in the build command, or build `rbs-app` in its own cargo call.

Resolution (author, 2026-12-12): 1. Decision 5 now says inert and names what still registers; ADR-0209 decision 3 already states nothing can create a guest source when off. 2. Decision 3 now routes the flag through `build.* --no-guests` and fixes `--no-build`'s meaning. 3. Decision 4 now uses a pure `resolve(compiled_in, ..)` tested in the normal run; the release workflow and a PR check (both added in the public-release change, run on GitHub runners of the public repository) cover the no-guests compile. 4. `guests = []` stated; Consequences widened to every package in the command.

### Round 2

Reviewer: independent AI session
Date: 2026-12-12
Verdict: changes requested
Concerns:
1. Round 1 concerns 1 and 4 are reflected correctly. Decision 5 says inert and names what still registers; decision 1 states `guests = []`; Consequences covers every package in the command. The package list holds across both scripts: `build.sh` builds `rbs-app`, `rbs-mcp` and `rbs-ndi-runner`; `build.ps1` adds `rbs-vcam-mf-source`; both add `rbs-browser-runner` only with the test-browser option. None of them declares features, and `rbs-app` has no default features today, so `--no-default-features` drops only `guests`. -> closed.
2. Decision 4 and decision 3 still rely on a release workflow and a PR check that are not in the tree (`.github/workflows` has only `ci.yml`, which runs only on `workflow_dispatch`, and `pages.yml`). Under the gate, step 3, GitHub CI is off and no change turns workflows on without the owner. An unmerged "public-release change" cannot be the evidence an accepted ADR rests on. -> Say that the no-guests compile is checked by the local package build (`package.*` -> `build.* --release --no-guests`), which runs on every published zip. Name the workflows as conditional ("once the owner turns on the release workflow and PR check"), or drop them. Open.
3. Round 1 concern 2 asked `--no-build` / `-NoBuild` to refuse, or to check the binary, before zipping. Decision 3 settles for a help-text note, and the help text cannot stop a stale `target/release` with guests from being packaged. -> Either refuse `--no-build` when the marker is missing (for example, `build.* --no-guests` writes a stamp file beside the binary that the package script requires), or record that the owner accepts the help-text-only guard. Open.
4. Minor wording: decision 2 lists `from` with `init` and `enabled` as passing `cfg!(feature = "guests")`. Today `from` is the pure function. State that `from(env, config)` becomes `resolve(cfg!(feature = "guests"), env, config)` and that the existing test `off_by_default_on_by_variable_or_file` moves to `resolve(true, ..)`. -> open, editorial.

Resolution of round 2 (author, 2026-12-12): 2. Decision 4 now states the dependency: the ADR lands with the release workflow and PR check, in the public repository where the owner turned CI on (plan decision 8, 2026-12-12); gate step 3 is updated in the same change. 3. Decision 3 now requires a `build-features.txt` stamp that `--no-build` checks and refuses. 4. Decision 2 now names `from` = `resolve(cfg!(..), ..)` and the test change.

### Round 3

Reviewer: independent AI session
Date: 2026-12-12
Verdict: approve
Concerns:
1. Round 2 concern 2 (checks rest on workflows not in the tree): resolved by making the dependency explicit. Decision 4 now lands only in the same change as the release workflow and PR check, after the owner's decision to turn CI on. Two small gaps remain. First, the resolution says gate step 3 (CLAUDE.md) is updated in the same change, but the Decision text does not say so; add it to decision 4. Second, "public release plan decision 8" is not in this tree; cite where it is recorded. Also, every package run already builds with `--no-guests` (decision 3), so decision 4 could name that as a check that does not depend on CI. -> editorial, not blocking.
2. Round 2 concern 3 (stale `target/release`): resolved. The `build-features.txt` stamp, which `--no-build` / `-NoBuild` requires to say `off`, closes the gap. Implementation notes: write the stamp only after the `rbs-app` cargo call succeeds, and only when the app is built (not with `--browser-only`). Delete or overwrite any old stamp before that call, so a failed build leaves no stale `off`. A plain `cargo build --release` run outside the script can still leave an `off` stamp beside a guests-on binary; that is accepted, because the package scripts build through `build.*` by default. -> not blocking.
3. Round 2 concern 4: resolved. Decision 2 matches `guest_feature.rs` (`from` is the pure function today; `init` and `enabled` call it), and `resolve(false, ..)` must not read the environment or the file. -> closed.
4. Nothing new is wrong. `--no-default-features` goes only to the main `cargo build` in `build.sh`. The CEF runner's separate `--manifest-path` call is a different workspace and must not get it. Consequences already covers the packages in the main call. -> closed.

Owner approval: Salih accepted ADR-0245 on the decision card in the project thread, 2026-12-12 13:26 UTC.
