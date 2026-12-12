# Capture port: Review

Part of the [Capture port spec](../capture-port.md): the review record of this spec.

## Review

Records written from the reviewer's own output (ADR-0014). The spec stays Draft.

### Round 1

- Reviewer: independent AI session (fresh context; given only the diff, principles, related ADRs, specs and code)
- Date: 2026-11-02
- Verdict: changes requested
- Concerns: (1) zero-copy cannot be negotiated without the importing device; (2) picker and permission flows do not fit `open` / `format()` / Standby; (3) clock conversion unspecified and untested, `latest_frame` takes no tick time; (4) real-time rules weaker than P6 (locks, frees and OS releases on the render thread, frees not counted); (5) the suite does not check what the spec claims (resources, in-flight, resize, target loss, latest wins, memory order, exact accounting, probe failure, leaks); (6) WGC delivers frames only on content change; (7) semver and evolution not stated; (8) camera model does not match real devices; (9) documentation and measurement gaps.

### Round 2 (re-review of the changes)

- Reviewer: the same independent AI session, given the updated diff
- Date: 2026-11-02
- Verdict: changes requested
- Resolved by the reviewer's check: round-1 concerns 2, 3, 6, 7, 8 and 9.
- Concerns: (1) no GPU adapter could pass the suite, which never set `gpu`; no device-mismatch test; (2) exact drop accounting races on real adapters; (3) latest wins missed a correctly counted queue, and a fixed 100 ms limit fails slow cameras; (4) the last lease of a frame held across `stop` freed the ring on the render thread; (5) the resource check relied only on the adapter's own report; (6) the review record in the spec was written by the author; (7) a cancelled picker was reported as a permission denial.
- Author's changes for round 2: `Options.gpu` and the `gpu import` check; `<=` accounting; interval-based age limit plus a second-call check and a lag-by-one wrapper; retired rings and a held-frame drop measurement after `stop`; `Options.process_threads` measured by the suite; this record; `CaptureError::Cancelled`.

### Round 3

- Reviewer: the same independent AI session
- Date: 2026-11-02
- Verdict: changes requested
- Resolved by the reviewer's check: round-2 concerns 1, 4, 5, 6 and 7.
- Concerns: (1) per-pair drop accounting still races (a drop counted early is charged to the previous pair); (2) a shallow queue still passed latest wins because the second-call check had one interval of slack.
- Open minor items listed by the reviewer, for the owner to accept: a retired ring keeps its buffers through Standby until `start` or drop (small exception to P13); a frame that outlives its dropped session frees the ring on the thread that drops it; the suite's own thread count works on Linux only. Fixed: `PermissionDenied` docs no longer mention a cancelled portal.
- Author's changes for round 3: accounting checked once over the run after `stop`; second call must return a frame captured after the first call, no slack; a three-frame-queue wrapper.

### Round 4

- Reviewer: the same independent AI session
- Date: 2026-11-02
- Verdict: approve (round-3 concerns 1 and 2 resolved, no regressions)
- Open minor items, for the owner to accept or schedule: the `<=` accounting does not catch an adapter that counts drops twice; a retired ring keeps its buffers through Standby until `start` or drop; a frame that outlives its dropped session frees the ring on the thread that drops it; the suite's own thread count works on Linux only; P15 asks for a human maintainer's approval of `latest_frame` (the owner's early-phase rule lets PRs merge on green CI; his later review covers it).

### WGC adapter and native surface rules (rounds 1-3)

- Reviewer: a fresh independent AI session, given the diff, specs and code only
- Date: 2026-11-02
- Round 1 verdict: request changes. Blocking: NT handle and fence values reused after stop/start could hit stale importer cache entries (stale texture, fence waits satisfied too early). Should-fix: resize retirement too short and early close, `Ring` made `LeaseOwner` promises it could not keep, last lease freed surfaces on the render thread, importer cap too small, `RoInitialize` on caller threads, unchecked agility, timestamp fallback, sticky errors, unstable window ids.
- Round 2 verdict: approve with changes (fence leak on failed start, freeze after window drags from the grave budget, uncounted ring graves, merge order with the importer, tick-based importer eviction).
- Round 3 verdict: approve with changes. The adapter is ready; merge with or after the importer's wall-time eviction (8 s), its larger surface cap and the matching gpu-compositor.md wording (rbs-gpu PR #18).
- Open for the owner: hot-path approval of the WGC hand-off (P15), approval of the native surface rules (P14), an end-to-end WGC-to-importer hardware test, hardware test hooks.

### Shared hand-off helpers

- Reviewer: a fresh independent AI session, given the diff, specs and code only
- Date: 2026-11-02
- Verdict: approve with changes. No soundness bug when the protocol is followed (ring ordering and janitor start/exit race checked).
- Resolved before merge: the module is marked adapter support outside the port contract, `FrameMeta` is `#[non_exhaustive]` with a constructor, `push` and `reap` are crate-private; the calling protocol is documented and `release` refuses underflow instead of wrapping or panicking; the janitor clears its flag and keeps the byte count on a panic; `Grave` methods are required; the janitor test waits on channels and joins the thread, covering exit and restart; janitor threads are named per adapter; spec listing matches the code; benchmark numbers recorded.
- Open: the WGC resize budget check-then-add is not atomic across sessions (overshoot by one texture each, predates this change); tokens carry no generation bits.
- Owner approval: Salih, 2026-11-02 (early-phase merge policy).

### ScreenCaptureKit adapter

- Reviewer: a fresh independent AI session, given the code and specs only
- Date: 2026-11-03
- Verdict: approve with changes. Ring protocol, latest_frame rules, retention after stop, timestamps, stop order and permission handling checked.
- Resolved before merge: start failures stop the stream; the stream follows target resizes; `Stopped` frames count as target loss; window sizes use their display's scale; the sample handler runs in an autorelease pool; the deployment target is documented; `open` checks the format before asking the OS; the attachment type and pixel format are checked; a hardware test for the surface-retention assumption was added.
- Hardware run, 2026-11-03: `held_surface_is_not_rewritten` and the hardware conformance passed on an M4 Pro Mac (all six tests with `RBS_CAPTURE_HW=1`), so the adapter may be wired into `rbs-app`. The tests never request permission, so grant screen recording to the terminal (under Claude Code, its helper app) first.
- Open, needs a Mac: confirm the content-rect units used for resizes; measure `enumerate` and `start` times; measure drops at 120 Hz with five held buffers. `Sendable` is a crate-private blanket `Send` wrapper; keep its uses to the documented types.
- Owner approval: Salih, 2026-11-03 (early-phase merge policy).

### PipeWire adapter (video source nodes)

- Reviewer: a fresh independent AI session, given the code and specs only
- Date: 2026-11-03
- Verdict: request changes, all addressed before merge.
- Resolved before merge: a held buffer leaked when its slot came free between returning buffers and claiming one (now returned on claim); held pointers went stale when PipeWire removed buffers (now forgotten in `remove_buffer`); retired rings could be freed on the render thread (now dropped on the control thread when idle, else buried); the consumer fixed the DMA-BUF modifier itself (now the source does); a missing target could fall back to another camera or stay silent (`node.dont-fallback`, loss after the first round trip); `enumerate` waited 500 ms (now 100 ms); the conformance test now counts the adapter's fds and threads with the source in a child process; CI waits for the daemon and WirePlumber.
- Open: the DMA-BUF path has no test until a Linux GPU runner exists, and its no-rewrite assumption (see the PipeWire notes) needs a hardware check before `rbs-app` offers DMA-BUF from this adapter; no unit test isolates the held-buffer bookkeeping.
- Owner approval: Salih, 2026-11-03 (early-phase merge policy).

### PipeWire screen-cast portal

- Reviewer: a fresh independent AI session, given the code and specs only, two rounds
- Date: 2026-11-03
- Verdict: round 1 request changes; round 2 request changes (one should-fix, four minor); all addressed before merge except the optional timeout test.
- Resolved in round 1: single-use restore tokens broke a second `start` and stored scenes (now a choice table with the newest token per choice, compare-and-set updates, serialised restores, and `CaptureSession::target_to_store` for the host); a slow setup call or a failed property read used up the token (only a `Start` answer or its dialog does now); unbounded waits on the portal (one 2 s setup budget, 500 ms closes, responses accepted from the portal's owner only, a portal leaving the bus ends a pick); D-Bus calls under the factory's lock; unbounded live picks (at most four, 60 s); several memory kinds offered at once (first requested only, invariant 4); the thread-count check of the conformance suite failed now and then on CI (thread ids and `PF_EXITING`, no waiting).
- Resolved in round 2: a portal `start` reported success at `Paused`, before a format was agreed, so a link that cannot deliver the requested memory kind never failed `start` (now success only after a format is accepted, else `FormatUnsupported`); the `restoring` flag stayed set if a restore panicked, blocking later starts on that choice forever (now cleared by a drop guard that wakes the waiters); invariant 1 overstated the 60 s bound (reworded); the breaking change of the conformance helpers is recorded under semver.
- Open: the owner's acceptance of the invariant 1 exception for live picks; a manual run against real portals (GNOME, KDE, wlroots); DMA-BUF casts are unverified (hosts request system memory for portal targets); no host calls `target_to_store` yet (`rbs-app` must store the new id after each `start`); the setup-budget timeout path is untested (the mock answers property reads with an error, not silence); a detached thread caught in `do_exit` passes the thread check.
- Owner approval: early-phase merge policy (Salih, 2026-11-02); the invariant 1 exception awaits the owner's big review.

### AVFoundation camera adapter and camera helpers

- Reviewer: a fresh independent AI session, given the diff, specs and code only
- Date: 2026-11-03
- Verdict: approve with changes. No soundness bug and no Objective-C exception path found (`return_free` cannot race the render thread; formats and durations are set under the configuration lock and checked against the device's ranges; inputs and outputs are added only after `canAdd*`).
- Resolved before merge: sample times are converted from the session's synchronization clock, with an arrival-time fallback for times more than 1 s off; `stop` drains the delegate queue; rates are reduced before conversion and refused at `open` when they do not fit a `CMTime`, and a vanished device format is `FormatUnsupported` instead of a retried `TargetNotFound`; undeliverable samples are counted as drops; the pool-reuse claim is marked unverified.
- Open, needs a Mac with a camera: the hardware tests; a run through the `rbs-gpu` Metal importer (several seconds with texture caching) to check that cached textures do not starve AVFoundation's pool; measure `start` latency.

### Media Foundation camera adapter

- Reviewer: a fresh independent AI session, given the code and specs only
- Date: 2026-11-03
- Verdict: request changes; all addressed before merge.
- Resolved before merge: the probe reader shut the media source down on release, so `start` would have failed on every camera (readers now disconnect instead); a callback could request a sample after `stop`'s flush and outlive `MFShutdown` (`stop` waits for running callbacks); the last free of a ring could still happen on the render thread in the gap inside `Lease::drop` (100 ms grace, and the `Arc` count decides at `stop`); a camera gone during `start` is `TargetNotFound`; overlapping I420 chroma rows are refused; the declaration of native formats is recorded as an invariant 10 exception for the owner instead of only being narrowed in the test.
- Open: the owner's decision on the invariant 10 exception (or converting missing formats); a hardware run on Windows with a camera; `latest_frame` uses the same system-memory consumer as the PipeWire adapter (allocation-free, unit-tested), and its human hot-path approval (P15) is part of the owner's later review.
