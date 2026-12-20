# CLAUDE.md

Instructions for AI coding agents working in the RBS repository. Read this file fully before any change.

## What RBS is

A headless live production engine in Rust (capture, compose, encode, stream, record) with swappable backends and a plugin system. Start with [docs/architecture/overview.md](docs/architecture/overview.md) and [docs/architecture/principles.md](docs/architecture/principles.md).

## Non-negotiable rules

1. **English only.** Code, identifiers, comments, docs, commit messages and PR text are in English, even when the conversation is in another language ([ADR-0011](docs/adr/0011-english-only-repository.md)).
2. **Spec first.** Before implementing a public API, port, node type or crate, find its spec in `docs/specs`. If it is missing or wrong, update the spec in the same change and say so. Do not invent contracts in code alone.
3. **Respect the layers.** Core and port crates never depend on adapters, vendor SDKs, FFmpeg, OS media APIs or UI toolkits (principle P1). Only the composition roots `rbs-app`, `rbs-cli` and `rbs-mcp` (ADR-0052) wire adapters together.
4. **Capabilities, not vendors.** Never branch on vendor or device model names in engine code. Add a capability instead (P3).
5. **Real-time paths.** No allocation, blocking, I/O or contended locks in audio callbacks or `Node::process` (P6). Use pre-allocated buffers and lock-free queues.
6. **Zero-copy by default.** Pass GPU texture handles; never read frames back to the CPU on the default path (P4).
7. **`unsafe` discipline.** Only in adapter crates or marked low-level modules, every block with a `// SAFETY:` comment explaining the invariant. Run the `risky-review` skill.
8. **No panics across boundaries.** Port and plugin calls return typed errors. No `unwrap()`/`expect()` in library code except for proven invariants with a comment.
9. **Do not change accepted decisions.** A changed decision gets a short new ADR that supersedes the old one, with an independent review and the owner's approval. A factual error in an accepted ADR (a wrong name, number, file or platform fact, the decision unchanged) is fixed in place with a `## Review` record saying what changed and why (owner decision D1, 2026-11-20; `write-adr` skill).
10. **Zero cost when unused.** Design every feature with the Installed / Standby / Active lifecycle (P13, [ADR-0013](docs/adr/0013-zero-cost-when-unused.md)). Installed items add no threads, polling, GPU resources, device handles or per-frame work. Never add per-iteration checks in hot loops that test whether a feature is enabled; keep inactive nodes out of the scheduled graph instead.
11. **Never review your own architecture.** ADRs, port changes, public contract changes (plugin SDK, control API, scene format), crate layering changes and new core/port dependencies need an independent review: a human, or a fresh AI session that gets only the proposal, specs and code (P14, [ADR-0014](docs/adr/0014-review-policy.md), `architecture-review` skill). An ADR stays `Proposed` until that review is recorded and the owner approves.
12. **Hot paths need numbers and a human.** Code edited inside, or called directly from, the [hot paths](docs/architecture/hot-paths.md) needs before/after measurements, the `hot-path-review` checklist and a human maintainer's approval (P15). Your own checklist is never the only review.
13. **UI follows binding rules.** Any UI work follows [UI principles](docs/ui/principles.md) (U1-U21), uses only design tokens and library components from the [design system](docs/specs/ui-design-system.md), and uses [glossary](docs/ui/glossary.md) terms ([ADR-0015](docs/adr/0015-ui-design-rules.md)). Run the `ui-review` skill. An element drawn by a native layer (meters, the gate bar, ADR-0035) must follow its Slint host's visibility, not only its position and clip: a hidden parent or closed section does not hide a native layer, so the element reports `shown: false` then and has a test that folds every section around it (owner, 2026-12-04).
14. **Tests are fast and deterministic.** No flaky or hanging test: one that fails without a code change blocks all other work until its root cause is fixed; never retry, ignore or re-run to get green. Time-dependent logic uses an injected clock (`TestClock`), tests never sleep for timing, wait for conditions or tick indices instead of durations, and bound real time only as hang guards. Unit tests run in milliseconds; slow ones are `#[ignore = "slow: ..."]` and named `slow_*`. Run the tests of the crates you touch, not the whole suite each time ([ADR-0032](docs/adr/0032-fast-deterministic-tests.md), `test-reliability` skill).

15. **No hard-coded visual values in UI.** Every size, spacing, padding, margin, radius, line width, font size, font weight, duration and colour in new or edited UI comes from a design token (rule U6, [design system](docs/specs/ui-design-system.md#tokens), user themes in [ADR-0057](docs/adr/0057-user-themes-and-appearance-settings.md) and the [themes spec](docs/specs/themes.md)). In `.slint` files use `Tokens.*` and `Theme.*`; in Rust, read the resolved theme (`rbs-app` `look`), never a literal `px` value or `#rrggbb`. If no token fits, add one in the same change (how: `ui-review` skill, "Adding a token"); do not reuse an unrelated token because its value happens to match. The only literals allowed are listed in the `ui-review` skill.
16. **Changes to existing UI are approved before merge; new windows and cards are checked after.** Any change a user can see to UI that already exists (layout, sizes, colours, icons, text placement, a row or control added to an existing card or window, token values, themes, library components, restyles) follows three steps: first propose what will change and how to the owner, then implement it and share screenshots in the dark theme (owner, 2026-11-28: light is no longer needed), or ask the owner to test locally, and merge only after the owner approves the result (see [the gate](#the-gate-one-rule-for-every-change) for CI). A new window, dialog, dockable panel, Settings page, card or panel section for a new feature (opened from a menu or Settings entry, not a new toolbar button), built from library components and tokens and changing nothing else in its parent, is merged without that approval and listed in [docs/ui/owner-checks.md](docs/ui/owner-checks.md); the owner checks it on the next device build ([ADR-0239](docs/adr/0239-new-ui-is-checked-by-the-owner-after-merge.md): what counts as new, when unsure it is existing). Docs-only and non-visual changes skip this.
17. **Lean and beyond parity.** RBS must be easy on memory, CPU and GPU, and should exceed the features of OBS and similar tools, not only match them. Do not copy a reference tool's design by default: find what it cannot do or does badly because of its technology, and design for that when technically possible. Hot-path changes that serve this are welcome when done very well and measured (rules 10 and 12). Details: [vision](docs/vision.md#product-expectations-owner-2026-11-08).
18. **UI stop rule.** An AI agent whose change would break a rule of `docs/ui/principles.md`, the design system spec (`docs/specs/ui-design-system.md`) or an accepted UI ADR must stop and ask the owner in writing before making the change. It must not add an exception, raise a count or mark a literal to get past a check. ([ADR-0115](docs/adr/0115-ui-stop-rule-for-agents.md))
    - `cargo xtask check-ui` counts what it can (six checks, against `docs/ui/baseline.toml` plus `docs/ui/exceptions.toml`); never edit those two files by hand: `check-ui --lower` when a count falls, and `check-ui --except ...` only after the owner's written approval. What the checks cannot see is checked with the `ui-review` checklist (item 15 lists the checks).
19. **Build features extension-ready.** A new source, filter, transition, output, adapter or automation trigger registers through a registry, is stored and addressed by a type id, declares its settings as an `rbs-params` schema (the one settings schema for every source and feature, [ADR-0213](docs/adr/0213-source-settings-schemas-and-one-source-for-option-lists.md): no second settings format, no hand-built option list), and reaches the rest of RBS only through what a plugin could also be given (ports, the parameter schema, lent frames and buffers, host services). A new source type registers in `rbs_sources::SourceTypeRegistry` ([ADR-0221](docs/adr/0221-source-type-registry-and-type-ids-in-the-control-api.md)); until a type's registry exists, extend the existing closed lists (`rbs_api::SourceKind`, `TransitionKind`); never add a new closed list or a new `match` on built-in types in the engine or studio host. A feature that cannot meet this says why in its ADR (owner, 2026-11-21; principle P16, [ADR-0162](docs/adr/0162-extension-ready-registries-and-plugin-order.md)).
20. **Log through the diagnostics log.** Report what the system does with `rbs_core::{error,warn,info,debug,trace}!(Area::X, ...)`, called by path, at the level the [diagnostics log spec](docs/specs/diagnostics-log.md#what-is-logged) gives for the area ([ADR-0158](docs/adr/0158-diagnostics-log.md)). No `println!`, `eprintln!`, `dbg!`, `errln!` or `log`/`tracing` macro in library code, never a log call on a hot path (count the event and summarise it on a cold thread), and never a secret, stream key, command or setting payload or text source content in a line. `cargo xtask check-layers` enforces the output and hot-file parts.
21. **Check the need before designing a feature.** Every new feature idea, the owner's or an AI session's, gets an independent need check (who needs it and how often, evidence, what RBS already covers, cost, smallest useful version, verdict build / build smaller / park / drop) before any ADR decision or code; the owner decides after seeing it. Do not add features just to have more features ([vision](docs/vision.md#feature-need-check-owner-2026-12-15), owner 2026-12-15).
22. **Every shown text is translated.** A text a user can see in new or changed UI (label, button, tooltip, menu, notice, error, Settings row, search name) goes through the translation table: `@tr(...)` in `.slint`, the `rbs_ui::text` catalogue or a label list in Rust. `cargo xtask i18n-export` writes it into `translations/rbs.pot`, and each shipped language translates it in a new numbered `.po` file in the same PR. No English literal in UI code; a text that reads the same in every language (a product, OS or key name) carries `// tr: none (why)`. `cargo xtask check-i18n` enforces this in `verify --quick` and the PR check (owner, 2026-12-20; [ADR-0273](docs/adr/0273-ui-languages-load-po-files-at-run-time.md)).

## Workspace layout

- `crates/rbs-core`: time and clocks, capability model, adapter registry. Foundation for everything.
- Planned crates and layers: see the table in [overview.md](docs/architecture/overview.md#layers).
- `docs/adr`: decisions. `docs/specs`: contracts. `docs/ui`: binding UI rules and glossary. `docs/roadmap.md`: phases.
- [docs/architecture/where-things-live.md](docs/architecture/where-things-live.md): feature area to crate, spec and ADRs. Look here first to find the code of a feature.
- [docs/platform-parity.md](docs/platform-parity.md): which feature works on which platform. Update its row when a change adds or drops a platform.
- [docs/adr/implementation.toml](docs/adr/implementation.toml): how far each accepted ADR is built. The change that builds (part of) an ADR updates its line; the ADR file itself stays unchanged (rule 9).
- `.claude/skills`: repeatable procedures. Use them.

## Worktrees and `target/`

- **Never share one `CARGO_TARGET_DIR` between two checkouts** (a worktree and the main checkout, or two clones): cargo can silently reuse artifacts built from the other checkout's sources. Each checkout has its own target directory; remove a worktree and its target directory together when the branch is done ([why](tools/dev/README.md#worktrees-and-target-directories)).
- **On the owner's Mac, no extra worktrees and no extra target directories** (owner, 2026-11-28): build only in the owner's checkout. Remove leftovers you find there.
- **In the cloud**, use your own `CARGO_TARGET_DIR` and build with `CARGO_BUILD_JOBS=2`: more jobs run the shared container out of memory.
- Do not turn full debug info back on for dependencies (`[profile.dev.package."*"]` in `Cargo.toml`); a crate you step through may set its own `debug`.

## Commands

```sh
cargo xtask verify --quick        # every change, before the push: fmt, check-layers, check-ui, check-size, check-docs, check-code, check-text, check-i18n (see "The gate")
cargo xtask affected test         # every change: tests of the changed crates and their dependents (narrow: -- -E 'test(/^module::/)')
cargo xtask affected clippy       # every change: clippy of the same crates
cargo xtask verify                # the combined check: run by the coordinator once after a batch of merges, not per change
cargo xtask check-ui              # after any change under crates/rbs-app/ui (rule 18)
cargo xtask ui-dev                # UI work: run the app; saving a .slint file reloads it (no Rust build)
cargo xtask check-size            # long files and functions may not grow (docs/quality/size-baseline.toml)
cargo xtask check-docs            # links, conflict markers, ADR index and implementation.toml, layer table, CODEOWNERS
cargo xtask check-code            # forbid(unsafe_code) where there is no unsafe; counts that may only fall (docs/quality/ratchet-baseline.toml)
cargo xtask check-i18n            # every @tr text in rbs.pot, every shipped language translates all of rbs.pot, Rust labels outside rbs.pot may only fall (rule 22, docs/quality/i18n-baseline.toml)
cargo xtask check-text            # user-facing sentences built in the studio host, OBS importer, rbs-app and the rbs-ui command, shortcut and settings index modules may only fall (ADR-0215, ADR-0273, docs/quality/text-baseline.toml)
cargo xtask bump <protocol|scene-format>  # at merge: move the branch's numbers past the ones main took meanwhile
cargo xtask next <adr|protocol|scene-format>  # highest number on main and every pushed branch, and the next free one
cargo xtask perf-snapshot --machine <name>  # fixed bench list against docs/perf/snapshot/<name>.toml (only when asked)
cargo xtask device-check <lint|adapters|hardware|app|all|live> [--fast]  # on a Mac or Windows machine: OS-only lint, tests, a 1-minute app run with an idle line; live: record, replay and a browser page on its own RBS
tools/dev/build.sh --fast         # device TEST build (Mac; Windows: tools\dev\build.ps1 -Fast): profile devrel, minutes not 15-20; run with run.sh --fast
```

## The gate (one rule for every change)

This replaces the older "full `verify` before every push" rule (owner, 2026-11-22 and 2026-12-04). Many sessions work in parallel, and the full workspace build and test run takes too long to repeat per change.

1. **Per change, before you push:** `cargo xtask verify --quick` (fmt, `check-layers`, `check-ui`, `check-size`, `check-docs`, `check-code`, `check-text`, `check-i18n`, no workspace build) plus `cargo xtask affected test` and `cargo xtask affected clippy` (the changed crates and their dependents; narrow a slow suite with `-- -E 'test(/^module::/)'`; a narrowed run still runs the `rbs-app` tests that check `.slint` files against the code). Paste the result lines in the commit message or PR. Never run the full `cargo xtask verify` for one change.
   - **Never `cargo test -p`, `cargo nextest run -p` or `cargo clippy -p` for `rbs-app` or a crate it depends on.** A `-p` subset builds a second feature variant of everything below it and ran the cloud container out of memory (2026-12-11). By hand, use `cargo nextest run --workspace -E 'package(rbs-app) & test(...)'` ([testing strategy](docs/specs/testing-strategy.md#which-tests-to-run)).
2. **After a batch of merges:** the coordinator (or whoever merges the batch) runs the full `cargo xtask verify` once on `main`, plus `check-size --lower` and `check-ui --lower`, and fixes or hands out what is red. A batch told "no checks until the end" skips step 1 too and is covered by this one combined run.
3. **GitHub CI runs the PR check only in the public repository** (owner, 2026-12-12): `ci.yml` runs on pull requests and nightly on `main` there (not on a push to `main`: the pull request already ran it), and every job is skipped while a repository is private. A pull request builds every test binary but runs only the tests of `cargo xtask affected` (all of them when it changes `.github/` or a build-wide file), and macOS clippy and rustdoc plus the Windows rustdoc steps run only nightly (owner, 2026-12-13: pull request checks as fast as possible); a nightly red is fixed the same morning. A red PR check is fixed like any failing test (rule 14), never re-run to get green. No agent starts, re-runs or dispatches a workflow run by hand, and only the owner starts the Release workflow (`release.yml`, a draft release).

`cargo xtask verify` is `--quick` plus `affected clippy`, `affected test` and the control API schema snapshot test. The baseline files of `check-ui`, `check-size`, `check-code`, `check-text` and `check-i18n` are never edited by hand: counts only fall, with `--lower` (`finish-and-merge` skill, step 2); a rise needs the owner's written approval and `--except`. A new user-facing sentence goes into the `rbs_ui::text` catalogue (ADR-0215).

Changes reach `main` only through a pull request (owner, 2026-12-13: the repository is public; this replaces decision D2 of 2026-11-20). Push your branch, open a PR, let the PR check run, merge or update it against `origin/main` on a conflict, and add an independent review where rules 11 and 12 ask for one. Never push to `main` directly. A change under `translations/` (UI translation files, which installed copies download from `main` without a release, ADR-0273) merges only with the owner's own approval on that pull request (owner, 2026-12-18). A hot-path or contract change carries its measurement note (before/after numbers, machine) in the commit message or its ADR. Check `git status` before a commit: `git commit -a` leaves new files out.

A task is done when its gate checks pass, the acceptance criteria are met, and specs are in sync. Saying it works is not evidence; show the command output.

## Numbers you do not pick yourself

The control API protocol version, scene and other file format versions, and ADR numbers are shared counters that parallel sessions bump at the same time. Ask the coordinator (or the owner, when you work alone) for the next free number before you write it into code, a spec or an ADR file name, and do not reuse a number another branch already took. `cargo xtask next <adr|protocol|scene-format>` prints the highest number on main and on every pushed branch and the next free one; the coordinator checks it before handing a number out.

## Device builds and device tests

Procedure: `device-test` skill. The rules:

- **Fast profile** for every device test build: `tools/dev/build.sh --fast` (Windows: `.\tools\dev\build.ps1 -Fast`), output in `target/devrel`, run with `tools/dev/run.sh --fast`. `--release` only for hot-path numbers (rule 12) or distribution, and only when asked ([tools/dev/README.md](tools/dev/README.md)).
- **Prove it in the cloud first.** Before asking the owner to test on a device, prove the whole user flow end to end with an automated test, add a regression test for the bug, and check the nearby flows that share the code. The owner does not debug by trial and error.
- **Short trials**: a checklist of a few steps that fits in about five minutes.
- **One device session at a time** per machine, handed out by the coordinator. Do not start or quit RBS on the owner's machine without asking, no GPU stress loops without the owner's OK, clean up what you started.
- **Mac signing and permissions** (owner, 2026-12-04): never ad-hoc sign (`--sign -`), never bypass `bundle.sh`/`tools/dev/build.sh`, never ask the owner to re-grant permissions; a changed designated requirement is a bug to fix (`device-test` step 3a).
- **On the Mac, start RBS only with `tools/dev/run.sh`** (it uses `open`), never by running the bundle executable from a shell or an RC session: macOS then attributes it to the parent app and never shows RBS's permission prompts (ADR-0141).
- Merge everything approved first, then make one device build of `main`, and say how long it will take.

## Skills

| Skill | Use when |
| --- | --- |
| `add-backend` | Adding an adapter for any port (encoder, capture, transport, ...) |
| `add-graph-node` | Adding a source, filter, transition or other node type |
| `add-source-type` | Adding a new kind of source end to end (registry, `rbs-params` schema, picker, settings, tests) |
| `add-api-method` | Adding or changing a control API method (protocol number, types, schema snapshot, `command_path.rs`, spec) |
| `add-setting` | Adding a user setting (settings index, `SettingRow`, `settings.get/set`, search) |
| `add-automation-type` | Adding an automation trigger or action type (ADR-0200 registry) |
| `bump-format` | Changing a stored file format (upgrade function, backup, fixture test, spec) |
| `write-adr` | A decision is hard to reverse or crosses crates |
| `measure-performance` | Touching a hot path or claiming a performance change |
| `risky-review` | Before finishing any change with `unsafe`, FFI, GPU interop, threads or public API changes |
| `hot-path-review` | Any change in or called from a hot path |
| `architecture-review` | Reviewing someone else's ADR, port or contract change (never your own) |
| `ui-review` | Any change to UI code, tokens, components, UI text or plugin UI (includes adding a missing token and the approval steps) |
| `test-reliability` | Writing or changing tests, or a test that failed, hung or got slow |
| `device-test` | Before asking the owner to test on the Mac or SC-PC (entry condition, short checklist, `device-check`) |
| `finish-and-merge` | Finishing a change: the gate, merge slot, shared numbers, status and index rows |

## How to work

- Keep each change to one crate and one concern where possible. Prefer several small PRs over one large one.
- Read the relevant spec and ADRs before writing code; cite them in the PR.
- Write tests first for contracts: conformance tests for ports, property tests for pure logic.
- Settle the decisions a task needs with the owner at the start, then work through without stopping; the stops left are dark screenshots of a change to existing UI and a device test before merge. A small fix may skip an ADR when it changes no decision or contract.
- When a requirement is unclear or a spec seems wrong, stop and ask the human instead of guessing.
- A change a user can notice adds one plain line under `[Unreleased]` in [CHANGELOG.md](CHANGELOG.md) in the same PR (owner, 2026-12-16); the release workflow copies that section into the release notes.
- Read [docs/status.md](docs/status.md) before trusting the roadmap or a "planned" line in an index. If a spec's implementation status and an index disagree, the spec section written beside the code wins, and the index is fixed in the same change.
- Do not implement a Proposed ADR. An ADR stays Proposed until an independent review is recorded and the owner approves (ADR-0014).
- An encoder with no native input still reads frames back to the CPU (`YuvDownload`, ADR-0038); macOS VideoToolbox already takes the compositor's IOSurface directly (ADR-0147). Do not add another per-frame CPU copy, and do not change the readback path outside ADR-0038's exit criteria. A window operation that has a control API method is sent as `studio_host::Command::Api` (ADR-0163); a new `studio_host::Command` variant is window-only with a reason in `command_path.rs`, and its counts there may only fall.
- Prefer well-maintained crates already listed in specs. Adding a new dependency to a core or port crate needs a justification in the PR.

