# ADR-0252: Timed show with enter and exit motion, and cues that stay through scene changes

- Status: Proposed
- Date: 2026-12-15
- Deciders: Salih (owner)
- Builds on: [ADR-0105](0105-timed-show.md), [ADR-0100](0100-configurable-glide-duration-and-easing.md), [ADR-0065](0065-global-sources-and-safe-source-removal.md), [ADR-0107](0107-temporal-sources-sleep-when-hidden.md), [ADR-0193](0193-simple-group-show-and-scroll-resources.md), [ADR-0013](0013-zero-cost-when-unused.md)
- Supersedes in part, on acceptance: ADR-0105 decision 5 (a cue draws only on a shown scene) for items with decision 4 below; decision 3 below fulfils ADR-0105 decision 10, which left motion to a later change. Open question Q2 may also supersede ADR-0105 decision 3 (what a second Show does).

## Context

Timed show (ADR-0105) draws a hidden item for `show_for_ms` without touching the undo stack. It is the RBS answer to vMix overlay channels: a sponsor, arrow or lower third waits hidden in the scene and appears on a key. The owner (2026-12-15, after the vMix comparison) chose to make it more useful instead of adding overlay channels. Two gaps stand out:

1. **It is a hard cut.** The item pops on and off. ADR-0105 decision 10 left fade and slide to a later hot-path change on top of ADR-0100. Every live tool fades lower thirds; a pop looks like a mistake on air.
2. **A cue dies with its scene.** ADR-0105 decision 5 draws a cue only while the item's scene is shown. Switching scenes during a 10 second sponsor cuts the sponsor off. vMix overlays survive a cut because they are not part of the scene.

What exists already:

- The compositor already animates a layer's opacity and box on the render tick: `rbs_gpu::node::Fade { from, start, duration, easing }` and `Slide { from, start, duration, easing, from_crop }` (ADR-0100, scene-change fade-ins and slides; ADR-0128 transitions; ADR-0140 stinger). No new shader or pass is needed for fade, slide or zoom.
- Global sources (ADR-0065) are drawn on every scene of a canvas. A hidden global item with `show_for_ms` already behaves like a vMix overlay channel: Show draws it on whatever scene is on air, and a scene change does not end it. What is missing there is only the motion (gap 1).
- Cues are host-session state on the studio clock (`ShowCues`, `rbs-record` `studio/cues.rs`), with one wake for the soonest deadline and nothing armed while the map is empty (P13). Held program copies ([ADR-0124](0124-pause-recording-and-hold-stream.md)) and outgoing transitions already capture cue sets.

Constraints: the render tick is a hot path (P6, P15); unused features cost nothing (P13); the scene document and control API are contracts (ADR-0014); `rbs-gpu` does not depend on `rbs-scene` (P1); visible changes to the existing Timed show section need the owner's approval (CLAUDE.md rule 16).

## Decision

1. **An item may store a show style.** `SceneItem` gains `show_style: Option<ShowStyle>`. `ShowStyle { enter: ShowMotion, exit: ShowMotion, carry: bool }`. `ShowMotion { kind: ShowMotionKind, duration_ms: u32, easing: GlideEasing }` with `duration_ms` in `0..=MAX_GLIDE_MS` (5000) and `GlideEasing` reused from ADR-0100. `ShowMotionKind` is `Cut`, `Fade`, `Slide { edge: Edge }` (`Left`, `Right`, `Top`, `Bottom`) or `Zoom`, `#[non_exhaustive]`. `None` means `Cut` in and out and no carry: today's behaviour, byte for byte. Edit: `set_item_show_style(item, Option<ShowStyle>)`, one undo step, refused with `InvalidShowStyle` out of range. Group Show (ADR-0193) uses each member's own style.
2. **What each kind draws.** The host maps a motion to the layer's existing compositor fields; `rbs-gpu` gains no type and no pass:
   - `Fade`: `Fade { from: 0 }` to the item's opacity on enter, from the opacity to 0 on exit.
   - `Slide`: a `Slide` from (enter) or to (exit) the box moved just past the chosen canvas edge, in the item's own layout on that canvas, with the opacity unchanged.
   - `Zoom`: a `Slide` from or to the box scaled to `ZOOM_FROM` (0.6) about its centre, together with a `Fade` as above.
   - `Cut` or `duration_ms` 0: no field set, as today.
   An exit is the enter played backwards in time, with the same easing.
3. **A cue has a leaving phase.** When a cue's deadline passes and its item has an exit motion, the cue does not end. It turns into *leaving* until `deadline + exit.duration_ms`. A leaving item is still drawn, heard (ADR-0105 decision 6, the sound ramping with the opacity is not required in this ADR) and kept Active (ADR-0107), with the exit fields on its layer. The cue map keeps one wake for the soonest instant, whether a deadline or a leaving end, so a running cue adds one extra wake and an empty map still arms nothing. Show on a leaving item starts the enter motion from the opacity and box it has at that instant, so it never jumps. Opening the eye during a cue or a leaving phase drops the cue as today (ADR-0105 decision 3).
4. **Carry: a cue may stay through scene changes.** With `carry` set, a running or leaving cue survives a change of the program scene of its canvas. Until it ends, its item is drawn on that canvas above the new program scene's layers and above the global scene's layers, with its layout on that canvas, and it counts as drawn for audio (`visible_sources`) and for Active sources. Rules:
   - Only on the program compositor. A carried cue never appears on Preview of another scene, and a cue started on Preview does not carry to Program (ADR-0105 decision 5 stays for preview).
   - The host passes one live-state argument to flatten, `LiveDraw { cued: BTreeSet<ItemId>, carried: BTreeSet<ItemId> }` (replacing the bare cued set of `flatten_cued`), and each set is looked up only while it is not empty (ADR-0105 decision 8). Later live overlays join this one struct as fields rather than as new arguments (the sequence pose overlay of ADR-0253 is the first). A carried item keeps its own path, so hit testing and selection never pick it on a scene it does not belong to.
   - When the program comes back to the item's own scene, the item is drawn in its own place again and is no longer carried.
   - If the new scene plus the carried layers would pass `MAX_LAYERS`, the carried cue ends at once (a cut) and the host logs a `warn!` under its area. Removing the item or its scene drops the cue, as today.
   - Without `carry`, a scene change ends the cue as today, except that an item with an exit motion plays it during the transition (it is in the outgoing capture already).
   - Items in the global scene never need `carry`: they are on every scene already. The UI hides the switch for them.
5. **Document format.** `show_style` is an optional item key, written only when set, under the next free scene format at implementation time (`cargo xtask next scene-format`, `bump-format` skill). Older formats load with no style. Older builds refuse the new format without touching the file (P9).
6. **Control API.** `item.set_show_style { item, show_style: null | {...} }`, `control` scope, undoable, under the next free protocol minor at implementation time (`cargo xtask next protocol`, `add-api-method` skill). `source.list` carries `show_style` when set. The API has no cue event today and this ADR adds none. `item.show` stays live (ADR-0052).
7. **Hot path and zero cost.** The render tick already evaluates `Fade` and `Slide` per layer; this ADR adds no work there for a layer without them. The host sets the fields on the control thread when a cue starts, turns leaving or ends, never per frame. The `carried` lookup is bounded by running carried cues and skipped while empty. A collection with no `show_style` must produce the same layer list as today. The implementation PR carries `hot-path-review`, before/after numbers of `flatten_cued` and the layer build with 0 and 8 running cues, and a human maintainer's approval (P15).
8. **UI.** Properties › Timed show (existing UI, rule 16: proposal and dark screenshots before merge) gains, under Show for: **Appear** and **Disappear**, each a `Select` (Cut, Fade, Slide, Zoom), a duration `NumberField` in ms, and for Slide an edge `SegmentedControl`; and a **Stay through scene changes** `Toggle` (not for global items). Easing is the collection's Ease in-out unless changed in an advanced level row (U2). Tokens only (rule 15). The Sources row's remaining-time label says "Leaving" during the leaving phase. Glossary: "Appear", "Disappear", "Stay through scene changes".
9. **Rule 19.** Show motions are not a plugin type: each kind is a fixed recipe of the two compositor primitives a plugin could not extend without a layer shader API, which RBS does not have. `ShowMotionKind` is a document enum like `GlideEasing`, `#[non_exhaustive]`, and must not grow a `match` outside the one host function that maps a motion to layer fields. If a later ADR adds per-layer shader effects, motions move into that registry (ADR-0162 decision 8).
10. **Out of scope.** Repeating a cue on a timer (an automation action under ADR-0200 can call `item.show` later), motion for the eye toggle unless Q1 says so, sound ramps, more easing curves, and keyframed item states (the separate "sequence steps" ADR, which should reuse `ShowMotion` for its moves rather than define a second motion type).

## Open questions for the owner

- **Q1. Should the eye use the same motion?** Recommended: yes, on a scene shown on Program or Preview: turning an item on with the eye plays Appear and off plays Disappear, so one style covers both a timed show and a manual on/off. The eye stays an undoable document edit; only the drawing animates.
- **Q2. What does a second Show do while the cue runs?** Today it restarts the time (ADR-0105 decision 3). Recommended: it ends the cue early with Disappear, so the operator has a way out on air; restart stays on the API (`item.show { restart: true }`). This supersedes ADR-0105 decision 3 in part.
- **Q3. Carry default.** Recommended: off for existing items, on by default for an item whose source is a still picture, text or media file the first time Show for is set, since those are the sponsors and lower thirds.
- **Q4. Default motion.** Recommended: an item that has no style keeps the cut (no surprise in existing shows), and setting Show for on an item the first time also sets Fade 300 ms in and out.

## Consequences

- Timed lower thirds and sponsors fade, slide or zoom without any new GPU code, and a sponsor survives a scene change when asked.
- Global sources plus timed show plus motion cover the vMix overlay channel use without a new panel or a new concept.
- Cost: one optional item key, one extra wake per running cue with an exit motion, one more bounded set lookup in `flatten_cued` while a carried cue runs.
- Harder: the cue map gains a phase; held copies (ADR-0124), transitions' outgoing capture and the restart handover (`rebased`) must carry the leaving end and the carry flag too.
- Follow-ups: scene-model spec (`show_style`, flatten with `carried`, rule 6 layer count with carried layers), recording/studio spec (leaving phase, carried draw), control-api spec, studio-panels spec (Timed show rows), glossary (not `docs/ui/owner-checks.md`: this changes an existing section).

## Reference tools (CLAUDE.md rule 17)

- **vMix** has four overlay channels with an in/out transition each; an input on a channel stays through cuts. A channel holds one input at a time, so two timed graphics need two channels, and the transition belongs to the channel, not to the graphic.
- **OBS Studio** has per-item Show/Hide transitions on the eye, but no timed show; timing needs a plugin or a macro, and the item is cut off by a scene change unless it is in a nested scene added to every scene.
- **RBS by this decision:** the motion belongs to the item, any number of items can run at once, timing and motion need no plugin, carry is per item, and nothing costs anything while no cue runs.

## Alternatives considered

- **Overlay channels like vMix.** A second way to put pictures on air beside scenes and global sources; owner rejected it on 2026-12-15 in favour of this.
- **A collection-wide show motion only.** Simple, but a sponsor wants a fade while an arrow wants a slide; per item, with a default, costs the same.
- **Carry by making the item global for the cue.** Would edit the document (undo stack) or move the item; rejected for the same reason as ADR-0105's alternatives.
- **A new compositor pass for motions.** Not needed: `Fade` and `Slide` already cover fade, slide and zoom.

## Review

Pending: independent review per ADR-0014 (`architecture-review` skill) and the owner's answers to Q1 to Q4.
