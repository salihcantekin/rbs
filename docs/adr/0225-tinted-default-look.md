# ADR-0225: The tinted default look

- Status: Accepted
- Date: 2026-12-05
- Deciders: Salih (owner)
- Amends: principle U12 (last bullet), ADR-0112 decision 6, ADR-0120 decisions 4, 10, 12 and 14, ADR-0122 decisions 9 and 11, for the calm setting only; builds on ADR-0118 (Tint look), ADR-0057 (user themes)

## Context

The owner found the default look too flat: every window "looks like a flat panel" and could pass for a decades-old toolkit (owner, 2026-12-05). ADR-0120 decision 4 keeps the built-in themes calm, so the default draws no depth at all: no elevation between ground and panels, hairline or plain fills on buttons, and an outlined chosen row. The owner reviewed several directions in real Slint renders. Overdone glow, glass and strong colour were rejected as "AI slop". He chose the "tinted" direction: a quiet professional look with faint corner tints, soft panel lift and rim-light buttons with a ring on hover. He approved it in renders of the app's own `.slint` files in Dark and Light on 2026-12-05.

## Decision

1. **Calm is the tinted look.** The ground (2), the docked panel cards (3) and the chosen row and switch shape (6) apply under every effects setting; Settings cards (`SurfaceCard`) keep the theme's effects shadow when effects are on. The button faces, lifts and ring (4, 5) and the segment lift (6) are drawn only with `Theme.effects-on` false (Calm, the built-in themes' setting). Glow, Glass and Tactile keep their own button, segment, switch-track and well effects (ADR-0120, ADR-0122). Built-in themes stay on Calm, which now means this look.
2. **Ground.** The main, floating and Settings windows draw `GroundTint`: `surface.base` with two static radial tints, `color.ground.tint-a` top left and `.tint-b` bottom right, `size.ground.tint` across, fading to transparent. The frame bar and status bar are transparent over it. The drawn-pair test cannot see a sibling ground, so the inks drawn there carry hand-listed rules on both tints: `text.primary`, `.secondary`, `state.warning`, `state.error` (4.5:1), and `border.focus` and `button.ring` (3:1). The fixed live dot on the tints is accepted without a rule, as on `surface.raised`: live always shows its words (ADR-0057 review item 1).
3. **Panels.** Docked panels (`PanelCard`) and Settings cards (`SurfaceCard`) have a one-pixel `color.panel.rim` and a `color.panel.lift` shadow of `size.panel.lift` blur and `size.panel.lift-y` drop. The shadow (4 px blur, 1 px drop) must stay inside the gap between panels (`Shell.gap`, 6 px). Themes with `panel-outline` keep the `border.subtle` outline.
4. **Buttons.** A primary, secondary, framed, danger with text, or checked `Button` has a one-pixel rim: `color.accent.rim` (primary), `color.button.rim` (secondary, framed), `border.subtle` (danger), or `accent` (checked). At rest and hovered it stands on a `color.button.lift` shadow of at most 2 px reach (the compact extent of ADR-0120 decision 11), drawn by a conditional base item, so a button that draws no lift has no shadow item. At rest and hovered, unless the focus ring shows, a primary, secondary or framed (not danger) face shades from `top` through its fill to `bottom` (`color.accent.top`/`.bottom`, `color.button.top`/`.bottom`). Pressed, it is flat and on the ground: the shadow changes with press here, which ADR-0120 decision 12 forbade for effects.
5. **Hover ring.** A hovered enabled `Button` with text, of any kind but `link` and `live`, gets a `HoverRing`: one `size.border` line `size.ring.gap` outside its edge, in the neutral `color.button.ring`. With the built-in lengths its reach is 2 px, inside the extent of ADR-0120 decision 11 in every density, and it is thinner than the 2 px focus ring. A user theme that thickens `size.border` or narrows the spacing accepts a wider ring; a ring width token of its own is a follow-up. It never shows while the keyboard focus ring does. It must stay clearly apart from the blue `border.focus` by hue and width, so a hovered button never reads as the focused one (U7). A colour-difference floor between the two in the theme rules is a follow-up. A clipping panel may cut it at its edge.
6. **Rows and controls.** A chosen `ListRow` is an `accent.subtle` plate with a `size.row.mark` accent mark at its left edge, with no outline. The `Toggle` track is a pill with a round knob on the button lift, a shadow on the knob itself that drops while pressed (its width animates then, so its shadow does not). A chosen `ListRow` uses `radius.md`. Section headers in Properties and the Library are back to the classic row (owner 2026-12-05): a plain chevron, the title and a `border.subtle` rule to the end of the row ("Title ———"); `HeaderBand` no longer draws a strip, rail or tint. The title and the rule are one click target that opens and closes the section; on hover the row takes `surface.overlay` and the rule turns `border.strong` (owner 2026-12-05). A chosen `Segment` stands on the button lift. This replaces ADR-0120 decision 14's rule that these take depth only with effects.
7. **Accent.** The Dark accent is calmer (`#4f8ae6`, with its hover, pressed and stops; owner 2026-12-05: the old blue glared on the dark ground). Glass's and Tactile's computed primary stops follow from it (ADR-0122 decision 5's table is derived, not fixed).
8. **Tokens.** Every value is a token in both built-in themes: opaque colours, as the token file requires, and lengths. The colours are themeable, and the sizes are not. The rims (`panel.rim`, `button.rim`, `accent.rim`) are decorative edges, exempt from the drawn-pair test like `border.subtle`. `HoverRing` is checked against what is around its control, as `FocusRing` is. Contrast rules cover `text.primary` and `.secondary` on `button.top`/`.bottom`, `border.focus` on them (3:1) and `text.inverse` on `accent.top`/`.bottom` (4.5:1, kept at least 0.05 above for Skia rounding, ADR-0122), and `button.ring` on `surface.raised`, `.base`, `.overlay`, `.sunken`, `accent.subtle`, `toast.surface` and both tints (3:1).
9. **Library only.** Every shadow and gradient of this look lives in `components.slint`, so the `effects` count outside the library stays 0.
10. **Performance gate.** Before acceptance, Calm on this branch is measured against `main` with ADR-0120 decision 13's method: release build, five runs, within the run-to-run spread, on the Mac and the Windows machine (dGPU and iGPU) and on Skia's CPU raster (`winit-skia-software`). The runs are idle, Mixer meters redrawing, a hover sweep across the toolbar, a window resize and a splitter drag. Process and GPU memory may grow by at most 16 MB. Slint keeps a blurred image per shadowed item, and the panel shadows are the largest, so if the gate fails, the panel lift is dropped first, then the button and segment lifts. The tints, rims and faces stay.

## Consequences

- The default look has depth in both themes with no new settings, and Glow, Glass and Tactile keep working as before.
- Soft shadows cost a cached blur per distinct size, and the GPU path repaints the ground with the rest of the window at the meter rate. Decision 10 gates this with a measurement.
- The themes spec, design system and principle U12 carry the new wording. The theme editor lists the new colours.
- Hover cannot be shown in a still render, so the ring is checked on a device.
- User themes that recolour the surfaces keep the built-in tints until they set `color.ground.*`; the new tint and ring rules may raise colour warnings in such themes.

## Alternatives considered

- **A new effects setting ("Tinted") beside Calm**: this needs a new `Effects` variant, a stored-format change and an editor entry, and the default would still be flat unless the built-in themes chose it. That is the same change to decision 4 with more surface.
- **Make Glass or Tactile the default**: these were rejected as too strong a look, and they have no hover ring or ground tints.
- **Translucent (glass) panels over the tints**: the owner rejected glass. Slint also has no backdrop blur.

## Review

Decision numbers below are as they stood in each round: the accent decision (7) was added after round 4, so tokens became 8 and the gate 10.

Round 1: independent AI session, 2026-12-05, changes requested.
1. `cargo test -p rbs-ui` failed (`themeable_metadata_is_complete`) -> resolved: the colours are themeable (decision 7).
2. Amended rules were not named -> resolved: the header and decisions name U12, ADR-0112 d6, ADR-0120 d4/10/12/14 and ADR-0122 d9/11; `principles.md` U12 reworded.
3. The hover ring had the focus ring's blue, and ground pairs were unchecked -> resolved: a neutral ring (decision 5), and contrast rules on both tints (decision 7).
4. The panel shadow reached neighbours, the ring's reach was unstated, and there was no performance gate -> resolved: lift 5/1 within the 6 px gap (decision 3), ring reach 3 px (decision 5), Mac gate (decision 9).
Round 2: independent AI session, 2026-12-05, changes requested.
1. The drawn-pair test would fail on the rims and the ring -> resolved: rims exempt as decorative (decision 7, themes spec), the ring is the `HoverRing` edge ring, ring rules on overlay, sunken, accent.subtle and toast.
2. Shadow cache and gate -> resolved: decision 9 adds hover, resize and Windows, and names the fallback.
3. Compact reach and ring vs focus -> resolved: the ring is a 1 px line with 2 px reach, the button lift reaches 2 px, and the panel lift reaches 5 px.
Round 3: independent AI session, 2026-12-05, changes requested.
1. The gate measured the wrong cost -> resolved: decision 9 uses ADR-0120 d13's method, adds memory limits, Skia CPU raster and Windows, and drops the panel lift first.
2. Panel, row and switch changes were not gated on effects -> resolved: decision 1 states they apply under every effects setting.
3. The tints and face stops left pairs unchecked -> resolved: rules for warning and error on the tints (Light tints re-tuned to pass), text.secondary and border.focus on the button stops, faces flat under the focus ring, framed danger not shaded, live on the tints accepted. Minor: the Segment shadow item now follows decision 4, the Toggle knob is described in decision 6, and the ring's hue floor is a follow-up.
Round 4: independent AI session, 2026-12-05, approve with follow-ups. Round 3's resolutions are confirmed in code: the tint and face-stop rules are present and pass in both themes, the face is flat under the focus ring, and the Button and Segment lifts are conditional bases. `rbs-ui` tests, check-ui and check-docs pass. Wording on SurfaceCard, the Toggle knob and built-in-length bounds is settled.
Follow-ups (not blocking):
- a ring width token of its own, or clamping the lift and ring to the ADR-0120 extent;
- `Tokens::parse` rules for the reach bounds and the 0.05 Skia margin;
- the drawn-pair test checking ground inks against both tints;
- a hue floor between `button.ring` and `border.focus`.

Owner approval: Salih approved the look in the running app on the Mac (fast build of fc051bc, 2026-12-05) and approved the merge of fa4ab10 on 2026-12-05 19:30 UTC without another device test. The decision 10 performance gate is still owed and is tracked in `implementation.toml`.
