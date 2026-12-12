---
name: device-test
description: Prepare and run a test of an RBS change on the owner's Mac or Windows PC (SC-PC). Use before asking the owner to try anything on a device, and before any device build or Remote Control session.
---

# Device test

Rules: CLAUDE.md "Device builds and device tests", `docs/specs/testing-strategy.md` ("Device checks"), `tools/dev/README.md`. The owner's time is the scarce resource: a device trial is short, prepared, and never a debugging session.

## Entry condition (all before asking for a device)

1. **Proven in the cloud.** An automated test runs the whole path the user takes (control API or studio host flow, not only the changed function) and passes. The bug being fixed has a regression test. Nearby flows that share the code were checked. A flow that depends on what the collection holds also runs against the owner-shaped collection (`crates/rbs-studio-host/tests/fixtures/owner-setup.toml`, started by `owner_setup::start` in the `studio` tests: global microphone, camera, screen, screen with a round camera, and the other source kinds), not only an empty one.
2. **Only what needs a device is left**: an OS API, a real camera, microphone or GPU, the look on a real screen, the feel of an interaction. Everything else was tested in the cloud.
3. **Visual changes approved first**: dark-theme screenshots made and approved before the device trial (rule 16); the device trial is not the first time the owner sees the change.
4. **Checklist ready**: at most a few steps that fit in about five minutes, each with what to do and what should be seen ("Add source > Application > pick Safari: Safari's windows and menu appear; close Safari: the source shows its placeholder").
5. **Merged first when possible.** Merge everything approved, then make one device build of `main`; a branch build only when the trial decides the merge.

## Getting the device

1. Ask the coordinator for the device slot (one session per machine at a time). Mac: the owner's own checkout only (its path is in the project notes), no extra worktrees or target folders. Windows SC-PC: the owner's checkout there, through a Remote Control session in this thread.
2. In the Remote Control session, pull the branch or `main`; keep the owner's local changes (stash with a clear name, never drop a stash you did not make).
3. **Build with the fast profile**: `tools/dev/build.sh --fast` (Mac) or `.\tools\dev\build.ps1 -Fast` (Windows), output in `target/devrel`. Tell the owner the expected time (a small change: minutes; a cold build on SC-PC: about 8 minutes). A release build only for hot-path numbers or distribution, when asked.
3a. **Mac signing (hard rule).** Builds are always signed with the local "RBS Development" identity by the scripts (`sign-lib.sh`); never ad hoc, never `codesign --sign -`. Check `codesign -d -r- target/devrel/RBS.app` shows a `certificate leaf` requirement, not `cdhash`. Never ask the owner to re-grant camera, microphone or screen-recording permission after a build: if the app is denied, the signature changed, so fix the signing instead.
4. **Owed checks.** Take the open lines of [docs/ui/owner-checks.md](../../../docs/ui/owner-checks.md) for this machine into the checklist, and remove the lines the owner confirmed. Run `cargo xtask device-check live` first: it covers recording, replay and a browser source on its own RBS (empty settings folder, never the owner's), so those need no hands.
5. Optional automatic run: `cargo xtask device-check <lint|adapters|hardware|app>`; `app` runs RBS for `--seconds` (default 60) in the UI measure mode and reports panics, error lines, crash reports, the quit time and an idle line (CPU, wake-ups, memory, threads); `--fast` builds the `devrel` profile, `--release` only for numbers. `adapters` runs this OS's adapter tests. Its logs go to `<target>/device-check/`.

## The trial

1. Do not start or quit RBS or other apps on the owner's machine without asking. Ask the owner to start it (`tools/dev/run.sh --fast` / `run.ps1 -Fast`) or ask before you do.
2. Post the checklist; the owner tests and answers. Do not make screen recordings yourself.
3. Read the diagnostics log instead of asking what happened: macOS `~/Library/Logs/RBS/`, Windows `%LOCALAPPDATA%\RBS\logs\` (`RBS_LOG_DIR` wins).
4. No GPU stress loops on SC-PC without the owner's OK.
5. A failure goes back to the cloud: reproduce it there with a test, fix, prove again, then ask for a new short trial. Never iterate by asking the owner to try again.

## Clean up

Quit what you started, restore the owner's stash, remove temporary files and branches you made on the device, end the Remote Control session and tell the coordinator the slot is free. Save what was measured or learned (idle CPU, a platform fact) to the spec or project memory.

Done when: the owner confirmed each checklist step on the device, or the failure has a cloud test and a fix in progress, and the device is as it was.
