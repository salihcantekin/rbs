# ADR-0252: Timed show and the eye with enter and exit motion

- Status: Accepted (decisions 10 and 14 superseded in part by ADR-0261; decisions 1 and 2 superseded in part by ADR-0272)
- Date: 2026-12-15
- Deciders: Salih (owner)
- Builds on: [ADR-0105](0105-timed-show.md), [ADR-0100](0100-configurable-glide-duration-and-easing.md), [ADR-0065](0065-global-sources-and-safe-source-removal.md), [ADR-0107](0107-temporal-sources-sleep-when-hidden.md), [ADR-0193](0193-simple-group-show-and-scroll-resources.md), [ADR-0013](0013-zero-cost-when-unused.md)
- Fulfils ADR-0105 decision 10, which left motion to a later change. Supersedes in part, on acceptance: ADR-0105 decision 3 (a second Show now ends the cue early, decision 13).

## Context

Timed show (ADR-0105) draws a hidden item for `show_for_ms` without touching the undo stack. It is the RBS answer to vMix overlay channels: a sponsor, arrow or lower third waits hidden and appears on a key. The owner (2026-12-15, after the vMix comparison) chose to make it more useful instead of adding overlay channels.

The gap is that it is a hard cut: the item pops on and off, and so does an item turned on or off with the eye. ADR-0105 decision 10 left fade and slide to a later hot-path change on top of ADR-0100. Every live tool fades lower thirds; a pop looks like a mistake on air.

What exists already:

- The compositor already animates a layer's opacity and box on the render tick: `rbs_gpu::node::Fade { from, start, duration, easing }` and `Slide { from, start, duration, easing, from_crop }` (ADR-0100 scene-change fade-ins and slides, ADR-0128 transitions, ADR-0140 stinger). No new shader or pass is needed for fade, slide or zoom.
- A cue that must survive a scene change is already possible: a hidden item in the canvas's global scene (ADR-0065) with `show_for_ms` is drawn on whatever scene is on air, so Show on it behaves like a vMix overlay channel. The owner's need check (2026-12-15) dropped a separate "stay through scene changes" option for that reason.
- Cues are host-session state on the studio clock (`ShowCues` in `rbs-record` `timed_show.rs`, its `Studio` operations in `studio/cues.rs`), with one wake for the soonest deadline and nothing armed while the map is empty (P13). Held program copies ([ADR-0124](0124-pause-recording-and-hold-stream.md)) and outgoing transitions capture cue sets.

Constraints: the render tick is a hot path (P6, P15); unused features cost nothing (P13); the scene document and control API are contracts (ADR-0014); `rbs-gpu` does not depend on `rbs-scene` (P1); visible changes to the existing Timed show section need the owner's approval (CLAUDE.md rule 16).

## Decision

1. **An item may store a show style.** `SceneItem` gains `show_style: Option<ShowStyle>`. `ShowStyle { enter: ShowMotion, exit: ShowMotion }`. `ShowMotion { kind: String, duration_ms: u32, easing: GlideEasing, direction: SwipeDirection }`: `kind` is a type id, built in `"cut"`, `"fade"`, `"slide"` and `"zoom"`; `duration_ms` in `0..=MAX_GLIDE_MS` (5000); `GlideEasing` (ADR-0100) and `SwipeDirection` (ADR-0128, read only by `"slide"`) are reused, no new enum. `None` means cut in and out: today's behaviour, byte for byte. An unknown `kind` loads as cut and keeps its id on save. The motion's fields are declared as an `rbs-params` schema (ADR-0213), used by the Properties rows and the API. Edit: `set_item_show_style(item, Option<ShowStyle>)`, one undo step, refused with `InvalidShowStyle` out of range. Group Show (ADR-0193) uses each member's own style.
2. **What each kind draws.** `rbs-record`'s layer build (the code that turns flattened layers into `NodeLayer`s, beside `studio/glide.rs`; `rbs-studio-host` never touches layers) maps a motion to the layer's existing compositor fields; `rbs-gpu` gains no type and no pass:
   - `fade`: `Fade { from: 0 }` to the item's opacity on enter; from the opacity to 0 on exit.
   - `slide`: a `Slide` from (enter) or to (exit) the item's canvas bounding box (rotation included) moved just past the canvas edge `direction` names, the opacity unchanged.
   - `zoom`: a `Slide` from or to that box scaled to `ZOOM_FROM` (0.6) about its centre, with a `Fade` as above.
   - `cut` or `duration_ms` 0: no field set.
   An exit of kind K is the reverse of an enter of kind K, with the exit's own duration and easing. Show fades use the chosen easing (the "fade-ins stay linear" rule of ADR-0100 is for scene changes only). The offset and scale come from the item's box and apply to every layer under its path. A member of a group with group Scroll (drawn into a `GroupSpan`) has `slide` and `zoom` refused (`InvalidShowStyle`), since the span window would clip them; `fade` is allowed.
3. **Motion record.** Layer lists are rebuilt without state on every studio update, so the fields must be re-applied each time. `Studio` keeps, next to `Glide`, a `ShowMotions` map `ItemId -> { phase: Entering | Leaving, start, duration, kind, easing, direction, from_opacity, from_transform, from_crop }`, filled when a motion starts and read by every layer build (`paint_layers`, `move_layers`). An entering record is dropped lazily at the first rebuild after its end, with no wake. The map is empty while nothing moves, and an empty map skips the lookup (P13).
4. **A cue has a leaving phase.** `ShowCues` entries gain an explicit phase: `Shown { deadline }` or `Leaving { end, from_eye: bool }`. When a `Shown` deadline passes and the item has an exit motion, the entry becomes `Leaving` until `deadline + exit.duration_ms`. A leaving item stays in the cued set, so it is drawn and kept Active (ADR-0107) with its exit record. The map keeps one wake for the soonest instant. Remaining-time reporting (`cue_remaining_ms`, `publish_cues`) counts only `Shown`; `Update::Cues` carries the phase so the Sources row can say "Leaving". Show on a leaving item (timed or eye) with `show_for_ms` starts the enter from the opacity and box it has at that instant, so it never jumps.
5. **The eye uses the same motion (owner, Q1, 2026-12-15).** On a scene shown on Program or Preview (ADR-0105 decision 5), `visible` turning on plays the enter motion and turning off plays the exit motion. The eye stays an undoable document edit, written at once; only the drawing animates.
   - One hook detects it: a diff of `visible` on items reachable from the shown scenes, run after each edit and each undo or redo, and skipped on load, collection replace and collection switch. It covers every write path: `set_item_visible`, the group eye (`group_flags`) and history.
   - Eye on: an `Entering` record from the current opacity and box; an eye-on during a cue drops the cue as today (ADR-0105 decision 3).
   - Eye off: a `Leaving { from_eye: true }` cue entry for `exit.duration_ms` (a new `ShowCues` entry point, since `show` needs `show_for_ms`) and its record.
   - Sound on eye-off follows decision 15. A scene change, a scene not shown and a load draw no eye motion. Removing an item draws no exit.
6. **Scene changes and other animations.** A layer has one `Fade` and one `Slide`, and glides, transitions and the stinger already write them. Rule: when a scene change, studio-mode Take or push Swipe starts while a show motion runs, the motion is frozen at its current value, that value becomes the `from` of the glide or transition, and the show record ends. A push Swipe composes its shift onto the item's current box instead of replacing its `slide`. Outgoing captures (`capture_outgoing_cues`), held captures and the restart handover carry the phase, start and from-state, not only the id and deadline (`HeldShowCues::rebased` and `snapshot_remapped` rebase and remap them too).
7. **Layer hand-over.** `rbs-gpu`'s `take_list` holds a new list up to `HOLD_LIMIT` (1 s) while a producer is not linked and then delays every fade and slide in it. That must not replay or pop a running motion: the delay applies only to layers whose producer was waiting, and a leaving end removes its layer only after the compositor applied the list that started the exit (or at `end + HOLD_LIMIT` at the latest).
8. **Document format and control API.** `show_style` is an optional item key, written only when set, under the next free scene format at implementation time (`cargo xtask next scene-format`, `bump-format` skill); older builds refuse the new file without touching it (P9). `item.set_show_style { item, show_style: null | {...} }`, `control` scope, undoable, `OFF_AIR` in the on-air check (it changes nothing on air by itself), under the next free protocol minor (`cargo xtask next protocol`, `add-api-method` skill). `source.list` carries `show_style` when set. Both changes are additive for clients. `item.show` and `item.set_visible` keep their effect classes (ADR-0052).
9. **Hot path and zero cost.** The render tick already evaluates `Fade` and `Slide`; nothing is added there for a layer without them, but a sliding layer takes the slower `sliding` path and any running fade or slide makes the compositor redraw every tick (hot-paths.md, 2026-11-23). The implementation PR measures `CompositorNode::process` and `frame_1080p` with 0 and 8 layers fading and sliding, and the control-thread layer build; carries `hot-path-review`; and needs a human maintainer's approval (P15). Tests: no `show_style` gives byte-identical layer lists and the same wakes; a finished exit at opacity 0 does not keep the compositor redrawing.
10. **UI.** Properties › Timed show (existing UI, rule 16: proposal and dark screenshots before merge) gains **Appear** and **Disappear** rows rendered from the motion's `rbs-params` schema (kind, duration, direction for slide), with easing as an advanced row (U2). The summary says the motion also applies to the eye. Tokens only (rule 15). Glossary: "Appear", "Disappear".
11. **Rule 19.** The kind is a type id with four built-in recipes in one host function, and the fields are an `rbs-params` schema. When the transition registry of ADR-0162 lands, show motions register there by the same ids, with no format change. Until then no other code may `match` on the kind.
12. **Out of scope.** Keeping a scene-local cue through a scene change (use a global item, ADR-0065), repeating a cue on a timer (an ADR-0200 automation action can call `item.show` later), sound ramps, more easing curves, and keyframed item states (a separate, parked "sequence steps" proposal, which should reuse `ShowMotion` if it comes back).
13. **A second Show ends the cue early (owner, Q2, 2026-12-15).** Show on an item whose cue is `Shown` turns it `Leaving` at once and plays Disappear (with no exit motion, it hides at once). Show on a `Leaving` item starts it again (decision 4). This supersedes ADR-0105 decision 3's "mid-cue Show restarts the deadline"; restart is dropped, `item.show` gains no parameter. Group Show (ADR-0193) follows the same rule per member.
14. **Default motion (owner, Q4, 2026-12-15).** An item with no `show_style` keeps the cut, for timed show and the eye. When Show for is set on an item for the first time (from none to a value) and it has no style, the same undo step also sets Fade 300 ms in and out with Ease in-out.
15. **Sound on eye-off stops at once (owner, Q5, 2026-12-15).** An eye-off `Leaving { from_eye: true }` entry counts for the picture only (`cued_drawn_sources` leaves it out), so the source is silenced as today when the eye closes. A timed cue's exit keeps its sound until the exit ends (ADR-0105 decision 6).

## Consequences

- Timed lower thirds and sponsors, and items turned on and off with the eye, fade, slide or zoom without any new GPU code.
- A hidden global item plus timed show plus motion covers the vMix overlay channel use without a new panel or a new concept.
- Cost: one optional item key, one extra wake per cue or eye-off with an exit motion, a per-frame redraw while a motion runs; nothing for items without a style.
- Harder: the cue map gains a phase, a motion map sits beside the glide, and held copies (ADR-0124), outgoing captures and the restart handover carry motion state. Undoing this in a year means dropping one stored key (kind stored by id) and one API method.
- Follow-ups: scene-model spec (`show_style`), recording/studio spec (leaving phase, eye motion), control-api spec, studio-panels spec (Timed show rows), glossary (not `docs/ui/owner-checks.md`: this changes an existing section).

## Reference tools (CLAUDE.md rule 17)

- **vMix** has four overlay channels with an in/out transition each; an input on a channel stays through cuts. A channel holds one input at a time, so two timed graphics need two channels, and the transition belongs to the channel, not to the graphic.
- **OBS Studio** has per-item Show/Hide transitions on the eye, but no timed show; timing needs a plugin or a macro, and the item is cut off by a scene change unless it is in a nested scene added to every scene.
- **RBS by this decision:** the motion belongs to the item and applies to the eye and timed show alike, any number of items can run at once, a global item stays through cuts, timing and motion need no plugin, and nothing costs anything while no cue runs.

## Alternatives considered

- **Overlay channels like vMix.** A second way to put pictures on air beside scenes and global sources; owner rejected it on 2026-12-15 in favour of this.
- **A collection-wide show motion only.** Simple, but a sponsor wants a fade while an arrow wants a slide; per item, with a default, costs the same.
- **A per-item "stay through scene changes" option.** Drafted first; dropped in the owner's need check (2026-12-15) because a hidden global item with timed show already does it.
- **Per-item transition settings (a `TransitionKind` subset with `SwipeSettings`).** Close in shape, but transition kinds describe whole-canvas changes (stinger, crossfade through a colour) that make no sense on one item; the show motion reuses `SwipeDirection` and `GlideEasing` instead.
- **Eye motion first, no cue phase.** Smaller, but timed show is the main use and would still pop at its end; both share the motion record, so splitting saves little.
- **A new compositor pass for motions.** Not needed: `Fade` and `Slide` already cover fade, slide and zoom.

## Review

Owner need check: Salih, 2026-12-15: motion only, eye uses the same motion (Q1 yes), carry dropped.

Reviewer: independent AI session (fresh context; given only this ADR, principles, related ADRs, specs and code)
Date: 2026-12-15
Verdict: changes requested
Concerns:
1. Motion state has nowhere to live: layer lists are rebuilt without state, `ShowCues` keeps only deadlines, eye-on has no carrier. -> resolved: decision 3 (a `ShowMotions` record beside `Glide`, applied on every build, entering records dropped lazily) and decision 2 names `rbs-record`'s layer build.
2. `take_list` delays every fade and slide in a held list (ADR-0199), so a running exit can jump back and end with a pop. -> resolved: decision 7 (delay only layers whose producer waited; leaving end waits for the applied list, `HOLD_LIMIT` at most); test with an exit while another producer joins.
3. One `Fade` and one `Slide` per layer, already written by glides, transitions, push Swipe and stinger; no precedence. -> resolved: decision 6 (a running motion freezes into the glide or transition `from`; push Swipe composes; captures carry the motion); tests for Move and push Swipe during a motion.
4. Eye-off as a leaving cue mixes meanings in remaining-time reporting; no entry point; eye write paths unnamed. -> resolved: decision 4 (explicit phase, `Update::Cues` carries it, only `Shown` counts) and decision 5 (one visible-diff hook after edits and undo/redo, skipped on load and switch; `group_flags` included; new entry point).
5. Eye-off would keep sound up to 5 s then cut: a change to the existing eye. -> resolved by the owner (Q5): decision 15, sound stops at once on eye-off.
6. Groups with Scroll spans and nested layers are not covered by "the item's box". -> resolved: decision 2 (offset from the item's canvas bounding box applied to every layer under its path; slide and zoom refused for Scroll-group members). Nested scenes are not in valid collections (ADR-0188), so only groups apply.
7. Rule 19: new closed enum, `Edge` duplicating `SwipeDirection`, hand-built UI options. -> resolved: decision 1 (kind as a string type id, unknown loads as cut and is kept; `SwipeDirection` and `GlideEasing` reused; `rbs-params` schema) and decision 11; `TransitionKind` weighed under Alternatives.
8. Wrong facts: `ShowCues` file, `item.show { restart }` does not exist, ADR-0253 cited by number, "exit is the enter backwards", show fades vs linear rule. -> resolved in Context, decisions 2 and 12, and Q2.
9. Wrong thing measured; per-tick redraw while moving not stated. -> resolved: decision 9 (measure `CompositorNode::process` and `frame_1080p` with 0 and 8 moving layers; test that a finished exit stops redraws).
10. Held and restart carry-over, on-air class of `item.set_show_style`, item removal. -> resolved: decision 6 (rebase and remap phase, start and from-state), decision 8 (`OFF_AIR`), decision 5 (removal draws no exit).
11. Alternatives (per-item transition settings, eye-only first step) and semver impact missing. -> resolved: both under Alternatives; decision 8 and Consequences state the additive protocol change, the refused older file and the cost of undoing.

Owner answers: Salih, 2026-12-15, "önerilerini uygulayalım" ("let's apply your recommendations"): Q2, Q4 and Q5 as recommended, written as decisions 13 to 15.

Owner acceptance: Salih, 2026-12-15: "Accepted yap ve ayrı bir branchte çalışmaya başla" ("mark it Accepted and start work on a separate branch").
