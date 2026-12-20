# Specifications

Specs are the current contracts of RBS. Code must match them; a PR that changes a contract updates the spec in the same PR. Each spec has a status:

- **Draft**: under design, may change freely.
- **Stable**: implemented; changes follow semver of the crate that implements it.

A spec stays under about 60 KB. A larger one keeps its contract core in the main file and moves self-contained sections to a folder of the same name, which the main file links: `control-api/` (one part per namespace group and the implementation status), `ui-design-system/` (icons, components, panels, Settings window, panel model, commands and menus), `recording/`, `gpu-compositor/`, `output-ports/`, `capture-port/`, `scene-sources/` (one part per source type) and `scene-model/`. Add new text to the part it belongs to. What is built is in each spec's Implementation status section; [status.md](../status.md) links there.

| Spec | Status | Implemented in |
| --- | --- | --- |
| [backend-ports.md](backend-ports.md) | Draft | `rbs-core` (capabilities, registry), port crates |
| [capture-port.md](capture-port.md) | Draft | `rbs-capture`, `rbs-capture-*` adapters |
| [input-port.md](input-port.md) | Draft | `rbs-input`, `rbs-input-mac` (Windows adapter later, ADR-0165) |
| [media-decode-port.md](media-decode-port.md) | Draft | `rbs-media-decode`, `rbs-media-decode-test`, media decode adapters |
| [audio-io-port.md](audio-io-port.md) | Draft | `rbs-audio-io`, `rbs-audio-io-*` adapters |
| [output-ports.md](output-ports.md) | Draft | `rbs-codec`, `rbs-mux`, `rbs-transport` |
| [obs-import.md](obs-import.md) | Draft (ADR-0131 Accepted) | `rbs-import-obs` (planned), `rbs-app`, `rbs-cli` |
| [media-graph.md](media-graph.md) | Draft | `rbs-graph` (graph description, plan, node contract, executor and controller, parameter channels, restart with back-off, partitions and queues), `rbs-core` (`lifecycle`) |
| [audio-graph.md](audio-graph.md) | Draft | `rbs-audio` (input node, resampler, mixer, meters, encoder node), `rbs-graph` (audio values, audio queue) |
| [engine.md](engine.md) | Draft | `rbs-engine` (worker threads per partition, pacing, control loop, shutdown, non-blocking handle) |
| [ndi-source.md](ndi-source.md) | Draft | `rbs-ndi-*`, `rbs-sources` (`ndi/`) (not started) |
| [ingest-port.md](ingest-port.md) | Draft | `rbs-ingest` (network stream receive port, conformance checks), `rbs-ingest-test` (fake), `rbs-srt` (adapter, planned). ADR-0275 |
| [srt-source.md](srt-source.md) | Draft | `rbs-sources` (`srt/`), `rbs-studio-host`, `rbs-record` (not started). ADR-0275 |
| [mpegts-demux.md](mpegts-demux.md) | Draft | `rbs-mpegts` (MPEG-TS demuxer for the SRT input source: PAT, PMT, PES, PCR, ADTS; ADR-0275) |
| [media-types.md](media-types.md) | Draft | `rbs-core` (`media`, `timing`) |
| [scene-model.md](scene-model.md) | Draft | `rbs-scene` (model, edits, undo, flattening, graph binding, validating loader) |
| [user-data.md](user-data.md) | Draft | `rbs-user-data` (versioned documents, libraries, output profiles, scene collection document; ADR-0051) |
| [add-ons.md](add-ons.md) | Draft | `rbs-add-ons`, `rbs-add-ons-sys`, `rbs-app` (downloaded add-ons, the browser engine first, Settings › Add-ons; ADR-0145) |
| [automation.md](automation.md) | Draft | `rbs-automation` (automation rules engine, trigger and condition registry; ADR-0200) |
| [gpu-compositor.md](gpu-compositor.md) | Draft | `rbs-gpu` |
| [video-filters.md](video-filters.md) | Draft | `rbs-filters` (filter type trait, filter node, catalogue, conformance), `rbs-sources`, `rbs-record` (ADR-0062) |
| [audio-filters.md](audio-filters.md) | Draft | `rbs-audio-filters` (audio filter type trait, DSP, filter node, Gain, Noise gate, conformance), `rbs-params` (ADR-0082) |
| [params.md](params.md) | Draft | `rbs-params`: the settings schema; document fields for settings in files and calls (ADR-0200 decision 12) |
| [virtual-camera.md](virtual-camera.md) | Draft | `rbs-vcam` (port, conformance), `rbs-vcam-ring` (frame ring), `rbs-vcam-*` adapters, `rbs-nodes` (virtual camera node), `rbs-record` (ADR-0066) |
| [text-port.md](text-port.md) | Draft | `rbs-text` (text rendering port, conformance), `rbs-text-parley` (adapter), `rbs-text-test` (fake). ADR-0129 |
| [scene-sources.md](scene-sources.md) | Draft | `rbs-sources` (built-in source types, adapter registry for sources, instances for bound sources) |
| [io-nodes.md](io-nodes.md) | Draft | `rbs-nodes` (capture source, video export, video encoder and output nodes), `rbs-gpu` (`upload`, `download`) |
| [recording.md](recording.md) | Draft | `rbs-record` (scene to encoders and a muxed output on the engine), `rbs-cli` (`record`, `devices`) |
| [diagnostics-log.md](diagnostics-log.md) | Draft | `rbs-core` (`log`), `rbs-log` (rotating log file, redaction, `log` bridge; ADR-0158) |
| [recording-protection.md](recording-protection.md) | Draft | `rbs-record` (`protection`: guard, probe port and worker), `rbs-system-probe` (OS readings), `rbs-app` (host, `protection.status`; ADR-0090 phase one) |
| [person-mask-port.md](person-mask-port.md) | Accepted | `rbs-segment`, `rbs-segment-*` adapters, `rbs-filters-segment` |
| [output-estimate.md](output-estimate.md) | Draft | `rbs-record` (`estimate`: the pure cost estimate of a start and the disk probe), `rbs-app` (`calibration_file`: `calibration.toml`). Calibration run, API and UI are later steps (ADR-0087) |
| [plugin-sdk.md](plugin-sdk.md) | Draft | `rbs-plugin-sdk` (manifest), `rbs-plugin-host` (reads manifests, loads nothing). Loaders are not started |
| [performance-budgets.md](performance-budgets.md) | Draft | `benches/`, CI |
| [control-api.md](control-api.md) | Draft | `rbs-api`, `rbs-api-ws`, `rbs-api-ipc` (ADR-0044). What is still missing is in that spec's implementation status |
| [mcp-server.md](mcp-server.md) | Draft | `rbs-mcp` (ADR-0052). While RBS is unreachable the only tool is `studio_summary`. IPC and generated tools are not started |
| [crash-resilience.md](crash-resilience.md) | Draft | `rbs-crash` (panic boundary, crash reports, unclean-exit detection), `rbs-app` (`entry.rs`, `clippy.toml`, studio host recovery; ADR-0055) |
| [testing-strategy.md](testing-strategy.md) | Draft | CI, conformance suites |
| [ui-design-system.md](ui-design-system.md) | Draft | `rbs-ui` (tokens), `rbs-app` |
| [themes.md](themes.md) | Draft | `rbs-ui` (`tokens`), `rbs-user-data`, `rbs-app` (user themes, Settings › Appearance; ADR-0057) |
| [settings-search.md](settings-search.md) | Draft | `rbs-ui` (`settings_index`, RBS menu search), `rbs-app` (`find:` keys, `SettingsFind`, the Settings window's search field, `ui.settings.open {setting, command}`) |
| [shortcuts.md](shortcuts.md) | Draft | `rbs-ui` (`shortcut`), `rbs-user-data`, `rbs-app` (shortcuts, global shortcuts, Settings › Shortcuts; ADR-0060) |
| [studio-host.md](studio-host.md) | Draft | `rbs-studio-host` (ADR-0159); system seams in `rbs-app` |
| [stream-deck.md](stream-deck.md) | Draft | `integrations/stream-deck/` (TypeScript Stream Deck plugin, a Control API client; ADR-0198) |

New specs start from [template.md](template.md).
