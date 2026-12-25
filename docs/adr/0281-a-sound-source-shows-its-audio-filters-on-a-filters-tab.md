# ADR-0281: A sound source shows its audio filters on a Filters tab

- Status: Accepted
- Date: 2026-12-25
- Deciders: Salih (owner)
- Supersedes in part: ADR-0082 decision 10 ("The Audio tab of Properties gains a **Filters** section below Sound"), and in ADR-0062 decision 9 the words "or Filters" of "A source without a picture has no Transform or Filters tab" (it still has no Transform tab)

## Context

A source with a picture shows its filter chain on the Filters tab of Properties (ADR-0062 decision 9). A source with only sound (a microphone, application audio, an audio file) has no Filters tab: ADR-0082 decision 10 put its audio filter chain in a foldable Filters section at the bottom of the Audio tab, under Sound, Sync offset and Recording. The owner asked on 2026-12-25 to show it on a Filters tab like every other source: the same chain is found in two different places depending on the kind of source, and on a sound source it sits at the end of a long tab.

The noise gate's level bar in that chain is drawn by the native meter layer in the main window (ADR-0035). A native layer does not follow a hidden Slint parent, so the bar reports whether it is shown (`GateBar.shown`) and goes away when its tab changes (`Sources.gate-relayout`, the sweep in `meter_bridge`). The move must keep that: the bar may never be drawn over another tab, a folded section or a scrolled-away place (owner, 2026-12-04, CLAUDE.md rule 13).

## Decision

1. **Tabs of a sound source.** A source with sound and no picture shows the tabs **Audio** and **Filters**, then **Source** when it has one. Audio is first and opens by default, as before. The `Sources.properties-tab` numbers do not change (1 Filters, 2 Audio, 3 Source); a sound source accepts 1, 2 and 3 and falls back to Audio for any other.
2. **Filters tab.** It is the same `FiltersFields` as a picture source's, with the audio filter catalogue (`audio: true`), the "Filters" title, the chain, Add filter, the dip note and the selected filter's settings. The Audio tab keeps Sound, Sync offset and Recording and loses its Filters section (`properties.audio-filters`), and with it that section's search entry and its fold in Collapse all. Searching "filters" on a sound source then finds no section, as on a picture source, whose Filters tab has no search entry either.
3. **Gate bar.** `GateBar.shown` is bound to the filter's own settings section only, as on a picture source's Filters tab. Leaving the Filters tab drops the bar from Slint, the tab change calls `gate-relayout`, and the bridge's next sweep finds no bar, so the layer stops drawing it. No new native-layer code.
4. **Commands.** `ui.properties.show?tab=filters` is enabled for every source (picture filters, or audio filters for a source with only sound); it was disabled for a source without a picture.

## Consequences

- Every source's filters are on the Filters tab; the Audio tab of a sound source is shorter.
- A visible change to existing UI: dark screenshots and the owner's approval before merge (CLAUDE.md rule 16). No new text: "Audio", "Filters" and "Source" are translated already. The menu reason "This source has no picture filters." is no longer shown; its catalogue entry stays until the next translation update removes it.
- Specs: `ui-design-system/studio-panels.md` (Properties tabs), `ui-design-system/commands-and-menus.md` (Add filter menu), `audio-filters.md` (Noise gate level bar).
- Tests: `gate_bar_hidden` runs the gate bar on a sound source's Filters tab (fold, scroll, ask again) and checks that the bar leaves the layer when the Audio tab is chosen and comes back with the Filters tab.

## Alternatives considered

- **Keep the section on the Audio tab.** The owner asked for the tab; one place per kind of edit is what ADR-0062 asked for picture sources.
- **Filters first, then Audio.** Matches a picture source's order (Filters before Audio), but a sound source would open on its filters instead of its volume; Audio stays first.

## Review

- Independent AI session, 2026-12-25: approve. Checked that the gate bar's native layer cannot draw over the Audio tab, a folded section or a scrolled place (the tab change's `gate-relayout` sweep, `shown` bound to the settings section, the scroll's `gate-epoch`), the tab mapping for sound sources with and without a Source tab, and the search and Collapse all lists. Optional points taken: stale "Audio tab" comments in `studio_ui/filters.rs` and `tool_windows/bus_window.rs` fixed; the superseded ADR-0062 words narrowed to "or Filters"; the search change named in decision 2. Not taken: a unit test for the enabled `tab=filters` command (a one-line rule, covered by the spec).
- Owner's approval: Salih, 2026-12-25, after the dark screenshots (CLAUDE.md rule 16): accepted. A real microphone also keeps its Source tab (Audio, Filters, Source); the screenshots' test source had no target.
