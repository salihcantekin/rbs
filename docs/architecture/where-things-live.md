# Where things live

One page from a feature area to its crates, its spec and the decisions behind it. Use it to find where to start; the spec is the contract and [overview.md](overview.md#layers) is the layer table that `cargo xtask check-layers` enforces. Whether an ADR is built is in [implementation.toml](../adr/implementation.toml), which platforms a feature works on is in [platform-parity.md](../platform-parity.md), and what is true today is in [status.md](../status.md).

Checked against the tree at `ccfa3d5` (2026-12-04). A change that moves a feature to another crate, or adds a crate or a spec for one, updates its row.

## Engine and media

| Area | Crates | Spec | ADRs |
| --- | --- | --- | --- |
| Time, clock, capabilities, registry, log facade | `rbs-core` | [media-types](../specs/media-types.md), [diagnostics-log](../specs/diagnostics-log.md) | 0004, 0013, 0158 |
| Media graph, nodes, scheduling | `rbs-graph`, `rbs-nodes` | [media-graph](../specs/media-graph.md), [io-nodes](../specs/io-nodes.md) | 0002, 0020, 0023, 0024, 0026, 0038 |
| Engine loop and threads | `rbs-engine`, `rbs-thread-os` | [engine](../specs/engine.md), [threads](threads.md) | 0027, 0030, 0154 |
| GPU compositing, readback, export | `rbs-gpu` | [gpu-compositor](../specs/gpu-compositor.md) | 0005, 0025, 0053, 0146, 0147, 0174 |
| Audio graph, mixer, buses, loudness | `rbs-audio`, `rbs-record` (buses on the studio) | [audio-graph](../specs/audio-graph.md) | 0037, 0092, 0097, 0169, 0170 |
| Voice check (measure a microphone, suggest its filters) | `rbs-voice-check`, `rbs-audio` (`VoiceCheckProbeNode`), `rbs-record` (`studio::voice_check`), `rbs-studio-host` (`studio_host::voice_check`), `rbs-app` (Settings › Audio) | [control-api/sources](../specs/control-api/sources.md) | 0236 |
| Scene model, collections, undo | `rbs-scene` | [scene-model](../specs/scene-model.md) | 0021, 0059, 0065, 0110, 0182, 0188 |
| Source types and their schemas (`SourceTypeRegistry`, `type_registry.rs`) | `rbs-sources`, `rbs-params` | [scene-sources](../specs/scene-sources.md), [params](../specs/params.md) | 0039, 0074, 0106, 0107, 0152, 0162, 0213, 0221 |
| Video filters | `rbs-filters`, `rbs-filters-segment` | [video-filters](../specs/video-filters.md) | 0062, 0179, 0183, 0202 |
| Audio filters | `rbs-audio-filters`, `rbs-denoise` | [audio-filters](../specs/audio-filters.md) | 0082, 0095, 0130, 0155 |
| Transitions and studio mode | `rbs-sources` (stinger), `rbs-studio-host` | [scene-model](../specs/scene-model.md), [studio-host](../specs/studio-host.md) | 0061, 0063, 0098, 0128, 0135, 0140, 0151, 0153, 0221 |
| Scrolling and motion | `rbs-sources`, `rbs-gpu` | [gpu-compositor](../specs/gpu-compositor.md) | 0100, 0150, 0177, 0185, 0214 |
| Text source | `rbs-text`, `rbs-text-parley` | [text-port](../specs/text-port.md) | 0129 |
| Media files | `rbs-media-decode`, `rbs-media-anim`, `rbs-media-mov`, `rbs-media-avf`, `rbs-media-mf` | [media-decode-port](../specs/media-decode-port.md) | 0108, 0280 |
| Browser source | `rbs-browser-ipc`, `rbs-browser-shm`, `rbs-browser-runner`, `rbs-browser-frames` (studio-side GPU slots), `rbs-browser-cef` (outside the workspace) | [scene-sources](../specs/scene-sources.md) | 0109, 0132, 0149, 0157, 0167 |

## Capture, encode and output

| Area | Crates | Spec | ADRs |
| --- | --- | --- | --- |
| Capture port and adapters | `rbs-capture`, `rbs-capture-sck`, `-avf`, `-wgc`, `-mf`, `-pipewire` | [capture-port](../specs/capture-port.md) | 0003, 0058, 0103, 0175, 0204, 0210, 0212 |
| Audio I/O | `rbs-audio-io`, `-coreaudio`, `-wasapi`, `-pipewire` | [audio-io-port](../specs/audio-io-port.md) | 0033, 0126 |
| Encoders | `rbs-codec`, `rbs-codec-hw`, `-nvenc`, `-amf`, `-qsv`, `-vaapi`, `-videotoolbox`, `-audiotoolbox`, `-mf`, `-opus`, `-flac`, `-pcm`, `-ffmpeg` | [backend-ports](../specs/backend-ports.md) | 0007, 0019, 0031, 0085, 0211 |
| Muxers and transports | `rbs-mux*`, `rbs-transport*`, `rbs-media-format` | [output-ports](../specs/output-ports.md) | 0019, 0127 |
| Recording, streams, outputs | `rbs-record`, `rbs-manifest`, `rbs-project` | [recording](../specs/recording.md), [output-estimate](../specs/output-estimate.md), [recording-protection](../specs/recording-protection.md) | 0040, 0041, 0045, 0047, 0086, 0087, 0088, 0089, 0090, 0124, 0148 |
| Virtual camera | `rbs-vcam`, `rbs-vcam-ring`, `rbs-vcam-mf`, `rbs-vcam-mf-source` | [virtual-camera](../specs/virtual-camera.md) | 0066, 0070 |
| Platform adapter list | `rbs-platform` | [studio-host](../specs/studio-host.md) | 0160 |

## Studio, control and integrations

| Area | Crates | Spec | ADRs |
| --- | --- | --- | --- |
| Studio host (control thread, commands) | `rbs-studio-host` | [studio-host](../specs/studio-host.md) | 0159, 0163, 0164, 0168 |
| Control API | `rbs-api`, `rbs-api-ws`, `rbs-api-ipc`, `rbs-remote-settings` | [control-api](../specs/control-api.md), generated [command reference](../reference/control-api-commands.md) | 0044, 0046, 0196 |
| MCP server for AI tools | `rbs-mcp` | [mcp-server](../specs/mcp-server.md) | 0052, 0134 |
| Automation rules | `rbs-automation`, `rbs-input` (foreground watch) | [automation](../specs/automation.md) | 0200 |
| Remote guests | `rbs-peer`, `rbs-peer-str0m`, `rbs-aec`, `rbs-aec-sonora` | [peer-port](../specs/peer-port.md), [guest-source](../specs/guest-source.md), [echo-canceller-port](../specs/echo-canceller-port.md) | 0139, 0201, 0203, 0205, 0206, 0207, 0208, 0209 |
| Mouse and keyboard input | `rbs-input`, `rbs-input-mac`, `rbs-input-win` | [input-port](../specs/input-port.md) | 0165, 0202 |
| Background removal | `rbs-segment`, `rbs-segment-vision`, `rbs-segment-ort` | [person-mask-port](../specs/person-mask-port.md) | 0179, 0183, 0199 |
| User data: profiles, collections, themes | `rbs-user-data` | [user-data](../specs/user-data.md), [themes](../specs/themes.md) | 0051, 0057 |
| Sample scenes and profiles shipped with the app | `samples/`, `rbs-app` `samples` | [user-data](../specs/user-data.md) | 0227 |
| OBS import | `rbs-import-obs` | [obs-import](../specs/obs-import.md) | 0131 |
| Add-ons (browser engine download) | `rbs-add-ons`, `rbs-add-ons-sys` | [add-ons](../specs/add-ons.md) | 0145 |
| Plugins | `rbs-plugin-sdk`, `rbs-plugin-host` | [plugin-sdk](../specs/plugin-sdk.md) | 0006, 0162 |
| Stream Deck | `integrations/stream-deck/` | [stream-deck](../specs/stream-deck.md) | 0198 |
| Crash handling and logs | `rbs-crash`, `rbs-log` | [crash-resilience](../specs/crash-resilience.md), [diagnostics-log](../specs/diagnostics-log.md) | 0055, 0158 |

## Desktop app

| Area | Crates | Spec | ADRs |
| --- | --- | --- | --- |
| Window, panels, workspaces | `rbs-app`, `rbs-ui` | [ui-design-system](../specs/ui-design-system.md) | 0017, 0049, 0073, 0172, 0197 |
| Status bar items and "+N" | `rbs-ui` `status_bar` (registry, fit, place), `rbs-app` `status_bar_view.rs` (the bar) and `status_items.rs` (who publishes what) | [ui-design-system](../specs/ui-design-system.md) (Frame) | 0226, 0237, 0254 |
| Slint UI files and generated code | `crates/rbs-app/ui`, `rbs-app-ui-*` | [ui-design-system](../specs/ui-design-system.md) | 0022, 0138 |
| Design tokens and themes | `rbs-ui`, `crates/rbs-app/ui` | [themes](../specs/themes.md), [UI principles](../ui/principles.md) | 0015, 0057, 0112, 0120, 0122, 0123 |
| Menus, commands, shortcuts, search | `rbs-ui` (registry), `rbs-app` | [shortcuts](../specs/shortcuts.md), [settings-search](../specs/settings-search.md) | 0050, 0060, 0069, 0137 |
| Preview and meters as native layers | `rbs-gpu` (`share`: preview, projector and meter layers with safe attach), `rbs-app` (`meter_layer`, `meter_bridge`) | [gpu-compositor](../specs/gpu-compositor.md) | 0028, 0034, 0035, 0036, 0048, 0161 |
| Platform shell: Dock, tray, title bar, capture exclusion, second launch | `rbs-shell` (port, `NullShell`), `rbs-shell-mac`, `rbs-shell-win`; `rbs-app` `shell.rs` picks one | [platform-shell](../specs/platform-shell.md) | 0055, 0056, 0071, 0180, 0181, 0222 |
| Settings pages | `rbs-app`, `rbs-ui` (`settings_index`) | [settings-search](../specs/settings-search.md) | 0114, 0141 |
| Command line recorder | `rbs-cli` | [recording](../specs/recording.md) | 0040 |

## Rules and tooling

| Area | Where | ADRs |
| --- | --- | --- |
| Checks (`verify`, layers, UI counts, sizes, logs) | `xtask/` | 0115, 0144, 0158 |
| Tests | [testing-strategy](../specs/testing-strategy.md) | 0032 |
| Performance | [performance-budgets](../specs/performance-budgets.md), [hot-paths](hot-paths.md), [perf plan](../perf/plan-2026-11.md) | 0009, 0143 |
| Code quality | [quality plan](../quality/plan-2026-11.md), `docs/quality/size-baseline.toml` | 0144 |
