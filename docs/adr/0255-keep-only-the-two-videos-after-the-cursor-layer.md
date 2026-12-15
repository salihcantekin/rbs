# ADR-0255: Keep only the two videos after the cursor layer is made, in a folder of their own

- Status: Accepted (2026-12-15; independent review recorded below, owner approved)
- Date: 2026-12-15
- Deciders: Salih (owner)
- Supersedes: in ADR-0247, the parts of decision 9 that keep the cursor file for later (*Re-render cursor layer* with another style, owed renders found from the cursor file after a successful render), the re-render part of decision 11 (`recording.render_cursor` re-rendering a made layer) and the *Re-render the last recording's layer* row of decision 12; decision 10 (a later layer for the edited timeline) can no longer read a deleted cursor file and needs its own decision when it is built. Decision 6 also replaces where ADR-0089 decision 5 puts a plain take's manifest (next to its file): such a take is now a folder. Every other decision of ADR-0247, ADR-0249 and ADR-0089 stands.
- Touches when built: the studio host's `cursor_layer.rs` (the clean-up after a made layer), `recording.rs` (the take folder, the move at stop, `project.export` lookup), `rbs-cursor-render` (`LayerJob::shape_files`, the layer synced to disk), `rbs-manifest` (`write` syncs before the rename), `recording/files.md`

## Context

A main-canvas take with the cursor track on leaves five things in the recording folder: the master (cursor-free), the cursor layer `.cursor.mov`, the cursor file `.cursor.jsonl`, the shapes folder `.cursors/` and the manifest `.rbs.toml`. ADR-0247 keeps the cursor file and shapes so the layer can be rendered again with another style, made later when a render was stopped, and one day rendered for an edited timeline.

After his Mac take (2026-12-15) the owner asked why the folder holds more than two videos. The layer already has the pauses taken out and starts at the master's first frame (fixed the same day), so the master and the layer are enough to edit: both go on the timeline from their first frame, the layer on the track above. He decided (2026-12-15): once the layer is made, delete the files that only serve to make it again; keep the manifest only when it carries something else; add no setting to keep them.

## Decision

1. **After every made layer the cursor file and its shapes are deleted.** Once the layer file is written and synced to disk and listed in the manifest (written to a temporary name, synced, then renamed), the cursor file named by the manifest's master entry is read for its shape names; each listed PNG (plain names only, the `LayerJob::of` rule) is removed from the shapes folder, whose name derives from the cursor file's name (`<stem>.cursors/`), then the folder with a plain `remove_dir` (a file the cursor file does not name keeps it), then the cursor file. A removal that fails is logged (`warn`, Area::Record) and left; the take and the layer are not failed for it. This holds for every path that makes a layer: the worker at stop today, and the next-start offer for owed layers and `recording.render_cursor` when they are built (ADR-0247 decisions 9 and 11) run the same clean-up.
2. **The manifest is deleted too when it carries nothing else.** It stays when the recording has an editor project written at stop, a marker, or any file besides the master and the layer (separate video, audio or image files); then the master entry's `cursor` key is dropped, so no reader looks for the deleted file and the layer counts as made (not owed). Pauses and `[[skipped]]` entries alone do not keep it: the layer already has the pauses taken out, and a skip is reported by the notice at record start.
3. **When the layer is made but the editor project is not written,** the manifest stays (it names a project to write, decision 2) and the cursor data still goes: the layer is listed, so it is not owed, and `project.export` can write the project again from the kept manifest. The window shows why the project is missing.
4. **Nothing is deleted when the layer is not made.** A failed render, a stopped one (a quit, *Quit anyway*), *Make the layer when recording stops* turned off, or a layer that never started keeps every file, so the layer stays owed and can be made later, as ADR-0247 decision 9 says.
5. **No setting.** There is no "keep the cursor data" option (owner). A made layer is not rendered again, so its style is the one in force at stop: today the default style (the Settings card has no style rows yet; ADR-0247 decision 9's style schema adds them, chosen before the take).
6. **A take RBS names never leaves more than one file loose** (owner, 2026-12-15). It applies to takes whose file RBS names (the window's Record, `record.start`, *Record when the stream starts*); `record.start_to_file` promises the exact path, so its take is written there and never moved (MCP, Stream Deck, `device-check live`). A take that writes files beside its master from the start (a main take with the cursor track on, or any take with the editor project setting) records into a new folder `<file stem>/` in the recordings folder, holding the master under its usual file name and everything beside it; the folder must not exist yet (the separate-files rule, ADR-0086), and a refused start removes it. A plain take that gets a manifest only from markers (known only once a marker is added) has its master and manifest moved into `<file stem>/` at stop, after the manifest is written; the stop reports the moved path. A failed manifest or chapter write skips the move; a move that fails half-way moves the master back and removes the folder; an existing `<file stem>/` skips the move with a warning (and refuses a start that would record into it); a crash between the two renames leaves the files apart, with no data lost. Which case a take is in is kept as host state from its start, not guessed from folder names. A take with separate files keeps its ADR-0086 folder. `project.export` finds a take in such a folder by the folder name or by the file name.

## Consequences

- A plain take with the cursor track leaves one folder with two videos: the master and its `.cursor.mov`. With markers, separate files or an editor project it also keeps its manifest, as it would without the cursor track.
- `project.export` of a cursor take whose manifest was removed answers `not_found`, and its text now names that case.
- A take that would leave more than one file is always a folder, so the recordings folder holds one entry per take that has extras.
- A layer cannot be re-styled after it is made; a user who wants another look records again or styles the layer in the editor (opacity, scale with the track).
- The later edited-timeline layer (ADR-0247 decision 10) needs the cursor data; building it means a new decision about keeping that data.
- Tests: a made layer removes the listed shapes, the shapes folder, the cursor file and a manifest with nothing else; a file the cursor file does not name keeps the folder; a manifest with a separate file or an editor project stays without the master's `cursor` key and the layer is not owed; a failed editor project still clears the data and keeps the manifest; a failed or stopped render removes nothing; a cursor or editor-project take records into its folder and `project.export` finds it; a plain take with a marker is moved into its folder at stop.

## Alternatives considered

- **Keep everything (ADR-0247).** Allows re-styling and the edited-timeline layer later; the owner prefers a clean folder, and the data is small but confusing next to the videos.
- **Move the data into one folder.** Keeps re-styling possible with a tidier folder; not chosen by the owner.
- **Delete with a Settings switch to keep the data.** More UI for a rare need; the owner chose no setting.

## Review

### Independent review, 2026-12-15 (on d76e006)

Accept with changes, no second round needed after them: (1) sync the layer file before the data goes and the manifest's temporary file before its rename; (2) remove only the PNGs the cursor file names, then a plain `remove_dir`, and name the shapes folder from the cursor file; (3) say that the style is the default until the card has style rows; (4) `project.export` of a cursor take whose manifest was removed answers `not_found`, with text and spec updated; (5) decision 1 covers every path that makes a layer; (6) decide the made-layer-but-no-project case. All six are in the text above (decisions 1, 3, 5 and the consequences). Decision 6 (the take folder) was added after the review at the owner's request (2026-12-15).

### Independent review of decision 6, 2026-12-15 (on 6edfae9)

Accept with changes, no further round: (1) an exact path from `record.start_to_file` is kept (blocking); (2) a half-way move rolls back (blocking); (3) an existing folder is logged and refuses a start into it; (4) the case is host state, not a name comparison; (5) docs: the files spec sentence, ADR-0089's status line, the failure and crash cases. All five are in the text and code.

### Owner approval

Salih accepted ADR-0255 on 2026-12-15 (decision card), after checking the take folder on his Mac build.
