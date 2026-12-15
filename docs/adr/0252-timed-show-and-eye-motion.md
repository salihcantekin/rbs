# ADR-0252: Timed show and the eye with enter and exit motion

- Status: Proposed
- Date: 2026-12-15
- Deciders: Salih (owner)
- Builds on: [ADR-0105](0105-timed-show.md), [ADR-0100](0100-configurable-glide-duration-and-easing.md), [ADR-0065](0065-global-sources-and-safe-source-removal.md), [ADR-0107](0107-temporal-sources-sleep-when-hidden.md), [ADR-0193](0193-simple-group-show-and-scroll-resources.md), [ADR-0013](0013-zero-cost-when-unused.md)
- Fulfils ADR-0105 decision 10, which left motion to a later change. Open question Q2 may supersede ADR-0105 decision 3 in part (what a second Show does).

## Context

Timed show (ADR-0105) draws a hidden item for `show_for_ms` without touching the undo stack. It is the RBS answer to vMix overlay channels: a sponsor, arrow or lower third waits hidden and appears on a key. The owner (2026-12-15, after the vMix comparison) chose to make it more useful instead of adding overlay channels.

The gap is that it is a hard cut: the item pops on and off, and so does an item turned on or off with the eye. ADR-0105 decision 10 left fade and slide to a later hot-path change on top of ADR-0100. Every live tool fades lower thirds; a pop looks like a mistake on air.

What exists already:

- The compositor already animates a layer's opacity and box on the render tick: `rbs_gpu::node::Fade { from, start, duration, easing }` and `Slide { from, start, duration, easing, from_crop }` (ADR-0100 scene-change fade-ins and slides, ADR-0128 transitions, ADR-0140 stinger). No new shader or pass is needed for fade, slide or zoom.
- A cue that must survive a scene change is already possible: a hidden item in the canvas's global scene (ADR-0065) with `show_for_ms` is drawn on whatever scene is on air, so Show on it behaves like a vMix overlay channel. The owner's need check (2026-12-15) dropped a separate "stay through scene changes" option for that reason.
- Cues are host-session state on the studio clock (`ShowCues`, `rbs-record` `studio/cues.rs`), with one wake for the soonest deadline and nothing armed while the map is empty (P13). Held program copies ([ADR-0124](0124-pause-recording-and-hold-stream.md)) and outgoing transitions capture cue sets.

Constraints: the render tick is a hot path (P6, P15); unused features cost nothing (P13); the scene document and control API are contracts (ADR-0014); `rbs-gpu` does not depend on `rbs-scene` (P1); visible changes to the existing Timed show section need the owner's approval (CLAUDE.md rule 16).

## Decision

1. **An item may store a show style.** `SceneItem` gains `show_style: Option<ShowStyle>`. `ShowStyle { enter: ShowMotion, exit: ShowMotion }`. `ShowMotion { kind: ShowMotionKind, duration_ms: u32, easing: GlideEasing }` with `duration_ms` in `0..=MAX_GLIDE_MS` (5000) and `GlideEasing` reused from ADR-0100. `ShowMotionKind` is `Cut`, `Fade`, `Slide { edge: Edge }` (`Left`, `Right`, `Top`, `Bottom`) or `Zoom`, `#[non_exhaustive]`. `None` means `Cut` in and out: today's behaviour, byte for byte. Edit: `set_item_show_style(item, Option<ShowStyle>)`, one undo step, refused with `InvalidShowStyle` out of range. Group Show (ADR-0193) uses each member's own style.
2. **What each kind draws.** The host maps a motion to the layer's existing compositor fields; `rbs-gpu` gains no type and no pass:
   - `Fade`: `Fade { from: 0 }` to the item's opacity on enter, from the opacity to 0 on exit.
   - `Slide`: a `Slide` from (enter) or to (exit) the box moved just past the chosen canvas edge, in the item's own layout on that canvas, with the opacity unchanged.
   - `Zoom`: a `Slide` from or to the box scaled to `ZOOM_FROM` (0.6) about its centre, together with a `Fade` as above.
   - `Cut` or `duration_ms` 0: no field set, as today.
   An exit is the enter played backwards in time, with the same easing.
3. **A cue has a leaving phase.** When a cue's deadline passes and its item has an exit motion, the cue does not end. It turns into *leaving* until `deadline + exit.duration_ms`. A leaving item stays in the cued set, so it is still drawn, heard (ADR-0105 decision 6; a sound ramp with the opacity is not required here) and kept Active (ADR-0107), with the exit fields on its layer. The cue map keeps one wake for the soonest instant, a deadline or a leaving end, so a running cue adds one extra wake and an empty map still arms nothing. Show on a leaving item starts the enter motion from the opacity and box it has at that instant, so it never jumps. Without a style nothing changes.
4. **The eye uses the same motion (owner, Q1, 2026-12-15).** On a scene shown on Program or Preview (ADR-0105 decision 5), turning `visible` on plays the item's enter motion and turning it off plays its exit motion. The eye stays an undoable document edit, written at once; only the drawing animates:
   - Eye on: the layer gets the enter fields from the instant the edit lands. Opening the eye during a cue or a leaving phase drops the cue as today (ADR-0105 decision 3) and the enter starts from the current opacity and box.
   - Eye off: the host puts the item in the cue map as *leaving* for `exit.duration_ms`, so it is drawn with the exit fields until then and then dropped. This uses the same map, wake and cued set as decision 3; flatten gains no new argument.
   - Undo and redo of the eye animate the same way. An eye change on a scene not shown, a load, and a scene change draw no motion (scene changes keep the ADR-0100 and ADR-0128 rules).
5. **Document format.** `show_style` is an optional item key, written only when set, under the next free scene format at implementation time (`cargo xtask next scene-format`, `bump-format` skill). Older formats load with no style. Older builds refuse the new format without touching the file (P9).
6. **Control API.** `item.set_show_style { item, show_style: null | {...} }`, `control` scope, undoable, under the next free protocol minor at implementation time (`cargo xtask next protocol`, `add-api-method` skill). `source.list` carries `show_style` when set. The API has no cue event today and this ADR adds none. `item.show` and `item.set_visible` keep their effect classes (ADR-0052).
7. **Hot path and zero cost.** The render tick already evaluates `Fade` and `Slide` per layer; this ADR adds no work there for a layer without them. The host sets the fields on the control thread when a cue starts, turns leaving or ends and when the eye changes, never per frame. A collection with no `show_style` must produce the same layer list and arm the same wakes as today. The implementation PR carries `hot-path-review`, before/after numbers of the layer build with 0 and 8 running cues, and a human maintainer's approval (P15).
8. **UI.** Properties › Timed show (existing UI, rule 16: proposal and dark screenshots before merge) gains, under Show for: **Appear** and **Disappear**, each a `Select` (Cut, Fade, Slide, Zoom), a duration `NumberField` in ms, and for Slide an edge `SegmentedControl`. The section's summary says the motion also applies to the eye. Easing is Ease in-out unless changed in an advanced level row (U2). Tokens only (rule 15). The Sources row's remaining-time label says "Leaving" during the leaving phase. Glossary: "Appear", "Disappear".
9. **Rule 19.** Show motions are not a plugin type: each kind is a fixed recipe of the two compositor primitives, which a plugin could not extend without a layer shader API that RBS does not have. `ShowMotionKind` is a document enum like `GlideEasing`, `#[non_exhaustive]`, and must not grow a `match` outside the one host function that maps a motion to layer fields. If a later ADR adds per-layer shader effects, motions move into that registry (ADR-0162 decision 8).
10. **Out of scope.** Keeping a scene-local cue through a scene change (use a global item, ADR-0065), repeating a cue on a timer (an automation action under ADR-0200 can call `item.show` later), sound ramps, more easing curves, and keyframed item states (the parked "sequence steps" ADR-0253, which should reuse `ShowMotion` if it comes back).

## Open questions for the owner

- **Q2. What does a second Show do while the cue runs?** Today it restarts the time (ADR-0105 decision 3). Recommended: it ends the cue early with Disappear, so the operator has a way out on air; restart stays on the API (`item.show { restart: true }`). This supersedes ADR-0105 decision 3 in part.
- **Q4. Default motion.** Recommended: an item that has no style keeps the cut (no surprise in existing shows, eye included), and setting Show for on an item the first time also sets Fade 300 ms in and out.

## Consequences

- Timed lower thirds and sponsors, and items turned on and off with the eye, fade, slide or zoom without any new GPU code.
- A hidden global item plus timed show plus motion covers the vMix overlay channel use without a new panel or a new concept.
- Cost: one optional item key, one extra wake per cue or eye-off with an exit motion; nothing for items without a style.
- Harder: the cue map gains a phase and an eye-off entry; held copies (ADR-0124), the transitions' outgoing capture and the restart handover (`rebased`) must carry the leaving end too.
- Follow-ups: scene-model spec (`show_style`), recording/studio spec (leaving phase, eye motion), control-api spec, studio-panels spec (Timed show rows), glossary (not `docs/ui/owner-checks.md`: this changes an existing section).

## Reference tools (CLAUDE.md rule 17)

- **vMix** has four overlay channels with an in/out transition each; an input on a channel stays through cuts. A channel holds one input at a time, so two timed graphics need two channels, and the transition belongs to the channel, not to the graphic.
- **OBS Studio** has per-item Show/Hide transitions on the eye, but no timed show; timing needs a plugin or a macro, and the item is cut off by a scene change unless it is in a nested scene added to every scene.
- **RBS by this decision:** the motion belongs to the item and applies to the eye and timed show alike, any number of items can run at once, a global item stays through cuts, timing and motion need no plugin, and nothing costs anything while no cue runs.

## Alternatives considered

- **Overlay channels like vMix.** A second way to put pictures on air beside scenes and global sources; owner rejected it on 2026-12-15 in favour of this.
- **A collection-wide show motion only.** Simple, but a sponsor wants a fade while an arrow wants a slide; per item, with a default, costs the same.
- **A per-item "stay through scene changes" option.** Drafted first; dropped in the owner's need check (2026-12-15) because a hidden global item with timed show already does it.
- **A new compositor pass for motions.** Not needed: `Fade` and `Slide` already cover fade, slide and zoom.

## Review

Owner need check: Salih, 2026-12-15: motion only, eye uses the same motion (Q1 yes), carry dropped.

Pending: independent review per ADR-0014 (`architecture-review` skill) and the owner's answers to Q2 and Q4.
