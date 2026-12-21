# Status

One page for what is true in this tree. A roadmap phase or a "planned" line in an index does not override it. When a change moves a row, update this file in the same pull request.

ADR status is the file header, not only the index. Where those two disagree, both are listed and the header wins until the owner records approval (ADR-0014).

A row is at most two lines: what is built in a few words and a link to the Implementation status section of its spec, where the details live. Change the details there and keep the row short.

| Item | State | Where |
| --- | --- | --- |
| Headless engine, one master clock, scheduled graph | Running | `rbs-core`, `rbs-graph`, `rbs-engine`. Only `Lifecycle::Active` nodes are scheduled |
| Ports and adapters, vendor names kept out of ports | Running | Overview layer table. `cargo xtask check-layers` enforces it |
| Desktop UI | Running | Slint, ADR-0022 Accepted. Tokens in `rbs-ui`, themes ADR-0057 Accepted |
| Control API | Partial | `rbs-api`, `rbs-api-ws`, `rbs-api-ipc`, served by `rbs-app` while remote control is on. [status](specs/control-api/implementation-status.md#implementation-status) |
| `audio.levels` | Partial | Sampled from source meters while a client is subscribed. `rms_db` is the root mean square since the previous sample. The master meter is not in the payload |
| JSON Schema, `stats`, `ui.*` routing | Partial | Schemas (protocol 1.108, in parts 1.110) and `ui.command.*` routing built; `stats` and raw `ui.*` wire methods not. [status](specs/control-api/implementation-status.md#implementation-status) |
| Mouse input on the picture (ADR-0165 phase 1) | Running (phase 1) | `rbs-input`, `rbs-input-mac`, `rbs-input-win`, pointer filters and pointer zoom (ADR-0202) on both systems; SC-PC numbers for pointer zoom open. [status](specs/input-port.md#implementation-status) |
| U20 command parity (ADR-0163, ADR-0164, ADR-0166, ADR-0168) | Done: no `Pending` row left | `studio_host/command_path.rs`, `docs/research/command-path-inventory-2026-11.md`. [status](specs/control-api/implementation-status.md#implementation-status) |
| Audio filters (gain, noise gate, ducker) | Running | ADR-0082 and ADR-0095 Accepted. Catalogue, API and Properties |
| Several outputs | Partial | ADR-0047 Accepted. Record and stream together, shared encoder when settings match. `MAX_OUTPUTS` is 4 in total and `MAX_OUTPUTS_PER_CANVAS` is 2 (ADR-0093 decision 6) |
| Multistreaming | Running | ADR-0127 and ADR-0148 Accepted. RTMPS, destinations in `rbs-record` and the host, protocol 1.74, the Destinations card and the live destinations list built; the fan-out P15 measurement (decision 11) is open. [status](specs/recording/outputs.md#implementation-status) |
| Default video encode | Native surface on macOS (VideoToolbox); CPU readback elsewhere | macOS VideoToolbox takes the compositor's IOSurface directly (ADR-0147, PR #545), falling back to readback; encoders with no native input use `YuvDownload` in `rbs-nodes` export (ADR-0038). [status](specs/recording.md#implementation-status) |
| Second canvas | Partial, ADR Accepted | ADR-0093 and ADR-0111 Accepted. Engine steps, add and remove, the dialog and protocol 1.28/1.42 built. [status](specs/recording/studio.md#implementation-status) |
| Source transform commands | Running, ADR Accepted | ADR-0084 Accepted. Transform, Arrange, Visibility, Source and Remove menus; multi-selection deferred. [status](specs/scene-model.md#implementation-status) |
| Group Properties and group Scroll | Running, ADRs Accepted; hot-path measurements pending | ADR-0184 to ADR-0188 and ADR-0193 Accepted, protocol 1.109; ADR-0193 measurements and sign-off open. [status](specs/scene-model.md#implementation-status) |
| Replay buffer | Partial, ADR Accepted | ADR-0088 Accepted 2026-11-10. Host and control API are in the tree |
| Platform adapter list | Running | ADR-0160 Accepted 2026-11-20. `rbs-platform` holds the one list; `rbs-app` and `rbs-cli` both use it |
| Diagnostics log | Partial | ADR-0158 Accepted. `rbs_core::log`, `rbs-log`, the app log file, Settings › Advanced and crash report tails built. [status](specs/diagnostics-log.md#implementation-status) |
| Crash isolation | Partial, ADR Accepted | `catch_unwind` around `Node::process`, `rbs-crash`, ADR-0055 Accepted; fault injection for outputs. [status](specs/crash-resilience.md#implementation-status) |
| Remote guests | Phase 1 in progress, not in download builds | ADR-0139 Accepted; compiled off in download builds (ADR-0245). `rbs-peer`, `rbs-peer-str0m`, guest shares (1.116), guest sources (1.117) and the guest window built. [status](specs/peer-port.md#implementation-status) |
| Camera background removal | Built (macOS, Windows) | ADR-0179 and ADR-0183. Apple Vision and ONNX Runtime (DirectML) backends; Windows model files are placed by hand. [status](specs/person-mask-port.md#implementation-status) |
| Automation rules and scene switcher | Partial (phases 1 and 2) | ADR-0200 Accepted. `rbs-automation`, `automation.*` (1.129, 1.131, 1.132), panel and Rule window built; media-ended trigger and `media.state` topic (1.163) built; idle trigger not. [status](specs/automation.md#implementation-status) |
| Application source (macOS) | Built, macOS only | ADR-0212 Accepted, protocol 1.128, `rbs-capture-sck`. No Windows version. [status](specs/capture-port.md#implementation-status) |
| Source settings as `rbs-params` schemas | Built | ADR-0213 Accepted, steps a to g on main: every source type has a schema and option lists come from one place; `source.types` and `source.field_options` (protocol 1.130). Spec `params.md` |
| Extension-ready registries | Partial (ADR-0162 steps 1-2) | Video and audio filter registries (step 1); source type registry, `type_id` in the control API and missing transition kinds kept as Cut (step 2, ADR-0221, protocol 1.137). Plugin-registered types and a transition registry not built; the window shows a missing source (its Sources row) and a missing transition ("Not installed, plays as a Cut"). [ADR-0221](adr/0221-source-type-registry-and-type-ids-in-the-control-api.md) |
| B-frames in hardware encoders | Built for NVENC and AMF H.264 | ADR-0211 Accepted. NVENC and AMF H.264 (ADR-0219, SC-PC checked 2026-12-04) use a reorder depth; QSV and VideoToolbox still declare 0 (VideoToolbox tried 2026-12-04: larger files at equal quality on an M4 Pro, not merged). [status](specs/output-ports/hardware-encoders.md#implementation-status) |
| OS permissions | Running, ADR Accepted | ADR-0141 Accepted. Port states, platform prompts, Settings › Permissions and `permissions.status` (decision 13, protocol 1.158) built. [status](specs/capture-port.md#implementation-status) |
| Plugin SDK | Started | `rbs-plugin-sdk` parses the manifest. `rbs-plugin-host` reads installed manifests and loads nothing. No native, WASM or process loader |
| MCP | Partial | Settings › AI tools (ADR-0134) and `rbs-mcp` with typed schemas and `scene_build` (one undo step through `edit.apply`, protocol 1.164) built; prompts, resources and packaging not. [status](specs/mcp-server.md#implementation-status) |
| Compact spacing | Running | Appearance format 3, `density` `regular` or `compact`, `compact_steps` 1 to 3. Compact steps `space.*`, `size.control.*` and the panel gaps; floors hold |
| Performance budgets in CI | Not enforced | ADR-0009 Accepted. CI does not run `cargo bench`. Idle-cost rows in the performance-budgets spec have no workflow |
| Loudness meter | Partial | ADR-0092 stage 1 (BS.1770 meter, `loudness.*`, Mixer bar, Settings target), the master chain and the Leveler (stage 3, ADR-0271, protocol 1.166) built; per-recording measurement (stage 2) not. [status](specs/audio-graph.md#implementation-status) |
| Recording markers and editor projects | Partial | ADR-0089 Accepted. Markers, manifest, FCPXML and FCP7 XML export, Matroska chapters built; MP4/MOV chapters later. [status](specs/recording/files.md#implementation-status) |
| MOV recordings | Partial | ADR-0085. Fragmented QuickTime in `rbs-mux-fmp4`, protocol 1.51; finalize-on-stop later. [status](specs/output-ports/mux-and-transport-adapters.md#implementation-status) |
| OBS importer | Running | ADR-0131 Accepted. `rbs-import-obs`, `rbs-cli obs-import`, the desktop wizard and `import.obs.*` (1.82). [status](specs/obs-import.md#implementation-status) |
| NDI | Built (receive) | ADR-0229 (receive via helper process loading the user's NDI Runtime; protocol 1.138), checked by the owner with a real NDI Runtime; output later |
| SRT source | Built, device trial owed | ADR-0275 (in-process `rbs-srt` receiver, `rbs-mpegts` demuxer, `rbs-ingest` port, worker and node in `rbs-sources/src/srt/`, AAC through Media Foundation and AudioToolbox); macOS and Windows only; P15 numbers and device checks owed |
| Scene levels | Running, ADR Accepted | ADR-0091 Accepted. Model, format 17, `scene.audio.*` (1.48) and the visual stage (Mixer scene mark and This scene menu, Properties › Sound note, Own levels in the scene menus) built. [status](specs/audio-graph.md#implementation-status) |
| Configurable glide (duration / easing) | Done | ADR-0100 Accepted. Collection defaults (Settings › General) and per-source override (Properties); scene format 12; protocol 1.35. Not on the Transition rail or panel |
| Mixer orientation | Running, ADR Accepted | ADR-0083 Accepted 2026-11-12. `auto`, rows and columns, saved in the workspace `panel_options`. The Layout menu and `ui.mixer.set_orientation` are in the tree |
| Mixer columns | Running, ADR Accepted | ADR-0101 Accepted 2026-11-12. Column strips keep `size.mixer.strip`, clusters sit side by side, and the row scrolls horizontally |
| Output size | Partial, ADR Accepted | ADR-0102 Accepted 2026-11-12. Each recording and stream stores its own size; equal size stays the 1:1 download. macOS is done. Windows is built (D3D12 native export and the readback scale the same way; the Video settings row reads the framebuffer and DPI through WGC) and waits for a device check |
| Audio-only recording | Started | WAV and FLAC (protocol 1.45) built; the Format card is not, and one hot-path sign-off is open. [status](specs/recording.md#implementation-status) |
| Projector windows | Partial, ADR Accepted | ADR-0125 Accepted. Program projectors (macOS, Windows) built; `ui.projector.*`, scene and source projectors not. [status](specs/ui-design-system/panel-model.md#implementation-status) |
| Text source | Running, ADR Accepted | ADR-0129 Accepted. `rbs-text`, `rbs-text-parley`, the type, live kinds (1.84), crisp resizing, the Text tab and the Keys pressed kind (ADR-0266, Windows and macOS) built. [status](specs/scene-sources/text.md#implementation-status) |
| Stream delay | Running, device checks owed | ADR-0250 Accepted. Delay queue, safe cut, Restore delay, Settings › Stream card, live controls and status bar, protocol 1.152. Recording, replay and previews stay live |
| Adaptive stream bitrate | Running (streams) | ADR-0090 decision 5 for CBR streams, off by default (Settings › Stream › While live, protocol 1.159); recordings keep their bitrate |
| Cursor as a separate track | Running, device checks owed | ADR-0247, ADR-0249, ADR-0255, ADR-0259 Accepted. Cursor file, layer render after stop on a background thread, queue, status bar progress, `recording.render_cursor` (1.168) and the Cursor size row |
| UI languages | Partial | ADR-0273 Accepted. `.po` catalogue, live switch in Settings › General › Language, language add-ons (protocol 1.170), Turkish shipped; about 300 plain `rbs-app` literals still English |
| Item style background | Running | ADR-0274 Accepted. Solid or gradient fill with Motion under any item, inside its shape, in box space |

Do not treat a Proposed ADR as shipped because code for an early step has merged.

## Owner backlog (2026-11-11)

Not scheduled. Each item already has a decision or a partial start. None of them is in the app yet, except where a row says so.

| Item | State | Where |
| --- | --- | --- |
| Separate files next to the master | Started | ADR-0086 Accepted. Separate audio (1.46) and picture files (1.52) with the main recording. [status](specs/recording/files.md#implementation-status) |
| Say it will not fit, and check the disk, before Record or Go live | Started | ADR-0087 and ADR-0090 Accepted. Estimate, start gate, *Test this computer* with its Settings card and the left-out note, and protection phase one built; the cost meter and start confirmation are parked. [status](specs/output-estimate.md#implementation-status) |
| A different mix for the stream, the recording and the headphones | Partial | ADR-0097 and ADR-0170 Accepted. Monitor, buses, multi-track recording, filters on tracks and the master (Filters… in the Mixer) and Send levels built. Device sends (a bus minus chosen sources on a second device, ADR-0246 Accepted) built, device checks owed. [status](specs/audio-graph.md#implementation-status) |
| A failed piece does not end the show, and says why in one sentence | Partial | Panicking nodes are skipped (ADR-0055); the window survives a studio failure and the studio restarts in-process with a bounded automatic restart (ADR-0099). Native faults and hangs still end or freeze the app. [status](specs/crash-resilience.md#implementation-status) |
| Picture and sound on one source | Partial | ADR-0106 Accepted. Built for media files and browser pages; browser lip-sync check open. [status](specs/scene-sources.md#implementation-status) |
| Temporal sources sleep when hidden | Partial | ADR-0107 and ADR-0152 Accepted. Activity, warm-up, linger and continue built; async image load pending. [status](specs/scene-sources.md#implementation-status) |
| A local media file as a source | Partial | ADR-0108 Accepted. Decode workers, playback controls, play range, platform decoders, and the async probe, open and reaper built. [status](specs/scene-sources/media.md#implementation-status) |
| A sound file as a source (Audio file) | Partial | ADR-0277 Accepted. Built in the cloud on the media worker in sound-only mode; device runs and the owner check owed. [status](specs/scene-sources/media.md#audio-file-orgrbssourceaudio-file-adr-0277) |
| A browser page as a source | Partial | ADR-0109, ADR-0132, ADR-0149 Accepted. CEF runner as an add-on, Page tab, Interact window, GPU copy on Windows and macOS. [status](specs/scene-sources/browser.md#implementation-status) |
| Source region (not item crop) | Partial | ADR-0103 Accepted 2026-11-17. Source settings: region_grab preview + drag, Apply keeps the item's box centre and area and takes the region's aspect (ADR-0178) |
| Display chrome (hide taskbar / Dock) | Partial | ADR-0104 Accepted 2026-11-17. Source settings: one edge + thickness UI (stores four insets); Reset from work_rect; Fit |
| Timed show (show for N ms, no undo) | Partial | ADR-0105 Accepted 2026-11-17. Properties Show now + duration; Sources bolt while hidden; eye is lasting visibility only |
| Meters on the native layer (ADR-0035) | Partial | Mixer bars, the loudness bar and the noise gate bar on macOS and Windows; floating windows, Linux and Remote Desktop draw in Slint. [status](specs/ui-design-system.md#implementation-status) |
| Settings search (find a card or setting, open Settings there) | Started | Spec `settings-search.md`. Index, menu search, Settings search field and `ui.settings.open` (1.56) built. [status](specs/settings-search.md#implementation-status) |
