# ADR-0247: Record the cursor as a separate track

- Status: Proposed (owner answered the open questions 2026-12-14; independent review approved on round 2; the owner then replaced the PNG sequence with one MOV file (decision 9), approved by the round-3 review with its fixes; owner acceptance owed)
- Date: 2026-12-14
- Deciders: Salih (owner)
- Builds on: ADR-0165 (input port, picture mapping), ADR-0202 (pointer zoom), ADR-0086 and ADR-0119 (separate files), ADR-0117 (image tracks), ADR-0089 (recording manifest, editor project), ADR-0141 (OS permissions), ADR-0013 (zero cost when unused), ADR-0162 (extension-ready registries), ADR-0213 (`rbs-params`)
- Touches when built: `input-port.md` (an additive `current_cursor` call and two capabilities), `recording/files.md` (the cursor file format, the cursor layer, skips), `recording.md` (manifest key and role), `scene-model.md` and `user-data.md` (one optional key, a scene format bump), `control-api.md` (one field, one method), `rbs-project` (a `cursor-layer` role and lane), `rbs-core` (`CodecId::Png`, additive), `rbs-mux-fmp4` (a `png ` sample entry in MOV), `xtask` crate classes and `overview.md` layers (two new crates, decision 8), `capture-port.md` (the mapping switch predicate gains one term)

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

So the cursor-free screen file already exists (Show the cursor off + a separate video file). Missing: the cursor as data, its images, and a transparent layer an editor can use.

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

2. **Which sources offer it, and where the switch lives.** The option **Record the cursor as data** is offered for a source whose picture is marked for a separate **video** file and whose capture adapter declares `capture.mapping` for the source's target kind (read from the source type record and the adapter's capabilities; never a list of type ids, P3 and P16), so a plugin capture source that publishes a mapping gets it too. It is stored in the source's `record_separately` table as `cursor = true` (scene format bump, `bump-format` skill; written only when true; valid only with `video = true` and a picture form that is not `image`). Turning it on suggests turning *Show the cursor* off, in one sentence, but does not change it. The cursor needs its screen file, so it counts against the separate-video limit (Consequences).

3. **Coordinates describe the filter-free picture at native size.** The cursor file's positions are in the pixels of the source's own picture, which is what the separate video file holds by default (ADR-0119). The mapping's `picture` size can be one pixel smaller than the file (rounding to even): positions are in picture pixels from the top-left, which are the same pixels in the file, and the header carries both sizes. When the separate file takes the filter chain (`include_filters`) or a later size option (`size: master`, `max_height`), the cursor option is refused for that source (`invalid_params` in the API, disabled with its reason in the UI) until a later step defines the fit; filters that move pixels (pointer zoom, later transforms) are never applied to the coordinates. When the mapping's picture size changes during the take (a resized window), the writer writes a `size` line and positions in the new size; a renderer fits them the same way the file fits a changed source, or marks them `v: false` if the file stopped taking frames.

4. **Skips.** No cursor file without its screen file. When the screen file is not written (`limit`, `no_picture`, `audio_only`, `open_failed`), the cursor track is listed in `[[skipped]]` with `role = "cursor"` and the same reason. When the input monitor cannot start (Input Monitoring denied or not yet asked on macOS, or `Unsupported`), the cursor tracks of the take are skipped with `reason = "input_permission"` or `"input_unsupported"`, and the take goes on. Turning the switch on in the app asks for Input Monitoring just in time, as adding a pointer filter does (ADR-0141, ADR-0165).

5. **The cursor file** (format specified in `recording/files.md`, golden-file tested). One file per marked source, `<track stem>.cursor.jsonl` (JSON Lines, UTF-8), and a folder `<track stem>.cursors/` with one PNG per distinct shape (straight alpha, sRGB). Every `t` is an integer of nanoseconds from the manifest's `t0`; `x` and `y` are picture pixels rounded to 0.01. Lines:
   - header (first line): `{"kind":"rbs-cursor","format":1,"source":<id>,"picture":[w,h],"file":[w,h],"frame_duration":"num/den"}`;
   - `{"t":…,"x":…,"y":…,"v":true}`: a position, written on the 4 ms grid of decision 6 only when the position or `v` changed; `v` is false when the pointer is outside the picture, the window is covered there (mapping `cover`), or the mapping is stale (decision 6);
   - `{"t":…,"down":"left","x":…,"y":…,"v":…}`, `{"t":…,"up":…}` and `{"t":…,"wheel":[dx,dy],"x":…,"y":…,"v":…}`; buttons `left`, `right`, `middle`, `back`, `forward`;
   - `{"t":…,"shape":"s3"}` when the shape changes, and once per new shape, before its first use, `{"shape_def":"s3","png":"s3.png","size":[w_pt,h_pt],"hot":[hx,hy],"scale":s,"name":"ibeam","invert":false}`: size and hot spot in the cursor's points, `scale` the PNG's pixels per point, `name` only for a standard cursor the OS names, `invert` true when the shape had inverting pixels (decision 7);
   - `{"t":…,"hidden":true|false}` only where the platform has `input.cursor_hidden` (Windows);
   - `{"t":…,"size":[w,h]}` when the picture size changes (decision 3);
   - `{"t":…,"gap":n}` when the writer detected `n` lost pointer samples or events (decision 6).
   Reader rules: ignore unknown line kinds and unknown keys; refuse a header with a higher `format`; a click without `v` uses the last position line's `v`. The writer flushes at least once a second, so after a crash every complete line up to the last second is valid. Size: about 10 kB/s while the mouse moves, nothing while it is still; under 40 MB per hour of constant motion. The manifest lists the cursor file under its track with the key `cursor = "<name>"`; older readers ignore unknown keys (`rbs-manifest` test `unknown_keys_are_ignored`), so the manifest format does not change.

6. **How it runs (zero cost, cold thread).** Installed and standby cost nothing (P13): no subscription, no thread, no file. At record start, if any source of the take records its cursor, the host (control thread) opens **one** input subscription for the recording (`POINTER | BUTTONS | WHEEL`; events are desktop-wide, so one serves every source and the monitor's 8 subscriptions are not used up), and the source's mapping switch is turned on by the host's existing computation, whose predicate becomes "a pointer filter of this source is scheduled **or** a cursor track of this source is recording" (`capture-port.md`); nothing else sets the switch. One **cursor writer thread** per recording wakes every 8 ms, drains the subscription's event ring, and samples the pointer with `InputReader::pointer_at(t)` for each 4 ms grid time since its last wake (no port change; the grid gives the 250 Hz thinning). 64 history samples cover an 8 ms wake up to 8000 Hz; if a wake is late enough that the oldest needed sample is gone, or the ring reports drops, it writes a `gap` line and counts it. For each source it reads that source's `MappingCell` (lock-free; readers never wait) and writes `v: false` while the mapping's `frame_time` is older than two render periods (the source node republishes the mapping on frame-less ticks while it is scheduled; once ADR-0086 decision 8 is built, which keeps a source with a separate file scheduled for the whole take, a stale mapping means the capture stopped; until then it also means the source left the program scene, and both write `v: false`). It reads the cursor shape through decision 7 and appends lines through a buffered writer. It never runs on the render thread, an audio callback or `Node::process`, adds no GPU work and no per-frame check, and reads only the real-time-safe structures that already exist. At stop the host drops the subscription, the switch term goes false, the thread flushes, writes its summary to the diagnostics log (lines, gaps, shapes; never per event) and exits.

   **Cost** (P15 numbers, measured on the RTX 4090 PC and the M4 Pro before the code is merged): the writer thread's CPU at 1000 Hz motion (target under 0.5% of one core), the macOS shape read rate and cost (decision 7), and the capture adapter's mapping work that the switch turns on (ADR-0165 measured the input side at up to 0.47% of a core at 129 reports/s on Windows and 6.1% of a core at 1000 moves/s on macOS for the tap; the mapping thread's 50 ms poll is measured with the writer).

7. **Cursor shape is an additive input-port call.** `InputBackend` gains `fn current_cursor(&self) -> Option<CursorShape>` with a default of `None`, so every adapter and the test backend keep compiling (semver minor of the port); `InputMonitor::current_cursor()` forwards it while running. `CursorShape { key: u64, size_pt: [f32; 2], hot_pt: [f32; 2], scale: f32, rgba: Vec<u8>, width: u32, height: u32, name: Option<&'static str>, invert: bool }` lives in `rbs-input` (plain types, no new dependency); `rgba` is straight sRGB. Capabilities: `input.cursor_shape` and `input.cursor_hidden`. It is a cold-path call, made only by the writer thread, and only after a move, click or wheel event, at most 30 times a second.
   - **Windows** (`rbs-input-win`): `key` is the `HCURSOR`; the image is read only when the handle changes. Inverting pixels become black with a one-pixel white outline and `invert: true`, so a renderer that can invert may; animated cursors record their first frame in v1; `scale` is the cursor's DPI scale (the accessibility pointer size is already in the bitmap). `input.cursor_hidden` from `CURSOR_SHOWING`.
   - **macOS** (`rbs-input-mac`): `NSCursor.currentSystem`. There is no handle, so `key` is a hash of the image's 2x bitmap, drawn and hashed only when the rate limit allows a read; a hit on a known key writes only a `shape` line. The image's largest representation can be 2x or 10x, so the PNG is drawn at 2x of the point size. If the call must run on the main thread, the writer asks the main run loop with the same rate limit and the cost is measured (decision 6). A nil answer reports `input.cursor_shape` absent and the track writes no shapes (the layer then draws a standard arrow). No `input.cursor_hidden` on macOS.

8. **Crates and layering** (a layering change, part of this ADR's review). The cursor file's types and its line reader and writer are a new small crate **`rbs-cursor`** (depends on `rbs-core` and a JSON crate; no engine, port, adapter or UI crate), so the host, the renderer, tests and outside tools share one definition of the open format. The renderer is a new crate **`rbs-cursor-render`** (depends on `rbs-core`, `rbs-manifest`, `rbs-cursor`, the `rbs-mux` port and `png`), used only by composition roots, like `rbs-project`. Both get their own class in `xtask` with exactly these allowed dependencies, and rows in `overview.md`. The writer thread lives in the studio host, which already wires the input monitor and the mapping cells.

9. **Render cursor layer (v1).** A command on a finished recording, and a setting to run it at stop (off by default), reads the cursor file and renders, on a worker thread after the media is closed, a transparent layer the size of the screen file at its frame rate (or a lower rate the user picks). Style, as an `rbs-params` schema: cursor size (scaled around the hot spot, not by scaling the layer in the editor, which would also move the path), opacity (0 hides the cursor), path smoothing, hide when still for N seconds, click effect (rings like the Click rings filter), and shape: the recorded shapes, a standard arrow, or one chosen image for every shape. Format:
   - **v1, both platforms: one MOV file whose frames are PNG images** (`<track stem>.cursor.mov`; QuickTime `png ` sample entry, 32-bit depth, straight alpha). The owner refused a folder of thousands of PNG files (2026-12-14). The renderer encodes each frame with the `png` crate (as image tracks do, ADR-0117) and hands the packets to the existing MOV writer (`rbs-mux-fmp4`, `ContainerId::Mov`); no encoder adapter and no codec port change, because a PNG frame needs no encoder session. A new sample is written **only when the layer's picture changes** (position, shape, click effect or opacity state, which the renderer knows without comparing pixels); each sample lasts until the next one, as the MOV writer already takes a sample's duration from the next sample's time. A sample is capped at 1 s and then repeated, in case an editor mishandles long samples, so a still cursor stores one frame per second, not 60. The composition root hands the renderer the MOV `MuxerFactory` from the mux registry; the renderer writes the muxer's `MuxChunk`s to the file itself with `std::fs`, seeking back for the `Patch` chunks at `finish` (no transport port). Two additive changes: `CodecId::Png` in `rbs-core` (the enum is `#[non_exhaustive]`; its `as_str` and media-kind methods gain `png` and video in the same change; no encoder adapter declares `png`, so it never appears in `codec.video.encode` or a Settings codec list; `recording/files.md` says `Png` is valid only in MOV and only written by the cursor renderer) and the `png ` sample entry in the MOV writer (`stsd` with depth 32, no `colr` transfer change; MP4 and other containers refuse `Png` with their existing unsupported-codec error). Import test on the owner's SC-PC (Review): Resolve Studio 21.1.1 on Windows reads PNG-in-MOV with alpha ("Straight"), and a 50% transparent pixel blends exactly. The file RBS writes is fragmented MOV with variable sample durations; the same import test is repeated on the first file RBS writes, including a layer with long still stretches, in Resolve on Windows and macOS, Premiere and Final Cut, before the feature is announced (ADR-0089 decision 9).
   - **Later, if wanted**: ProRes 4444 through VideoToolbox on macOS (smaller for busy layers; needs an alpha input on the codec port). QuickTime Animation (`qtrle`) also passed the import test and is the fallback if an editor refuses PNG in MOV.
   The manifest gets a `[[files]]` entry `role = "cursor-layer"`, `of = "<track name>"`, `name` (the MOV), `frame_duration` and the frame count, written when the render finishes. `rbs-project` places it on the lane directly above its screen track in FCPXML and FCP7 XML (golden tests). A build whose `rbs-project` predates this refuses a manifest with that role (`UnknownRole`), which is acceptable because both ship in the same release. No format is announced until it was imported by hand in Resolve (Windows and macOS), Premiere and Final Cut, with the result recorded in `files.md` (ADR-0089 decision 9).

10. **Later: a layer for the edited timeline.** Cuts in the editor make the cursor jump. A later step reads the edited timeline exported from the editor (FCPXML or EDL), maps each clip back to its range of the recording, and renders one layer for the whole edit that glides across cuts. This gives path editing across cuts in any editor without building an editor into RBS.

11. **Control API.** `source.set_record_separately` gains `cursor?: bool` (same patch rules; `invalid_params` when decision 2 or 3 refuses it). Decision 9 adds `recording.render_cursor {recording, track, style?}` with the naming and path rules of `project.export`. Protocol numbers are taken at merge (`cargo xtask next protocol`).

12. **UI** (rule 16: a row added to an existing card, so a proposal and dark screenshots before merge). One switch, *Record the cursor as data*, under the picture's separate-file mark in Properties › Recording, with one line of help: "Saves where the cursor was and when it clicked, so you can add or change the cursor in your editor." A *Render cursor layer…* entry for a finished recording and a Settings › Recording row for "at stop".

## Consequences

- The cursor-free screen plus a cursor that can be changed afterwards becomes possible with existing parts plus one cold thread and an offline renderer. OBS cannot do this without plugins, and no plugin records the shape.
- A cursor track needs its screen file, so it uses one of the separate video files (3 by default): a user who only wants the cursor still pays for that encoder.
- The layer is one lossless MOV file on both platforms. PNG frames are larger than a lossy codec for busy layers, but a cursor layer is mostly transparent and a sample is written only when the picture changes (at least once a second); the size and render time of a one-hour layer are measured before the feature is announced.
- macOS shape capture rests on a deprecated API; when Apple removes it, macOS layers draw a standard arrow.
- A scene format bump (`record_separately.cursor`), one manifest key and one manifest role, one control API field and one method, two crates and two `xtask` classes, `CodecId::Png` and a MOV sample entry.
- Tests: the writer against a fake input backend, a fake mapping and `TestClock` (1000 Hz motion thinned to the 4 ms grid; a still pointer writes nothing; clicks keep order and carry `v`; `v` false when covered and when the mapping is stale; a late wake writes `gap`; a size change writes `size`; shapes deduplicated by key); the switch predicate with a pointer filter and a cursor track starting and stopping in every order; the skip rules (limit, audio-only take, denied permission); a golden cursor file; the host test that a take without `cursor` opens no subscription and starts no thread; golden renders of the layer (decoded back frame by frame), a MOV writer test for the `png ` sample entry and repeated samples, and golden projects with the `cursor-layer` lane.

## Alternatives considered

- **A folder of PNG files (an image sequence).** Editors import it with alpha and it needs no container change, but an hour at 60 fps is about 216 000 files; the owner refused it.
- **FFV1 with alpha in Matroska** (RBS has a Matroska writer). Rejected by the import test: Resolve shows it Media Offline (`yuva420p`) or ignores the alpha (`bgra`). PNG in Matroska did not import.
- **Live alpha video only (option b).** Rejected for v1: fixed look, a hot-path encoder and pass, no Windows alpha encoder.
- **Keyframed cursor sprite in the editor project** (one still clip per shape, its position keyframed in FCPXML or FCP7 XML, no render). Rejected: the path needs hundreds of keyframes per second of motion, and editors import keyframed transforms from these formats partly or not at all, so the result would differ per editor. Per-editor scripts that build such a layer from the open cursor file remain possible outside RBS.
- **RBS draws the cursor live into the picture (a "Cursor" pointer filter, OS cursor off)**, so the master keeps a cursor while the separate file stays clean. Attractive and beyond OBS, but a full-frame filter pass per moving frame (hot path) and it needs the shape on both OSes first. A separate decision after v1.
- **Cursor data in master pixels.** Needs every item's transform per tick and breaks across scene changes; deferred.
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
