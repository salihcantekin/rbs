# Linux checks on the cloud container

Record of what was run on the Ubuntu cloud agent VM (Cursor AnyOS desktop), and the commands to re-run there. These checks cover Linux adapters and lavapipe; they do **not** replace a Linux machine with a real GPU, camera, or a downloaded browser-engine add-on.

`cargo xtask device-check adapters` runs the Linux adapter package list in one command (`rbs-capture-pipewire`, `rbs-audio-io-pipewire`, `rbs-codec-vaapi`). The Linux `hardware` scenario sets `RBS_CAPTURE_HW` / `RBS_AUDIO_HW`, but the PipeWire suites gate on a running daemon and `RBS_REQUIRE_PIPEWIRE`, not those variables (see below).

## Machine (2026-12-01)

| Fact | Value |
| --- | --- |
| OS | Ubuntu 24.04.5 LTS, x86_64 |
| Desktop | AnyOS / TigerVNC on `DISPLAY=:1` (1920×1200) |
| CPU / memory | 4 vCPU, about 15 GiB |
| GPU | None (`/dev/dri` missing). Mesa **llvmpipe** (GL) and **lavapipe** (Vulkan ICD `lvp_icd.json`) |
| Audio / capture | PipeWire 1.0.5 + WirePlumber; `pipewire-pulse` and a null sink added for the run. No `/dev/video*`, no ALSA card |
| Toolchain | `rust-toolchain.toml` channel 1.97.0 |

Build notes for this VM: leave incremental on for device work (`tools/dev/build.sh --fast`). Do not carry the cloud cook's `CARGO_INCREMENTAL=0` into interactive builds. Compiling several Slint UI crates at once at `opt-level=3` OOMs a 15 GiB pod; use `CARGO_BUILD_JOBS=1` for `devrel` / UI app builds here. Several groups at once can still be fine for smaller crates.

## Environment for a re-run

```sh
export DISPLAY=:1
export XDG_RUNTIME_DIR=/run/user/1000
export DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus
export LIBGL_ALWAYS_SOFTWARE=1
export VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json
# PipeWire + WirePlumber + session bus must be up (desktop-init / start script).
```

## Adapters (device-check `adapters`)

```sh
cargo test -p rbs-capture-pipewire -p rbs-audio-io-pipewire -p rbs-codec-vaapi
```

**2026-12-01:** passed (EXIT 0). Soft VA-API cases skip encode when nothing probes; that is expected without `/dev/dri`.

## PipeWire capture conformance

```sh
RBS_REQUIRE_PIPEWIRE=1 cargo test -p rbs-capture-pipewire --test conformance -- --nocapture
RBS_REQUIRE_PIPEWIRE=1 cargo test -p rbs-capture-pipewire --test portal -- --nocapture
```

Why: the suite publishes its own `Video/Source` (or a mock portal on a private bus). It needs PipeWire + WirePlumber + D-Bus; it does **not** need a camera or a real screen-cast picker. `RBS_CAPTURE_HW` is unused by these crates.

**2026-12-01:** `passes_conformance` and `captures_through_the_portal` passed. Skips that stayed skips: display/window pick (“picker needs a user”), and `formats: dmabuf` when no GPU import target is given.

## PipeWire audio (slow)

```sh
RBS_REQUIRE_PIPEWIRE=1 cargo test -p rbs-audio-io-pipewire --test conformance -- --ignored --nocapture
```

Why: `slow_passes_conformance` drives fixture mic / sink / app endpoints through a real daemon (~14 s in the crate docs; ~11 s on this VM). Gated by daemon presence / `RBS_REQUIRE_PIPEWIRE`, not `RBS_AUDIO_HW`.

**2026-12-01:** passed.

## VA-API

```sh
# Soft: empty probe is OK
cargo test -p rbs-codec-vaapi

# Strict: fails when nothing encodes (needs Intel/AMD VA on /dev/dri)
RBS_REQUIRE_VAAPI=1 cargo test -p rbs-codec-vaapi
```

**2026-12-01:** soft passed (encode cases skipped). `RBS_REQUIRE_VAAPI=1` failed as expected (`VA-API probed to nothing`).

## GPU packages on lavapipe

```sh
cargo nextest run -p rbs-gpu -p rbs-filters -p rbs-nodes -p rbs-record --no-fail-fast
```

Why: compositor goldens, filters, nodes and record/studio paths open a Vulkan device. Lavapipe counts; set `RBS_REQUIRE_GPU=1` (and CI's `RBS_REQUIRE_NV12_SURFACE=1`) when a missing adapter must fail the run. Linux nextest puts these packages in the `gpu-linux` group (up to four processes).

**2026-12-01:** 763 tests run, 763 passed, 3 skipped (ignored helpers). DMA-BUF import (`interop_dmabuf`, `RBS_REQUIRE_DMABUF`) is not claimed here: lavapipe has no DMA-BUF import path.

## App measure (UI)

Prefer an already-built binary, or the fast device profile:

```sh
tools/dev/build.sh --fast --no-browser   # CARGO_BUILD_JOBS=1 on this VM
CONFIG=$(mktemp -d)
RBS_MEASURE_UI=5 RBS_CONFIG_DIR="$CONFIG" ./target/devrel/rbs
```

`cargo xtask device-check app --seconds 30 --fresh-config` is the summarised form (builds `rbs` in the requested profile, then measure mode).

**2026-12-01:**

| Binary | Result | Notes |
| --- | --- | --- |
| `target/debug/rbs` | EXIT 0 | Fresh config; redraw render p50 ≈ 4.7 ms (software) |
| `target/devrel/rbs` after `build.sh --fast --no-browser` | EXIT 0 | Cold `devrel` with `CARGO_BUILD_JOBS=1` ≈ 10 min; redraw render p50 ≈ 1.0 ms |

These are lavapipe/llvmpipe costs, not shipping GPU budgets (rule 12 / measure-performance).

## What was not finished on this VM

| Item | Why |
| --- | --- |
| Full `cargo nextest run --workspace` | UI crates OOM’d at `CARGO_BUILD_JOBS≥2`; aborted after adapters + GPU packages already passed |
| `RBS_REQUIRE_VAAPI=1` green | No `/dev/dri` |
| DMA-BUF / `RBS_REQUIRE_DMABUF` | Lavapipe has no DMA-BUF import |
| Real display / window / camera capture | Portal picker needs a user; no V4L2 camera |
| Real CEF (`real_cef`) | Needs `RBS_TEST_CEF_RUNNER` + installed browser-engine add-on |
| Mac / Windows adapters | Not built on Linux |

## What this machine cannot decide

A Linux box with Intel/AMD VA-API, working DMA-BUF/`udmabuf`, a camera, and a real GPU compositor path is still required to sign off encode, zero-copy import, and hardware capture. This cloud run only proves the software Vulkan + PipeWire daemon path that hosted CI already aims at.
