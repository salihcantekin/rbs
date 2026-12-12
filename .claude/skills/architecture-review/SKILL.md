---
name: architecture-review
description: Independent review of an RBS architecture proposal (ADR, new or changed port, plugin SDK, control API, scene format, crate layering, new core dependency). Use as the reviewer, never on your own proposal in the same session.
---

# Independent architecture review

Policy: `docs/adr/0014-review-policy.md`, principle P14.

## Independence

- You must not be the author. If you wrote or discussed the proposal in this session, stop and ask for a fresh reviewer session.
- Inputs: the proposal (ADR or PR diff), `docs/architecture/principles.md`, the relevant specs and ADRs, and the code. Do not read the author's conversation or notes; judge what is written.
- When you start a reviewer as an AI agent, give it only those inputs and ask it to try to break the proposal, not to confirm it.

## Questions to answer

1. **Problem:** Is the context real and stated with evidence? Would doing nothing be acceptable?
2. **Principles:** Does it break any of P1-P16? Especially layering (P1), capabilities not vendors (P3), real-time rules (P6), zero cost when unused (P13), extension-ready features (P16: a registry entry, a type id, an `rbs-params` schema, and only interfaces a plugin could also be given; no new closed list or `match` on built-in types, ADR-0162). Check the layering claims against `cargo xtask check-layers` and the class table in `xtask/src/main.rs`, not only the text.
3. **Alternatives:** Are the strongest alternatives considered fairly? Is there a simpler option that was missed?
4. **Swappability:** Does it make any external technology harder to replace later?
5. **Contracts:** Can the new or changed interface evolve without breaking plugins and adapters? Is semver impact stated?
6. **Performance:** What does it cost on hot paths and when idle? Is there a plan to measure it?
7. **Failure:** What happens when it fails at runtime? Is the failure contained to one node?
8. **Testability:** Can the decision be checked by a fast, deterministic test (ADR-0032), a conformance suite or an xtask check? (A check that only GitHub CI would run is not enough: agents work in containers and on devices first.)
9. **Reversibility:** What would it cost to undo in a year?
10. **Facts:** Do the files, types, function names, numbers and platform facts it cites exist as written in the tree? Read the code; a wrong fact is a concern even when the decision is sound.

## Output

Write a `## Review` section (in the ADR, or as a PR comment for non-ADR changes):

```
Reviewer: <handle or "independent AI session">
Date: YYYY-MM-DD
Verdict: approve | changes requested
Concerns:
1. <concern> -> <resolution or open>
```

"Approve" with open concerns is allowed only for concerns explicitly accepted by the project owner. Approval of the review does not accept the ADR: the status becomes `Accepted` only when the owner approves (ADR-0014).
