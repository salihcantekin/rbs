# ADR-0247: Record the cursor as a separate track

- Status: Accepted (2026-12-14; independent review approved on round 5, owner approved with the confirmation of decision 2); decision 4 superseded by ADR-0249; keeping the cursor file after a made layer (re-render in decisions 9, 11 and 12) superseded by ADR-0255; the layer's sample layout and the click effect default in decision 9 superseded by ADR-0259
- Date: 2026-12-14
- Deciders: Salih (owner)
- Builds on: ADR-0165 (input port, picture mapping), ADR-0202 (pointer zoom), ADR-0086 and ADR-0119 (separate files), ADR-0117 (image tracks), ADR-0089 (recording manifest, editor project), ADR-0141 (OS permissions), ADR-0013 (zero cost when unused), ADR-0162 (extension-ready registries), ADR-0213 (`rbs-params`)
- Touches when built: `input-port.md` (an additive `current_cursor` call and two capabilities), `capture-port.md` (the mapping switch predicate gains one term; the host uses the existing `reconfigure(CaptureChange::Cursor)` during a take), `recording/files.md` and `recording.md` (the cursor file format, the cursor layer, manifest key and role, skips, pause mapping), `user-data.md` (an output profile section, a profile format bump), `control-api.md` (settings section, one method), the studio host (placement snapshot built from `flatten`, cursor override and its ADR-0055 panic recovery, writer thread, background render), `video-filters.md`, the filter type registry and `plugin-sdk.md` (an additive "moves pixels" property of a filter type, ADR-0162), `rbs-core` (`CodecId::Png`, additive), `rbs-mux-fmp4` (a `png ` sample entry in MOV), `rbs-project` (a `cursor-layer` role and lane), the ADR-0156 quit card (one variant), `xtask` crate classes and `overview.md` layers (two new crates, decision 8)

## Context

A user who edits tutorials in Camtasia asked for this (2026-12-14). Camtasia records the screen **without** the cursor and keeps the cursor as data: where it was, when it clicked, and which cursor image it showed. Its editor then redraws the cursor, so the editor can hide it (opacity), enlarge it, swap the pointer image or smooth its path, also across cuts. Editors such as DaVinci Resolve, Premiere Pro and Final Cut have no such feature: they need the cursor as a second video track with transparency. The user said a second track is enough to start with; path editing can come later.

### What RBS already has (checked on main `dc97e69`)

| Need | Exists today | Where |
| --- | --- | --- |
| Screen or window picture without the cursor | Yes. Display, window and application capture have **Show the cursor** (`CaptureRequest::cursor`); off asks the OS not to draw it (WGC `SetIsCursorCaptureEnabled`, ScreenCaptureKit `showsCursor`). | `rbs-capture-wgc`, `rbs-capture-sck` |
| That picture as its own file | Yes. A source marked for a separate video file is recorded beside `master.<ext>` from the source's **own picture, without its filters** by default (ADR-0119 decision 1); `IsoVideoStart::include_filters` takes the chain tail instead (not exposed in the app yet). The file has the source's picture size at the start, rounded up to even; `size: master` and `max_height` are later steps. At most 3 separate video files by default (`SEPARATE_VIDEO_LIMIT`, or the measured limit). | ADR-0086, `recording/files.md` |
| Pointer position with time | Yes, Windows and macOS: the last 64 samples (desktop coordinates, engine-clock time), read with `InputReader::pointer_at(t)` and `latest_pointer()`; no in-order iteration. At most 8 subscriptions per monitor (`MAX_SUBSCRIPTIONS`). | ADR-0165, `rbs-input` |
| Clicks and wheel with time | Yes: `ButtonDown`/`ButtonUp` (5 buttons) and `Wheel`, in a per-subscription ring. | `rbs-input::InputEvent` |
| Desktop point to source picture pixels | Yes, while the source's `MappingSwitch` is on: `PictureMapping` (origin, scale, picture size, cover, `frame_time`), published per frame and on frame-less ticks into the source entry's `MappingCell`. Both WGC and ScreenCaptureKit declare `capture.mapping` for displays and windows. The switch is computed by the host as "a pointer filter of this source is scheduled". | ADR-0165 decision 5, `rbs-capture/src/mapping.rs` |
| Times relative to the recording | Yes: the manifest's `t0`; markers already use `t_ns` from `t0`. Unknown manifest keys are ignored by readers. | ADR-0089, `rbs-manifest` |
| Editor project with extra lanes | Yes: FCPXML 1.9 and FCP7 XML from the manifest; roles `master`, `video`, `audio` (other roles are refused with `UnknownRole`). | `rbs-project` |
| **Cursor image (shape) and hot spot** | **No.** | gap |
| **Writing pointer data to disk** | **No.** | gap |
| **Alpha video encoder** | **No.** VideoToolbox can encode ProRes 4444 on Apple silicon; Windows has no OS encoder for an alpha codec; FFmpeg is the optional Linux adapter (ADR-0007). PNG writing exists (`png` crate, ADR-0117). | gap |

So a cursor-free picture already exists (Show the cursor off), in the master or in a separate file. Missing: the cursor as data, its images, and a transparent layer an editor can use.

### Platform facts

- **Windows**: `GetCursorInfo` gives the current `HCURSOR`, its position and whether it is shown (`CURSOR_SHOWING`); `GetIconInfo` gives colour bitmap, mask and hot spot. The handle changes when the shape changes. Monochrome cursors and colour cursors with XOR pixels invert what is under them, which straight alpha cannot show. Animated cursors (`IDC_APPSTARTING`, `.ani`) keep one handle across frames. The cursor's size follows DPI and the accessibility pointer size. No permission; the secure desktop and elevated windows are not seen (as for Raw Input).
- **macOS**: `NSCursor.currentSystem` (Swift; `currentSystemCursor` in Objective-C) returns the system-wide cursor image and hot spot. Deprecated since macOS 15; the SDK says it will return nil in a future macOS. The owner's spike on macOS 26.7.1 showed it works and follows shape changes (Review). There is no handle, and no public system-wide "cursor hidden" query. Mouse events need Input Monitoring on macOS 26 (ADR-0165).
- **Linux**: out, as in ADR-0165.
- **Editors and transparency**: Resolve keeps alpha from ProRes 4444, DNxHR 444, uncompressed video and image sequences; Premiere and Final Cut read ProRes 4444 with alpha; all three import PNG image sequences with alpha.

### Options

- **(a) Cursor data file** beside the separate screen file: positions, clicks, shapes, and one PNG per shape. Cheap and exact, keeps every look choice for later, but an editor cannot open it directly.
- **(b) Cursor video with alpha, recorded live.** The look is fixed at record time (what the user wants to change later), it adds a GPU pass and an encoder to the recording (hot path, P15), and Windows has no alpha encoder.
- **(c) (a) live, plus a transparent layer rendered offline from it** with the style the user picks, placed on its own lane in the editor project. Nothing new on the live hot path; the look can be re-rendered.

## Decision (proposed)

1. **v1 is option (c): the data file and the rendered cursor layer together** (owner, 2026-12-14). v1 records the cursor file (decisions 2 to 7) and ships *Render cursor layer* with its editor lane (decision 9). The layer for an edited timeline (decision 10) and a cursor drawn live by RBS into the master are later steps with their own decisions.

2. **One switch in Settings, aligned with the master recording** (owner, 2026-12-14: no extra encoder). Settings › Recording gains a card **Cursor as a separate track** (output profile section `recording.cursor`: `enabled`, default off; `render_at_stop`, default on; the layer `style`, decision 9; profile format bump, `bump-format` skill). **Turning it on asks for confirmation** (owner, 2026-12-14), in a confirm dialog with *Turn on* and *Cancel*: during a recording the cursor is not drawn into the picture, and not into anything else that shows the same screen (stream, virtual camera, projector); its movements, clicks and shape are saved; after the recording a separate cursor layer is made for the editor. The switch changes only on *Turn on*; turning it off needs no confirmation. The same request through the control API needs no dialog (the API caller is the confirmation). One cursor track per recording of the **main canvas**; the vertical canvas's recording has none in v1. No separate video file is needed: the cursor-free picture is the master itself.

3. **Coordinates are master pixels, through the item's place in the scene.** The cursor file's positions are in the pixels of the master file (the recording's output size, ADR-0102). The host, on the control thread, publishes a **placement snapshot** whenever the main canvas's program scene, an item's layout or visibility, a source's visible area or the output size changes. It is built from the **same `flatten` output the compositor gets** (layer rectangles, crop insets through `VisibleArea`, rotation, flips, shape masks, opacity, order), never from a second copy of the layout math (the ADR-0204 lesson), plus the canvas-to-output scale: for each layer whose source's adapter declares `capture.mapping` for its target kind (never a list of type ids, P3 and P16), the transform from that source's picture pixels to canvas pixels, and the layers above it. A property test checks that a point mapped by the snapshot lands on the pixel the compositor draws for it, for scaled, cropped, rotated, flipped and masked items. The writer reads the snapshot under an `RwLock` (a cold thread; no new dependency). For a desktop point it takes the topmost such item whose source mapping contains the point and is not covered there, and maps source picture → canvas → output. `v` is false when: no layer shows the point; the point is outside the layer's shape mask (a circle crop, ADR-0053, counts as cover outside the circle); a higher layer covers it, tested in that layer's own rotated space and inside its mask (a camera over the screen hides the cursor, as it hides the OS cursor); layers with opacity 0 are skipped, as `flatten` skips them; a transition, glide or layout animation of the main canvas is running (from its start to its end); the item's source has an enabled filter that moves pixels (pointer zoom, ADR-0202; read from a declared property of the filter type, added if missing, never a match on type ids); or the mapping is stale (decision 6). With pointer zoom (or another pixel-moving filter) on the screen source, the cursor is therefore not drawn for the whole time the filter is enabled; v1 accepts that, and the Settings card says so in one line when the main canvas's program scene has such a filter. The "moves pixels" property is an additive field of the filter type record (ADR-0162; plugins declaring filter types set it too). A separate-file mode (positions in a source's own file) is a later step.

4. **The cursor is hidden only while recording, and the user's setting is never changed** (owner, 2026-12-14). While the feature is on and a main-canvas recording runs, the host turns the OS cursor off in every capture session whose source has *Show the cursor* on and whose adapter declares `capture.cursor`, with the existing `reconfigure(CaptureChange::Cursor(false))`; at stop, and when the feature is turned off, it calls `reconfigure(CaptureChange::Cursor(<the source's own setting>))`. The source's saved *Show the cursor* is never written, so turning the feature off, a crash or a quit leaves every source exactly as the user set it; a session opened during the take (a source added or retargeted) starts with the cursor off while the take runs. The capture session is shared, so during the take **every output of the canvas loses the cursor**: preview and program, a parallel stream, the replay buffer, the virtual camera, projectors (a Meet share) and separate files (owner decision, 2026-12-14: hide anyway). When a stream, the virtual camera or a projector is live at record start, a one-line notice says the cursor is hidden for them too until the recording stops; the confirmation of decision 2 says the same. **A panic that ends a take** (ADR-0055 recovery) restores each session's cursor from the source's saved setting in the same recovery path; a crash of the whole process is already safe, because the setting is never written. An adapter whose `reconfigure` answers `Unsupported` keeps drawing its cursor; the take goes on and the cursor track notes it in the log once. When the input monitor cannot start (Input Monitoring denied or not yet asked on macOS, or `Unsupported`), the take is recorded with no cursor track, its cursor is **not** hidden, and the manifest lists `[[skipped]] role = "cursor"` with `reason = "input_permission"` or `"input_unsupported"`. Turning the card on asks for Input Monitoring just in time, as adding a pointer filter does (ADR-0141, ADR-0165).

5. **The cursor file** (format specified in `recording/files.md`, golden-file tested). One file per recording, `<master stem>.cursor.jsonl` (JSON Lines, UTF-8), and a folder `<master stem>.cursors/` with one PNG per distinct shape (straight alpha, sRGB). Every `t` is an integer of nanoseconds from the manifest's `t0`; `x` and `y` are master pixels rounded to 0.01. Lines:
   - header (first line): `{"kind":"rbs-cursor","format":1,"canvas":"main","size":[w,h],"frame_duration":"num/den"}` (the master's size and rate);
   - `{"t":…,"x":…,"y":…,"v":true}`: a position, written on the 4 ms grid of decision 6 only when the position or `v` changed; `v` is false in the cases of decision 3;
   - `{"t":…,"down":"left","x":…,"y":…,"v":…}`, `{"t":…,"up":…}` and `{"t":…,"wheel":[dx,dy],"x":…,"y":…,"v":…}`; buttons `left`, `right`, `middle`, `back`, `forward`;
   - `{"t":…,"shape":"s3"}` when the shape changes, and once per new shape, before its first use, `{"shape_def":"s3","png":"s3.png","size":[w_pt,h_pt],"hot":[hx,hy],"scale":s,"name":"ibeam","invert":false}`: size and hot spot in the cursor's points, `scale` the PNG's pixels per point, `name` only for a standard cursor the OS names, `invert` true when the shape had inverting pixels (decision 7);
   - `{"t":…,"hidden":true|false}` only where the platform has `input.cursor_hidden` (Windows);
   - `{"t":…,"gap":n}` when the writer detected `n` lost pointer samples or events (decision 6).
   Reader rules: ignore unknown line kinds and unknown keys; refuse a header with a higher `format`; a click without `v` uses the last position line's `v`. The writer flushes at least once a second, so after a crash every complete line up to the last second is valid. Size: about 10 kB/s while the mouse moves, nothing while it is still; under 40 MB per hour of constant motion. The manifest lists the cursor file under the master with the key `cursor = "<name>"`; older readers ignore unknown keys (`rbs-manifest` test `unknown_keys_are_ignored`), so the manifest format does not change.

6. **How it runs (zero cost, cold thread).** Installed and standby cost nothing (P13): no subscription, no thread, no file. At record start, when the feature is on, the host (control thread) opens **one** input subscription for the recording (`POINTER | BUTTONS | WHEEL`), and the mapping switch of every capture source placed in the main canvas's program scene is turned on by the host's existing computation, whose predicate becomes "a pointer filter of this source is scheduled **or** the cursor track is recording and the source is scheduled" (`capture-port.md`); nothing else sets the switch. One **cursor writer thread** per recording wakes every 8 ms, drains the subscription's event ring, and samples the pointer with `InputReader::pointer_at(t)` for each 4 ms grid time since its last wake (no port change; the grid gives the 250 Hz thinning). 64 history samples cover an 8 ms wake up to 8000 Hz; if a wake is late enough that the oldest needed sample is gone, or the ring reports drops, it writes a `gap` line and counts it. It reads the placement snapshot and the `MappingCell` of the item it maps through (lock-free; readers never wait) and writes `v: false` while that mapping's `frame_time` is older than two render periods (the source node republishes the mapping on frame-less ticks while it is scheduled, so a stale mapping means the capture stopped). It reads the cursor shape through decision 7 and appends lines through a buffered writer. It never runs on the render thread, an audio callback or `Node::process`, adds no GPU work and no per-frame check, and reads only the real-time-safe structures that already exist. **Pauses** (ADR-0124): the writer keeps writing during a pause, on the same `t0` clock; the renderer maps each `t` to file time with the master's `start_offset_ns` and its `[[pauses]]` (paused spans are dropped), so the layer stays aligned after a pause (golden test with a pause). At stop the host drops the subscription, the switch term goes false, the thread flushes, writes its summary to the diagnostics log (lines, gaps, shapes; never per event) and exits.

   **Cost** (P15 numbers, measured on the RTX 4090 PC and the M4 Pro before the code is merged): the writer thread's CPU at 1000 Hz motion (target under 0.5% of one core), the macOS shape read rate and cost (decision 7), and the capture adapter's mapping work that the switch turns on (ADR-0165 measured the input side at up to 0.47% of a core at 129 reports/s on Windows and 6.1% of a core at 1000 moves/s on macOS for the tap; the mapping thread's 50 ms poll is measured with the writer).

7. **Cursor shape is an additive input-port call.** `InputBackend` gains `fn current_cursor(&self) -> Option<CursorShape>` with a default of `None`, so every adapter and the test backend keep compiling (semver minor of the port); `InputMonitor::current_cursor()` forwards it while running. `CursorShape { key: u64, size_pt: [f32; 2], hot_pt: [f32; 2], scale: f32, rgba: Vec<u8>, width: u32, height: u32, name: Option<&'static str>, invert: bool }` lives in `rbs-input` (plain types, no new dependency); `rgba` is straight sRGB. Capabilities: `input.cursor_shape` and `input.cursor_hidden`. It is a cold-path call, made only by the writer thread, and only after a move, click or wheel event, at most 30 times a second.
   - **Windows** (`rbs-input-win`): `key` is the `HCURSOR`; the image is read only when the handle changes. Inverting pixels become black with a one-pixel white outline and `invert: true`, so a renderer that can invert may; animated cursors record their first frame in v1; `scale` is the cursor's DPI scale (the accessibility pointer size is already in the bitmap). `input.cursor_hidden` from `CURSOR_SHOWING`.
   - **macOS** (`rbs-input-mac`): `NSCursor.currentSystem`. There is no handle, so `key` is a hash of the image's 2x bitmap, drawn and hashed only when the rate limit allows a read; a hit on a known key writes only a `shape` line. The image's largest representation can be 2x or 10x, so the PNG is drawn at 2x of the point size. If the call must run on the main thread, the writer asks the main run loop with the same rate limit and the cost is measured (decision 6). A nil answer reports `input.cursor_shape` absent and the track writes no shapes (the layer then draws a standard arrow). No `input.cursor_hidden` on macOS.

8. **Crates and layering** (a layering change, part of this ADR's review). The cursor file's types and its line reader and writer are a new small crate **`rbs-cursor`** (depends on `rbs-core` and a JSON crate; no engine, port, adapter or UI crate), so the host, the renderer, tests and outside tools share one definition of the open format. The renderer is a new crate **`rbs-cursor-render`** (depends on `rbs-core`, `rbs-manifest`, `rbs-cursor`, the `rbs-mux` port and `png`), used only by composition roots, like `rbs-project`. Both get their own class in `xtask` with exactly these allowed dependencies, and rows in `overview.md`. The writer thread lives in the studio host, which already wires the input monitor and the mapping cells.

9. **Render cursor layer (v1).** At stop (`render_at_stop`, on by default, owner 2026-12-14) and on demand (*Re-render cursor layer* with another style), a worker thread reads the cursor file after the media is closed and renders a transparent layer the size of the master at its frame rate (or a lower rate the user picks). The render runs at background priority, off the media partitions, and pauses while any recording, stream or replay buffer is live, resuming when they stop. A toast says when it starts and when it is done (with *Show in folder*); progress shows in the status bar. The render time of a one-hour layer at 1080p60 and 4K60 is measured on both machines before the feature is announced. **Owed renders** are found, not stored: a recording among the recent recordings whose manifest has a cursor file and no `cursor-layer` entry. **Quitting while it renders** (owner, 2026-12-14): the ADR-0156 quit card gains a variant "The cursor layer is still being made (n %). Wait / Quit anyway"; *Wait* keeps RBS open and quits when the render ends, *Quit anyway* stops it, deletes the partial file, and the next start offers to make it again (an owed render, found as above; the cursor file is complete, so nothing is lost). An OS shutdown cannot be blocked; the same next-start offer covers it. Style, as an `rbs-params` schema: cursor size (scaled around the hot spot, not by scaling the layer in the editor, which would also move the path), opacity (0 hides the cursor), path smoothing, hide when still for N seconds, click effect (rings like the Click rings filter), and shape: the recorded shapes, a standard arrow, or one chosen image for every shape. Format:
   - **v1, both platforms: one MOV file whose frames are PNG images** (`<master stem>.cursor.mov`; QuickTime `png ` sample entry, 32-bit depth, straight alpha). The owner refused a folder of thousands of PNG files (2026-12-14). The renderer encodes each frame with the `png` crate (as image tracks do, ADR-0117) and hands the packets to the existing MOV writer (`rbs-mux-fmp4`, `ContainerId::Mov`); no encoder adapter and no codec port change, because a PNG frame needs no encoder session. A new sample is written **only when the layer's picture changes** (position, shape, click effect or opacity state, which the renderer knows without comparing pixels); each sample lasts until the next one, as the MOV writer already takes a sample's duration from the next sample's time. A sample is capped at 1 s and then repeated, in case an editor mishandles long samples, so a still cursor stores one frame per second, not 60. The composition root hands the renderer the MOV `MuxerFactory` from the mux registry; the renderer writes the muxer's `MuxChunk`s to the file itself with `std::fs`, seeking back for the `Patch` chunks at `finish` (no transport port). Two additive changes: `CodecId::Png` in `rbs-core` (the enum is `#[non_exhaustive]`; its `as_str` and media-kind methods gain `png` and video in the same change; no encoder adapter declares `png`, so it never appears in `codec.video.encode` or a Settings codec list; `recording/files.md` says `Png` is valid only in MOV and only written by the cursor renderer) and the `png ` sample entry in the MOV writer (`stsd` with depth 32, no `colr` transfer change; MP4 and other containers refuse `Png` with their existing unsupported-codec error). Import test on the owner's SC-PC (Review): Resolve Studio 21.1.1 on Windows reads PNG-in-MOV with alpha ("Straight"), and a 50% transparent pixel blends exactly. The file RBS writes is fragmented MOV with variable sample durations; the same import test is repeated on the first file RBS writes, including a layer with long still stretches, in Resolve on Windows and macOS, Premiere and Final Cut, before the feature is announced (ADR-0089 decision 9).
   - **Later, if wanted**: ProRes 4444 through VideoToolbox on macOS (smaller for busy layers; needs an alpha input on the codec port). QuickTime Animation (`qtrle`) also passed the import test and is the fallback if an editor refuses PNG in MOV.
   The manifest gets a `[[files]]` entry `role = "cursor-layer"`, `of = "<master name>"`, `name` (the MOV), `frame_duration` and the frame count, written when the render finishes. `rbs-project` places it on the lane directly above the master in FCPXML and FCP7 XML (golden tests). A build whose `rbs-project` predates this refuses a manifest with that role (`UnknownRole`), which is acceptable because both ship in the same release. No format is announced until it was imported by hand in Resolve (Windows and macOS), Premiere and Final Cut, with the result recorded in `files.md` (ADR-0089 decision 9).

10. **Later: a layer for the edited timeline.** Cuts in the editor make the cursor jump. A later step reads the edited timeline exported from the editor (FCPXML or EDL), maps each clip back to its range of the recording, and renders one layer for the whole edit that glides across cuts. This gives path editing across cuts in any editor without building an editor into RBS.

11. **Control API.** `settings.get/set` carry the `recording.cursor` section (`add-setting` skill). `recording.render_cursor {recording, style?}` renders or re-renders a layer, with the naming and path rules of `project.export`. Protocol numbers are taken at merge (`cargo xtask next protocol`).

12. **UI.** A new card *Cursor as a separate track* on the Settings › Recording page (a new card for a new feature: merged without pre-approval and listed in `docs/ui/owner-checks.md`, ADR-0239), with the switch and its confirmation (decision 2), *Make the layer when recording stops*, the layer style, and *Re-render the last recording's layer*. The quit card's new text variant and the toasts use the `rbs_ui::text` catalogue.

## Consequences

- The cursor-free screen plus a cursor that can be changed afterwards becomes possible with existing parts plus one cold thread and an offline renderer. OBS cannot do this without plugins, and no plugin records the shape.
- No extra encoder: the master is the cursor-free picture. While the feature is on, every output of the canvas (stream, virtual camera, projector, replay) shows no cursor during a take; a notice says so when one is live.
- With pointer zoom on the screen source, the layer has no cursor while the zoom filter is enabled (decision 3).
- Rendering at stop costs CPU and disk after each take; it waits while anything is live.
- Cursor positions depend on the scene layout; during transitions, animations, covered spots and pixel-moving filters the cursor is not drawn (`v: false`).
- The layer is one lossless MOV file on both platforms. PNG frames are larger than a lossy codec for busy layers, but a cursor layer is mostly transparent and a sample is written only when the picture changes (at least once a second); the size and render time of a one-hour layer are measured before the feature is announced.
- macOS shape capture rests on a deprecated API; when Apple removes it, macOS layers draw a standard arrow.
- A profile format bump (`recording.cursor`), one manifest key and one manifest role, one control API field and one method, two crates and two `xtask` classes, `CodecId::Png` and a MOV sample entry.
- Tests: the writer against a fake input backend, a fake mapping and `TestClock` (1000 Hz motion thinned to the 4 ms grid; a still pointer writes nothing; clicks keep order and carry `v`; `v` false when covered and when the mapping is stale; a late wake writes `gap`; a size change writes `size`; shapes deduplicated by key); the switch predicate with a pointer filter and a cursor track starting and stopping in every order; the placement snapshot (scaled, cropped, rotated and covered items, a scene change, a transition); the cursor override (a source's saved setting is unchanged after stop, after turning the feature off and after a simulated crash; a session opened mid-take starts hidden); the quit card variant; the render's pause while live and the owed-render search; ADR-0055 recovery restores the cursor; a golden render with a pause; denied permission keeps the cursor and skips the track; a golden cursor file; the host test that a take without `cursor` opens no subscription and starts no thread; golden renders of the layer (decoded back frame by frame), a MOV writer test for the `png ` sample entry and repeated samples, and golden projects with the `cursor-layer` lane.

## Alternatives considered

- **A folder of PNG files (an image sequence).** Editors import it with alpha and it needs no container change, but an hour at 60 fps is about 216 000 files; the owner refused it.
- **FFV1 with alpha in Matroska** (RBS has a Matroska writer). Rejected by the import test: Resolve shows it Media Offline (`yuva420p`) or ignores the alpha (`bgra`). PNG in Matroska did not import.
- **Live alpha video only (option b).** Rejected for v1: fixed look, a hot-path encoder and pass, no Windows alpha encoder.
- **Keyframed cursor sprite in the editor project** (one still clip per shape, its position keyframed in FCPXML or FCP7 XML, no render). Rejected: the path needs hundreds of keyframes per second of motion, and editors import keyframed transforms from these formats partly or not at all, so the result would differ per editor. Per-editor scripts that build such a layer from the open cursor file remain possible outside RBS.
- **RBS draws the cursor live into the picture (a "Cursor" pointer filter, OS cursor off)**, so the master keeps a cursor while the separate file stays clean. Attractive and beyond OBS, but a full-frame filter pass per moving frame (hot path) and it needs the shape on both OSes first. A separate decision after v1.
- **Cursor positions in a source's separate file** (rounds 1-3). Exact without layout math, but every take needs an extra encoder for the screen file; the owner chose the master (decision 2). Kept as a later mode.
- **Writing the source's *Show the cursor* off while the feature is on.** Simple, but a crash or a turned-off feature could leave the user's setting changed; the owner asked that it always return to its previous state (decision 4).
- **Iterating the pointer history through a new port call.** Not needed: sampling with `pointer_at` on the 4 ms grid gives the same data with the existing API.
- **One subscription per source.** Rejected: the monitor has 8 subscriptions shared with the pointer filters, and the events are desktop-wide anyway.
- **Binary or CSV file.** JSON Lines is a little larger but self-describing, valid line by line after a crash, and readable by any script.

## Review

### Owner answers, 2026-12-14

- v1 ships the data and the rendered cursor layer together; the edited-timeline layer comes later (decision 1). Reason: the user who asked wants the cursor on a second track first.
- Cursor coordinates follow the source's separate file, not the master (decision 3).
- A cursor drawn live by RBS into the master is a later, separate ADR.
- The macOS cursor-shape spike runs on the owner's Mac; without the shape macOS draws a standard arrow (decision 7).
- Owner, 13:44: implementation starts after the independent review.

### macOS cursor-shape spike, 2026-12-14 (owner's M4 Pro, macOS 26.7.1, Swift 6.4)

`NSCursor.currentSystem` in a process with `NSApplication.shared`, sampled every 500 ms for 90 s while the owner moved the pointer: 180 samples, no nil, 5 distinct shapes caught on the next sample: I-beam (23x22 pt, hot spot 12,11), arrow (28x40 pt, 5,5), pointing hand (32x32 pt, 13,8), magnifier (28x26 pt, 12,11), horizontal resize (24x18 pt, 12,9). Largest representations were 2x or 10x depending on the shape. A run without `NSApplication` saw only the arrow, but the pointer did not move during it, so that case is undecided; it does not matter for RBS, which always has an `NSApplication`. Cost and delay at the writer's rate, and whether the call may run off the main thread, are measured in the first implementation step (decision 7).

### Independent review, round 1

```
Reviewer: independent AI session (architecture-review skill; read only the ADR, specs and code)
Date: 2026-12-14
Reviewed: branch claude/project-thread-39z588 at 8a63cfd (includes the macOS spike record)
Verdict: changes requested
```

Full text: `cursor-track/adr-0247-review.md` in the project files. Eighteen concerns; how each was resolved in this text:

1. Separate files are filter-free by default: Context table corrected; decision 3 builds on it.
2. No `size: master` yet: decision 3 defines native size only, with the rounding to even, and refuses the option for later size modes.
3. No in-order history read: decision 6 samples with `pointer_at` on the 4 ms grid, wakes every 8 ms (covers 8000 Hz), and writes `gap` lines.
4. `current_cursor` placement: decision 7 puts it on `InputBackend` with a `None` default, forwarded by `InputMonitor`; types named; additive.
5. Renderer layering: decision 8 adds `rbs-cursor` and `rbs-cursor-render` with their own `xtask` classes.
6. Manifest role: decision 9 defines `role = "cursor-layer"`, `of`, the lane and golden tests; decision 5 says the per-track key needs no format bump.
7. Mapping switch: decision 6 extends the host's predicate; nothing else sets the switch.
8. Subscriptions: one per recording (decision 6).
9. Filters that move the picture: decision 3 ties coordinates to the filter-free picture and refuses the option with `include_filters`.
10. Skipped or resized screen files: decisions 3 and 4 (skip rule, `size` line), and Consequences (counts against the limit).
11. Stale mapping: decision 6 (`v: false` after two render periods), with a test.
12. Windows XOR and animated cursors, DPI: decision 7.
13. macOS dedupe, main-thread cost, hidden query, permission: decisions 4, 6 and 7.
14. Windows layer format: decision 9 settles a PNG sequence for v1 and names a single alpha video file as a later decision; the keyframed-sprite project is weighed and rejected under Alternatives.
15. Capability gate: decision 2 uses `capture.mapping`, never type ids.
16. Mapping cost: decision 6 lists the measurements, citing ADR-0165's numbers.
17. Format contract: decision 5 (reader rules, integer ns, rounding, flush every second).
18. Clicks outside the picture: click and wheel lines carry `v` (decision 5).

### Independent review, round 2

```
Reviewer: independent AI session (architecture-review skill)
Date: 2026-12-14
Reviewed: branch claude/project-thread-39z588 at 8823b78
Verdict: changes requested (two text fixes; with exactly these edits the verdict is approve, no round 3 needed)
```

All 18 round-1 concerns resolved; the new claims were checked against the tree. Two new concerns, both fixed in this text:

19. ProRes 4444 on macOS hid a core type, a port contract and a muxer change: decision 9 now ships a PNG sequence on both platforms in v1, and a single alpha video file is one later decision with its own review.
20. The stale-mapping reason cited ADR-0086 decision 8 as built: decision 6 now says a stale mapping also means the source left the program scene until decision 8 is built; the behaviour (`v: false`) is unchanged.

With these edits the reviewer's verdict is **approve**.

### Owner decision and import test, 2026-12-14 (after round 2)

The owner refused the PNG folder ("we can never accept thousands of PNGs") and approved an import test in Resolve on SC-PC. Resolve Studio 21.1.1.10, Windows, a new project deleted afterwards: 1920x1080, 30 fps, 3 s clips with a transparent background and a moving red square over a blue V1, still taken at frame 45.

| Format | Imports | Alpha mode | Background | Size |
| --- | --- | --- | --- | --- |
| PNG in MOV (`rgba`) | yes | Straight | blue (alpha kept); 50% pixel blends exactly (127,0,127) | 964 KB |
| QuickTime Animation in MOV (`argb`) | yes | Straight | blue; 50% pixel (139,0,118) | 798 KB |
| ProRes 4444 in MOV | yes | Straight | blue; 50% pixel (138,12,126) | 2.9 MB |
| FFV1 `yuva420p` in MKV | yes | Premultiplied | Media Offline | 431 KB |
| FFV1 `bgra` in MKV | yes | None | black (alpha ignored, Straight did not help) | 319 KB |
| PNG in MKV | no | | | 967 KB |

Control: setting PNG-in-MOV's alpha mode to None turned the background black, so the method tells alpha apart. Decision 9 now writes PNG in MOV.

### Independent review, round 3

```
Reviewer: independent AI session (architecture-review skill)
Date: 2026-12-14
Reviewed: branch claude/project-thread-39z588 at 9086b9a (scope: decision 9's single MOV file, Touches, decision 8's renderer dependencies, Consequences, Alternatives)
Verdict: changes requested (one design fix, two text fixes; with exactly these edits the verdict is approve, no round 4 needed)
```

The direction is sound and better than the folder. Three concerns, all fixed in decision 9 and Consequences:

21. Repeated samples are not stored once in fragmented MOV (a transparent PNG frame is still about 8 KB at 1080p): a sample is now written only when the picture changes, lasting until the next one, capped at 1 s; the variable-duration case joins the import test.
22. How the renderer gets a muxer and writes the file: the composition root hands it the MOV `MuxerFactory`; it writes `MuxChunk`s and `Patch` chunks itself with `std::fs`; no transport dependency.
23. `CodecId::Png` never appears as a recording codec: no encoder declares it, `as_str` and the media-kind methods are updated, and `files.md` says it is valid only in MOV, written by the renderer.

With these edits the reviewer's verdict is **approve**.

### Owner decisions after round 3, 2026-12-14

- No extra encoder: align the cursor with the master recording (decisions 2, 3).
- The feature is a Settings card the user turns on deliberately, with an explanation (decision 2); the layer is made automatically at stop and can be re-rendered (decision 9).
- Quitting must not silently lose the layer while it renders (decision 9, the quit card variant).
- Turning the feature off must leave *Show the cursor* as it was (decision 4: the saved setting is never written).
- During a take the cursor is hidden in every output of the canvas, with a notice when a stream, the virtual camera or a projector is live (decision 4, after round 4).
- Turning the feature on in Settings asks for confirmation instead of only showing a note (decision 2). The owner accepts the ADR with this change, once the independent review approves.

### Independent review, round 4

```
Reviewer: independent AI session (architecture-review skill)
Date: 2026-12-14
Reviewed: branch claude/project-thread-39z588 at 75ee975 (scope: decisions 2, 3, 4, 6, 9, 11, 12 after the owner's change to master alignment)
Verdict: changes requested
```

Full text in `cursor-track/adr-0247-review.md`, "Round 4". Resolutions:

24. Hiding the OS cursor reaches every output of the canvas (stream, replay, virtual camera, projector): the owner chose to hide anyway, with a notice at record start when one is live (decision 4); ADR-0055 panic recovery added.
25. No second layout engine: the snapshot is built from `flatten`, with a property test; masks, opacity 0 and rotated cover defined (decision 3).
26. Pauses: the renderer maps `t` through `start_offset_ns` and `[[pauses]]`; golden test (decision 6).
27. Render priority: background, off the media partitions, paused while live; measured; owed renders found from manifests (decision 9).
28. Pointer zoom excludes the cursor: accepted for v1, card line, the filter-type property in Touches (decision 3, Consequences).
29. Touches line rewritten.
30. Master pixels in decision 5; `RwLock` instead of an atomic swap.

### Independent review, round 5

```
Reviewer: independent AI session (architecture-review skill)
Date: 2026-12-14
Reviewed: branch claude/project-thread-39z588 at acf52bb
Verdict: approve
```

Concerns 24 to 30 are resolved; no open concerns. Implementation notes, not blocking: if `flatten`'s layer does not carry what the snapshot needs (for example the mask shape), extend that layer rather than reading the scene model a second way; keep the measured numbers (writer CPU, macOS shape reads, the mapping work, render time) in the merge PR for the P15 sign-off. Addendum at `f3e7c7a`: the later owner change (a confirmation dialog when turning the feature on, decision 2) is UI only, with no new contract, and consistent with decision 4; verdict approve. Use the library's existing confirm dialog and `rbs_ui::text` for its text.

### Owner approval

Salih, 2026-12-14 15:37: accepts the ADR with the confirmation dialog of decision 2.

### Factual fixes during implementation, 2026-12-14

- Decision 8 says the writer thread lives in "the studio host". The input monitor, the source entries' mapping cells and the switches are held by `rbs-record`'s `Studio`, so the writer, the placement snapshot and the switch predicate are built there (`rbs-record` `cursor_track`, `studio/cursor_track.rs`); `xtask` lets `rbs-record`, and no other engine crate, depend on `rbs-cursor`. The decision is unchanged.
- Decision 4 says the host turns the cursor off with the existing `reconfigure(CaptureChange::Cursor(false))`. The adapters implement it, but the session is owned by the capture node on the render thread and the host cannot call it; the way to reach it is an owner choice still open (implementation note in `implementation.toml`), and a capture-port change, if chosen, gets its own review.
- The `[[skipped]] role = "cursor"` entry of decision 4 needs a manifest skipped entry without a source (`SkippedEntry.source` is required today); until that small manifest change lands, a track that cannot start is logged and the take goes on.

### Factual fixes after the owner's Mac take, 2026-12-15

- Decision 6 says the source node's republish on frame-less ticks keeps a scheduled source's mapping fresh. The republish stores the last frame's mapping as it is, so its `frame_time` stays old, and on a still screen (no frames from ScreenCaptureKit) every position was written `v: false`. The decision is unchanged (stale means the capture stopped); the writer now tells a living source by the cell's publish count, `MappingCell::generation()` (an additive, read-only call on the cold thread; publish and get are unchanged), and counts two render periods from the later of the frame time and the last publish it saw.
- Decision 9 builds the layer from the master's timing, which the host kept only for a take with an editor project or separate files; a plain take with the cursor track had none and its layer was "not made". The host now keeps the master's timing for a main take with the cursor track on.
- Decision 3's "glide running" read the latest glide as running after it ended (the glide stays set until the next one); it is now "running" only from its start to its end, as the decision says.
