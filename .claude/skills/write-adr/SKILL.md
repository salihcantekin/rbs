---
name: write-adr
description: Write an Architecture Decision Record for RBS when a decision is hard to reverse, crosses crate boundaries, adds a core dependency or changes a contract.
---

# Write an ADR

1. Check `docs/adr/README.md` for an existing ADR on the topic. If one exists, decide which case you are in (owner decision D1, 2026-11-20):
   - **A factual error** in an accepted ADR (a wrong file, API name, number, platform fact or measurement; the decision itself stays): fix it in place and append a `## Review` record that says what was wrong, what it says now, who found it and the date. No new ADR.
   - **A changed decision** (anything a reviewer would check code against differently): write a short superseding ADR that names the decisions it replaces, set the old one's status line to `Superseded by ADR-NNNN`, and do not change its text otherwise. The new ADR needs the independent review of step 7 and the owner's approval.
   - When unsure which case it is, treat it as a changed decision.
2. Ask the coordinator for the ADR number (threads run in parallel, so never take "the next free number" yourself), then copy `docs/adr/template.md` to `docs/adr/NNNN-short-kebab-title.md`.
3. Fill in:
   - **Context:** the forces and constraints, with links to specs, issues and measurements. No solution here.
   - **Decision:** stated so a reviewer can check code against it. Use "must" / "must not".
   - **Consequences:** both positive and negative, plus the follow-up work (tests, tooling, spec updates).
   - **Alternatives considered:** each with the reason it lost.
4. Status `Proposed`; date today (YYYY-MM-DD).
5. Add the row to the index in `docs/adr/README.md`, with the same status as the header (`cargo xtask check-docs` compares them). Add the ADR's implementation state (`not started`) to `docs/adr/implementation.toml` (ADR-0144); the change that builds it keeps that state current, never the ADR's own header.
6. Update affected specs in the same PR, or list them as follow-ups in Consequences.
7. Leave the `## Review` section for the reviewer. Request an independent review (`architecture-review` skill, ADR-0014): a human maintainer or a fresh AI session that gets only the ADR, specs, principles and code, not this conversation. Never review your own ADR.
8. The status becomes `Accepted` only after the review is recorded and the owner approves. Do not implement a `Proposed` ADR (CLAUDE.md "How to work"). Write the header exactly as the template's `- Status:` line, one value only (not `Proposed ACCEPTED`).
9. A new source, filter, transition, output, adapter or automation trigger states how it meets rule 19 (registry, type id, `rbs-params` schema, plugin-reachable interfaces), or why it cannot (ADR-0162 decision 8). A hot-path decision carries its before/after numbers (rule 12).
10. Keep it short: one to two pages. English only.
