# ADR-0255: Keep only the two videos after the cursor layer is made

- Status: Proposed
- Date: 2026-12-15
- Deciders: Salih (owner)
- Supersedes: in ADR-0247, the parts of decision 9 that keep the cursor file for later (*Re-render cursor layer* with another style, owed renders found from the cursor file after a successful render), the re-render part of decision 11 (`recording.render_cursor` re-rendering a made layer) and the *Re-render the last recording's layer* row of decision 12; decision 10 (a later layer for the edited timeline) can no longer read a deleted cursor file and needs its own decision when it is built. Every other decision of ADR-0247 and ADR-0249 stands.
- Touches when built: the studio host's `cursor_layer.rs` (the clean-up after a successful render), `recording/files.md` (what stays in the folder), the ADR-0247 Settings card text if it mentions re-rendering

## Context

A main-canvas take with the cursor track on leaves five things in the recording folder: the master (cursor-free), the cursor layer `.cursor.mov`, the cursor file `.cursor.jsonl`, the shapes folder `.cursors/` and the manifest `.rbs.toml`. ADR-0247 keeps the cursor file and shapes so the layer can be rendered again with another style, made later when a render was stopped, and one day rendered for an edited timeline.

After his Mac take (2026-12-15) the owner asked why the folder holds more than two videos. The layer already has the pauses taken out and starts at the master's first frame (fixed the same day), so the master and the layer are enough to edit: both go on the timeline from their first frame, the layer on the track above. He decided (2026-12-15): once the layer is made, delete the files that only serve to make it again; keep the manifest only when it carries something else; add no setting to keep them.

## Decision

1. **After a successful render the cursor file and the shapes folder are deleted.** When the worker has written the layer, listed it in the manifest and (when asked) written the editor project, it removes `<stem>.cursor.jsonl` and the folder `<stem>.cursors/`. Only the two names the manifest's master entry gives are removed (the same plain-name rule as `LayerJob::of`, so nothing outside the recording folder is touched); the folder holds only the PNGs the writer made. A file that cannot be removed is logged (`warn`, Area::Record) and left; the take and the layer are not failed for it.
2. **The manifest is deleted too when it carries nothing else.** It stays when the recording has an editor project written at stop, a marker, or any file besides the master and the layer (separate video, audio or image files); then the master entry's `cursor` key is dropped, so no reader looks for the deleted file and the layer counts as made (not owed). Pauses and `[[skipped]]` entries alone do not keep it: the layer already has the pauses taken out, and a skip is reported by the notice at record start.
3. **Nothing is deleted when the layer is not made.** A failed render, a stopped one (a quit, *Quit anyway*), *Make the layer when recording stops* turned off, or a layer that never started keeps every file, so the layer stays owed and can be made later, as ADR-0247 decision 9 says.
4. **No setting.** There is no "keep the cursor data" option (owner). The style of the layer is therefore chosen before the take, in the Settings card (ADR-0247 decision 9's style schema); a made layer is not rendered again.

## Consequences

- A plain take with the cursor track leaves two videos: the master and its `.cursor.mov`. With markers, separate files or an editor project it also keeps its manifest, as it would without the cursor track.
- A layer cannot be re-styled after it is made; a user who wants another look records again or styles the layer in the editor (opacity, scale with the track).
- The later edited-timeline layer (ADR-0247 decision 10) needs the cursor data; building it means a new decision about keeping that data.
- Tests: a successful render removes the cursor file, the shapes folder and a manifest with nothing else; a manifest with a marker, a separate file or an editor project stays without the master's `cursor` key and the layer is not owed; a failed or stopped render removes nothing.

## Alternatives considered

- **Keep everything (ADR-0247).** Allows re-styling and the edited-timeline layer later; the owner prefers a clean folder, and the data is small but confusing next to the videos.
- **Move the data into one folder.** Keeps re-styling possible with a tidier folder; not chosen by the owner.
- **Delete with a Settings switch to keep the data.** More UI for a rare need; the owner chose no setting.

## Review
