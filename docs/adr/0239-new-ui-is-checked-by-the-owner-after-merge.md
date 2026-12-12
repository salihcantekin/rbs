# ADR-0239: New windows and cards are checked by the owner after merge; changes to existing UI are still approved before

- Status: Accepted
- Date: 2026-12-11
- Deciders: Salih (owner)
- Amends: `CLAUDE.md` rule 16 (which visual changes need the owner's approval before merge); [ADR-0115](0115-ui-stop-rule-for-agents.md) decision 8, [ADR-0123](0123-remove-the-high-contrast-theme.md) decision 5 and the screenshot clause of [ADR-0015](0015-ui-design-rules.md) decision 5 (screenshots are evidence for decision 3 changes only); and the pre-merge proposal or screenshot steps that accepted feature ADRs ask for their own UI ([ADR-0082](0082-audio-filter-chains-on-sources.md), [0086](0086-recording-sources-separately-iso.md), [0090](0090-recording-protection-disk-lag-and-adaptive-bitrate.md), [0091](0091-per-scene-audio-levels.md), [0098](0098-transition-keeps-the-preview-scene.md), [0103](0103-source-region.md), [0126](0126-measured-sync-offset-and-device-memory.md), [0130](0130-voice-filters-noise-suppression-compressor-limiter-eq.md), [0134](0134-ai-tools-settings-page.md)): for the parts that fall under decision 1 they follow this ADR, for decision 3 parts they stay in force
- Spec: [ui-design-system](../specs/ui-design-system.md), [ui principles](../ui/principles.md)

## Context

`CLAUDE.md` rule 16 asks three steps of every change a user can see: a proposal to the owner, then screenshots in the dark theme (owner, 2026-11-28, written into rule 16; ADR-0115 decision 8 and ADR-0123 decision 5 still say dark and light) or a local test by the owner, then the owner's approval before merge.

The development bottleneck analysis of 2026-12-11 found these steps to be the largest wait in feature work that adds UI. A feature thread that adds one Settings card or one small window stops twice for the owner, and each stop can last hours. The owner tests the merged result on the next device build anyway. On 2026-12-11 he asked that new feature UI be built without his pre-approval and tested by him after merge, and at 17:12 he accepted plan item A12 in these words: new windows and cards are tested after merge; changes to the look of existing UI still need a proposal first.

The other UI rules do not depend on rule 16: tokens only (rule 15), library components and glossary terms (rule 13), the stop rule and counted checks (rule 18, ADR-0115 decisions 1 to 7), the `ui-review` checklist, and the end-to-end proof before a device test. Those keep new UI consistent with the rest; the pre-approval mostly catches taste, which the owner can still correct after merge.

## Decision

1. **New UI needs no approval before merge.** New UI is a new container that did not exist before, with everything inside it: a window, a dialog, a dockable panel, a Settings page, a card on a Settings page, or a section of a panel; and the one menu entry or Settings navigation entry whose only job is to open it. A button in the toolbar or in a panel header that opens it is decision 3, because toolbar space is scarce and the button moves its neighbours. Inserting the container into its parent is part of the new UI; nothing else in the parent may change (no other element's properties, order or size). New UI is built and merged without a proposal and without screenshots for approval. It must be built from existing library components and design tokens (a new token used only by the new UI is allowed under rule 15; changing an existing token is decision 3), follow every other UI rule and the `ui-review` checklist, and have its flow proven by automated tests as `CLAUDE.md` asks before a device test.
2. **The owner checks new UI after merge.** The change lists each new container, with the one or two steps that open it, in its commit message, in its thread's report, and in [docs/ui/owner-checks.md](../ui/owner-checks.md) (one line per container: what, how to open, commit, date). The coordinator's next device-build checklist takes the open lines from that file. When the owner has looked at it, the line is removed in the change that applies his remarks, or on its own if he has none. Dark screenshots in the report are welcome; they are not a gate.
3. **Changes to existing UI keep the three steps of rule 16.** Everything else a user can see keeps proposal, dark screenshots or a local test, and the owner's approval before merge. This covers layout, sizes, colours, icons and text placement of existing windows, cards, rows and controls; a row, control, button or menu entry added to an existing container (other than decision 1's opener); moving or removing existing UI; every change to an existing token value, a built-in theme, the effects, or the component library (a new library component included, as it changes what every screen may use); a toolbar or panel-header button; and new UI that replaces, wraps or takes over the role of existing UI.
4. **Until the owner's check.** New UI listed in `owner-checks.md` may be changed under decision 1 only by its own feature thread or by fixes the owner asked for. Any other change to it follows decision 3. After the check it is existing UI.
5. **When unsure, it is existing UI.** If a change both adds new UI and touches existing UI, the touched part follows decision 3. If it is unclear which case applies, the agent treats it as decision 3.
6. **Nothing else changes.** The stop rule (rule 18, ADR-0115 decision 1) applies to new UI as to existing UI: a change that would break a UI rule stops and asks the owner, whatever this ADR says. ADR-0015 decision 5 keeps its `ui-review` checklist, keyboard check and independent review of core-flow changes, new components and changed token names; its screenshots, like ADR-0115 decision 8 and ADR-0123 decision 5, are asked for decision 3 changes only, in the dark theme (owner, 2026-11-28).

## Consequences

- A feature thread that adds a window or a card no longer stops for a proposal and for screenshots; it stops at most once, for the device test, which the owner does on the next build of main.
- More look issues reach main and are fixed after merge. They are limited to new containers built from library components and tokens, so they cannot change how the rest of RBS looks.
- A feature that adds a row to an existing card still asks first. Putting a new feature's settings in a new card instead is allowed, and is often the cleaner design anyway.
- The owner's after-merge checks are not forgotten: they are listed in `docs/ui/owner-checks.md`, which works for features with and without an ADR.
- The owner stated (2026-12-11) that his project instructions still carry the old wording of rule 16; he updates that text himself, or it is read together with this ADR.
- Follow-up in this change: `CLAUDE.md` rule 16, `AGENTS.md`, `.cursor/rules/ui.mdc` (also its stale "three things" and "dark and light" lines), the `ui-review` skill (items 12, 13, a new item "no hunk changes a pre-existing element" for decision 1, and the closing line), `docs/ui/principles.md` ("How rules are checked", last row), the `finish-and-merge` skill (approvals), `.github/pull_request_template.md`, `.cursor/commands/ui-review.md`, and the new `docs/ui/owner-checks.md`.
- Reversal: restore the old rule 16 text; no code depends on it.

## Alternatives considered

- **Keep rule 16 for everything:** the measured cost is hours of waiting per feature thread, for screens the owner tests after merge anyway.
- **Drop pre-approval for all visual changes:** a restyle of existing UI can change many screens at once and is hard to undo once other work builds on it; the owner wants to see those first.
- **Pre-approval only from screenshots, no proposal:** still a stop per feature thread, and the owner said proposals for new UI are not needed.

## Review

Independent review per ADR-0014.

Round 1. Reviewer: independent AI session (got the ADR, `CLAUDE.md`, the UI ADRs, principles and skills, not the drafting conversation). Date: 2026-12-11. Verdict: changes requested. Concerns and how each was resolved:

1. Decisions 1 and 3 contradicted each other (a new row or menu entry was in both). Resolved: decision 1 now defines new UI as a new container with its contents plus its opener; rows, controls and entries added to existing containers are decision 3.
2. ADR-0015 decision 5 (light and dark screenshots on every UI pull request) was called unchanged. Resolved: its screenshot clause is in the Amends header and decision 6.
3. Feature ADRs that ask for pre-approval of their own UI (0082, 0086, 0090, 0091, 0098, 0103, 0126, 0130, 0134) were not declared. Resolved: listed in the Amends header.
4. ADR-0123 decision 5 was missing. Resolved: in the Amends header.
5. Restyle by replacement (a "new" window that takes over an existing one). Resolved: decision 3 covers new UI that replaces, wraps or takes over existing UI; decision 1 forbids changing any other element of the parent; a `ui-review` item checks it.
6. The state between merge and the owner's check was undefined. Resolved: decision 4.
7. Tracking assumed a feature ADR. Resolved: `docs/ui/owner-checks.md`.
8. Follow-up list incomplete. Resolved: the named lines are in the Consequences list and changed in this change.
9. Facts: the current screenshot rule (dark only) and the project-instructions remark. Resolved: Context states dark only with its source; the remark is marked as the owner's statement.
10. New token vs changed token unclear. Resolved: decision 1 and 3 say which.

Round 2. Reviewer: independent AI session. Date: 2026-12-11. Verdict: approve after changes. Round 1 concerns 1 to 7, 9 and 10 resolved, 8 partly. New concerns and how each was resolved:

1. `implementation.toml` said `done` while the ADR is Proposed. Resolved: `not started`; the rule-16 edits land with the owner's acceptance.
2. The pull request template, the Cursor `ui-review` command and `AGENTS.md`'s check count were stale. Resolved: changed in the same change and listed in Consequences.
3. An opener button could go anywhere, the toolbar included. Resolved: the opener is a menu or Settings navigation entry; toolbar and panel-header buttons are decision 3.
4. A new dockable panel was not named. Resolved: it is new UI (decision 1).
5. `ui-review` item 12 asked for an owner test of every interaction change. Resolved: limited to decision 3 changes.

Owner approval: Salih, 2026-12-11 17:18 UTC (project thread, decision card "Kabul et").
