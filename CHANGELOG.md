# Changelog

All notable changes to RBS are listed here, newest first. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org/spec/v2.0.0.html). Before 1.0, a minor version (0.2, 0.3) may change behaviour; scene collections and settings saved by 0.1.0-beta.1 or later keep loading in every later version.

A section is written when a release is made; the release workflow copies it into the release notes.

## [Unreleased]

### Changed

- RBS runs on macOS 12.3 (Monterey) and later; it needed macOS 13 before. Reported and first tried on an Intel Mac with macOS 12.7 by @sametcelikbicak (#13). Features that need a newer macOS stay off there as before: source thumbnails need macOS 14, application sound needs macOS 14.4, and the video encoder uses an average bit rate with a 1 s cap instead of true constant bit rate on macOS 12.

### Fixed

- Display capture shows a live picture on macOS 12 instead of staying black. RBS's own windows are left out of a display capture there. Cause found and fix measured on macOS 12.7.6 by @sametcelikbicak (#14).

## [0.1.0-beta.2] - 2026-12

Fixes for the first beta. Same systems and downloads as 0.1.0-beta.1.

### Fixed

- Browser pages load after switching to a scene collection that has them, on the first start, without restarting RBS.
- The noise gate's meter no longer draws over another source.
- Visible area learns the real capture size the first time it is turned on for a display, so the first save crops at the right scale.
- Background removal keeps a still picture's matte after the picture's aspect ratio changes.
- Arrow shapes draw on Windows machines that use software rendering.

### Changed

- Build and CI warnings cleaned up; pull request checks run faster.

## [0.1.0-beta.1] - 2026-12

The first public beta, for Windows 10/11 (x64) and macOS 13 or later (Apple silicon; Intel builds are provided but untested). Downloads are not code-signed yet.

### Studio

- Scenes with sources you move, resize, rotate, crop and group, with undo for every change.
- Smart alignment guides snap a dragged source to other sources' edges, centres and sizes; the selection frame follows rotation.
- Studio mode (Preview and Program) with configurable transitions, glide moves and a stinger sample.
- Preview zoom, safe-area and grid guides, and a projector window with size presets.
- A vertical second canvas from the same sources, recorded and streamed together with the main one.
- Command search (Ctrl/Cmd+K) for every studio, scene, source and settings action.
- Sample scenes and output profiles to start from, and an OBS import wizard for scene collections, profiles and hotkeys.

### Sources

- Display, window and camera capture on both systems; one application's windows as one source on macOS.
- Media files, images, slide shows, text with live clocks, countdowns and fields, browser pages (browser engine downloaded in Settings › Add-ons), and NDI receive with the NDI Runtime installed.
- Visible area with crop, region and zoom, searchable Properties, and camera background removal (Apple Vision on macOS; ONNX Runtime with DirectML on Windows, model files placed by hand).
- Pointer effects: click rings, halo and pointer zoom.

### Audio

- Mixer with gate, noise suppression, compressor, EQ, limiter and ducker per source, and an EBU R128 loudness meter.
- Voice check: records your microphone briefly and suggests voice filters proved on that recording.
- Six buses and multi-track recording.

### Recording and streaming

- Hardware encoding through NVENC, AMF, Quick Sync and VideoToolbox, with B-frames on NVENC and AMF H.264.
- Fragmented MP4 and MOV recordings that survive a crash, separate files per source, markers, and export to Final Cut Pro and DaVinci Resolve projects.
- RTMP, RTMPS and SRT streaming to several destinations from one encode, a replay buffer, and recording and streaming at the same time.
- Problem warnings name the cause when a recording or stream drops frames, runs out of disk or loses its connection.

### Control

- Control API over WebSocket, an MCP server for AI tools (Claude, Cursor, VS Code and others) with its own tokens, and a Stream Deck plugin.
- Automation rules switch scenes and run commands on triggers such as the app in front, sound level, stream or recording state and time of day.

### Known limitations

- Remote guests are not part of download builds yet ([ADR-0245](docs/adr/0245-download-builds-compile-the-guest-feature-off.md)).
- No Linux download; Linux builds from source are incomplete.
- No plugin loader yet, and no update check: watch the repository's releases.
- See [docs/known-issues.md](docs/known-issues.md).
