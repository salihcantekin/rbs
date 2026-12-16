## Summary

What changes and why. Link the issue (`Fixes #123`).

## Specs and ADRs

- Spec(s) touched or followed:
- ADR(s) relevant or added:

## Checks

Paste the result lines of:

```
cargo xtask verify --quick
cargo xtask affected test
cargo xtask affected clippy
```

## Checklist

- [ ] Follows the [architecture principles](../docs/architecture/principles.md); spec updated if a contract changed
- [ ] User-visible change? One line under `[Unreleased]` in [CHANGELOG.md](../CHANGELOG.md)
- [ ] Tests added or updated (conformance suite for adapters); fast and deterministic ([ADR-0032](../docs/adr/0032-fast-deterministic-tests.md))
- [ ] Inactive features add no cost (P13): no threads, polling, resources or hot-loop checks when unused
- [ ] Commits signed off (`git commit -s`, [DCO](https://developercertificate.org/))
- [ ] Hot path touched ([list](../docs/architecture/hot-paths.md))? Before/after numbers and the `hot-path-review` checklist included
- [ ] UI changed? `ui-review` checklist done; existing UI: dark-theme screenshots attached; new window/card/panel: line added to `docs/ui/owner-checks.md` (ADR-0239)
- [ ] UI exceptions added (ADR-0115): none | list (`cargo xtask check-ui --against origin/main`)
- [ ] ADR, port or public contract changed? Independent review recorded (`architecture-review`, ADR-0014)
- [ ] Touches `unsafe`, FFI, GPU interop, real-time threads or public API? `risky-review` checklist done
