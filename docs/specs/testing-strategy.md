# Spec: Testing strategy

- Status: Draft
- Related ADRs: [0003](../adr/0003-ports-and-adapters.md), [0009](../adr/0009-performance-budgets-in-ci.md), [0012](../adr/0012-ai-assisted-development.md), [0032](../adr/0032-fast-deterministic-tests.md)

## Layers

| Layer | What | Where it runs |
| --- | --- | --- |
| Unit tests | Pure logic in every crate | Hosted CI, all platforms |
| Property tests | Clock conversion, capability matching, mux output, protocol framing (`proptest`) | Hosted CI |
| Conformance suites | One per port; every adapter runs it | Hosted CI (software adapters), self-hosted (hardware) |
| Durability tests | Seeded, deterministic damage and generation for every reader of input RBS did not write: control API requests from the published schemas (`rbs-api` `fuzz_requests`), user-data documents and the kept fixture of every format (`rbs-user-data` `durability_documents`, `tests/fixtures/documents/<kind>/fNN-*.toml`, never edited or deleted), the OBS importer (`rbs-import-obs` `fuzz_import`), the extradata and AMF0 readers of the FLV and fMP4 muxers (`rbs-media-format` `fuzz_parsers`); fault injection for a full disk while recording (`rbs-record` `disk_full`) and a lost GPU device (`rbs-gpu` `device_loss`). A few hundred cases in the fast tier, many more in `slow_*` | Fast tier everywhere; `slow_*` in the slow tier |
| Fuzzing | The same readers with coverage guidance: `fuzz/` (its own workspace and lock file), `cargo +nightly fuzz run <target>` | Nightly, on demand while CI is off |
| Miri / sanitizers | Crates with `unsafe` | Hosted CI where supported |
| Model-checked tests | Lock-free protocols shared between processes: the browser GPU slot section (`loom`, built only with `--cfg loom`) | On demand, before a change to the protocol is merged |
| Golden image tests | Compositor and filters render reference scenes; compared with tolerance | Hosted CI with software rendering (WARP / lavapipe) |
| Scenario benchmarks | End-to-end headless scenes with budgets | Self-hosted GPU runners, nightly |
| Soak tests | 4-hour stream + record per tier-1 platform | Before each release |

## Rules

Binding ([ADR-0032](../adr/0032-fast-deterministic-tests.md); procedure: `test-reliability` skill).

GPU tests get the shared context from `rbs-test-support`, which also gives the test process the 1 ms timer resolution that the app's workers set (`rbs_thread_os::fine_timer_for_process`, Windows only). Tests run engines without the app's thread policy, so without it a short timed wait on Windows rounds up to the 15.6 ms system tick: on the Windows CI runner a 1 ms park woke 6.5 ms late at the median, and pipeline tests ran 20 to 30 times slower than on Linux (2026-12-16).

1. **No flaky, no hanging test.** A test that fails once without a code change is fixed (root cause, in the test or the code) before any other work merges. No retries, no `#[ignore]` or skip to get green, no "re-run CI".
2. **Fake time.** Time-dependent logic reads an injected clock (`rbs_core::time::Clock`; `TestClock` in tests) or takes `now` as an argument. Tests advance fake time and never sleep for timing.
3. **Wait for conditions, not durations.** Another thread is awaited by polling the condition (`eventually`, a channel, a join). A tick is awaited by its index, not by a counter bumped after it. Thread order that matters is set by the test.
4. **Timeouts that must fire** hold the other side until the timeout was observed (a gate opened on an observable step such as `WorkerStats::stops`), never for a fixed time.
5. **Real-time bounds are hang guards**: at least 10x the expected time and never below 250 ms (prefer 1 s or more when a passing run does not wait for it), with a comment. Performance budgets are checked by benchmarks, not by wall-clock asserts in pass/fail tests.
6. **Tiers.** Fast tier: everything run by default; each test well under 1 s, a crate's fast tier in seconds; a binary over 1 s says why in a comment. Slow tier: deterministic tests that need seconds of real time, `#[ignore = "slow: <why>"]` and named `slow_*`, run with `cargo nextest run --run-ignored only -E 'test(/^slow_/)'` (other ignored tests are child-process helpers or need a tool). Hardware: skip unless `RBS_REQUIRE_<THING>=1`. External tools: `#[ignore = "needs <tool>"]` in `*_interop` binaries.
7. **CI** runs both tiers on every platform with `cargo nextest run --profile ci` (`.config/nextest.toml`): no retries, a test at 15 s is reported, at 60 s it is killed; job timeouts; the slowest tests are listed in the job summary (reported, not gated). Tests and lints (clippy, rustdoc) are separate jobs that run side by side. A pull request that changes only documentation (`docs/`, `.claude/`, Markdown files at the repository root) skips the build and test steps; pushes to main always run everything.
8. **A flake fix is proven**: root cause in the PR, and the test run repeatedly under CPU load before and after.
9. No test depends on network access except explicitly marked integration tests against local servers started by the test.
10. Hardware-dependent tests skip with a clear message when hardware is absent.

## Shared test helpers

Helpers that more than one test file needs live once, in `rbs-test-support` (ADR-0144 Q5; a dev-dependency only, xtask class Tool). A test, bench or example uses these instead of its own copy:

| Helper | Feature | What |
| --- | --- | --- |
| `wait_until(what, limit, cond)`, `eventually(limit, cond)`, `HANG_GUARD` | none | Yield until another thread makes `cond` true (rule 3); the limit is a hang guard (rule 5), and `wait_until` panics naming what it waited for |
| `gpu_or_skip()`, `gpu::shared()` | `gpu` | The one GPU context of the test process, on any adapter, software included; `None` (with `SKIPPED` on standard error) without an adapter, a failure instead when `RBS_REQUIRE_GPU` is set (rule 10) |
| `cpu_time()`, `peak_rss_mib()` | `bench` | This process's CPU time and peak resident memory for benches and the `*_cost` examples, read through `rbs-system-probe`; zero on a platform without a reading |

One GPU context per process is binding: several devices in one process crash software Vulkan drivers, and releasing a D3D12 device on NVIDIA can deadlock against pipeline creation on other threads. `rbs-gpu`'s own tests wrap `gpu::shared()` with a per-test turn on the device (`tests/all/common/mod.rs`), because wgpu runs a map callback on whichever thread polls next.

### Test binaries

Each integration test file under `tests/` is its own binary, compiled and linked on its own; 54 binaries in `rbs-app` linked Slint and Skia 54 times. A crate keeps one or two binaries:

- `tests/all/main.rs` declares one module per test file (`mod record;`), and shared helpers are a module of that binary (`mod support;`, used as `crate::support`).
- A second binary only where the first cannot hold the tests: the screenshot tools run by hand (`rbs-app` `tests/shots/`, ignored tests until they become `cargo xtask shots` under ADR-0144 Q5, quality plan WP-06), a binary with its own `#[global_allocator]` that counts allocations, a `harness = false` binary, a binary that needs a feature (`[[test]] required-features`), one that starts itself as a child process, or one that loses its own GPU device on purpose (`rbs-gpu` `device_loss`).
- Run one file's tests with a filter: `cargo test -p rbs-record --test all record::` (or `cargo nextest run -p rbs-record -E 'binary(all) & test(/^record::/)'`).

New test files join `tests/all/`. Crates still on one binary per file move when they are next touched.

## Running tests

| Goal | Command |
| --- | --- |
| The crates a change touches | `cargo xtask affected test` (narrow with `-- -E 'test(...)'`); by hand `cargo nextest run --workspace -E 'package(<crate>)'`, never `-p` for `rbs-app` or a crate below it |
| Everything a branch can break | `cargo xtask affected test` (also `check`, `clippy`, `list`; `--base <rev>`, extra arguments after `--`) |
| Whole fast tier | `cargo nextest run --workspace` (or `cargo test --workspace`) |
| Model-check the browser GPU slot protocol | `RUSTFLAGS="--cfg loom" cargo test -p rbs-browser-shm --release --lib loom` with its own `CARGO_TARGET_DIR` (the flag rebuilds every dependency); each test runs the studio on a spawned thread, because loom 0.7 misses an earlier load by the other thread when a thread loads a word and then writes it |
| Slow tier | `cargo nextest run --workspace --run-ignored only -E 'test(/^slow_/)'` |
| Stress one test binary | run it 50 times pinned to two cores (`taskset -c 0,1`) with busy loops on the others |

### Which tests to run

**The owner-shaped collection.** `crates/rbs-studio-host/tests/fixtures/owner-setup.toml` is a scene collection shaped like the owner's own setup (a global microphone with voice filters, a full camera scene, a full screen scene, the screen with a round camera at the bottom right, and scenes with the other source kinds), with no device ids, paths or keys. `owner_setup::start` in the `studio` tests runs a host with it on the reference adapters. A studio host flow whose result depends on what the collection holds (lists of sources, globals, groups, filters) gets a test against it too, not only against an empty collection: the voice check once listed no microphone because the owner's is a global source (2026-12-11). The fixture is in the format this build saves; after a scene format bump rewrite it with `RBS_REGEN_FIXTURES=1` and its format test.

`cargo xtask affected` diffs the working tree, untracked files included, against the merge base with `origin/main` and selects the workspace packages the change can break:

- the package that owns each changed file under `crates/` or `xtask/`;
- every package whose Rust sources name a changed file or its directory (the `build.rs` of each `rbs-app-ui*` crate compiles `../rbs-app/ui`, `rbs-import-obs` includes `docs/specs/obs-import.md`, `xtask` reads `docs/ui`);
- for a `Cargo.lock` change, the users of each lock entry that changed;
- then every package that depends on a selected one (normal, build and dev dependencies, from `Cargo.lock`).

When a selected package is one of the UI crates, `affected test` also runs `cargo check -p rbs-app --features ui-live-preview` with `SLINT_LIVE_PREVIEW=1` in `target/live-preview`, so a change cannot break the live preview's build unnoticed.

A change to the root `Cargo.toml`, `.cargo/`, `.config/`, a toolchain file or an unknown root file selects the whole workspace. Documentation, `.claude/`, `.github/` and `prototypes/` select nothing unless a source names them. `test` runs `cargo nextest run` (`cargo test` when nextest is missing), `clippy` adds `--all-targets -- -D warnings` and then lints the libraries and binaries once more without `--all-targets`, so code that compiles only with a feature a crate's own dev-dependencies turn on (`rbs-app`'s `fault-injection`) fails here instead of in a release build, and `check` adds `--all-targets`.

When the selection holds `rbs-app`, `test` builds the whole workspace and runs only the selected packages' tests (`cargo nextest run --workspace -E 'package(=a) | package(=b)'`). A `-p` subset resolves features over the subset alone, so it compiles third-party crates and about 46 workspace crates a second time with other features: `-p rbs-app` beside a workspace build took 248 s and 7 GB of disk, while the workspace build after a change in `rbs-app` takes about 70 s (4-core cloud container, 2026-11-17). A filter of the caller's own (`-- -E <expr>`) is joined to the package filter with "and"; only filter forms it does not parse (`-E=...`, `--filterset`, two filters) keep `-p`. `clippy` checks the whole workspace for the same reason when the selection holds `rbs-app`. A narrowed run that selects `rbs-app` (or the whole workspace) also runs the `rbs-app` tests that check one file against another: guarded callbacks, the Settings section list and search index, contrast rules of drawn pairs, option lists, menu slots, number limits and window fit (35 tests, about 6 s; `APP_CONSISTENCY` in `xtask/src/affected.rs`). A narrowed run on 2026-12-11 let two of them break on main. On 2026-12-11 (main `44251c5`, 4 cores, 15 GB, dependencies prebuilt by the setup script) the workspace test build took 7 min 17 s and the `rbs-app` tests 12 s after it, while `cargo nextest run -p rbs-app` beside it rebuilt the UI crates and was killed for lack of memory with three build jobs. Every `cargo` that xtask starts drops the `CARGO_MANIFEST_DIR` and `CARGO_PKG_*` variables `cargo run` set for xtask; passed on, they made `ring`'s build script rerun, and every switch between `cargo xtask affected test` and a plain `cargo test` rebuilt `ring`, `rustls` and everything above them (about 200 s).

What runs when is one rule, [the gate](../../CLAUDE.md#the-gate-one-rule-for-every-change) in `CLAUDE.md`: per change, `cargo xtask verify --quick` (`cargo fmt --all -- --check`, `check-layers`, `check-ui` and `check-size`) plus the tests and clippy of the changed crates (`cargo xtask affected test`, `cargo xtask affected clippy`); the coordinator runs one full `cargo xtask verify` after a batch of merges; GitHub CI is off for now and no thread starts it. The full `cargo xtask verify` runs the quick part, then `affected clippy` and `affected test`, and ends with one result line; the affected part is skipped when a quick check fails.

### Device checks

Some code builds or runs only on one OS: the `#[cfg(windows)]` and `#[cfg(target_os = "macos")]` parts of `rbs-app`, the adapter crates of each platform, and the hardware suites. A cloud container lints and tests the Linux side only. `cargo xtask device-check <scenario>` runs the rest on a real machine in one command and summarises it (stability plan Faz 4.6):

| Scenario | What it runs |
| --- | --- |
| `lint` | `cargo clippy --workspace --all-targets -- -D warnings` on this OS, then the same for the CEF runner outside the workspace (`--manifest-path crates/rbs-browser-cef/Cargo.toml --features cef/dox`), whose `clippy.toml` forbids waits in CEF's callbacks (ADR-0157 decision 1) |
| `adapters` | `cargo test` of this OS's adapter crates (Windows: WGC, Media Foundation, NVENC, AMF, QSV, WASAPI, the virtual camera; macOS: ScreenCaptureKit, AVFoundation, Core Audio, VideoToolbox, AudioToolbox; Linux: PipeWire, VAAPI); hardware tests skip themselves |
| `hardware` | the hardware conformance suites with their `RBS_CAPTURE_HW`, `RBS_AUDIO_HW` and `RBS_REQUIRE_*` variables set ([Windows checks on SC-PC](../research/windows-checks-sc-pc.md); [Linux checks on the cloud container](../research/linux-checks-cloud.md)); needs a logged-in desktop, a camera and audio endpoints (on Linux the PipeWire suites gate on a daemon / `RBS_REQUIRE_PIPEWIRE`, not those two variables) |
| `app` | builds `rbs` (dev profile; `--fast` for the `devrel` device test profile, [tools/dev/README.md](../../tools/dev/README.md); `--release` for the release profile, only for numbers) and runs it in the UI measure mode (`RBS_MEASURE_UI`, ADR-0120 decision 13) for about `--seconds` (default 60), which ends with a normal quit. An idle line samples the process from outside in the idle phase: CPU, wake-ups (Linux context switches, macOS idle wake-ups; not on Windows), resident memory and threads |
| `all` | `lint`, `adapters`, then `app` |
| `live` | builds `rbs` and `rbs-cli` (`--workspace --bin rbs --bin rbs-cli`, so the workspace's feature variant), refuses to start while another RBS answers on this user's control endpoint, writes an empty settings folder in the log folder with remote control on (`rbs-cli remote on --port 4467`), starts RBS there and drives it with `rbs-cli app call` over local IPC as the same user (no token): a few seconds' recording to a file in the log folder (`record.start_to_file` with the first profile, `record.stop`, file not empty), a replay clip (`settings.set` of the replay folder to the log folder, `replay.arm`, `replay.save`, `last_saved` not empty, `replay.disarm`) and a browser source with a `file:` page written to the log folder that must reach `running` (a missing browser engine says so). The app is stopped at the end. The owner's settings, collections and recordings are never touched. Not part of `all`. These are the checks the AI tools token cannot run, because it lacks the irreversible-actions permission (2026-12-04) |

Each step's output is shown and written to `<target>/device-check/<scenario>-<unix seconds>/<step>.log`. `summary.txt` beside them lists what to read first (lint locations, failed tests, measure lines, panics, error lines, new crash reports) and ends with one result line, also printed, such as `device-check app on Mac: passed: build ok (41 s), app ok (58 s, quit 120 ms, 0 panics, 2 error lines, idle 0.8 % CPU, dev build)`; `summary.txt` also holds the `rbs idle:` line. The app step fails on a panic, a new file in the configuration's `crash-reports`, an exit with an error, or a run with no measure report. `quit` is the time from the last measure line to the process's exit (WP-C's quit budget). A run still alive 60 s after its planned end is stopped and reported as hung. `--fresh-config` runs with `RBS_CONFIG_DIR` in the output folder (the first-run page); without it the app uses the machine's own configuration and scenes.

Keep device runs short: one scenario at a time, one thread per machine, and the app run at a minute or two.

### UI live preview

A UI edit does not need a Rust build. `cargo xtask ui-dev` builds and runs `rbs` with the `ui-live-preview` feature (`rbs-app`, forwarding `rbs-app-ui`'s `live-preview`) and `SLINT_LIVE_PREVIEW=1`, in `target/live-preview` (under `CARGO_TARGET_DIR` when it is set) so that switching between it and a normal build never rebuilds either. The facade `rbs-app-ui` then re-exports `rbs-app-ui-single`, which compiles every window from `ui/roots/single.slint` as small wrappers, and the split crates skip their code generation (ADR-0138 decision 5; Slint's live-preview wrappers cannot import a Slint library). The app interprets `crates/rbs-app/ui` at run time. Saving a `.slint` file reloads the open windows and keeps the state the Rust side set. An editor that saves by writing a new file and renaming it over the old one may not trigger a reload; saving in place does. Arguments after `ui-dev` go to `cargo run` (`cargo xtask ui-dev --features demo-sources`).

Measured on a 4-core cloud container (2026-11-17): `rbs-app-ui` builds in 8 s instead of about 330 s, a cold `rbs` build takes 3 min 17 s instead of 8 min 26 s, and a saved file reloads in about 1.5 s. The Slint compiler is optimised in dev builds (`[profile.dev.package.i-slint-compiler]`); unoptimised, a reload took about 20 s, and the normal build's code generation in `rbs-app-ui`'s build script takes 19 s instead of 11 s.

The live preview is for looking at and adjusting the UI only. The interpreter is slower than the generated code, so performance measurements, tests and builds that ship use the normal build. A change made this way is still checked with `cargo xtask check-ui`, the UI review and the normal test run before it is pushed. `SLINT_LIVE_PREVIEW` without the feature fails in `rbs-app-ui`'s build script; the feature without the variable uses the split crates and only compiles the unused interpreter (`cargo doc --all-features`).

### UI crates (ADR-0138)

The Rust code Slint generates from `crates/rbs-app/ui` is split by window group: `rbs-app-ui-base` (shared globals, structs, enums and tokens, built as the Slint library `@rbsui`), `rbs-app-ui-main` (main and floating windows), `rbs-app-ui-settings`, `rbs-app-ui-dialogs` and `rbs-app-ui-probes` (test-only windows, built for `rbs-app`'s tests). `rbs-app` names only the facade `rbs-app-ui`. Each window group has its own root (`ui/roots/<group>.slint`) that imports its windows from their own files (`main_window.slint`, `settings_window.slint`, the dialog files, `overlay_probe.slint`), never through `app.slint`, so Cargo reruns only the groups whose files changed. The Settings pages live in `studio_settings.slint`, apart from the panels in `studio.slint`. A change to a file every group uses (`components.slint`, `settings.slint`, `base/`) still rebuilds every group. `cargo xtask check-ui` enforces the name and import rules of the split.

Measured on a 4-core / 15 GB cloud container (2026-11-17, `CARGO_BUILD_JOBS=4`): the UI crates build cold in about 146 s instead of 346 s; one changed text in a Settings page rebuilds only `rbs-app-ui-settings`, in 99 s with incremental compilation (138 s without) instead of 381 s; the largest rustc process peaks at 6.5 GB instead of 12.8 GB. Several groups peaking at once can still add up to about 16 GB, so use `CARGO_BUILD_JOBS=2` on a 16 GB machine (with 3, two UI crates beside a `-p` variant were killed for lack of memory, 2026-12-11). With 2 it still happened once in four cold workspace builds on 2026-12-11, when `rbs-app-ui-settings` (8.3 GB) and `rbs-app-ui-main` (7.5 GB) reached their peaks together. On Linux `rbs-app-ui-main` therefore depends on `rbs-app-ui-settings` for build order only, so Cargo never compiles the two at once ([ADR-0240](../adr/0240-build-the-main-window-crate-after-the-settings-crate-on-linux.md)); the macOS CI job (7.5 GB) builds all four window crates one after another with `--cfg rbs_ui_order` ([ADR-0258](../adr/0258-build-the-ui-crates-in-order-on-macos-ci.md)); the settings crate beside the probes or dialogs crate can still come close to the limit, and if a build is killed, run the same command again: the crates that finished stay built.

### Cloud containers

Cloud sessions run on about 4 vCPUs, 16 GB of memory and 30 GB of disk. The cloud environment's setup script is a copy of `tools/cloud/setup.sh`: it installs the system packages the build needs (Vulkan through lavapipe, PipeWire, ALSA, D-Bus, xkbcommon, fontconfig, Wayland, udev, clang), `cargo-nextest`, builds every third-party crate of the workspace into `rbs/target` with `cargo chef cook`, which compiles the dependencies against a stub of the workspace, and cooks them a second time with `--clippy` so `cargo clippy` does not re-check the 444 third-party crates in every session (about 4.5 minutes each, measured 2026-12-11). The script takes about 3.5 minutes without the clippy cook; the environment caches the file system when setup finishes in under about 5 minutes and rebuilds it about every 7 days or when the script changes, so a session starts with the dependencies already compiled. A `Cargo.lock` change since the cache only rebuilds the crates it changed.

The environment also sets `CARGO_INCREMENTAL=0` (the incremental directory alone reached 10 GB), `CARGO_BUILD_JOBS=2` (the UI crates can peak at about 16 GB together; 3 ran out of memory on 2026-12-11) and `CARGO_PROFILE_DEV_DEBUG=0` (no line tables in the cloud; panic messages still name the file and line). Local builds keep the profile in `Cargo.toml`.

Measured on a 4-core cloud container (main c4974cb, 2026-11-17, `cargo test --workspace --no-run`, `CARGO_BUILD_JOBS=3`, incremental off):

| Setup | Time | Disk | Peak memory |
| --- | --- | --- | --- |
| Cold, line tables (before) | 473 s | 17 GB | about 12 GB |
| Cold, `mold` linker | 484 s | 19 GB | about 12 GB |
| Cold, no debug info | 450 s | 12 GB | about 12.6 GB |
| Dependencies cooked by the setup script, no debug info | 284 s | 14 GB | about 12.7 GB |
| Then a change in `rbs-app` (`cargo xtask affected test -- --no-run`) | about 70 s | | about 3.8 GB |

Verified in a fresh session (main b971eb0, 2026-11-17): `cargo test --workspace --no-run` took 273 s and compiled no third-party crate.

**Building the app in the cloud.** Do not run a separate `cargo build` for the app. `cargo test --workspace --no-run` already builds the `rbs` binary (integration tests use it) and leaves it at `target/debug/rbs`, so one test build gives both. Other commands build the UI and its dependencies again with other features: `cargo build -p rbs-app` took 187 s and recompiled 35 third-party crates (wgpu, naga, zbus, Slint), and `cargo build --workspace --bin rbs` after the test build took 146 s and rebuilt Slint and the UI crates, because a plain build does not enable the features that dev-dependencies turn on (for example `rbs-app-ui/probes`). The binary from the test build carries that test-only probe UI; it behaves like the app otherwise. Build the app on its own only for a release or for a check without test features.

The `mold` linker is not used: Rust links with `rust-lld` on this target already, and it was not faster. Of the 17 GB of the cold build, 11.7 GB are test executables (213 integration-test binaries); merging each crate's integration tests into one binary is the largest remaining saving. When the disk fills, `cargo clean` and the setup's cooked dependencies are gone too; `rm -rf target/debug/deps/*-????????????????` without an extension removes only the test executables, which the next run builds again.

## Counted UI checks (ADR-0115)

`cargo xtask check-ui` reads the `.slint` files under `crates/rbs-app/ui` as text, with comments and string contents removed, and counts over the whole tree:

| Check | Counts | Outside the library only |
| --- | --- | --- |
| `touch` | `TouchArea {` elements and components that `inherits TouchArea` | yes |
| `duplicate` | component declarations whose name is declared in more than one file | no |
| `help` | `help:` statements, up to their `;`, that hold a string literal over 90 characters | yes |

The library is the `library` list in `docs/ui/baseline.toml`. Each count must equal its number in that file plus the entries for that check in `docs/ui/exceptions.toml`; a count above or below fails. The unit test `the_tree_matches_the_baseline_and_the_register` in `xtask` runs the check, so `cargo test --workspace` includes it; it reads only the tree and takes milliseconds.

| Command | Does |
| --- | --- |
| `cargo xtask check-ui` | Fails unless every count matches |
| `cargo xtask check-ui --lower` | Writes lower counts down: register entries of that check first (oldest first), then the baseline; refuses to raise |
| `cargo xtask check-ui --except <check> <count> <file> <reason> <owner's approval> <date>` | Appends a register entry after the owner approved in writing; `<check>` is a check name or `library` for a new library file |
| `cargo xtask check-ui --against <commit>` | The pre-merge gate, run by the owner: also fails when a baseline number is above the one at `<commit>` or a library file was added without a `library` entry, and prints the register entries added since |
| `cargo xtask check-ui --hook pre\|post` | An agent's edit hook (`.claude/settings.json`): `pre` refuses a direct edit to the two files, `post` runs the check after an edit to a `.slint` file or `tokens.toml`; exit code 2 on refusal |

Neither file is edited by hand. The checks see only what they name; the `ui-review` skill lists what stays a review rule.

