---
name: test-reliability
description: Rules and procedure for RBS tests (ADR-0032). Use when writing or changing any test, when a test failed once, hung or got slow, or before claiming a flaky test is fixed.
---

# Test reliability

Policy: `docs/adr/0032-fast-deterministic-tests.md`. Rules: `docs/specs/testing-strategy.md#rules`.

## A test failed once, hung, or a run was red without a code change

This blocks all other work. Do not re-run to get green, do not retry, do not `#[ignore]` it. Never start or re-run a GitHub workflow run to reproduce or check a fix; reproduce it locally or in the cloud container.

1. **Get the evidence.** The failing assertion, platform, command and log lines (for a device run, the step log under `<target>/device-check/`). Note which other tests ran at the same time.
2. **Find the root cause.** Ask of every wait and assertion in the test: *what if this thread is descheduled for 500 ms right here?* Typical causes found in this repository:
   - A counter read right after an engine call that the worker bumps *after* the work the call waited for (`WorkerStats::ticks` after `apply`): the next clock advance is then skipped as late. Wait for the tick by its index instead (`Ticks` runtime in `crates/rbs-engine/tests/support`).
   - Two threads on the same cadence "in either order": order them (a cadence offset) and drive the clock in steps.
   - A gate or stall that ends after a real duration while the test expects an engine timeout: open it on an observable engine step (`WorkerStats::stops`, a tick index, a release log) with `open_when`.
   - A wall-clock bound with a small margin (`elapsed() < budget + 50 ms`): make it a hang guard (rule 4) or measure in a benchmark.
   - OS state read too early (thread counts in `/proc` after `join`): poll for the condition with a bound only a failing run reaches.
3. **Reproduce if you can**, before the fix: build the test binary and stress it:

   ```sh
   cargo test -p <crate> --test <binary> --no-run   # <binary> is `all` in a merged crate; filter with <module>::
   # 6 busy loops, the test pinned to two cores, 50 runs
   for i in 1 2 3 4 5 6; do yes > /dev/null & done
   for i in $(seq 50); do taskset -c 0,1 target/debug/deps/<binary>-<hash> -q || echo FAIL; done
   kill %1 %2 %3 %4 %5 %6
   ```

   A race that does not reproduce locally is still fixed from the analysis; say so in the PR.
4. **Fix the cause**, in the test or in the code if the test found a real race. Then run the same stress loop after the fix and put both results in the PR.

## Writing or changing a test

Check each item; a reviewer checks them again.

- [ ] Time-dependent logic gets time from an injected `Clock` (`TestClock`) or a `now` argument; the test advances it. No `thread::sleep` in a test except as the behaviour under test (a fake adapter that blocks), with a comment.
- [ ] Waits are for conditions (`eventually`, channel, join, tick index), never for durations.
- [ ] Every real-time bound is a hang guard: at least 10x the expected time, at least 250 ms (prefer 1 s or more when a passing run does not wait for it), with a comment saying so. No wall-clock performance asserts; use a benchmark (`measure-performance`).
- [ ] An engine built for a test that applies graphs on real workers gets `EngineConfig::default().swap_timeout(LIMIT)` (the hang guard), never the 1 s production default: a swap on a loaded CI runner (WARP, 4 vCPUs) can take longer than that without anything being wrong. A test that expects `SwapTimeout` sets its own short value.
- [ ] An expected timeout cannot be missed because the other side finished early: the other side is held until the timeout was observed.
- [ ] The outcome does not depend on thread order unless the test sets the order.
- [ ] Fast: the test takes well under 1 s in a debug build; a feature's tests together take seconds, not minutes. Expensive fixtures are built cheaply (`slice::repeat` instead of per-byte iterators; small frames unless size is the point). A test that must take seconds of real time is `#[ignore = "slow: <why>"]` and named `slow_*` (the slow tier selects by name).
- [ ] Hardware tests skip unless `RBS_REQUIRE_<THING>=1`; external tools are `#[ignore = "needs <tool>"]` in a `*_interop` binary.
- [ ] No test depends on other tests in the same process (nextest runs each test in its own process; `cargo test` runs them as threads of one process: both must pass).
- [ ] A new integration test goes into an existing test file when one fits. A new test file is a module of the crate's `tests/all/main.rs` (or `tests/shots/` for an `rbs-app` screenshot tool), never a new `tests/*.rs` binary: every binary is linked separately (the workspace had over 300), which costs build time and disk. A crate still on one binary per file moves to `tests/all/` when you add a file to it; a second binary only for the reasons in the testing strategy, "Test binaries".
- [ ] Shared helpers come from `rbs-test-support` (`wait_until`, `eventually`, `gpu_or_skip`, `cpu_time`, `peak_rss_mib`), never a new copy; a test binary opens at most one GPU context (`gpu_or_skip`), except a test whose point is a second one.
- [ ] A bug fix comes with a regression test that fails without the fix, and the nearby flows it touches are covered too.

## Which tests to run

- While iterating: only the new or changed tests, `cargo nextest run --workspace -E 'package(<crate>) & test(...)'`. The `--workspace` build is the one the cloud setup prebuilds; `-p` compiles a second feature variant (for `rbs-app` it ran the cloud container out of memory, 2026-12-11).
- When finishing a change: `cargo xtask affected test` (the changed crates and their dependents; it builds the workspace variant when `rbs-app` is selected). Never the full `cargo xtask verify` per change.
- The whole workspace and the slow tier run once, after a batch of merges, by whoever merges them (the coordinator), not by each thread.
- In the cloud container set `CARGO_BUILD_JOBS=2`.
- Check the time of the tests you added (`cargo nextest run` prints it); anything near a second gets cheaper fixtures or becomes `slow_*`.
