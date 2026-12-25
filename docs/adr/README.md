# Architecture Decision Records

An ADR records one decision that is hard to reverse or affects more than one crate: the context, the decision, and its consequences. Specs in [../specs](../specs/) describe the current contract; ADRs explain why it looks that way.

## Process

1. Copy [template.md](template.md) to `NNNN-short-title.md` with the next free number.
2. Open a pull request with status `Proposed`.
3. Get an independent review ([ADR-0014](0014-review-policy.md), `architecture-review` skill) and record it in the ADR's `## Review` section.
4. The status becomes `Accepted` only when the review is recorded and the owner approves; a PR may be merged while the ADR is still `Proposed`. To change a decision, write a new ADR that supersedes the old one and update the old one's status to `Superseded by ADR-NNNN`. Do not rewrite accepted ADRs.

A factual error in an accepted ADR (a wrong name, number, file or platform fact, the decision unchanged) is fixed in place with a note in its `## Review` section saying what changed and why (CLAUDE.md rule 9, owner decision D1, 2026-11-20; `write-adr` skill).

## Implementation state

Whether an ADR is built lives in [implementation.toml](implementation.toml), not in its header or in this index (ADR-0144 Q8): `not started`, `partial: <what is missing>` or `done`, kept by the change that builds it. An ADR missing from that file counts as `not started`. A Proposed ADR is never anything but `not started`.

## Index

The title is the ADR's `# ADR-NNNN:` heading and the status is the first word of its `- Status:` line, with the ADRs that amend or supersede it in part. The header wins when the two disagree; fix the index in the same change. Numbers 0067, 0068, 0079 and 0121 were never used.

| ADR | Title | Status |
| --- | --- | --- |
| [0001](0001-record-architecture-decisions.md) | Record architecture decisions | Accepted; amended or superseded in part by ADR-0014 |
| [0002](0002-headless-engine-and-media-graph.md) | Headless engine built on a media graph | Accepted |
| [0003](0003-ports-and-adapters.md) | Every external technology behind a port with swappable adapters | Accepted |
| [0004](0004-single-master-clock.md) | Single master clock for all media | Accepted |
| [0005](0005-gpu-compositing-with-wgpu.md) | GPU compositing with wgpu and zero-copy frames | Accepted |
| [0006](0006-three-tier-plugin-model.md) | Three-tier plugin model | Accepted |
| [0007](0007-ffmpeg-as-optional-adapter.md) | FFmpeg only as an optional codec adapter | Accepted |
| [0008](0008-ui-as-api-client.md) | User interfaces are clients of the control API | Accepted; amended or superseded in part by ADR-0016 |
| [0009](0009-performance-budgets-in-ci.md) | Performance budgets enforced in CI | Accepted |
| [0010](0010-project-license.md) | Project license | Accepted |
| [0011](0011-english-only-repository.md) | English for all repository content | Accepted |
| [0012](0012-ai-assisted-development.md) | Spec-first, AI-assisted development workflow | Accepted |
| [0013](0013-zero-cost-when-unused.md) | Zero cost when unused | Accepted |
| [0014](0014-review-policy.md) | Independent review for architecture, extra review for hot paths | Accepted |
| [0015](0015-ui-design-rules.md) | Binding UI design rules and a single design system | Accepted; amended or superseded in part by ADR-0017, ADR-0049 |
| [0016](0016-native-desktop-ui.md) | Native desktop UI, no web technology | Accepted |
| [0017](0017-flexible-panels-and-workspaces.md) | Flexible panels and saved workspaces | Accepted; amended or superseded in part by ADR-0049 |
| [0018](0018-media-frame-representation.md) | Media frames as small values with leased memory | Accepted |
| [0019](0019-encode-mux-transport-ports.md) | Separate encode, mux and transport ports for outputs | Accepted |
| [0020](0020-node-contract-and-schedule-swap.md) | Node contract and lock-free schedule swap | Accepted |
| [0021](0021-scene-collection-model.md) | Scene collection as a validated model with scoped scenes and inverse-edit undo | Accepted; amended or superseded in part by ADR-0188 |
| [0022](0022-native-ui-toolkit.md) | Slint as the desktop UI toolkit | Accepted |
| [0023](0023-node-parameter-channels.md) | Latest-value parameter channels for running nodes | Accepted |
| [0024](0024-node-restart-with-back-off.md) | Restart failed nodes with back-off, contained to the failed node | Accepted |
| [0025](0025-encoder-surface-export.md) | Hand encoders exported GPU surfaces as native frames | Accepted |
| [0026](0026-partitions-and-queues.md) | Partitions joined by queue endpoint nodes | Accepted |
| [0027](0027-engine-loop.md) | Engine loop: a worker thread per partition in a headless rbs-engine crate | Accepted; amended or superseded in part by ADR-0154 |
| [0028](0028-cross-process-preview-surfaces.md) | Share preview surfaces with the UI process as native handles | Accepted |
| [0029](0029-final-ticks-on-drain.md) | Final ticks on drain | Accepted |
| [0030](0030-worker-thread-setup.md) | Worker thread setup: a thread policy port and a runtime attach hook | Accepted |
| [0031](0031-adapter-support-crates.md) | Adapter support crates | Accepted |
| [0032](0032-fast-deterministic-tests.md) | Fast, deterministic tests: no flaky or hanging test, fake time, tiers and per-test timeouts | Accepted |
| [0033](0033-audio-input-port.md) | Audio input port: pull planar `f32` from a lock-free sample ring, no resampling in adapters | Accepted |
| [0034](0034-preview-as-native-layer.md) | Show the engine preview as a native compositor layer, not through the toolkit's redraw | Accepted |
| [0035](0035-meters-as-native-layers.md) | Draw the moving parts of audio meters as native compositor layers | Accepted |
| [0036](0036-windows-preview-layer.md) | Cross-process preview on Windows: shared D3D12 textures, a named pipe and a composition swapchain layer | Accepted; amended or superseded in part by ADR-0161 |
| [0037](0037-audio-graph.md) | Audio graph: block-cadence partitions on the shared executor, drift correction in input nodes, one graph format | Accepted |
| [0038](0038-io-graph-nodes.md) | Graph nodes for capture, encoding and outputs in an engine crate | Accepted; amended by ADR-0265 |
| [0039](0039-scene-source-types.md) | Scene source types map to port nodes through a registry; the binder routes audio to a mixer per canvas | Accepted |
| [0040](0040-recording-composition.md) | A recording of a canvas is assembled by an engine crate; `rbs-cli record` is the first composition root that runs it | Accepted |
| [0041](0041-studio-recording-on-a-running-engine.md) | A studio keeps a canvas running for preview and meters; recordings start and stop on the running engine | Accepted; amended or superseded in part by ADR-0169 |
| [0042](0042-loopback-presentation-latency.md) | Loopback audio is delayed by the render endpoint's measured output latency | Rejected |
| [0043](0043-end-of-stream-on-final-ticks.md) | Final ticks are marked, and the video encoder flushes on them | Accepted |
| [0044](0044-control-api-protocol-and-security.md) | Control API: one typed request layer, JSON-RPC over swappable transports, scoped token authentication | Accepted |
| [0045](0045-recording-tail-on-stop.md) | A stopped recording keeps its tail: the export ends first, the audio encoder flushes when its input ends | Accepted |
| [0046](0046-network-access-over-tls.md) | Network access to the control API: TLS on the remote control port, a generated key the client pins | Accepted |
| [0047](0047-several-outputs-per-canvas.md) | Several outputs per canvas: record and stream at once, encoders shared when their settings match | Accepted |
| [0048](0048-selection-overlay-on-the-preview-layer.md) | Draw the preview's selection outline and handles as native layers of the preview | Accepted |
| [0049](0049-main-window-areas-panel-states-and-sizes.md) | Main window areas, panel states and sizes (workspace format 2) | Accepted |
| [0050](0050-command-registry-menus-and-toolbar.md) | One command registry for menus, context menus, the toolbar and the palette | Accepted |
| [0051](0051-user-data-profiles-and-scene-collections.md) | User data as versioned documents; output profiles and scene collections as libraries of named files | Accepted; amended or superseded in part by ADR-0188 |
| [0052](0052-ai-agent-control-through-mcp.md) | AI agents control RBS through an MCP server that is a plain control API client | Accepted; amended by ADR-0268 |
| [0053](0053-item-style-and-video-filter-chains.md) | Item shape, border and shadow drawn by the compositor; video filters as a per-source chain of GPU nodes | Accepted |
| [0054](0054-preview-never-disappears.md) | The preview picture never disappears behind popups | Accepted |
| [0055](0055-crash-resilience.md) | Crash resilience: a fault in the app must not end a recording or a stream | Accepted |
| [0056](0056-keep-running-after-the-main-window-closes.md) | Keep running after the main window closes | Accepted; amended or superseded in part by ADR-0156 |
| [0057](0057-user-themes-and-appearance-settings.md) | User themes as checked token overrides in a theme library; Settings › Appearance picks and edits them | Accepted |
| [0058](0058-crop-editing-of-sources.md) | Crop editing of sources: keep the scale, read the picture size from the capture node | Accepted |
| [0059](0059-scenes-lock-and-source-audio-in-the-studio.md) | Scenes, item lock and source volume in the studio | Accepted |
| [0060](0060-shortcuts-in-app-and-global.md) | Shortcuts bind registry commands to key chords, in the app or globally; Settings › Shortcuts edits them | Accepted |
| [0061](0061-studio-mode-in-the-desktop-app.md) | Studio mode in the desktop app | Accepted |
| [0062](0062-built-in-video-filters-and-properties-tabs.md) | Built-in video filters: one filter node behind a filter type trait, settings through parameter channels, and the Properties tabs | Accepted; amended or superseded in part by ADR-0217, ADR-0224 |
| [0063](0063-hold-the-program-while-its-scene-is-edited-in-preview.md) | Hold the program while its scene is edited in preview | Accepted |
| [0064](0064-transition-rail-with-the-pictures.md) | The Transition rail sits with the pictures | Accepted |
| [0065](0065-global-sources-and-safe-source-removal.md) | Global sources as a global scene per canvas, and safe source removal | Accepted |
| [0066](0066-virtual-camera.md) | Virtual camera on Windows: the program as a camera for meeting apps, off by default | Accepted |
| [0069](0069-rbs-menu-and-command-search.md) | The RBS menu: an app menu with command search, and the menu bar only on macOS | Accepted |
| [0070](0070-virtual-camera-per-user-source-class.md) | Virtual camera on Windows: a per-user source class instead of camera properties | Accepted |
| [0071](0071-merged-title-bar-on-windows.md) | The toolbar row is the title bar on Windows, and the row leaves no gaps | Accepted |
| [0072](0072-theme-colour-rules-warn.md) | Theme colour rules warn instead of refusing; every editor change shows at once | Accepted |
| [0073](0073-pictures-area-and-studio-mode-switch.md) | The Pictures area, a resizable rail and Studio mode as one switch | Accepted; amended or superseded in part by ADR-0172 |
| [0074](0074-still-image-and-colour-sources.md) | Still sources: an image file and a solid colour or gradient, drawn once and costing nothing per frame | Accepted |
| [0075](0075-looks-and-library-panel.md) | Looks and the Library panel: presets of style and filters, and generated sample pictures | Accepted |
| [0076](0076-component-standards-and-panel-spacing.md) | Component standards, collapsible panel sections and a spacing floor | Accepted |
| [0077](0077-source-health-retarget-and-settings-window.md) | Source health, re-picking a source's target, and the Source settings window | Accepted |
| [0078](0078-saved-section-state-and-shared-section-components.md) | Saved section state and shared section components in every panel | Accepted |
| [0080](0080-hide-sources-in-the-mixer.md) | Hide sources in the Mixer | Accepted |
| [0081](0081-master-strip-in-the-mixer.md) | Master strip in the Mixer | Accepted |
| [0082](0082-audio-filter-chains-on-sources.md) | Audio filter chains on sources | Accepted |
| [0083](0083-mixer-orientation-chosen-by-the-user.md) | The Mixer orientation is chosen by the user, not only by the panel shape | Accepted |
| [0084](0084-source-transform-commands-and-source-context-menu.md) | Source transform commands (flip, rotate, fit, align) and a categorized source context menu | Accepted |
| [0085](0085-more-containers-codecs-and-advanced-encoder-settings.md) | More containers and codecs, and advanced video and audio encoder settings | Accepted |
| [0086](0086-recording-sources-separately-iso.md) | Record sources separately (ISO recording) next to the master recording | Accepted |
| [0087](0087-output-cost-estimate-and-hardware-limits.md) | Show the cost of outputs before they start, and the limits of this hardware | Accepted |
| [0088](0088-replay-buffer-and-retroactive-recording.md) | Replay buffer: keep the last minutes in memory, save a clip, or turn the buffer into a recording | Accepted |
| [0089](0089-recording-markers-and-editor-project-export.md) | Recording markers and an editor project (FCPXML) written from the recording manifest | Accepted |
| [0090](0090-recording-protection-disk-lag-and-adaptive-bitrate.md) | Recording protection: early warnings for disk and encoder trouble, ordered load shedding, and adaptive bitrate | Accepted |
| [0091](0091-per-scene-audio-levels.md) | Per-scene audio levels: a scene can remember its own volumes and mutes | Accepted |
| [0092](0092-loudness-metering-and-leveling.md) | Loudness: BS.1770 metering first, then a slow leveler, and gain advice for editing | Accepted; decisions 5 and 6 changed by ADR-0271 |
| [0093](0093-vertical-second-canvas-from-the-same-sources.md) | A vertical (9:16) second canvas running at the same time as the main one | Accepted |
| [0094](0094-ui-interaction-patterns-and-tabler-icon-set.md) | UI interaction patterns (info hints, feature sections, one menu system) and the Tabler icon set | Accepted |
| [0095](0095-audio-ducker-and-key-tap.md) | Audio ducker and the pre-fader key tap | Accepted |
| [0096](0096-capture-audio-companions-and-camera-microphone.md) | "Capture audio too" companions and the camera's own microphone | Accepted; amended or superseded in part by ADR-0186 |
| [0097](0097-audio-monitoring-and-buses.md) | Audio monitoring and buses | Accepted |
| [0098](0098-transition-keeps-the-preview-scene.md) | Transition keeps the preview scene; swapping is a setting, off by default | Accepted |
| [0099](0099-studio-in-its-own-process.md) | Keep the window when the studio fails, inside one process | Accepted |
| [0100](0100-configurable-glide-duration-and-easing.md) | Configurable glide duration and easing | Accepted |
| [0101](0101-mixer-columns-panes-and-pinned-master.md) | Mixer columns use fixed strips, side-by-side clusters and horizontal scroll | Accepted |
| [0102](0102-output-size-distinct-from-canvas.md) | Output size distinct from the canvas | Accepted |
| [0103](0103-source-region.md) | A source may store a capture region distinct from the item crop | Accepted |
| [0104](0104-display-chrome-insets.md) | Display chrome insets hide the taskbar or Dock via the source region | Accepted |
| [0105](0105-timed-show.md) | Timed show draws a hidden item for a deadline without undo | Accepted |
| [0106](0106-picture-and-sound-on-one-source.md) | A source that has both picture and sound is a picture node and a sound node fed by one producer | Accepted |
| [0107](0107-temporal-sources-sleep-when-hidden.md) | Temporal sources sleep unless a shown scene draws them | Accepted |
| [0108](0108-media-file-source.md) | A local media-file source for video and animated pictures | Accepted |
| [0109](0109-browser-source.md) | A browser source is CEF in a helper process, one process per Active source | Accepted; amended or superseded in part by ADR-0145, ADR-0157 |
| [0110](0110-canvas-layout-space.md) | Canvas layout space | Accepted |
| [0111](0111-vertical-outputs-start-with-the-main-ones.md) | Vertical outputs start and stop with the main ones, and each output shows its own state | Accepted |
| [0112](0112-calm-look-and-roomy-density.md) | The Calm look for the built-in themes and a roomy density | Accepted |
| [0113](0113-experience-level-and-first-run.md) | An experience level and the first-run choice | Accepted |
| [0114](0114-screen-grammar.md) | One screen grammar: row, list row, section marks, held edits, one home | Accepted |
| [0115](0115-ui-stop-rule-for-agents.md) | A stop rule for UI changes by AI agents, with counted checks and an exceptions register | Accepted |
| [0116](0116-audio-only-recording.md) | Audio recording, an output that writes the mix without a picture | Closed: shipped as WAV and FLAC recording formats instead |
| [0117](0117-still-sources-as-images.md) | Record still sources separately as images, not video | Accepted |
| [0118](0118-tint-buttons.md) | Tint buttons | Accepted |
| [0119](0119-where-separate-files-are-encoded.md) | Where and how separate files are encoded (smart mode and rehearsal) | Accepted |
| [0120](0120-theme-effects.md) | Theme effects: depth and effects chosen with the theme | Accepted (amended in part by ADR-0225) |
| [0122](0122-bold-theme-effects.md) | Bold theme effects: Glow, Glass and a deeper Tactile | Accepted |
| [0123](0123-remove-the-high-contrast-theme.md) | Remove the built-in high-contrast theme; Dark and Light are the built-in themes | Accepted |
| [0124](0124-pause-recording-and-hold-stream.md) | Pause a recording, hold a stream | Accepted |
| [0125](0125-projector-windows.md) | Projector windows | Accepted |
| [0126](0126-measured-sync-offset-and-device-memory.md) | Measure a source's sync offset with a clap, and remember it with the device | Accepted |
| [0127](0127-multistreaming-to-several-destinations.md) | Multistreaming: one stream to several destinations, one shared encoder, each destination isolated | Accepted |
| [0128](0128-scene-transitions.md) | Scene transitions: Cut, Fade, Move, Swipe and Slide, and later Stinger | Accepted; amended or superseded in part by ADR-0217 |
| [0129](0129-text-source.md) | A text source drawn on the CPU once per change, through a text rendering port, updated in place | Accepted |
| [0130](0130-voice-filters-noise-suppression-compressor-limiter-eq.md) | Voice filters: noise suppression, compressor, limiter and equaliser, with filter latency | Accepted; amended or superseded in part by ADR-0155 |
| [0131](0131-import-obs-scene-collections-and-profiles.md) | Import OBS scene collections, profiles and settings | Accepted; amended or superseded in part by ADR-0188 |
| [0132](0132-browser-engine-css-interaction.md) | The browser source runs CEF fetched on first use, with custom CSS, reload, interaction and an opt-in sign-in | Accepted; amended or superseded in part by ADR-0145, ADR-0157 |
| [0133](0133-duplicate-reset-and-paste-source-attributes.md) | Duplicate sources, reset them, and paste chosen attributes onto other sources | Accepted |
| [0134](0134-ai-tools-settings-page.md) | Start AI tools from Settings and hand the user a ready connection line | Accepted |
| [0135](0135-transitions-t-bar-scene-override-rehearse.md) | Transitions phase 3: T-bar, a transition into a scene, and Rehearse | Accepted |
| [0136](0136-no-halo-in-the-frame-bar.md) | No halo in the frame bar, so Glow keeps its height | Accepted |
| [0137](0137-rbs-drawn-context-menus-and-lists.md) | Context menus and drop-down lists are drawn by RBS; the macOS menu bar stays native | Accepted |
| [0138](0138-split-the-generated-ui-crate.md) | Split the generated UI code into a base crate and one crate per window group | Accepted; amended or superseded in part by ADR-0240 and ADR-0241 |
| [0139](0139-remote-guests-rbs-to-rbs-over-webrtc.md) | Remote guests: one RBS shares its program to another over peer-to-peer WebRTC, paired by two codes, with no server of ours | Accepted; amended or superseded in part by ADR-0203, ADR-0205, ADR-0206 |
| [0140](0140-stinger-transition.md) | Stinger transition: a media file played over the program change, cut point found from its alpha | Accepted |
| [0141](0141-os-permissions-page-and-just-in-time-requests.md) | OS permissions: ask when used, show them in Settings, explain a blocked source | Accepted |
| [0142](0142-companion-sound-leaves-the-scene-with-its-picture.md) | A companion sound leaves a scene with its picture | Accepted |
| [0143](0143-performance-rules-for-every-change.md) | Performance rules for every change | Accepted |
| [0144](0144-code-quality-rules-and-their-enforcement.md) | Code quality rules and how they are enforced | Accepted |
| [0145](0145-add-ons-one-place-to-download-and-install.md) | Add-ons: one place to download, verify and install what RBS does not ship | Accepted |
| [0146](0146-picture-identity-lets-encoders-reuse-an-unchanged-input.md) | Picture identity on video frames, so encoders reuse an unchanged input instead of copying it | Accepted |
| [0147](0147-native-encoder-input.md) | Native encoder input chosen by capability (exit the ADR-0038 readback per encoder) | Accepted |
| [0148](0148-streaming-follows-its-destinations.md) | Streaming follows its destinations: every destination can be removed, and Go live shows only while one is on | Accepted |
| [0149](0149-browser-page-automation-zoom-and-background-pages.md) | Browser page automation, zoom, background pages and load-error retry | Accepted |
| [0150](0150-scrolling-layers-in-the-compositor.md) | Scrolling is a layer motion evaluated by the compositor node, for every source | Accepted |
| [0151](0151-leaving-studio-mode-keeps-the-program-as-it-was.md) | Leaving studio mode keeps the program as it was on air | Accepted |
| [0152](0152-source-activity-when-a-source-runs-and-what-it-does-on-return.md) | Source activity: one rule for when a source runs and what it does when it returns | Accepted |
| [0153](0153-a-transition-of-its-own-outside-studio-mode.md) | A transition of its own outside studio mode | Accepted |
| [0154](0154-wake-the-control-thread-on-bypass.md) | Wake the control thread when a node is bypassed | Accepted |
| [0155](0155-one-noise-state-until-each-channel-is-selected.md) | One noise-suppression state until each channel is selected | Accepted |
| [0156](0156-ask-before-quitting-while-recording-and-stop-off-the-ui-thread.md) | Ask before quitting while recording, and stop the studio off the UI thread | Accepted; amended or superseded in part by ADR-0269 |
| [0157](0157-browser-gpu-pages-sync-on-a-shared-fence.md) | Browser pages on the GPU sync on a shared fence; the helper never waits on the CPU | Accepted |
| [0158](0158-diagnostics-log.md) | A diagnostics log with levels, written to a rotating file off the calling thread | Accepted |
| [0159](0159-studio-host-in-its-own-crate.md) | The studio host in its own toolkit-free crate, then split by concern | Accepted |
| [0160](0160-one-platform-adapter-list.md) | One platform adapter list in `rbs-platform`, shared by the composition roots | Accepted |
| [0161](0161-preview-layer-keeps-a-frame-whose-present-failed.md) | The Windows preview layer keeps a frame whose present failed and presents it again | Accepted |
| [0162](0162-extension-ready-registries-and-plugin-order.md) | Extension-ready registries, and the order the plugin tiers arrive in | Accepted |
| [0163](0163-one-command-path-for-the-window-and-the-api.md) | One command path for the window and the control API | Accepted |
| [0164](0164-protocol-minor-for-the-window-commands-left.md) | One protocol minor for the window commands that are left | Accepted |
| [0165](0165-show-mouse-and-keyboard-input.md) | Show mouse and keyboard input on the picture | Accepted; amended or superseded in part by ADR-0266 |
| [0166](0166-item-set-rotation.md) | `item.set_rotation`, a free angle for an item | Accepted |
| [0167](0167-browser-gpu-pages-on-macos.md) | Browser pages on macOS paint into studio-owned IOSurfaces | Accepted |
| [0168](0168-the-last-pending-window-commands.md) | The last fifteen Pending window commands | Accepted |
| [0169](0169-audio-branch-rests-while-nothing-reads-it.md) | The audio branch rests while nothing reads it | Accepted |
| [0170](0170-multi-track-recording-and-six-buses.md) | Multi-track recording and six buses | Accepted |
| [0171](0171-image-slide-show-source.md) | Image slide show source | Accepted |
| [0172](0172-panels-menu-toggles-and-panels-reopen-where-they-were.md) | The Panels menu toggles, and a closed panel reopens where it was | Accepted |
| [0173](0173-companion-sound-nested-under-its-picture.md) | A companion sound is shown under its picture in the Sources list | Accepted |
| [0174](0174-sdr-video-is-display-referred.md) | SDR video is display-referred | Accepted |
| [0175](0175-camera-colour-space-and-range-choice.md) | A camera's colour space and range can be chosen | Accepted |
| [0176](0176-camera-region-preview-from-the-running-source.md) | A camera's Region preview is one frame of the running source | Accepted |
| [0177](0177-a-scrolling-fill-moves-its-whole-shape.md) | A scrolling fill moves its whole shape | Accepted |
| [0178](0178-a-source-region-keeps-the-item-in-place.md) | Applying a source region keeps the item in place | Accepted |
| [0179](0179-camera-background-removal.md) | Camera background removal: key and reference-frame options first, a person-segmentation port later | Accepted; amended or superseded in part by ADR-0199 |
| [0180](0180-the-toolbar-row-is-the-title-bar-on-macos.md) | The toolbar row is the title bar on macOS too, as on Windows | Accepted |
| [0181](0181-one-rbs-at-a-time.md) | One RBS at a time, on every system | Accepted |
| [0182](0182-source-groups.md) | Sources can be grouped, and a group moves, resizes and hides as one | Accepted; amended or superseded in part by ADR-0186, ADR-0184, ADR-0194, ADR-0272 |
| [0183](0183-background-removal-picture-and-mask-in-step.md) | Background removal draws each picture with its own mask (Exact), the newest picture stays an option (Fast) | Accepted |
| [0184](0184-group-properties-batch-to-members.md) | Group Properties target the group and batch to its members | Accepted; amended or superseded in part by ADR-0185, ADR-0272 |
| [0185](0185-scroll-a-group-as-one-picture.md) | Scroll a group as one picture | Accepted; amended or superseded in part by ADR-0188, ADR-0187, ADR-0193 |
| [0186](0186-do-not-regroup-grouped-items.md) | Do not regroup items already in a group | Accepted |
| [0187](0187-version-group-scroll-settings.md) | Version group Scroll settings for run identity | Accepted |
| [0188](0188-defer-new-nested-scenes.md) | Scenes cannot contain scenes | Accepted |
| [0189](0189-address-source-placements.md) | Address source placements independently | Accepted |
| [0190](0190-prepare-group-resources-on-executors.md) | Prepare group resources on their owning executor | Superseded by ADR-0193 |
| [0191](0191-incremental-node-release-for-quiesce.md) | Bounded control-thread service and quiesce | Superseded by ADR-0193 |
| [0192](0192-transactional-group-show.md) | Transactional group Show | Superseded by ADR-0193 |
| [0193](0193-simple-group-show-and-scroll-resources.md) | Simple group Show and group Scroll resources | Accepted |
| [0194](0194-member-row-selects-the-member.md) | A member row in the Sources list selects that member | Accepted |
| [0195](0195-inactive-scenes-and-list-filters.md) | Inactive scenes and filters for the Scenes and Sources lists | Accepted |
| [0196](0196-load-control-api-schemas-in-parts.md) | Load control API schemas in parts | Accepted; amended by ADR-0268 |
| [0197](0197-panel-drag-feedback-and-full-height-side-areas.md) | Panel drag feedback and full-height side areas | Accepted |
| [0198](0198-stream-deck-plugin.md) | Stream Deck plugin as a Control API client in `integrations/stream-deck/` | Accepted |
| [0199](0199-background-removal-keeps-the-camera-until-its-first-mask.md) | Background removal keeps the camera until its first mask, then cross-fades | Accepted |
| [0200](0200-automation-rules-and-scene-switcher.md) | Automation rules and the automatic scene switcher | Accepted |
| [0201](0201-guest-share-of-several-scenes.md) | A guest share of several scenes | Accepted |
| [0202](0202-pointer-zoom-filter.md) | Pointer zoom, a filter that zooms in and follows the pointer | Accepted |
| [0203](0203-short-guest-pairing-codes.md) | Short guest pairing codes | Accepted |
| [0204](0204-one-visible-area-for-region-and-crop.md) | One visible area for the source region and the item crop | Accepted |
| [0205](0205-guest-share-follows-the-canvas.md) | A guest share follows its canvas, up to 4K | Accepted |
| [0206](0206-guest-return-feed.md) | A return feed to the guest: the host's sound without the guest's own, and optionally a picture | Accepted |
| [0207](0207-echo-cancellation-for-the-guest-return.md) | Echo cancellation on the guest's microphone | Accepted |
| [0208](0208-fixed-rules-for-guest-sessions.md) | Fixed rules for guest sessions (who mixes, who sees what, who hears whom) | Accepted |
| [0209](0209-guest-feature-flag.md) | The guest feature is off unless it is turned on | Accepted; superseded in part by ADR-0245 |
| [0210](0210-crop-a-display-to-a-window.md) | Crop a display to the area of a window | Accepted |
| [0211](0211-b-frames-in-hardware-encoder-sessions.md) | B-frames in hardware encoder sessions (NVENC first) | Accepted |
| [0212](0212-application-source.md) | An Application source on macOS, and windows on other Spaces in the window list | Accepted |
| [0213](0213-source-settings-schemas-and-one-source-for-option-lists.md) | Source settings schemas, and one source for option lists | Accepted |
| [0214](0214-gradient-item-border.md) | Gradient item border | Accepted |
| [0215](0215-message-ids-for-text-from-the-host.md) | Message ids for text from the host | Accepted |
| [0216](0216-preview-retire-on-the-frame-thread.md) | Preview frames retired on the frame thread's hop | Accepted |
| [0217](0217-gpu-memory-from-need-and-a-never-waiting-readback-lock.md) | GPU memory sized from need, and a never-waiting lock on the shared readback | Accepted |
| [0218](0218-media-source-probe-decoder-and-kept-animation-frames.md) | Media source: the probe's decoder kept for the first run, and kept animation frames | Accepted |
| [0219](0219-per-codec-b-frame-capability.md) | B-frame capability per codec | Accepted |
| [0220](0220-matched-rate-copy-mode-in-the-audio-resampler.md) | Copy instead of resampling when an audio device runs at the graph rate | Accepted |
| [0221](0221-source-type-registry-and-type-ids-in-the-control-api.md) | Source type registry, type ids in the control API, and transitions that survive a missing kind | Accepted |
| [0222](0222-platform-shell-adapters.md) | Platform shell adapters, so `rbs-app` has no unsafe code | Accepted |
| [0223](0223-the-picture-rests-while-no-window-shows-it.md) | The picture rests while no window shows it | Accepted |
| [0224](0224-three-filter-passes-and-a-half-size-blur.md) | Three filter passes and a half-size blur | Accepted; superseded in part by ADR-0256 |
| [0225](0225-tinted-default-look.md) | The tinted default look | Accepted |
| [0226](0226-small-view-touches.md) | Small view touches: projector window sizes, preview view guides and a clearer status bar | Accepted |
| [0227](0227-sample-scenes-and-profiles-in-the-package.md) | Sample scene collections and output profiles in the package | Accepted |
| [0228](0228-preview-zoom.md) | Preview zoom | Accepted |
| [0229](0229-ndi-source-through-a-runtime-loaded-helper-process.md) | NDI source, received through a helper process that loads the user's NDI runtime | Accepted |
| [0230](0230-second-copy-with-separate-settings.md) | A second copy of RBS with its own settings folder | Accepted |
| [0231](0231-sound-level-rules-listen-to-sources-that-are-off-air.md) | Sound-level rules listen to sources that are off air | Accepted |
| [0232](0232-smart-alignment-guides.md) | Smart alignment guides while dragging in the preview | Accepted |
| [0233](0233-guest-call-experience.md) | Guest call experience: a two-way call by default, a call window, a camera share without a scene | Accepted |
| [0234](0234-remembered-guest-pairings.md) | Remembered guest pairings: reconnect without codes or a check | Accepted |
| [0235](0235-copy-access-tokens-from-the-credential-store.md) | Keep access tokens in the credential store so they can be copied again | Accepted |
| [0236](0236-voice-check-measures-a-microphone-and-suggests-its-filters.md) | Voice check measures a microphone and suggests its filters | Accepted |
| [0237](0237-problems-while-recording-shown-on-the-program-panel.md) | Problems while recording or streaming are named by cause and shown on the Program panel | Accepted |
| [0238](0238-a-generated-stinger-animation-in-the-samples.md) | A generated Stinger animation in the samples | Accepted |
| [0239](0239-new-ui-is-checked-by-the-owner-after-merge.md) | New windows and cards are checked by the owner after merge; changes to existing UI are still approved before | Accepted |
| [0240](0240-build-the-main-window-crate-after-the-settings-crate-on-linux.md) | Build the main window crate after the settings crate on Linux | Accepted; superseded in part by ADR-0241 and ADR-0258 |
| [0241](0241-keep-inlined-slint-components-small.md) | Keep inlined Slint components small instead of splitting window crates further | Accepted; superseded in part by ADR-0258 |
| [0242](0242-zoom-is-a-control-of-the-visible-area.md) | Zoom is a control of the Visible area | Accepted |
| [0243](0243-guest-connection-robustness.md) | Guest connection robustness: an optional relay, the guest thread class, an automatic delay, faster clock recovery | Accepted |
| [0244](0244-guest-picture-limit-and-connection-line.md) | The host sets a guest's picture limit, the guest says what it sends, and both sides show a connection line | Accepted |
| [0245](0245-download-builds-compile-the-guest-feature-off.md) | Download builds compile the guest feature off | Accepted |
| [0246](0246-device-sends-with-mix-minus.md) | Device sends: play a bus, minus chosen sources, on a playback device | Accepted; superseded in part by ADR-0248 |
| [0247](0247-record-the-cursor-as-a-separate-track.md) | Record the cursor as a separate track | Accepted; superseded in part by ADR-0259 |
| [0248](0248-virtual-cable-sides-pair-on-windows.md) | Both sides of a virtual cable pair on Windows | Accepted |
| [0249](0249-hide-the-cursor-while-the-cursor-track-is-on.md) | Hide the cursor while the cursor track is on | Accepted |
| [0251](0251-scenes-panel-grid-view.md) | Scenes panel grid view with scene thumbnails | Accepted |
| [0252](0252-timed-show-and-eye-motion.md) | Timed show and the eye with enter and exit motion | Accepted; superseded in part by ADR-0261, ADR-0272 |
| [0250](0250-stream-delay-with-safe-cut.md) | Stream delay with a safe cut | Accepted; amended in part by ADR-0270 |
| [0254](0254-status-bar-items-from-one-registry.md) | Status bar items come from one registry, in priority order, with timeouts and a "+N" popover | Accepted |
| [0255](0255-keep-only-the-two-videos-after-the-cursor-layer.md) | Keep only the two videos after the cursor layer is made, in a folder of their own | Accepted |
| [0256](0256-blur-decodes-once-and-works-at-quarter-size-for-large-radii.md) | Blur decodes its input once and works at quarter size for a large radius | Accepted |
| [0257](0257-area-mean-for-non-integer-output-downscale.md) | Area mean for a non-integer output downscale | Accepted |
| [0258](0258-build-the-ui-crates-in-order-on-macos-ci.md) | Build the UI crates in order on macOS CI | Accepted |
| [0259](0259-write-every-frame-of-the-cursor-layer.md) | Write every frame of the cursor layer | Accepted |
| [0260](0260-removing-a-scene-deletes-the-sources-it-leaves-placed-nowhere.md) | Removing a scene deletes the sources it leaves placed nowhere | Accepted |
| [0261](0261-show-and-hide-apart-from-timed-show.md) | Show and hide apart from Timed show | Accepted |
| [0262](0262-system-info-in-the-control-api.md) | `system.info`, a short description of this computer in the control API | Accepted |
| [0263](0263-keep-the-computer-awake-while-an-output-runs.md) | Keep the computer awake while an output runs | Accepted |
| [0264](0264-a-replugged-camera-comes-back-by-an-arrival-event.md) | A replugged camera comes back by an arrival event | Accepted |
| [0265](0265-camera-frames-are-chosen-by-timestamp-on-the-render-tick.md) | Camera frames are chosen by timestamp on the render tick | Accepted |
| [0266](0266-pressed-shortcuts-are-a-text-source-kind.md) | Pressed shortcuts are a kind of the text source | Accepted |
| [0268](0268-edit-apply-runs-api-requests-as-one-undo-step.md) | `edit.apply` runs existing edit requests as one undo step | Accepted |
| [0269](0269-quit-does-not-ask-about-a-recording-that-is-stopping.md) | Quit does not ask about a recording that is already stopping | Accepted |
| [0270](0270-stream-delay-joins-keep-sound-on-the-picture.md) | Stream delay joins keep sound on the picture | Accepted |
| [0271](0271-the-leveler-carries-its-own-target-and-a-limiter-guards-its-peaks.md) | The leveler carries its own target, and a Limiter after it guards its peaks | Accepted |
| [0272](0272-group-opacity-rotation-and-show-motion.md) | Groups get opacity, rotation and their own Show and hide motion | Accepted |
| [0273](0273-ui-languages-load-po-files-at-run-time.md) | UI languages load `.po` files at run time, with English built in and more from Add-ons | Accepted |
| [0274](0274-item-background-in-box-space.md) | Item background drawn in box space, replacing the text background | Accepted |
| [0275](0275-srt-input-source.md) | SRT input source, received in-process through a network ingest port | Accepted |
| [0276](0276-live-decode-keeps-going-after-a-decode-error.md) | Live decode keeps going after a decode error when the sender cannot send a keyframe | Accepted |
| [0277](0277-audio-file-source.md) | Audio file source, a sound-only sibling of the media file source | Accepted |
| [0278](0278-browser-panels.md) | Browser panels show a user's web page, such as a live chat, in a dockable panel | Accepted |
| [0279](0279-floating-browser-panels-draw-their-page.md) | Floating browser panels draw their page, and a later change resizes the page in place | Accepted |
| [0280](0280-transparent-mov-files-and-alpha-in-placed-media-sources.md) | Transparent MOV files, and alpha kept in placed media sources | Accepted |
| [0281](0281-a-sound-source-shows-its-audio-filters-on-a-filters-tab.md) | A sound source shows its audio filters on a Filters tab | Proposed |
