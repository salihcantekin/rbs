<p align="center">
  <img src="crates/rbs-app/assets/brand/rbs-mark.svg" alt="RBS logo" width="96">
</p>

<h1 align="center">RBS</h1>

<p align="center"><b>Go live. Not heavy. Record, Stream, Mix, Extend.</b></p>

<p align="center">
  <a href="https://github.com/salihcantekin/rbs/releases"><img alt="Latest release" src="https://img.shields.io/github/v/release/salihcantekin/rbs?include_prereleases&label=download"></a>
  <img alt="Status: beta" src="https://img.shields.io/badge/status-beta-orange">
  <img alt="Windows and macOS" src="https://img.shields.io/badge/platforms-Windows%20%7C%20macOS-555">
  <img alt="License: GPL-3.0-or-later" src="https://img.shields.io/badge/license-GPL--3.0--or--later-blue">
  <img alt="Written in Rust" src="https://img.shields.io/badge/written%20in-Rust-b7410e">
</p>

<!-- SCREENSHOT 1 (dark): main window, program + preview, mixer live -->
<p align="center"><img src="docs/media/main-window-dark.png" alt="The RBS studio window" width="860"></p>

RBS (Rust Broadcasting Software) is a free, open studio for live streaming and
recording, built from scratch in Rust. Scenes, sources, a real mixer, hardware
encoding, several outputs at once and remote control are built in, and a feature
you do not use costs nothing.

**[Download the latest release](https://github.com/salihcantekin/rbs/releases)** ·
[Website](https://salihcantekin.github.io/rbs/) ·
[Discussions](https://github.com/salihcantekin/rbs/discussions) ·
[Report a bug](https://github.com/salihcantekin/rbs/issues/new/choose)

> **Beta.** RBS works for real recordings and streams, but it is young: test it
> beside your current setup before you rely on it for a show, and keep a backup
> of your scenes. Feedback is very welcome.

## Download and first start

| System | Download | Notes |
| --- | --- | --- |
| Windows 10/11, x64 | `RBS-<version>-windows-x64.zip` | Unzip anywhere and run `rbs.exe`. |
| macOS 12.3 or later, Apple silicon | `RBS-<version>-macos-arm64.zip` | Unzip and open `RBS.app`. |
| macOS 12.3 or later, Intel | `RBS-<version>-macos-x64.zip` | Built but not yet tested on Intel Macs. |

The downloads are portable (no installer) and **not code-signed yet**, so the
system warns the first time:

- **Windows:** SmartScreen says the publisher is unknown. Choose **More info**, then **Run anyway**.
- **macOS 14 and earlier:** right-click `RBS.app`, choose **Open**, then **Open** again.
- **macOS 15 and later:** open it once, then go to System Settings › Privacy & Security and press **Open Anyway**.

Each zip has a `.sha256` file to check it against. Only download RBS from this
repository's [Releases](https://github.com/salihcantekin/rbs/releases) page.
New to RBS? Use **Add from samples** for a ready-made set of scenes, or import
your OBS scene collections and profiles with the import wizard.

## What you get

- **Studio:** scenes with sources you move, rotate, crop and group, with undo for
  everything; alignment guides; Studio mode with transitions and stingers;
  preview zoom and safe-area guides; projector windows; a vertical second canvas
  from the same sources; command search with Ctrl/Cmd+K.
- **Sources:** display, window and camera capture, application capture (macOS),
  media files, images and slide shows, live text (clocks, countdowns, fields),
  browser pages, NDI receive, camera background removal and pointer effects.
- **Audio:** a mixer with gate, noise suppression, compressor, EQ, limiter and
  ducker per source; an EBU R128 loudness meter; a voice check that suggests
  filters for your microphone; six buses and multi-track recording.
- **Recording and streaming:** NVENC, AMF, Quick Sync and VideoToolbox encoding;
  crash-safe MP4 and MOV; separate files per source and markers, exported to
  Final Cut Pro and DaVinci Resolve projects; RTMP, RTMPS and SRT to several
  destinations from one encode; a replay buffer; clear warnings that name the
  cause when frames drop or the disk fills.
- **Control:** a control API, an MCP server for AI tools, a Stream Deck plugin,
  and automation rules that switch scenes on their own.

The full list for each release is in the [changelog](CHANGELOG.md).

### New since 0.1.0-beta.2

Finished on `main` and coming with the next beta ([build from source](#build-from-source) to try them now):

- **Stream delay** with a safe cut and Restore delay, while recording and previews stay live.
- **Scenes grid view** with a remembered picture of each scene; double-click a scene to put it on air.
- **Cursor as a separate track:** record without the pointer and get a transparent
  cursor layer video for your editor.
- **Audio:** filters on each track and on the master, a Leveler that holds the mix
  near a loudness target, Send levels per track, and Send to a device (for example
  VB-Cable or BlackHole) with mix-minus for calls.
- **Show and hide motions** (fade, slide, zoom) for sources and whole groups;
  group opacity, flip and rotate; an Opacity slider per source.
- **Item backgrounds:** a solid or moving gradient fill under any source, and one
  unbroken band for scrolling text.
- **Keys pressed:** a Text kind that shows the shortcut you press, for tutorials.
- **Languages:** RBS's windows in Turkish or the system language, more languages
  downloaded in Settings › Add-ons.
- **Also:** lower bitrate when the network is slow, a Media ended automation
  trigger, pointer-anchored preview zoom and pinch, `scene_build` for AI tools,
  `permissions.status` and `system.info` in the control API, a REC/LIVE taskbar
  badge on Windows, macOS 12.3 support, and many fixes.

## See it

<!-- SCREENSHOTS (dark): mixer, vertical canvas + transform, studio mode, command palette -->
| | |
| --- | --- |
| ![Mixer and loudness](docs/media/mixer-dark.png) | ![Vertical canvas and transform properties](docs/media/outputs-dark.png) |
| Mixer with loudness metering and EBU R128 readouts | Horizontal and vertical canvases with grouped transform properties |
| ![Studio mode](docs/media/source-settings-dark.png) | ![Command palette](docs/media/command-palette-dark.png) |
| Studio mode (Preview and Program) with live text properties | Floating command palette for studio, scene, source and settings actions |

## What RBS does differently from OBS

OBS is excellent and RBS owes it a lot. This is where RBS makes different
choices. Labels: **Built**, **Partial** (works, with known gaps), **Planned**.

| Area | RBS | State |
| --- | --- | --- |
| Idle cost | Only active nodes are scheduled; hidden browser, media and capture sources sleep and wake in about 70 to 150 ms ([ADR-0107](docs/adr/0107-temporal-sources-sleep-when-hidden.md), [0152](docs/adr/0152-source-activity-when-a-source-runs-and-what-it-does-on-return.md)) | Built |
| Second canvas | A vertical output from the same sources; record and go live start both ([ADR-0093](docs/adr/0093-vertical-second-canvas-from-the-same-sources.md)) | Partial |
| Several destinations | One encode shared by several stream destinations ([ADR-0127](docs/adr/0127-multistreaming-to-several-destinations.md)) | Partial |
| Audio | Gate, ducker, compressor, EQ, limiter, EBU R128 loudness meter, six buses and multi-track recording with filters and send levels per track, a master chain with a Leveler, and sends to a second device with mix-minus ([ADR-0170](docs/adr/0170-multi-track-recording-and-six-buses.md), [0246](docs/adr/0246-device-sends-with-mix-minus.md), [0271](docs/adr/0271-the-leveler-carries-its-own-target-and-a-limiter-guards-its-peaks.md)) | Built |
| Cursor in post | The cursor recorded as its own transparent layer video, placed over the take in an editor ([ADR-0247](docs/adr/0247-record-the-cursor-as-a-separate-track.md)) | Built |
| After the show | Separate files per source, markers, and export to Final Cut or Resolve projects ([ADR-0086](docs/adr/0086-recording-sources-separately-iso.md), [0089](docs/adr/0089-recording-markers-and-editor-project-export.md)) | Built (parts) |
| Live text | Clocks, countdowns, stopwatches and fields as a source ([ADR-0129](docs/adr/0129-text-source.md)) | Built |
| Camera background removal | Built-in matte with transparent, blur or colour background, on macOS (Apple Vision) and Windows (ONNX Runtime with DirectML). On Windows the runtime and model files are put in place by hand for now ([ADR-0179](docs/adr/0179-camera-background-removal.md)) | Built |
| Pointer effects | Click rings, halo (or laser look) and pointer zoom on the picture, macOS and Windows ([ADR-0165](docs/adr/0165-show-mouse-and-keyboard-input.md), [ADR-0202](docs/adr/0202-pointer-zoom-filter.md)) | Built |
| Application capture | One application's windows with its menus and pop-ups as one source, and windows on other Spaces in the window list ([ADR-0212](docs/adr/0212-application-source.md)) | Built (macOS only) |
| Automation | Rules with a trigger (app in front, audio level, stream or recording state, time of day, a media file ending), conditions and actions, with a rules panel and a pause switch ([ADR-0200](docs/adr/0200-automation-rules-and-scene-switcher.md)) | Partial |
| Moving from OBS | Import wizard for scene collections, profiles and hotkeys, with a report of what was approximated or skipped ([ADR-0131](docs/adr/0131-import-obs-scene-collections-and-profiles.md)) | Built |
| Everything doable by command | The window uses the same commands as the API, with undo ([ADR-0163](docs/adr/0163-one-command-path-for-the-window-and-the-api.md)) | Partial |

RBS does not load OBS plugins. It imports OBS scenes instead.

## AI and hardware control

**AI tools (MCP).** *Settings > AI tools* starts a local MCP server so Claude
Desktop, Claude Code, Cursor, VS Code and other MCP clients can read and edit
your studio: scenes, sources, filters, profiles, record and stream. It is
safe by design: an agent gets its own token, actions that cannot be undone are
refused unless you allow them, and the last 20 actions are listed
([ADR-0052](docs/adr/0052-ai-agent-control-through-mcp.md),
[0134](docs/adr/0134-ai-tools-settings-page.md)). An agent can build a whole
scene in one undoable step (`scene_build`). Prompts and packaging are still to
come.

**Stream Deck.** The [RBS plugin](integrations/stream-deck/) puts scenes,
record, stream, mute, source visibility, markers, replay save and volume dials
on your keys, and the keys show the live state
([ADR-0198](docs/adr/0198-stream-deck-plugin.md)). It is not on the Elgato
Marketplace yet: download the `.streamDeckPlugin` file from the
[latest release](https://github.com/salihcantekin/rbs/releases), double-click it
and follow the [install steps](integrations/stream-deck/README.md#install-a-built-package)
(Stream Deck 7.1 or newer).

Both are clients of the open [control API](docs/specs/control-api.md), which you
can script yourself.

<p align="center"><img src="docs/media/ai-tools-dark.png" alt="Settings, AI tools" width="360"></p>

<!-- SCREENSHOT: Stream Deck keys -->

## Privacy

RBS collects nothing and sends nothing about you or your use of it: no telemetry,
no analytics, no account. It connects to the internet only when you ask it to:
to stream to the destinations you set up, to load the browser pages you add, and
to download the browser engine in Settings › Add-ons. Logs and crash reports
stay on your computer until you choose to attach them to a bug report.

## Built to grow

<!-- DIAGRAM: layers (core, ports, adapters, composition roots) -->
The desktop studio sits on a headless media engine. Capture, audio, encoding
and transport are ports with replaceable adapters, so the core never depends
on a vendor SDK or a media library. New sources, filters and outputs register
by type id and declare their settings as a schema, so they reach the app the
same way a plugin could.

The plugin design has three tiers: native, sandboxed WebAssembly and separate
process ([ADR-0006](docs/adr/0006-three-tier-plugin-model.md)). Today the
plugin SDK reads manifests; **loading plugin code is not implemented yet.**
See the [architecture](docs/architecture/overview.md) and
[specifications](docs/specs/).

## Status

RBS is in beta. Windows and macOS are the supported platforms; Linux builds
from source are incomplete and there is no Linux download yet. Remote guests
(RBS to RBS over WebRTC) are in development and not in download builds yet.
Coming next: a plugin loader, more recording UI, more automation triggers,
more UI languages, and an update check. What works today, in detail:
[docs/status.md](docs/status.md); known problems:
[docs/known-issues.md](docs/known-issues.md).

From 0.1.0-beta.1 on, scene collections and settings you save keep loading in
every later version.

## Build from source

Install the Rust toolchain pinned in [`rust-toolchain.toml`](rust-toolchain.toml)
(rustup picks it up) and your platform's build tools, then:

```sh
tools/dev/build.sh --fast && tools/dev/run.sh --fast            # macOS / Linux
```

```powershell
.\tools\dev\build.ps1 -Fast; .\tools\dev\run.ps1 -Fast           # Windows
```

Add `--no-browser` (`-NoBrowser`) to skip the browser source helper, which needs
cmake and ninja. More options: [`tools/dev/README.md`](tools/dev/README.md).

## Contribute

Contributions are welcome: bug reports, fixes, backends, docs and translations.
Start with [CONTRIBUTING.md](CONTRIBUTING.md). The project records its contracts
(specs) and decisions (ADRs) next to the code, and checks most rules by machine.
Please follow the [Code of Conduct](CODE_OF_CONDUCT.md), and report security
problems privately as described in [SECURITY.md](SECURITY.md).

| Explore | Purpose |
| --- | --- |
| [Current status](docs/status.md) | Implemented features and known gaps |
| [Vision](docs/vision.md) | Goals and intended audience |
| [Architecture overview](docs/architecture/overview.md) and [principles](docs/architecture/principles.md) | System layers and design rules |
| [Specifications](docs/specs/) and [decisions](docs/adr/) | Contracts and rationale |
| [UI principles](docs/ui/principles.md) | Rules for the desktop experience |
| [Roadmap](docs/roadmap.md) | Planned phases and exit gates |
| [Agent instructions](CLAUDE.md) | Guidance for AI coding agents |

## License

RBS is free software under the [GNU General Public License v3.0 or later](LICENSE).
Third-party notices are in [NOTICE](NOTICE) and, in each download,
`THIRD_PARTY_LICENSES.txt`.
Copyright (C) 2026 Salih Cantekin and contributors.
