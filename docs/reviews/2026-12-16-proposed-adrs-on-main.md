# Review of Proposed ADRs whose code is on main (2026-12-16)

Independent review (a fresh AI session with no part in writing these ADRs or their code), against `main` at `131e102`. For each ADR: does the code match the text, what is missing, the risks, and a verdict. The owner decides; nothing here changes a status by itself.

Outcome: the owner accepted ADR-0226, 0227, 0228 and 0232 on 2026-12-16; the text changes asked below were made in the same change. ADR-0189 stays Proposed.

| ADR | Title | Verdict |
| --- | --- | --- |
| [0226](../adr/0226-small-view-touches.md) | Small view touches | **Accept** (two small text fixes) |
| [0227](../adr/0227-sample-scenes-and-profiles-in-the-package.md) | Sample scenes and profiles | **Accept with changes** (note the ADR-0238 amendment, fix one command) |
| [0228](../adr/0228-preview-zoom.md) | Preview zoom | **Accept with changes** (split into phase 1, built, and phase 2, owed) |
| [0232](../adr/0232-smart-alignment-guides.md) | Smart alignment guides | **Accept with changes** (record this review, drop the P15 line) |
| [0189](../adr/0189-address-source-placements.md) | Address source placements | **Keep Proposed, not built**; needs a need check and a rewrite before any build |

## ADR-0226: small view touches

**Matches the code.**

- Decision 1: `rbs-ui/src/projector.rs` has `Window`, `Exact`, `Long(n)`, `Canvas`, `Fill`, stored as `size=long:<side>`, `size=canvas`, `size=fill`; an unknown value reads as Window. `fitted_size` keeps the canvas shape and cuts down to the visible area. Registry `ui.projector.size`, API `ui.projector.set_size` (`UI_METHODS`).
- Decision 2: `transform::Guides` (95 % and 90 % frames, 3 × 3 grid, centre lines), drawn as `MarkKind::Guide` on the native layer. `StudioUi::guide_marks` builds nothing while `Guides::any()` is false. Main canvas only (`refresh_marks` draws them only when `marks_on() == Main`). Not saved.
- Decision 3: the status bar pickers and the disk-left text (`main_window.slint` `disk-left`, shown only while recording) are in place.
- Decision 4: `ui.preview.toggle_guide` and `ui.projector.set_size` are `ui.*` methods, not in the schema.

**Small fixes (text only).**

- "A layer takes 48 marks" is stale: the shared layer now holds 56 (`rbs-gpu` `share/geometry.rs` `MAX_MARKS`), raised for ADR-0232. The ui-design-system line (`outputs-and-live-controls.md`) says the same and should name the alignment marks too.
- Cmd/Ctrl+K from every window was shipped in the same batch but belongs to ADR-0069 and the shortcuts spec (`shortcuts.md`), not to this ADR. Nothing to change here.

**Risks.** None found. Every feature is off by default and builds nothing while off (rule 10).

**Verdict: accept.**

## ADR-0227: sample scenes and profiles

**Matches the code.** `samples/` (profiles, scenes, README) ships from every script the ADR names: `tools/package/package.sh` and `package.ps1`, `crates/rbs-app/macos/bundle.sh` (before signing), `tools/dev/build.sh` and `build.ps1`. `RBS_SAMPLES_DIR` is read in `rbs-app` `samples.rs` and documented in `tools/dev/README.md` and the user-data spec. The first-run switch (`first_run.rs`) and `ui.collection.add_samples` (registry entry, `UI_METHODS`, `EntryOp::AddSamples`) go through one `add_samples` path. The format-policy test (`samples::format_policy`) and `rbs-studio-host` `tests/sample_profiles.rs` guard the files.

**Gaps.**

1. ADR-0238 (Accepted) amends decision 3 and the rejected alternative "relative media paths": `samples/media/rbs-stinger.png` (1.3 MB) now ships and is copied into `sample-media/`. ADR-0227 should name the amendment in its header so a reader does not trust decision 3 alone.
2. Decision 8 tells you to regenerate with `cargo test -p rbs-app --lib samples::format_policy`. CLAUDE.md (gate, step 1) now forbids `-p` for `rbs-app` (out of memory in the cloud). It should read `RBS_REGEN_SAMPLES=1 cargo nextest run --workspace -E 'package(rbs-app) & test(/samples::format_policy/)'`; the same text in the `format_policy` doc comment should change with it.
3. The first-run row has no dark screenshot (the owner had asked for one build and one approval). It belongs on the next device build checklist, not before acceptance.

**Risks.** Low. Samples are read only after a user action and go through the normal import and upgrade code.

**Verdict: accept with changes** (gaps 1 and 2 in the acceptance docs change; gap 3 as an owner check).

## ADR-0228: preview zoom

Phase 1 is on main (`0b00b0a`, owner checked on the Mac on 2026-12-06). The ADR text describes the full design, so code and text differ in many places.

**Built and matching.**

- Fit, 50, 100, 200; 100 % is one canvas pixel per physical pixel (`view_state.rs` `set_zoom_choice` divides by the window's scale).
- Zoom submenu (`ui.preview.zoom`), window-only `ui.preview.set_zoom` in `UI_METHODS`, the level chip in the panel title row that returns to Fit, nothing extra at Fit.
- `PreviewLayer::set_view` on macOS (`share/layer.rs`, `masksToBounds` only while zoomed) and Windows (`share/win/layer.rs`), so the Fit path is the old path (decision 10).
- `Viewport` zoom and pan, so marks, guides and hit tests follow (decisions 6, 11), with a unit test in `transform.rs`.
- Zoom returns to Fit when the canvas size changes.

**Not built or built differently.**

| Decision | ADR text | Code |
| --- | --- | --- |
| 9 | Sharp second layer at canvas size while needed | Not built; zoom above 1280 is a soft upscale (spec says so) |
| 7, 18 | Performance gate before merge | Not measured |
| 13 | Registry id `ui.preview.zoom_to` | `ui.preview.zoom` |
| 13 | Ctrl/Cmd+wheel zooms around the pointer, ×1.1 per notch, snaps to the four levels, pinch | Ctrl/Cmd+wheel steps Fit, 50, 100, 200; the picture stays centred; no pinch |
| 13 | 100 % recomputed when the window moves to another display | Scale is captured when a level is chosen |
| 3 | Middle-button drag pans | Not built; the wheel pans |
| 12 | Pan keeps at least a quarter of the panel showing picture | The picture never moves past its edge |
| 14 | Reset on collection switch, studio restart, panel close | Only the canvas-size reset found in code |
| 19 | Manual Windows check of clip, covers and marks | Not done |

The ui-design-system spec line also says the levels are "of the canvas in logical pixels", while the code and decision 1 use physical pixels. The spec is wrong.

**P15.** Phase 1 changes only the UI-side layer files, which `hot-paths.md` puts outside the engine's hot path, so phase 1 needs no numbers. The sharp picture of phase 2 is a load on the "Preview export" hot-path row and needs the gate of decision 18 and the owner's sign-off.

**Risks.** The soft picture at 200 % may read as a bug to a new user; the chip tooltip or spec text already says why. The Windows clip has not been seen on a device.

**Verdict: accept with changes.** Add a short "Phases" section: phase 1 = what is built (the table's right column), accepted now; phase 2 = decisions 9, 13 (pointer-anchored wheel, snap, pinch, display change), 3, 12, 14 and the gate of 18, merged only with numbers and the owner's sign-off. Change decision 13's id to `ui.preview.zoom` and fix the spec's "logical pixels". Add the Windows zoom check to `docs/ui/owner-checks.md`.

## ADR-0232: smart alignment guides

**Matches the code.** `rbs-ui/src/align.rs` is one candidate list (the canvas is one target), nearest line per axis within the snap distance, edges, centres and sizes (decisions 1, 2). `StudioUi::align_targets` takes visible pictures, locked ones included, a rotated one as its bounds (decisions 3, 4); `PreviewEdit` freezes the targets without the dragged sources at press, so each pointer event is one loop (decision 7). "Align to other sources" sits in the Guides submenu, on by default, not saved (decision 5); off builds no target list. `MarkKind::Align` in the new token `color.guide.align` (in `tokens.rs`, `tokens/theme.rs`, the design system spec) (decision 6). Tests in `align.rs` and `preview_edit.rs` cover edges, centres, sizes, the canvas, off and Ctrl.

**Gaps.**

1. The header says "Review: none yet". This document is that review; the header should point here.
2. "Device numbers owed, P15": the search runs on the UI thread per pointer event while a drag runs, which is not a row of `hot-paths.md`. The cloud numbers (1.8 µs at 200 sources) are enough; the P15 line can go.
3. The saved Settings switch is "left for later" by decision 5 itself, so it is not a gap of this ADR.
4. Small bug outside the ADR's own lines: where no native layer shows the picture, the toolkit draws marks itself (`studio.slint`, "Where no layer shows the picture"), and that fallback colours `MarkKind::Guide` (kind 4) in the accent colour instead of `text.secondary`. Only reached where no native layer exists (Linux). A one-line fix.
5. `control-api/clients.md` lists `ui.preview.toggle_guide {guide}` as `safe`, `grid`, `centre`; the code also takes `align`.
6. Rule 13: the marks are sublayers of the preview layer, which already follows the panel's visibility, so they hide with it. No test of its own folds the panel around an alignment mark; low risk, since the marks exist only during a drag.

**Risks.** Low. Nothing runs outside a drag; Ctrl and the menu switch turn it off.

**Verdict: accept with changes** (gaps 1, 2 and 5 in the acceptance docs change; gap 4 as a small fix PR).

## ADR-0189: address source placements

**Status.** Proposed, `implementation.toml` "not started", and that is correct: `SetItemBox` (`rbs-api/src/request.rs`) has no `item` field, the window still selects by source id (`Sources.selected-source`), and the specs mark the contract "Proposed; not implemented" (`scene-model.md`, `ui-design-system.md`, `control-api/items.md`).

**Findings.**

- The protocol number in the specs ("Planned protocol 1.115") and in decision 10 ("currently 1.111") are long taken; main speaks 1.152. Any build takes a fresh number from `cargo xtask next protocol`.
- Region paste is still an open owner question (Review section).
- ADR-0204 step 2 depends on it.
- It predates rule 21 (need check). How often a user places one source twice in one scene, and how often the wrong placement is edited, is not shown.

**Verdict: keep Proposed and not built.** Before any work: a need check (rule 21), then a rewrite against today's API, then an independent review of the contracts. Nothing to change on main now.
