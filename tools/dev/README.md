# Build and run scripts

Scripts for building the RBS app together with the programs it starts from its own
folder, and for running it in different ways. `build.sh` and `run.sh` are for macOS
and Linux, `build.ps1` and `run.ps1` for Windows (PowerShell). Each prints its options
with `--help` (`Get-Help .\tools\dev\build.ps1 -Detailed` on Windows).

## Build

| Command | What it builds |
| --- | --- |
| `tools/dev/build.sh` | debug app, `rbs-mcp` and the CEF browser runner |
| `tools/dev/build.sh --release` | the same, optimised |
| `tools/dev/build.sh --fast` | device test build: profile `devrel` in `target/devrel` (see below) |
| `tools/dev/build.sh --no-browser` | without the browser runner |
| `tools/dev/build.sh --browser-only` | only the browser runner |
| `tools/dev/build.sh --test-browser` | also `rbs-browser-helper`, the synthetic page used without CEF |

Windows: `.\tools\dev\build.ps1` with `-Release`, `-Fast`, `-NoBrowser`, `-BrowserOnly`,
`-TestBrowser`. It also builds the virtual camera (`rbs_vcam_mf_source.dll`).

The result is in `target/debug`, `target/release` or `target/devrel` (`$CARGO_TARGET_DIR` when set):

| Platform | Layout |
| --- | --- |
| Windows | `rbs.exe`, `rbs-mcp.exe`, `rbs_vcam_mf_source.dll` and `rbs-browser-cef.exe` side by side |
| Linux | `rbs`, `rbs-mcp` and `rbs-browser-cef` side by side |
| macOS | `RBS.app`, with `rbs-mcp` and `rbs-browser-cef.app` (and its five helper apps) in `RBS.app/Contents/MacOS`, always signed with "RBS Development" (created on first build; never ad hoc, so macOS privacy grants survive rebuilds) |

The browser runner is its own Cargo workspace (`crates/rbs-browser-cef`, ADR-0132
decision 1), built with `--target-dir` pointing at the app's target folder so it lands
next to `rbs`. It needs cmake, ninja and a C++ compiler; on Windows the script loads
the Visual Studio `vcvars64` environment itself when `rc.exe` is not on `PATH`. The
first build downloads CEF once for its headers. The browser engine itself (the CEF
runtime) is not part of the build: the app downloads it in Settings › Add-ons
(ADR-0145, [add-ons spec](../../docs/specs/add-ons.md)).

### Disk use

Cargo never prunes old incremental data, so `target/<profile>/incremental` grows with every
branch and build (241 GB in all on the owner's Mac, 2026-12-04). `build.sh` and `build.ps1`
remove any incremental folder over `RBS_INCREMENTAL_CAP_GB` (default 20) before they build,
which makes that one build a few minutes longer, and print a note when the target directory
is over `RBS_TARGET_WARN_GB` (default 120): then `cargo clean --profile dev` removes
`target/debug`, which device builds do not use.

### Fast device test builds

`--fast` (`-Fast` on Windows) builds the `devrel` profile (`Cargo.toml`): it inherits `release`
(opt-level 3) but turns off cross-crate LTO, uses 16 codegen units instead of 1, builds
incrementally and writes no debug info. A release build is not incremental, and with
`codegen-units = 1` plus thin LTO it re-optimises and relinks the whole program for every
change. With `devrel` a change rebuilds only the touched crate and its dependents, and the
link step is the only whole-program cost. `build.sh --fast` also makes `RBS.app` on the Mac and
builds the browser runner with the same profile; `run.sh --fast` / `run.ps1 -Fast` run it.
The Slint UI crates (`rbs-app-ui`, `-base`, `-main`, `-settings`, `-dialogs`) build at
opt-level 1 in `devrel`: their generated code is the longest part of the build and runs only
on the UI thread. Idle CPU and other numbers therefore come from `--release` too. In `release` those crates and `rbs-app` use 16 codegen units and the UI crates build
for size (opt-level "s"), so the distribution build does not spend an hour on one core; every
other crate keeps opt-level 3 and one codegen unit.

Measured on SC-PC (Windows, RTX 4090, `-Fast -NoBrowser`): cold build 7 min 49 s and 4.5 GB in
`target/devrel`; a one-line change in `rbs-core` or in `rbs-app` rebuilds in about 70 s (release:
about 13 min). Trade-offs: no cross-crate inlining of non-`#[inline]` code and no line tables, so hot
loops may be slower (not measured) and crash backtraces show fewer lines. Use it to try
behaviour and UI on a device. For measurements (CLAUDE.md rule 12), `measure-performance` and
anything you ship, use `--release`. Keep `target/devrel` in the same target folder as the other
profiles (no extra target folders or worktrees on the Mac).

## Run

| Command | How it runs |
| --- | --- |
| `tools/dev/run.sh` | the debug build |
| `tools/dev/run.sh --release` | the release build |
| `tools/dev/run.sh --fast` | the fast device test build (`target/devrel`) |
| `tools/dev/run.sh --build` | builds first, then runs (add `--release`, `--no-browser`) |
| `tools/dev/run.sh --ui-dev` | UI live preview: saving a `.slint` file reloads the windows (`cargo xtask ui-dev`) |
| `tools/dev/run.sh --test-browser` | browser sources show the synthetic page instead of CEF (`RBS_BROWSER_HELPER`) |
| `tools/dev/run.sh --fresh-config` | starts from an empty configuration in a new temporary folder; yours is untouched |
| `tools/dev/run.sh --config DIR` | uses `DIR` as the configuration folder (`RBS_CONFIG_DIR`) |
| `tools/dev/run.sh --log LEVELS` | sets the diagnostics log levels for this run (`RBS_LOG`) |

Sample scenes and profiles (ADR-0227): the builds copy `samples/` next to the program (inside `RBS.app/Contents/Resources` on the Mac). `cargo run` from a checkout has no such folder: set `RBS_SAMPLES_DIR=<checkout>/samples`. `--fresh-config` shows the first-run page with its "Add sample scenes" switch.

On macOS `run.sh` prints RBS's output and ends when RBS quits. Ctrl-C ends only the script; RBS
keeps running.

Windows: `.\tools\dev\run.ps1` with `-Release`, `-Build`, `-UiDev`, `-TestBrowser`,
`-FreshConfig`, `-Config <dir>`, `-Log <levels>`. Arguments after `--` go to the app.

Examples:

```sh
tools/dev/run.sh --build --release          # build everything optimised and run it
tools/dev/run.sh --fresh-config             # try the first-run page
```

```powershell
.\tools\dev\run.ps1 -Build -Release
.\tools\dev\run.ps1 -FreshConfig
```

These scripts are for development. Measurements use `cargo xtask device-check app`
([testing strategy](../../docs/specs/testing-strategy.md)), and the download zip is made by
[`tools/package`](../package/README.md); there is no installer yet.

### Running programs on Windows

Windows locks a running exe, so cargo fails with "failed to remove file ... Access is
denied (os error 5)" when it rebuilds one that is running. `rbs-mcp.exe` often is: Claude
Code or Claude Desktop starts it as an MCP server and it outlives RBS. `build.ps1` renames
any locked output (`rbs.exe`, `rbs-mcp.exe`, runners, the camera dll) to `<name>.old-<n>`
before cargo runs, which Windows allows, and deletes such leftovers on a later build once
they are unlocked. It never kills a process; the running copy keeps working until it exits.

## Worktrees and target directories

A git worktree is a second checkout. Cargo puts `target/` in that checkout unless
`CARGO_TARGET_DIR` is set, so each worktree grows its own copy; one debug `target/` used to reach
about 55 GB, and several worktrees together filled the disk. Keep the number of worktrees small,
and when the branch is merged or abandoned remove the worktree with `git worktree remove` and
delete its target directory.

Never point two checkouts of the workspace at one `CARGO_TARGET_DIR`. Cargo's metadata hash leaves
out the checkout path and dep-info paths are relative, so a build in checkout B can silently reuse
artifacts compiled from checkout A's sources, including test code you did not write (found with
`rbs-params`, 2026-12-04).

`[profile.dev]` keeps line tables only and `[profile.dev.package."*"]` drops debug info for every
dependency (`Cargo.toml`); full debug info for dependencies is what made `target/` that large.
