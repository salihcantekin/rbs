# Architecture overview

RBS is a headless engine built around a **media graph**: a set of nodes (sources, filters, compositors, encoders, muxers, outputs) connected by typed links and driven by one master clock. Every user interface is a client of the engine's control API. Every external technology is reached through a **port** with swappable **adapters**.

```
 Desktop UI      Web panel / Stream Deck      CLI / scripts
      \                   |                       /
       +------- Control API (IPC / WebSocket) ---+
                          |
 +------------------------ Engine (headless) ------------------------+
 |  Scene document + command log          Master clock               |
 |                                                                   |
 |  Video:  Sources -> Filters -> Compositor (per canvas) -> Encoders |
 |                                                     \             |
 |  Audio:  Devices -> Audio graph (buses, mixes) -> Audio encoders  |
 |                                                       \           |
 |                                         Muxers / Transports -> Outputs
 +-------------------------------------------------------------------+
                          ^
            Plugin host: native ABI | WASM sandbox | out-of-process
```

## Layers

| Layer | Crates | May depend on |
| --- | --- | --- |
| Foundation | `rbs-core` (time, clock, timing, media types, capabilities, registry, the thread policy port, errors, metrics, the diagnostics log facade `log`, ADR-0158) | std, small utility crates (`bytes`) |
| Audio filters | `rbs-audio-filters` (Gain, Noise gate, Ducker, Noise suppression, the audio filter node; ADR-0082, ADR-0130) | `rbs-core`, `rbs-graph`, `rbs-params`, `rbs-denoise` |
| Speech denoiser | `rbs-denoise` (RNNoise, a vendored and patched copy of `nnnoiseless`; ADR-0130) | `realfft` |
| Settings schema | `rbs-params` (the field, value and validation types every filter kind shares; ADR-0082) | none (std only) |
| Diagnostics log | `rbs-log` (the rotating log file, redaction and the `log` crate bridge; ADR-0158). Used only by composition roots and the browser helper executables (xtask class Diagnostics) | `rbs-core`, `rbs-crash`, `log` |
| Format helpers | `rbs-media-format` (H.264/HEVC Annex B and length-prefixed conversion, parameter-set parsing, FLV tag bodies, ADTS; pure functions shared by muxer and transport adapters, ADR-0019), `rbs-browser-ipc` (browser helper messages and page rules; ADR-0109. Not CEF), `rbs-mpegts` (MPEG-TS demuxer with no dependencies, plain integers and slices; ADR-0275), `rbs-ndi-ipc` (versioned NDI helper control messages; pure Rust, no OS code; ADR-0229), `rbs-vcam-ring` (the virtual camera's shared-memory frame ring between an adapter and its consumer process; `std` only; ADR-0066) | Foundation only |
| Engine | `rbs-graph`, `rbs-scene`, `rbs-gpu`, `rbs-audio`, `rbs-engine` (engine loop: a worker thread per partition, control loop, shutdown; ADR-0027), `rbs-nodes` (built-in nodes wrapping the ports: capture sources, video export, encoders, outputs; ADR-0038), `rbs-sources` (scene source types to nodes through registered adapters; ADR-0039), `rbs-record` (the recording of a canvas: scene, encoders, muxed output on the engine; ADR-0040), `rbs-filters` (built-in GPU video filters: the filter type trait, the filter node and its catalogue; ADR-0062), `rbs-filters-segment` (the background removal filter beside the GPU filter chain; ADR-0179), `rbs-voice-check` (measures a voice check recording and suggests the voice filters by running their DSP; ADR-0236) | Foundation, ports, `wgpu`, the recording model (`rbs-manifest`), the speech denoiser (`rbs-denoise`); `rbs-gpu` also `raw-window-handle` under its `preview-layer` feature (safe layer attach, ADR-0222); `rbs-engine` only `rbs-core` and `rbs-graph` |
| Ports | `rbs-capture`, `rbs-audio-io`, `rbs-codec`, `rbs-mux`, `rbs-transport`, `rbs-vcam` (virtual camera; ADR-0066), `rbs-segment` (person mask: camera background removal; ADR-0179, spec person-mask-port.md), `rbs-ingest` (network stream receive: SRT and later protocols; ADR-0275), `rbs-media-decode` (local media-file decode; ADR-0108. FFmpeg adapter not linked yet), `rbs-text` (text layout and drawing; ADR-0129), `rbs-input` (mouse input from the desktop; ADR-0165), `rbs-peer` (guest pairing: codes, sessions, check phrase; ADR-0139, spec peer-port.md), `rbs-aec` (microphone echo canceller; ADR-0207, spec echo-canceller-port.md) | Foundation only |
| Adapter support | `rbs-codec-hw` (vendor-neutral session logic shared by the hardware video encoder adapters: slot ring, port contract, capability set, configuration checks; ADR-0031), `rbs-browser-shm` (the browser helper's studio-allocated frame section; `libc` and `windows` for OS shared memory only; ADR-0109), `rbs-ndi-shm` (the NDI helper's studio-allocated picture/sound ring section and runtime path probe; `libc` and `windows` only; ADR-0229), `rbs-mach` (Mach port and message helpers for cross-process surfaces, shared by the preview export and the browser surface handover; `mach2` only, macOS only; a marked low-level crate; ADR-0028, ADR-0167), `rbs-system-probe` (read-only OS information shared by adapters and composition roots, never changing OS state: free disk space and memory for recording protection, ADR-0090, this process's CPU time and peak memory for benches, and the app identity that holds the OS privacy grants, ADR-0141; plain functions, no RBS crate; `libc` and `windows-sys` only) | Its port, Foundation, format helpers; never a vendor library or an adapter, except the OS bindings named in xtask (`rbs-vcam-mf-source`, `rbs-browser-shm`, `rbs-ndi-shm`, `rbs-system-probe`); engine crates may not depend on those |
| Adapters | `rbs-srt` (SRT sender and receiver, transport and ingest ports; ADR-0275), `rbs-ingest-test`, `rbs-capture-wgc`, `rbs-capture-sck`, `rbs-capture-avf`, `rbs-capture-mf`, `rbs-capture-pipewire`, `rbs-codec-ffmpeg`, `rbs-codec-amf`, `rbs-codec-nvenc`, `rbs-codec-qsv`, `rbs-codec-vaapi`, `rbs-codec-videotoolbox`, `rbs-codec-audiotoolbox`, `rbs-codec-mf`, `rbs-codec-opus` (vendored libopus built with the C compiler, no CMake; ADR-0139), `rbs-mux-mpegts`, `rbs-mux-flv`, `rbs-mux-fmp4`, `rbs-mux-matroska`, `rbs-transport-file`, `rbs-transport-rtmp`, `rbs-srt`, `rbs-thread-os` (thread policy port in `rbs-core`, ADR-0030), `rbs-text-parley` and `rbs-text-test` (text renderers, ADR-0129), `rbs-media-anim`, `rbs-media-mov` (transparent MOV, ADR-0280), `rbs-media-avf` and `rbs-media-mf` (media-file decoders, ADR-0108), `rbs-browser-runner` (test-double browser helper) and `rbs-browser-cef` (CEF browser helper executable, outside the workspace with its own lock file; ADR-0109, ADR-0132), `rbs-ndi-runner` (NDI helper executable that dynamically loads the user's NDI runtime; ADR-0229), `rbs-add-ons-sys` (ADR-0145, implements the `rbs-add-ons` traits), `rbs-audio-io-wasapi`, `rbs-audio-io-coreaudio` and `rbs-audio-io-pipewire` (audio devices), `rbs-codec-flac`, `rbs-codec-pcm`, `rbs-mux-flac` and `rbs-mux-wav` (audio-only recording formats, pure Rust), `rbs-input-mac` and `rbs-input-win` (desktop mouse input, ADR-0165), `rbs-segment-ort` and `rbs-segment-vision` (person mask, ADR-0179), `rbs-vcam-mf` (Windows virtual camera, ADR-0066), the test doubles `rbs-audio-io-test`, `rbs-capture-test`, `rbs-media-decode-test` and `rbs-vcam-test` used by conformance suites and tests, `rbs-peer-str0m` (WebRTC guest pairing on str0m, pure-Rust crypto; ADR-0139, spec peer-port.md), `rbs-aec-sonora` (echo canceller on sonora's AEC3; ADR-0207) | Their port, Foundation, format helpers, adapter support crates of their port, vendor crates |
| Plugins | `rbs-plugin-sdk` (manifest), `rbs-plugin-host` (reads manifests; loads nothing yet) | The SDK crate only, until a loader exists |
| Control | `rbs-api` (typed requests, events, session, scopes; `ControlTarget` and `ControlTransport` traits; ADR-0044) | Foundation, `serde`, `serde_json`, `sha2`, `subtle`, `getrandom` (`schemars` behind a feature); no engine, adapter, network or UI crate |
| Control transports | `rbs-api-ws` (WebSocket), `rbs-api-ipc` (named pipe, Unix socket) | `rbs-api`, network and IPC crates |
| UI model | `rbs-ui` (toolkit-neutral panels, layout, workspaces, layout undo, design tokens, live indicator; ADR-0022 decision 4) | std, `serde`, `toml`; no engine, port, adapter or UI toolkit crate |
| Application settings | `rbs-remote-settings` (remote control settings file and config directory, shared by `rbs-app` and `rbs-cli`; ADR-0044) | `rbs-api`, `serde`, `toml`; no toolkit, engine or adapter crate |
| Recording model | `rbs-manifest` (the recording manifest: files, their timing, markers, TOML text; ADR-0089) | `rbs-core`, `toml`; no engine, port, adapter or UI crate |
| Editor projects | `rbs-project` (FCPXML from a recording manifest; ADR-0089). Used only by composition roots | `rbs-core`, `rbs-manifest` |
| Cursor track | `rbs-cursor` (the cursor track file: positions, clicks and shapes as JSON Lines; ADR-0247) | `rbs-core`, `serde_json`; no engine, port, adapter or UI crate |
| Cursor render | `rbs-cursor-render` (renders the transparent cursor layer, PNG pictures in MOV, from a cursor file and the recording manifest; ADR-0247). Used only by composition roots and the studio host; the MOV muxer factory is handed in | `rbs-core`, `rbs-manifest`, `rbs-cursor`, `rbs-mux`, `png`; no adapter, engine or UI crate |
| User data | `rbs-user-data` (versioned documents, output profiles, scene collection documents, import and export; ADR-0051) | `rbs-scene`, `rbs-core`, `rbs-graph`, `serde`, `toml`; no toolkit, engine or adapter crate |
| Add-ons | `rbs-add-ons` (catalog, download and unpack checks, installed add-ons; ADR-0145) | `rbs-core`, `serde`, `toml`, `sha2`, `unicode-normalization`; no toolkit, engine or adapter crate (HTTP, decompression and file system operations come through `rbs-add-ons-sys`, an adapter) |
| Importers | `rbs-import-obs` (reads an OBS scene collection and profile into an in-memory import plan and report; writes nothing; ADR-0131). Used only by composition roots | `rbs-core`, `rbs-graph`, `rbs-scene`, `rbs-params`, `rbs-ui`, `serde`, `serde_json`; no engine, user-data, adapter or toolkit crate |
| Applications | `rbs-app` (desktop UI; the Rust code Slint generates from its UI files lives in separate crates so it is compiled once per build and in parallel (ADR-0138): `rbs-app-ui-base` (shared globals, structs, enums and tokens, a Slint library), `rbs-app-ui-main`, `rbs-app-ui-settings`, `rbs-app-ui-dialogs` and `rbs-app-ui-probes` (window groups), `rbs-app-ui-single` (the live preview's one-crate build) and the facade `rbs-app-ui`, the only one `rbs-app` names), `rbs-cli` (headless `record`, `token`; ADR-0040) | Everything; this is the composition root |
| Studio host | `rbs-studio-host` (the control thread that owns the studio and answers the window's commands and the control API; ADR-0159, [spec](../specs/studio-host.md)). Used only by composition roots (xtask class StudioHost) | Foundation and ports, helpers, engine crates, `rbs-api`, `rbs-ui`, `rbs-remote-settings`, `rbs-user-data`, `rbs-add-ons`, `rbs-import-obs`, `rbs-manifest`, `rbs-project`, `rbs-cursor`, `rbs-cursor-render`, `serde`, `serde_json`, `toml`, `chrono`; no adapter, support crate, control transport, `rbs-log`, app UI crate or toolkit. Its tests may name adapters |
| Platform adapter list | `rbs-platform` (the one list of built-in adapters per platform, the local text clock and the virtual camera adapter; ADR-0160). Used only by `rbs-app` and `rbs-cli` (xtask class Platform, also for dev-dependencies) | Foundation and ports, helpers, support crates without OS bindings, engine crates, adapters (not `rbs-add-ons-sys` or `rbs-browser-runner`), `chrono`; no OS binding, toolkit, control API or UI crate |
| Platform shell port | `rbs-shell` (the `PlatformShell` trait: Dock, tray, title bar, capture exclusion, second launch; `NullShell`; the title bar's hit test and the tray icon's pixels; ADR-0222, [spec](../specs/platform-shell.md)). Used only by `rbs-app` and the shell adapters (xtask class ShellPort) | `rbs-core`, `raw-window-handle`; no OS binding, toolkit, engine or UI crate; forbids `unsafe` |
| Platform shell adapters | `rbs-shell-mac` (`MacShell`: Dock, title bar, quit and reopen routes, second launch, capture exclusion through AppKit) and `rbs-shell-win` (`WinShell`: tray icon, merged title bar, show event, capture exclusion and system reads through Win32); ADR-0222, [spec](../specs/platform-shell.md). Marked low-level crates that hold the app's `unsafe` shell code. Used only by `rbs-app` (xtask class ShellAdapter) | `rbs-shell`, `rbs-core`, `rbs-crash`, `raw-window-handle` and OS bindings (`objc2*`, `windows-sys`, `tray-icon`); no engine, port, toolkit or UI crate |
| Browser frame slots | `rbs-browser-frames` (a browser page's GPU frame slots on the studio side: Windows shared textures, ADR-0157, and macOS surfaces with their handover offer, ADR-0167, lent to the graph as `VideoFrame`s; ADR-0222 decision 7). Marked low-level crate. Used only by `rbs-app`, which keeps the grave (xtask class AppAdapter) | `rbs-core`, `rbs-gpu`, `rbs-browser-shm`, `rbs-browser-ipc`, `rbs-browser-runner`, `rbs-mach`; no toolkit or UI crate |
| Automation | `rbs-automation` (rules that run control API requests when a trigger fires, and the registry of trigger and condition types; ADR-0200). Used only by composition roots (xtask class Automation) | `rbs-core`, `rbs-params`, `rbs-api`, `serde`, `serde_json` |
| Test support | `rbs-test-support` (helpers of tests, benches and cost examples: waiting on a condition with a hang guard, one shared GPU context per test process, process CPU time and peak memory; ADR-0032, [testing strategy](../specs/testing-strategy.md#shared-test-helpers)). A dev-dependency only (xtask class Tool, ADR-0144 Q5) | `rbs-gpu` (feature `gpu`), `rbs-system-probe` (feature `bench`) |
| Agent application | `rbs-mcp` (MCP on stdio, ADR-0052; the unreachable-studio slice only so far) | `rbs-api`, `rbs-api-ipc` (its client, not wired yet), `rbs-remote-settings`; a composition root that uses no engine, port, other adapter or toolkit crate |

Arrows only point down or sideways into ports. Adapters never depend on each other; code several adapters share lives in an adapter support crate, which holds no vendor code. The engine never depends on an adapter.

## Key concepts

- **Media graph**: nodes and typed links (GPU video frame, audio block, encoded packet, data/event). The graph can change while running; changes apply atomically on a frame boundary. Spec: [media-graph.md](../specs/media-graph.md).
- **Canvas**: the composition grid (pixel grid, frame rate and colour space) with its own compositor node. Output size is the encoded picture size. Many canvases share the same sources.
- **Scene**: a declarative tree given to a compositor: layers, groups, transforms, crops, masks, blend modes, filter chains. Scenes can nest and be used as sources.
- **Command log**: every state change is a command. Undo, redo, remote control, macros and replay share this mechanism.
- **Port and adapter**: a trait plus capability model for one kind of external technology, and the implementations of it. Spec: [backend-ports.md](../specs/backend-ports.md).
- **Registry**: adapters register at start-up (statically or from plugins). The engine asks the registry for the best adapter that satisfies a capability request, following a user-adjustable preference order.

## Threads

The classes below are the design; [threads.md](threads.md) lists every thread the code starts today, what each may wait on, and the UI thread's waiting rule.

| Thread | Work | Priority |
| --- | --- | --- |
| Audio | Device callbacks, mixing, audio filters; lock-free queues, no allocation | Real-time (MMCSS, `THREAD_TIME_CONSTRAINT_POLICY`, rtkit) |
| Render (one per canvas) | Composition, GPU filters, hand-off to encoders | High |
| Encoder workers | One per encoder session | High |
| Network | Transports on a `tokio` runtime: connect, reconnect, adaptive bitrate | Normal |
| Control | Command handling, source warm-up, file I/O | Normal |

## Memory model

The shared frame, block and packet types are defined in the [media types spec](../specs/media-types.md) (ADR-0018).

- GPU textures come from reference-counted pools per format and size; nodes borrow handles.
- Audio uses a fixed block size for the whole graph (default 480 samples at 48 kHz = 10 ms), in pre-allocated ring buffers.
- Encoded packets use pooled, reference-counted buffers (`bytes::Bytes`) so one encode can feed many outputs without copies.

## Colour

Composition runs in linear light on at least 16-bit float textures. Colour-space conversion happens explicitly at inputs and outputs (sRGB, Rec.709, Rec.2020, PQ, HLG). Conversion to NV12 or P010 for encoders runs as a GPU compute pass.

## Related decisions

See the [ADR index](../adr/README.md).
