# UI review

Run the RBS UI review on the current change.

1. Read `.claude/skills/ui-review/SKILL.md` and go through every item of its checklist for the files this change touches. Answer each item OK, Issue or N/A with one line.
2. Run `cargo xtask check-ui`. If it fails because a count is lower, run `cargo xtask check-ui --lower`. If it fails because a count is higher, stop and ask the owner in writing (ADR-0115); do not edit `docs/ui/baseline.toml` or `docs/ui/exceptions.toml` by hand.
3. Run `cargo nextest run --workspace -E 'package(rbs-app) & test(/look::/)'` for the token and contrast tests (never `-p rbs-app`, CLAUDE.md "The gate").
4. If the change alters existing UI a user can see, list the screenshots the owner needs (dark only) and do not merge before the owner approves. A new window, dialog, dockable panel, Settings page or card is merged without that and gets a line in `docs/ui/owner-checks.md` (CLAUDE.md rule 16, ADR-0239).
