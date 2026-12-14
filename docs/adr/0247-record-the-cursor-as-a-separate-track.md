# ADR-0247: Record the cursor as a separate track

- Status: Proposed (owner answered the open questions 2026-12-14; independent review owed)
- Date: 2026-12-14
- Deciders: Salih (owner)
- Builds on: ADR-0165 (input port, picture mapping), ADR-0202 (pointer zoom), ADR-0086 (separate files), ADR-0117 (image tracks), ADR-0089 (recording manifest, editor project), ADR-0013 (zero cost when unused), ADR-0162 (extension-ready registries), ADR-0213 (`rbs-params`)
- Touches when built: `recording/files.md` (a cursor track and its file), `recording.md` (manifest entry), `input-port.md` (cursor shape, a capability), `capture-port.md` (no change expected), `scene-model.md` and `user-data.md` (one optional key, a scene format bump), `rbs-project` (a lane for the cursor layer), `plugin-sdk.md` (none in v1)

## Context

A user who edits tutorials in Camtasia asked for this (2026-12-14). Camtasia records the screen **without** the cursor and keeps the cursor as data: where it was, when it clicked, and which cursor image it showed. Its editor then redraws the cursor, so the editor can hide it, enlarge it, smooth its path or add click effects after the fact. Editors such as DaVinci Resolve, Premiere Pro and Final Cut have no such feature: they need the cursor either as a second video track with transparency or as keyframes a script turns into a layer.

### What RBS already has (checked on main `dc97e69`)

| Need | Exists today | Where |
| --- | --- | --- |
| Screen or window picture without the cursor | Yes. Display, window and application capture have **Show the cursor** (`CaptureRequest::cursor`, `capture.cursor`); off asks the OS not to draw it (WGC `SetIsCursorCaptureEnabled`, ScreenCaptureKit `showsCursor`). | `rbs-capture-wgc`, `rbs-capture-sck` |
| That picture as its own file | Yes. **Record separately** on a source writes its picture (its filter chain tail, or with *Exclude filters* the raw picture) to its own file beside `master.<ext>`, at native or master size. | ADR-0086, `recording/files.md` |
| Pointer position with time | Yes, Windows and macOS. The input port keeps the last 64 pointer samples (desktop coordinates, engine-clock timestamps from the monitor's `EdgeClock`), lock-free. | ADR-0165, `rbs-input`, `rbs-input-win` (Raw Input), `rbs-input-mac` (listen-only `CGEventTap`) |
| Clicks and wheel with time | Yes: `ButtonDown`/`ButtonUp` (left, right, middle, back, forward) and `Wheel`, in a per-subscription ring. | `rbs-input::InputEvent` |
| Desktop point to source picture pixels | Yes, while switched on: the capture adapter's mapping (display origin and scale, window frame, covered test), `CaptureSession::latest_mapping()`. | ADR-0165 decision 5 |
| Times relative to the recording | Yes: the manifest's `t0` on the master clock; markers already use `t_ns` from `t0`. | ADR-0089 |
| Editor project with extra lanes | Yes: FCPXML 1.9 and FCP7 XML from the manifest, each separate file on its own lane. | `rbs-project` |
| **Cursor image (shape) and hot spot** | **No.** Nothing reads which cursor is shown (arrow, I-beam, hand, resize). | gap |
| **Writing pointer data to disk** | **No.** The pointer data lives only in memory for the pointer filters. | gap |
| A cursor drawn by RBS (not the OS) | **No.** The halo and laser draw around the pointer; the cursor itself always comes from the OS capture. | gap |

So the cursor-free screen file already exists (Show the cursor off + Record separately). What is missing is the cursor itself as data, its images, and a way to bring it into an editor.

### Platform facts that shape the design

- **Windows**: `GetCursorInfo` gives the current `HCURSOR`, its position and whether it is shown; `GetIconInfo` (or `CopyIcon` plus `DrawIconEx` into a 32-bit DIB) gives the image, mask and hot spot. The handle changes when the shape changes, so the image is read once per new handle. No permission. Works for every app except the secure desktop and elevated windows (UIPI), as for Raw Input.
- **macOS**: `NSCursor.currentSystemCursor` returns the system-wide cursor image and hot spot, but Apple marks it deprecated from macOS 15, and developers report cursor capture changes in macOS 26 ([Apple forum 760305](https://developer.apple.com/forums/thread/760305), [Apple forum 819931](https://developer.apple.com/forums/thread/819931)). ScreenCaptureKit gives no cursor image apart from drawing it into the frame. So the cursor shape on macOS is a **capability** (`input.cursor_shape`) that a spike on the owner's Mac (macOS 26.7) must prove first; without it, the track records positions and clicks and the shape is `unknown` (an exporter draws a standard arrow).
- **Linux**: out, as in ADR-0165 (Wayland gives no global pointer).
- **Editors and transparency**: Resolve keeps alpha from ProRes 4444, DNxHR 444 and uncompressed formats and reads image sequences; Premiere and Final Cut read ProRes 4444 with alpha. RBS has no ProRes or other alpha video encoder today; VideoToolbox can encode ProRes 4444 on Apple silicon, Windows has no OS encoder for it. PNG writing exists (`png` crate, ADR-0117).

### Options

- **(a) Cursor data file (sidecar)** beside the separate screen file: timestamped positions, clicks, wheel, shape ids, plus one PNG per distinct cursor shape. Cheap to record (a few kB/s on a cold thread), exact, and keeps every choice (hide, size, smoothing, click effect) for later. Editors cannot open it directly: it needs an exporter (RBS's own, or a script for After Effects / Resolve Fusion).
- **(b) Cursor video with alpha**, recorded live: a second encoder per recording drawing the cursor on a transparent canvas. Drops onto any editor track, but the look is fixed at record time (the very thing the user wants to change later), it needs an alpha encoder RBS does not have on Windows, and it adds a GPU pass and an encoder to the recording (hot path, P15).
- **(c) Both, in order**: record (a) live; render the alpha video **offline from (a)** when the user asks (after the recording, with the style they pick), and put it on its own lane in the editor project. The look stays editable (re-render with other settings), and nothing is added to the live hot path.

## Decision (proposed)

1. **v1 is option (c): the data and the cursor layer together** (owner, 2026-12-14: users want the cursor on a second track first). v1 records the cursor track (data and shape images) with the separate screen file (decisions 2 to 6) and ships the offline *Render cursor layer* with its editor lane (decision 7). The cursor layer for an edited timeline (decision 8) is a later step. A cursor drawn live by RBS into the master (so the master keeps a cursor while the separate file is clean) is a later, separate decision (Alternatives).

2. **Where the switch lives.** A display, window or application source that is marked *Record separately* (video) gains one more option, **Record the cursor as data**. It is stored in the source's `record_separately` table as `cursor = true` (scene format bump, `bump-format` skill; written only when true). Turning it on suggests turning *Show the cursor* off for that source, in one sentence, but does not change it: some users want both a cursor in the picture and the data. The cursor track's coordinates are the separate file's pixels, so it is only offered with Record separately (decision 4).

3. **What is recorded.** One file per marked source, `<track stem>.cursor.jsonl` (JSON Lines, UTF-8), and a folder `<track stem>.cursors/` with one PNG per distinct cursor shape (straight alpha, sRGB, at the shape's physical pixel size), written beside the track's video in the recording folder. Lines, every time in nanoseconds from the manifest's `t0`:
   - a header: `{"kind":"rbs-cursor","format":1,"source":…,"width":…,"height":…,"frame_duration":"num/den"}` (the track file's size and rate);
   - `{"t":…,"x":…,"y":…,"v":true}`: pointer position in the **separate file's pixels** (floating point, through the capture mapping and the track's fit), `v` false when the pointer is outside the captured picture or the window is covered there (ADR-0165 mapping); written only when the position or `v` changes, at most once per 4 ms (250 Hz), so a still pointer writes nothing;
   - `{"t":…,"down":"left","x":…,"y":…}` and `{"t":…,"up":"left",…}`, `{"t":…,"wheel":[dx,dy],…}`;
   - `{"t":…,"shape":"s3"}` when the shape changes, and once per new shape `{"shape_def":"s3","png":"s3.png","hot":[hx,hy],"scale":2.0,"name":"ibeam"}` (`name` only when the OS tells a standard cursor; `unknown` when the platform lacks `input.cursor_shape`);
   - `{"t":…,"hidden":true}` when the OS hides the cursor (typing, full-screen video).
   The manifest lists the cursor file under its track (`cursor = "<name>"`) so the project writer and exporters find it without guessing. Size estimate: about 10 kB/s while the mouse moves at 250 Hz, nothing while still; under 40 MB per hour of constant motion.

4. **Coordinates follow the separate file, not the master.** The master is a composition: items move, scale, crop, and scenes change during a take, so a cursor position in master pixels would need the item's transform at every frame. v1 binds the cursor to the source's own file, where the mapping is exact (native size: source pixels; master size: the same letterbox fit the track uses). Master-aligned cursor data is a possible later step (the compositor knows each item's transform per tick).

5. **How it runs (zero cost, no hot path).** At record start, for each source with `cursor = true`, the host (control thread) subscribes to the input monitor with `POINTER | BUTTONS | WHEEL` and turns on that source's mapping switch (ADR-0165 decision 5); at stop it drops both. Installed and standby cost nothing (P13): no subscription, no thread, no file. One **cursor writer thread** per recording (not per source) drains each subscription's event ring and reads its pointer history every 16 ms (the history holds 64 samples, enough at 1000 Hz), reads the mapping cell (lock-free; readers never wait), and appends lines through a buffered writer. On Windows the same thread calls `GetCursorInfo` once per poll and reads a new shape's image only when the handle changes. The writer is not on the render thread, the audio callback or `Node::process`, adds no GPU work and no per-frame check, and reads only the real-time-safe structures that already exist, so it is not a hot-path change (P15); its CPU cost is measured on both machines (target: under 0.5% of one core while the mouse moves at 1000 Hz). It logs a summary at stop (lines written, samples dropped by the ring) through the diagnostics log, never per event.

6. **Cursor shape is an input-port capability.** `rbs-input` gains `input.cursor_shape` and a small cold-path call on the backend, `current_cursor() -> Option<CursorShape { id, image: Rgba8, hot_x, hot_y, scale, name }>`, called only by the writer thread. `rbs-input-win` implements it (decision 3 facts). `rbs-input-mac` implements it with `NSCursor.currentSystem` (Swift name; `currentSystemCursor` in Objective-C). The owner's Mac spike (decision record in the Review) showed it returns the system-wide cursor and follows shape changes on macOS 26.7.1 in a process with `NSApplication` (RBS is one). The image's largest representation can be 2x or 10x, so the size is taken from the image's point size and the hot spot, and the PNG is written at a fixed 2x of the point size. The API is deprecated and the SDK says it will return nil in a future macOS, so a nil answer reports the capability as absent and the track writes `unknown` (standard arrow in the layer). Whether it may be called off the main thread is checked in the first implementation step; if not, the writer asks the main run loop for it only when the pointer moved since the last read. No engine code checks the OS (P3).

7. **Offline cursor layer and editor lane (v1).** *Render cursor layer* (on a finished recording, and a setting to do it at stop, off by default) reads the cursor file and renders, on a worker thread after the media is closed, a transparent video the size and rate of the track, with the user's style, all as an `rbs-params` schema: cursor size, opacity (0 hides it), path smoothing, hide when still for N seconds, click effect (ring, as the Click rings filter), and use the recorded shapes, a standard arrow, or one chosen cursor image for every shape. Size is applied here around the hot spot, not by scaling the layer in the editor (which would also move the path). Format, decided by a manual import test in Resolve, Premiere and Final Cut before it is announced (as ADR-0089 decision 9 requires for projects): ProRes 4444 through VideoToolbox on macOS; on Windows a PNG image sequence or a lossless codec with alpha in MOV, whichever Resolve and Premiere import with alpha (to be tested; no new encoder dependency without its own decision). `rbs-project` places the cursor layer on the lane directly above its screen track. The renderer is a new crate in the recording model layer (depends on `rbs-core`, `rbs-manifest` and an image or encoder port, never the engine).

8. **Later: a cursor layer for the edited timeline.** Cuts in the editor make the cursor jump between two recorded positions. A later step reads the edited timeline exported from the editor (FCPXML or EDL from Resolve, Premiere or Final Cut), maps each clip back to its range of the recording, and renders one cursor layer for the whole edit that glides from the last position before a cut to the first one after it. This gives path editing across cuts in any editor without building an editor into RBS.

9. **Open format, so others can build on it.** The cursor file format is specified in `recording/files.md` with a golden-file test, so a script for After Effects (keyframes from JSON), a Resolve Fusion macro or a plugin can read it. RBS ships none of these scripts in v1; they are a later step if users ask.

10. **Control API.** `source.set_record_separately` gains `cursor?: bool` (same patch rules). Decision 7 adds `recording.render_cursor {recording, track, style?}` with the same naming and path rules as `project.export`. Protocol numbers are taken at merge (`cargo xtask next protocol`).

11. **UI** (rule 16: one option row added to an existing card, so proposal and dark screenshots before merge). One switch, *Record the cursor as data*, under *Record separately* in Source settings, with one line of help: "Saves where the cursor was and when it clicked, so you can add or change the cursor in your editor." For decision 7: a *Render cursor layer…* entry for a finished recording (where recordings are listed today) and a Settings › Recording row for "at stop".

## Consequences

- The cursor-free screen plus a cursor that can be changed afterwards becomes possible with features that already exist plus one cold thread. OBS cannot do this without plugins and no plugin records the shape.
- macOS shape capture depends on a deprecated API; if the spike fails, macOS records positions and clicks only and exporters draw a standard arrow.
- A scene format bump (`record_separately.cursor`) and one control API field.
- Tests: the writer against a fake input backend and a fake mapping on `TestClock` (positions at 1000 Hz thinned to 250 Hz, a still pointer writes nothing, clicks keep order, `v` false when covered, shapes deduplicated, times from `t0`); a golden cursor file; the host test that a take with `cursor = true` writes the file and the manifest entry and that a take without it starts no subscription and no thread; golden renders of the cursor layer.

## Alternatives considered

- **Live alpha video only (option b).** Rejected for v1: the look is fixed at record time, it adds an encoder and a GPU pass to the recording (hot path), and there is no alpha encoder on Windows.
- **RBS draws the cursor live into the picture (a "Cursor" pointer filter, OS cursor off), so the master keeps a cursor and the separate file with *Exclude filters* is clean.** Attractive and beyond OBS (live cursor size and smoothing), but it is a full-frame filter pass on every frame the cursor moves (hot path, P15) and needs the shape on both OSes first. A separate decision after v1 proves the shape capture.
- **Cursor data in master pixels.** Needs every item's transform per tick and breaks across scene changes; deferred (decision 4).
- **Store only frame-rate samples.** Smaller, but loses fast movements and click timing between frames; 250 Hz on change is small enough.
- **Binary or CSV file.** JSON Lines is a little larger but self-describing, appendable after a crash (every complete line is valid), and readable by any script.

## Review

### Owner answers, 2026-12-14

- v1 ships the data and the rendered cursor layer together; the edited-timeline layer comes later (decision 1). Reason: a user who asked for the feature wants the cursor on a second track first.
- Cursor coordinates follow the source's separate file, not the master (decision 4).
- A cursor drawn live by RBS into the master is a later, separate ADR.
- The macOS cursor-shape spike runs on the owner's Mac (about 5 minutes); without it macOS draws a standard arrow (decision 6).

### macOS cursor-shape spike, 2026-12-14 (owner's M4 Pro, macOS 26.7.1, Swift 6.4)

`NSCursor.currentSystem` in a process with `NSApplication.shared`, sampled every 500 ms for 90 s while the owner moved the pointer: 180 samples, no nil, 5 distinct shapes caught on the next sample: I-beam (23x22 pt, hot spot 12,11), arrow (28x40 pt, 5,5), pointing hand (32x32 pt, 13,8), magnifier (28x26 pt, 12,11), horizontal resize (24x18 pt, 12,9). Largest representations were 2x or 10x depending on the shape. A run without `NSApplication` saw only the arrow, but the pointer did not move during it, so that case is undecided; it does not matter for RBS, which always has an `NSApplication`.

### Independent review

Not reviewed yet. Needs an independent review (ADR-0014) of the input-port capability (decision 6), the scene format change and the manifest field before it is Accepted.
