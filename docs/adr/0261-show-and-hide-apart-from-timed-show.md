# ADR-0261: Show and hide apart from Timed show

- Status: Accepted
- Date: 2026-12-16
- Deciders: Salih (owner)
- Supersedes: [ADR-0252](0252-timed-show-and-eye-motion.md) in part: decision 10's place of the Appear and Disappear rows (inside Properties › Timed show), and decision 14's default (a first Show for also sets Fade 300 ms). The rest of ADR-0252 is unchanged. On acceptance, ADR-0252's status line becomes "Accepted (decisions 10 and 14 superseded in part by ADR-0261)", and its Follow-ups line's "studio-panels spec (Timed show rows)" now means the Show and hide section.

## Context

ADR-0252 gave an item a show style (Appear and Disappear) that plays for a timed show and for the eye alike, and put its rows in the Properties Timed show section. On the owner's device check (2026-12-16) the place misled: with Show for at 0 the rows still changed what the eye does, so they read as timer settings that "leak" into the eye. The owner wants to keep a per-item show and hide effect, with Cut 0 ms in and out by default, and Timed show to hold only its duration.

Decision 14 also changes a style the user did not pick: the first Show for silently set Fade 300 ms, which then plays on the eye too. With the effect in its own place, that default hides where the fade came from.

The style is stored on the scene item (`SceneItem::show_style`, per item, not per source). The Source tab and the Source settings window edit the source in every scene that places it; the Transform tab edits the item in this scene (its box, crop, shape).

## Decision

1. **A Show and hide section on the Transform tab.** The Appear and Disappear rows (kind, duration, direction for Slide, easing in the Expert experience) move out of the Timed show section into a Properties `Section` named **Show and hide** on the Transform tab, after Shape and border (`properties.show-hide`, closed by default, found by the Properties search). It shows for a picture source in the Advanced experience, as the rows did. Its hint says the motion plays for the eye and for a timed show. The Timed show section keeps only Show for, Show now and clear.
2. **No automatic style.** Setting Show for never sets a show style. An item keeps Cut, 0 ms in and out, until the user picks a motion. `ShowStyle::default_fade()` stays as a preset for tests and callers, unused by the edit path.
3. **The pinned section headers stand out (owner, 2026-12-16).** The headers of the pinned Timed show and Source options sections become a `surface.overlay` band (the colour of the Transform section headers) with the title in the `type.title` style under a `border.strong` rule, so open sections no longer run into each other. Tokens only.
4. **The style is the item's on every canvas.** The section sits under the Transform tab's Main | Vertical switch, but `show_style` is not part of a canvas layout; its hint says it applies on every canvas.
5. **Existing UI (rule 16).** Moving the rows into a new section of an existing tab and the header look are changes to existing UI, not a new section under ADR-0239: dark screenshots (`rbs-app` `tests/shots/show_hide_shots.rs`) go to the owner, and the change merges after the owner's approval. Collapse all and Expand all fold the new section with the others.
6. **Nothing else changes.** The model, document format, control API methods (`item.set_show_for`, `item.set_show_style`), cue phases and eye hook of ADR-0252 stay as they are. Items saved with a style keep it.

## Consequences

- The effect is found where the item's other look settings are, and Timed show reads as a timer only.
- A user who wants a fade on a timed show picks it once in Show and hide; nothing fades unasked.
- `item.set_show_for` gets simpler (no second field in its undo record). Tests that relied on the default fade set a style themselves.
- Collections saved since ADR-0252 keep any fade a first Show for gave them; that is intended, and the user now finds and changes it in Show and hide.
- Control API and MCP clients see `item.set_show_for` stop setting a style, with no protocol bump: no field changes, and a client that wants a fade calls `item.set_show_style`. The group path (`set_group_show_for`, ADR-0193) follows the same rule.
- With no exit motion by default, a second Show (ADR-0252 decision 13) hides the item at once until the user picks a Disappear.
- The name "Show and hide" is the owner's ("gösterme-gizleme efekti"); the rows keep the glossary terms Appear and Disappear.
- Docs: studio-panels spec, scene-model spec, control-api items spec, glossary, CHANGELOG.

## Alternatives considered

- **Keep the rows in Timed show and make them timer-only.** Drops the per-item eye effect the owner wants to keep.
- **Put the rows on the Source tab or in Source settings.** Those edit the source in every scene; a per-item setting there would look shared between scenes. Moving the style to the source instead is a format change for no gain.
- **A third pinned section under the Properties body.** The pinned area already holds Timed show and Source options and takes up to a third of the panel each; the effect is not needed at hand for every source.
- **Keep the automatic fade.** It sets a value the user did not choose, now in a section they may never open.

## Review

Owner direction: Salih, 2026-12-16 (Properties screenshot): keep per-item show and hide effects, Cut 0 ms by default, Timed show separate.

Reviewer: independent AI session (fresh context; given only this ADR, ADR-0252, principles, the touched specs and the diff)
Date: 2026-12-16
Verdict: changes requested
Concerns:
1. The Transform tab's Vertical caption says changes apply to the vertical canvas only, but the style is the item's. -> resolved: decision 4, the section's hint says it applies on every canvas.
2. Collapse all did not fold the new section. -> resolved: decision 5; `properties.show-hide` added to the panel's folds.
3. The header restyle was not named. -> resolved: decision 3, in the same owner screenshots.
4. Supersede form incomplete. -> resolved: the Supersedes line names ADR-0252's new status line and its Follow-ups note.
5. Implementation state while Proposed. -> `implementation.toml` says "not started" until acceptance; the change merges only after the owner accepts, then "done".
6. Missing consequences (saved fades, API behaviour, second Show cut, group path). -> resolved under Consequences.
7. "Show" glossary clash. -> the name is the owner's own; noted under Consequences for the owner to confirm with the screenshots.
8. Rule 16 approval. -> resolved: decision 5.

Owner acceptance: Salih, 2026-12-16, on the dark screenshots: "Onaylıyorum, uygula" ("I approve, apply it").
