# Contributing to RBS

Thank you for helping. RBS is a live production, streaming and recording studio written in Rust. It is designed so that contributions are checked by machines first and reviewed by people second. This page tells you how to get a change in.

- Questions and ideas: [Discussions](https://github.com/salihcantekin/rbs/discussions).
- Bugs: [open an issue](https://github.com/salihcantekin/rbs/issues/new/choose) with the bug form.
- Security problems: never in a public issue; see [SECURITY.md](SECURITY.md).
- Everyone taking part follows the [Code of Conduct](CODE_OF_CONDUCT.md).

## Ways to help

- **Try a release** on your own setup and report what breaks. Logs help most (Settings › Advanced › Save logs).
- **Fix a bug** marked `good first issue` or `help wanted`.
- **Add a backend** (an encoder, capture API or protocol) behind an existing port; see [Adding a backend](#adding-a-backend).
- **Improve the docs**: the specs in [docs/specs](docs/specs/) and the site in [site/](site/).
- **Translate** the user interface (the text catalogue is described in [ADR-0215](docs/adr/0215-message-ids-for-text-from-the-host.md)).

For anything larger than a bug fix, open an issue or a discussion first, so nobody spends a week on a change that conflicts with a decision already made.

## Build from source

You need the Rust toolchain pinned in [rust-toolchain.toml](rust-toolchain.toml) (rustup picks it up) and the platform tools below.

| Platform | Also needed |
| --- | --- |
| Windows 10/11 x64 | Visual Studio 2022 Build Tools with "Desktop development with C++" |
| macOS 12.3 or later (Apple silicon or Intel) | Xcode command line tools (`xcode-select --install`) |
| Linux (builds; not yet a supported release platform) | the packages listed in [tools/cloud/setup.sh](tools/cloud/setup.sh) |

```sh
git clone https://github.com/salihcantekin/rbs
cd rbs
tools/dev/build.sh --fast        # Windows: .\tools\dev\build.ps1 -Fast
tools/dev/run.sh --fast          # Windows: .\tools\dev\run.ps1 -Fast
```

The browser source needs `cmake`, `ninja` and a C++ compiler for its helper; pass `--no-browser` (`-NoBrowser`) to skip it. Details: [tools/dev/README.md](tools/dev/README.md).

## Before you write code

1. Read the [architecture overview](docs/architecture/overview.md) and the [principles](docs/architecture/principles.md). Every change respects them.
2. Find where your feature lives: [where-things-live.md](docs/architecture/where-things-live.md) maps each area to its crate, spec and decisions.
3. **Spec first.** A public API, port, node type or crate has a spec in [docs/specs](docs/specs/). If it is missing or wrong, update the spec in the same change.
4. **Decisions are ADRs.** A change that is hard to reverse or crosses crates gets an [ADR](docs/adr/) (template: [docs/adr/template.md](docs/adr/template.md)). ADRs, port changes and public contract changes need an independent review before they are accepted ([ADR-0014](docs/adr/0014-review-policy.md)). An accepted ADR is not edited to change its decision; a new ADR supersedes it.

The rules most often missed:

- **Layers.** Core and port crates never depend on adapters, vendor SDKs, FFmpeg, OS media APIs or UI toolkits. Only `rbs-app`, `rbs-cli` and `rbs-mcp` wire adapters together.
- **Capabilities, not vendors.** Engine code never branches on a vendor or device name.
- **Zero cost when unused** ([ADR-0013](docs/adr/0013-zero-cost-when-unused.md)). An installed feature that is not switched on adds no threads, polling, GPU resources or per-frame work.
- **Real-time paths.** No allocation, blocking, I/O or contended locks in audio callbacks or `Node::process`.
- **No panics across boundaries.** Ports and plugins return typed errors; no `unwrap()` in library code without a comment proving the invariant.
- **Extension-ready.** New sources, filters, transitions, outputs and triggers register through a registry and declare their settings as an `rbs-params` schema ([ADR-0162](docs/adr/0162-extension-ready-registries-and-plugin-order.md), [ADR-0213](docs/adr/0213-source-settings-schemas-and-one-source-for-option-lists.md)).
- **Logging** goes through `rbs_core::{error,warn,info,debug,trace}!`, never `println!`, and never a secret or stream key.

## User interface changes

UI code follows the [UI principles](docs/ui/principles.md), the [design system](docs/specs/ui-design-system.md) and the [glossary](docs/ui/glossary.md).

- Every size, spacing, radius, font size and colour comes from a design token (`Tokens.*` and `Theme.*` in `.slint`; the resolved theme in Rust). No literal `px` or `#rrggbb`.
- A change a user can see to existing UI is described in the PR with **dark-theme screenshots**, and a maintainer approves it before merge.
- A new window, dialog, panel or card for a new feature is listed in [docs/ui/owner-checks.md](docs/ui/owner-checks.md).
- `cargo xtask check-ui` must pass. Never edit `docs/ui/baseline.toml` or `docs/ui/exceptions.toml` by hand.

## Checks before you open a pull request

```sh
cargo xtask verify --quick      # fmt, layers, UI, size, docs, code and text checks; no workspace build
cargo xtask affected test       # tests of the crates you changed and the crates that depend on them
cargo xtask affected clippy     # clippy of the same crates
```

Paste the result lines into the PR. The PR check on GitHub runs the same checks on Windows and macOS.

Do not use `cargo test -p rbs-app` (or `-p` for a crate `rbs-app` depends on): it builds a second copy of everything below it. Use `cargo nextest run --workspace -E 'package(rbs-app) & test(...)'` instead ([testing strategy](docs/specs/testing-strategy.md#which-tests-to-run)).

### Tests

Tests are fast and deterministic ([ADR-0032](docs/adr/0032-fast-deterministic-tests.md)):

- Time-dependent logic uses an injected clock (`TestClock`); tests never sleep for timing.
- Unit tests run in milliseconds. A slow test is `#[ignore = "slow: ..."]` and named `slow_*`.
- A flaky or hanging test is fixed at its root before anything else merges. Never retry or ignore it to get green.

### Hot paths

Code in or called from a [hot path](docs/architecture/hot-paths.md) needs before/after measurements and the `hot-path-review` checklist ([.claude/skills/hot-path-review](.claude/skills/hot-path-review/SKILL.md)), and a maintainer's approval.

## Pull requests

1. Fork, branch from `main`, and keep the change to one concern. Several small PRs beat one large one.
2. Fill in the PR template. Link the issue, the specs and the ADRs you followed.
3. A maintainer reviews. Changes touching `unsafe`, FFI, GPU interop, real-time threads or public contracts get a closer human review.
4. PRs are squash-merged. Write the PR title as the commit message you want (`fix(audio): ...`, `feat(capture): ...`).

## Adding a backend

Follow [backend ports](docs/specs/backend-ports.md): a new crate that depends only on its port and `rbs-core`, declares its capabilities in `probe`, and passes the port's conformance suite. No engine change should be needed; if one is, the port is missing something, and that is a spec discussion first. The step-by-step procedure is in [.claude/skills/add-backend](.claude/skills/add-backend/SKILL.md).

## AI-assisted contributions

Welcome, under the same rules. The repository is set up for coding agents: [CLAUDE.md](CLAUDE.md) and [AGENTS.md](AGENTS.md) hold the binding rules, and [.claude/skills](.claude/skills/) the procedures (plain Markdown, usable by any agent). The person who opens the PR is responsible for it and must have read the change ([ADR-0012](docs/adr/0012-ai-assisted-development.md)).

Some rules in those files describe how the maintainer works with agents (device test slots, the maintainer's Mac and the Windows test PC called "SC-PC"). Outside contributors can ignore those parts.

## Licence and sign-off

RBS is licensed under [GPL-3.0-or-later](LICENSE) ([ADR-0010](docs/adr/0010-project-license.md)). By contributing you agree that your contribution is licensed the same way. Sign off every commit (`git commit -s`) to certify the [Developer Certificate of Origin](https://developercertificate.org/). New dependencies must use a licence on the allow list in [deny.toml](deny.toml); `cargo deny check bans licenses` checks it.

## Language

All code, comments, docs, commits, issues and PRs are in English ([ADR-0011](docs/adr/0011-english-only-repository.md)). Discussions may be in any language, but English reaches the most people.
