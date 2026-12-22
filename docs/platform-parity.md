# Platform parity

Which feature works on which system, by the adapter that serves it. Checked against the tree at `ccfa3d5` (2026-12-04): the adapter lists in `rbs-platform` (`crates/rbs-platform/src/lib.rs`), `rbs-app`, [status.md](status.md) and the ADRs. When a change adds a platform to a feature or takes one away, update the row in the same change.

The first releases are macOS (12.3 or later) and Windows. Linux builds and runs its tests in the cloud but is not tested on a device and is not a release target (owner, 2026-11-24 and 2026-11-27).

Legend: **Yes** built and checked on a device; **Built** in the tree, not yet checked on a device or with an open point in the note; **No** not built; **Not checked** not looked at for this table; **n/a** the system has nothing to serve it.

## Capture and sources

| Feature | macOS | Windows | Linux | Note |
| --- | --- | --- | --- | --- |
| Display capture | Yes (`rbs-capture-sck`) | Yes (`rbs-capture-wgc`) | Built (`rbs-capture-pipewire`) | Region and Visible area: ADR-0103, ADR-0204 |
| Window capture | Yes (`rbs-capture-sck`) | Yes (`rbs-capture-wgc`) | Built (PipeWire portal) | Crop a display to a window: ADR-0210 |
| Application source (one app's windows) | Yes (`rbs-capture-sck`) | No (by decision) | No | ADR-0212, macOS only. Windows keeps Window capture for this on purpose (owner, 2026-12-04) |
| Windows on other Spaces in the window list | Yes | n/a | n/a | ADR-0212 |
| Camera | Yes (`rbs-capture-avf`) | Yes (`rbs-capture-mf`) | Built (PipeWire) | Colour space and range: ADR-0175 |
| A replugged camera comes back (same port) | Built (`rbs-capture-avf`, connect notification; device check owed) | Built (`rbs-capture-mf`, `CM_Register_Notification`; device check owed) | No | ADR-0264; the same camera on another USB port stays Unavailable |
| Audio input and output | Yes (`rbs-audio-io-coreaudio`) | Yes (`rbs-audio-io-wasapi`) | Built (`rbs-audio-io-pipewire`) | ADR-0033 |
| Application or loopback audio | Built (Core Audio) | Built (WASAPI) | Not checked | |
| Device send (mix to a playback device, mix-minus) | Built (Core Audio; the feedback guard also catches an input of the same device, such as BlackHole) | Built (WASAPI; the feedback guard catches loopbacks only) | Built (PipeWire), not checked | ADR-0246; device checks owed |
| Media file: video | Yes (`rbs-media-avf`, zero-copy) | Yes (`rbs-media-mf`, zero-copy) | No (test decoder until FFmpeg ships) | ADR-0108 |
| Media file: GIF, APNG, WebP | Yes (`rbs-media-anim`) | Yes | Built | Pure Rust |
| Media file: transparent MOV (QuickTime Animation, PNG) | Built (`rbs-media-mov`; device check owed) | Built (`rbs-media-mov`; device check owed) | Built | Pure Rust, ADR-0280. ProRes 4444 and HEVC with alpha play transparent on macOS (AVFoundation copy path); on Windows ProRes says to export as Animation or PNG, and HEVC with alpha plays opaque |
| Audio file (sound only) | Built (`rbs-media-avf`: mp3, wav, m4a, aac, flac, aiff; device check owed) | Built (`rbs-media-mf`: mp3, wav, m4a, aac, flac; device check owed) | No (no sound-only adapter) | ADR-0277 |
| Browser page | Built (CEF, IOSurface path, ADR-0167) | Built (CEF, D3D12 fence path, ADR-0157) | Built (software paint) | macOS and Windows real-engine checks and the sandbox are open (ADR-0109) |
| Browser panel (a page in a dockable panel, ADR-0278) | Built, untested on a device | Built, untested on a device | No (menu entry disabled, the panel says why) | Shown in the main window and in floating windows (ADR-0279; floating checked on SC-PC 2026-12-21). Device check and render-tick numbers are open |
| Text source | Yes (`rbs-text-parley`) | Yes | Built | ADR-0129 |
| Text source "Keys pressed" (shortcuts) | Yes (`rbs-input-mac` key tap) | Yes (`rbs-input-win` Raw Input keyboard) | No (the Kind row says no keys on this system) | ADR-0266; device checks owed |
| Image slide show, colour, image | Yes | Yes | Built | ADR-0171, ADR-0074 |
| Guest source (remote guest) | Built | Built | No video decoder | Behind `RBS_GUESTS` (ADR-0209); decoders: VideoToolbox, Media Foundation H.264 |
| NDI source (receive) | Built (`rbs-ndi-runner`) | Built (`rbs-ndi-runner`) | No (not a release target) | ADR-0229; loads the user's NDI Runtime (v5+); macOS Apple silicon and Windows x64 device trial open |
| SRT source | Built (AudioToolbox AAC, VideoToolbox) | Built (Media Foundation AAC and H.264) | No (no AAC decoder; not a release target) | ADR-0275; H.264 + AAC in MPEG-TS; device trial open |

## Encoding and output

| Feature | macOS | Windows | Linux | Note |
| --- | --- | --- | --- | --- |
| Hardware video encoder | Yes (VideoToolbox, software fallback) | Yes (NVENC, AMF) | Built (NVENC, AMF, QSV, VA-API) | QSV is not registered on Windows |
| B-frames in the hardware encoder | No (VideoToolbox B-frames made files larger on an M4 Pro, not used) | NVENC; AMF H.264 | No | ADR-0211, ADR-0219 (AMF HEVC has no B pictures); QSV has no test hardware |
| Native encoder input (no CPU readback) | Built (IOSurface) | Built (NVENC, D3D12 buffers) | No | ADR-0147; readback (ADR-0038) is the fallback |
| AAC | Yes (AudioToolbox) | Yes (Media Foundation) | Built (FFmpeg) | |
| Opus, FLAC, PCM | Yes | Yes | Built | Pure Rust or shared crates |
| Recording containers (MKV, MP4, MOV, WAV, FLAC) | Yes | Yes | Built | ADR-0085; HEVC from the Annex B encoders (NVENC, AMF, QSV, VA-API) gets its hvcC from the muxer since 2026-12-17: Built, device check owed on Windows |
| Stream (RTMP, RTMPS, SRT) | Yes | Yes | Built | ADR-0127 |
| Output size distinct from the canvas | Yes | Built | Built | ADR-0102: the scaled readback and the D3D12 native export are shared code; Windows device check open |
| Virtual camera | No | Yes (`rbs-vcam-mf`) | No | ADR-0066, ADR-0070 |
| Replay buffer, markers, separate files | Yes | Yes | Built | ADR-0088, ADR-0089, ADR-0086 |

## Effects and input

| Feature | macOS | Windows | Linux | Note |
| --- | --- | --- | --- | --- |
| Background removal | Yes (`rbs-segment-vision`) | Built (`rbs-segment-ort`, DirectML) | No | ADR-0179; Windows model files are placed by hand |
| Mouse on the picture, pointer filters, pointer zoom | Yes (`rbs-input-mac`) | Yes (`rbs-input-win`) | No | ADR-0165, ADR-0202; SC-PC numbers for pointer zoom open |
| Keys on the picture | No | No | No | ADR-0165 later phase |
| Automation: app in front trigger | Yes | Yes | No foreground watch | ADR-0200; RBS's own window is not counted on Windows |
| Echo cancellation (guest microphone) | Built | Built | Built | `rbs-aec-sonora`, pure Rust (ADR-0207) |

## Desktop app

| Feature | macOS | Windows | Linux | Note |
| --- | --- | --- | --- | --- |
| Preview as a native layer | Yes (Core Animation) | Yes (DirectComposition) | No (drawn by Slint) | ADR-0034, ADR-0036 |
| Meters as native layers | Yes | Yes | No | ADR-0035; floating Mixer and Remote Desktop draw in Slint |
| Toolbar row as the title bar | Yes | Yes | Not checked | ADR-0071, ADR-0180 |
| Menu bar | Native | RBS menu | RBS menu | ADR-0069, ADR-0137 |
| Keep running after close | Dock | Tray icon | Not checked | ADR-0056 |
| Live state on the app icon ("REC", "LIVE") | Dock badge | Taskbar button icon | Not offered | ADR-0056 decision 7 |
| No sleep while an output runs | Built (activity, also no App Nap; device check owed) | Built (power request; device check owed) | Not offered (`NullShell`) | ADR-0263; the display may sleep |
| Platform shell (Dock, tray, title bar, capture exclusion) | `rbs-shell-mac` | `rbs-shell-win` | `NullShell` (no Dock or tray; behaviour unchanged) | ADR-0222, [spec](specs/platform-shell.md) |
| Global shortcuts | Built | Built | Not checked | ADR-0060; global scene hotkeys not yet tested on a device |
| OS permissions page and prompts | Yes | Yes (privacy switches) | Built (portal consent) | ADR-0141 |
| Projector windows | Built | Built | Not checked | ADR-0125 |
| Scenes grid remembered pictures | Built | Built | No (layout sketch only) | ADR-0251; the grid and sketches work everywhere; pictures need the program picture, which Linux does not run in the window |
| One RBS at a time | Built | Built | Built | ADR-0181 |
| Stream Deck plugin | Built | Built | n/a | ADR-0198, `integrations/stream-deck/` |
