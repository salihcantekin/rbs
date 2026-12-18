# ADR-0265: Camera frames are chosen by timestamp on the render tick

- Status: Accepted
- Date: 2026-12-17
- Deciders: Salih (owner), independent reviewer

## Context

The capture source node takes the newest frame at each render tick (`CaptureSession::latest_frame`, capture port spec "Pull, not push", ADR-0038 decision 2). The adapters' rings keep one waiting frame: a second frame published before the tick replaces the first (`Ring::publish`, counted as dropped).

Salih's setup (2026-12-17): a Cam Link 4K fed 50p by a Sony ZV-E10 II, RBS at 30 fps, Media Foundation. Frames arrive 30 to 36 ms apart. When the camera's frame phase sits near the render tick, arrival jitter moves frames across the tick: one tick finds no new frame (the picture repeats) and the next finds two (one is never shown). Recordings showed about 13% repeated frames, while the same device opened directly gives 30 distinct pictures per second. In a 28-minute recording the bad stretches come and go (0-55 s, about 21-24 min): the slow phase beat between the camera clock and the render clock.

OBS avoids this for asynchronous video sources by keeping a short queue and showing the frame whose timestamp matches the render time (`obs-source.c`, `ready_async_frame`), with a small delay so the frame has arrived. Salih asked for the same in RBS (thread "Smooth camera frames with timestamp pacing", 2026-12-17). The need check is waived: the owner asked for it (rule 21).

Constraints: `latest_frame` and the node's `process` are hot paths (P6, [hot paths](../architecture/hot-paths.md)): no allocation, lock or wait. Every frame's timestamp is already its capture instant in master time (capture port invariant 2), but some devices and paths stamp close to delivery, so timestamps can carry the same jitter as arrival.

## Decision

1. **A paced read beside `latest_frame`.** `CaptureSession` gets `frame_for_tick(&mut self, tick: Timestamp) -> Result<Option<VideoFrame>, CaptureError>`, real-time under the `latest_frame` rules. The default calls `latest_frame`, so an adapter that does not pace keeps today's behaviour. `latest_frame` keeps "latest wins" (capture port invariant 5) and the conformance suite is unchanged; replay and other consumers that want the newest frame keep it.
2. **Which frame.** `frame_for_tick` returns the newest waiting frame whose paced time (decision 4) is at or before `tick - delay` (decision 5). Older waiting frames are released and counted in `dropped`. Newer ones stay waiting for a later tick. `None` keeps the last frame on the link, as today. Safety rule: when no frame is due and the next claim would take the oldest waiting frame back (the ring holds its limit of waiting frames, decision 3, or consumers hold every other slot), the oldest is returned, so a delay larger than the ring can hold never stalls or halves the picture.
3. **The ring keeps a short queue.** `rbs_capture::handoff::Ring` keeps up to `pending_limit` published frames instead of one (each waiting slot tagged with a publish order number; a consumer takes a slot by compare-and-swap of that tag, so a slot the producer reused is never taken by mistake). The limit is 1 by default, which is today's "newest replaces the waiting one". An adapter that paces sets it at session start (`Ring::with_pending_limit`; cameras use 3 of their 7 slots: `paced_ring_slots`, the 3 in-flight frames, 3 waiting and 1 being filled). Publishing over the limit releases the oldest waiting frame (dropped). A `claim` that finds no free slot takes back the oldest waiting frame instead of dropping the new one (dropped either way; the newer frame wins). `take` keeps its contract: the newest waiting frame, older ones released and dropped. All of it stays lock-free and allocation-free; each call scans the fixed slots once, retries at most once per slot when the producer races it, and never waits.
4. **Paced time.** A `FramePacing` value held by the consumer (fixed size, no allocation) gives every frame a paced time from its timestamp: an alpha-beta tracker of the frame period (gain 1/8 on the phase, 1/128 on the period, the period measured as the mean interval over the first 16 frames). A gap of several periods (the OS dropped frames) advances by whole periods; a timestamp more than half a period from the prediction, or a gap over 8 periods, restarts the track at that timestamp. Paced times strictly increase. The frame's own timestamp is unchanged; the paced time is only used to choose.
5. **Delay.** `delay` starts at 0 when the session starts. Each frame first seen at a tick records its lateness, `previous tick - paced time` (0 when on time: the frame was not there at the previous tick, so its deadline must lie after it), in a window of the last 32 to 64 frames (two blocks of 32, so it is kept in constant time). The delay's target is the window's second largest lateness plus 2 ms, so one stalled delivery is ignored; it is capped at 100 ms and at `(pending_limit - 1)` frame periods. The delay rises to a higher target at once and falls toward a lower one by 1/512 of the gap per frame (about a 12 s half-life at 30 fps), so a past stall does not cost latency for the rest of the session. With device timestamps a few milliseconds behind arrival, the delay stays a few milliseconds plus the arrival jitter, below one frame. A frame is due at `tick - delay`, moved by a hysteresis band of an eighth of the tick interval while frames sit near a deadline: when the last frame taken was due by less than the band, a frame up to the band late is still taken; when it was due almost a whole tick early, a frame up to the band early still waits. So the small noise left in paced times cannot move a frame between two ticks when the camera's phase sits on the render tick.
6. **Where it applies.** The capture source node calls `frame_for_tick` with its tick time for every session. The camera adapters implement it: Media Foundation, AVFoundation, and PipeWire for camera nodes only (its portal screen and window casts keep pending limit 1 and the newest frame). Screen, window and application capture keep the default (newest frame): their content arrives only on change, and the lowest delay matters more there. A later change may pace them after measuring.
7. **Hot-path budget.** `frame_for_tick` with a due frame costs at most 2x the measured `take` cost and at most 100 ns per call more than the old `take` on the cloud bench (`cargo bench -p rbs-capture --bench handoff`); numbers below and in the capture port spec.

### Measurements

Cloud container (4 cores), `cargo bench -p rbs-capture --bench handoff`, the same machine before and after, 2026-12-17: publish, take and release 30.7 -> 43.2 ns (the waiting-frame scans in `publish` and `take`); take with nothing new 6.5 -> 5.6 ns; publish, `take_due` and release on a camera ring 54.1 ns; `take_due` with nothing due 9.7 ns. At 60 camera frames per second that is under 1 µs per second per camera.

Simulation (`cargo test -p rbs-capture --test pacing_simulation -- --nocapture`): a camera with 2 ms latency and 0-6 ms arrival jitter, the first second left out. The sweeps run 10 s at each phase between camera and render in 1 ms steps (34 runs); the other rows are single runs. Counted: ticks whose picture advanced by a number of frames the two rates cannot explain (a repeat where a frame was due, or a skipped frame).

| Case | Newest at tick | Paced read | Largest delay |
| --- | --- | --- | --- |
| 30 on 30, device timestamps (sweep) | 491 of 9181 (5.35%) | 0 | 9.0 ms |
| 30 on 30, delivery timestamps (sweep) | 491 of 9181 (5.35%) | 0 | 4.3 ms |
| 60 on 30 (sweep) | 522 of 4591 (11.37%) | 0 | 9.0 ms |
| 30 on 60 (sweep) | 0 of 18361 | 0 | 9.3 ms |
| 25 on 30 (sweep) | 0 of 10801 | 0 | 9.7 ms |
| 30 on 30, 20-28 ms latency (sweep) | 712 of 9181 (7.76%) | 0 | 29.0 ms |
| 29.97 on 30, 60 s | 32 bad, 34 repeats | 2 bad, 4 repeats of 1771 (the true beat is 2 repeats) | |
| 30 on 30, 3 frames held, a 60 ms stall every 10 s, 40 s | 587 bad, 295 repeats | 6 bad, 3 repeats of 1170; delay back to 7.0 ms | |
| 30 on 30, every 50th tick missed by the worker | | 5 of 264 (the tick after each miss) | |
| 30 fps falling to 25 fps after 4 s | | 0 of 270 | |
| 30 on 30, 80-88 ms latency, above the cap (sweep) | 746 of 9181 (8.13%) | 746 (8.13%) | 66.7 ms (the cap) |

The percentages average every phase, also those where the beat never hits; the device's 13% came from long stretches at an unlucky phase.

## Consequences

- Each tick gets exactly one new frame when the camera and the canvas run at the same rate, whatever their phase. A camera whose clock drifts from the render clock still gives one repeat or one skip per beat period (seconds to minutes), as in OBS; that cannot be removed without resampling.
- The camera picture is shown later than today by about `delay` on average and by at most one tick, depending on the camera's phase against the render tick; sound is not delayed. Because the phase drifts, the picture's offset against sound moves within that range over time. The device test measures it.
- `frame_for_tick` is an added trait method with a default, a minor change of the port. `Ring::take` now also releases older waiting frames and counts them as dropped, and a full ring's `claim` takes the oldest waiting frame back instead of failing (capture port invariant 9 reworded).
- The conformance suite gets `Options::paced_reads`: it reads through `frame_for_tick` at the pacer clock's time, and still checks invariant 5 through `latest_frame`. The camera adapters' conformance tests set it (they run on devices). The synthetic adapter runs it in its own test binary, but it has no ring of its own kind, so that run covers only the default method; in the cloud the paced path is covered by the ring and pacing unit tests and the simulations.
- Pacing helps only while a device's timestamp-to-arrival latency stays under the delay cap, `(pending_limit - 1)` periods (about 66 ms at 30 fps). Above it the paced read is no better and no worse than newest-at-tick (simulation row "80-88 ms latency"). `FramePacing` counts such frames (`capped`) and the largest delay (`max_delay`); Media Foundation logs both with the ring's peak at stop (`camera pacing (...)`), so the SC-PC run shows whether the Cam Link hits the cap.
- Up to two more camera surfaces are held while waiting. Slot counts do not change; a full ring drops the oldest waiting frame instead of the newest.
- Tests: deterministic ring tests (queue, limit, take-back on claim, take, `take_due`, clear, a two-thread race test), `FramePacing` unit tests, and simulations on a virtual clock with seeded jitter (30 on 30, 60 on 30, 30 on 60, 25 on 30, clock drift, delivery-stamped timestamps, a phase sweep) that count repeated and lost frames for newest-at-tick and for the paced read.
- Spec updates (in this change): capture port (`frame_for_tick`, ring queue, pacing, "Pull, not push"), io-nodes (capture source node `process`), hot paths list. On acceptance, ADR-0038's status line names this ADR as amending decision 2 (the node takes `frame_for_tick`, not `latest_frame`).
- Device checks owed: Salih's Cam Link setup on SC-PC at 30 fps, count repeated frames in a recording (before about 13%) and the camera-to-sound offset; on the Mac camera, the `dropped` count (AVFoundation drops frames when its pixel buffer pool runs low, and waiting frames hold more buffers).

## Alternatives considered

- **Fixed one-frame delay.** Simple, but costs a full frame of latency on every camera and still repeats when timestamps carry delivery jitter.
- **Change `latest_frame` itself.** Breaks "latest wins" for replay and screen capture and the conformance checks built on it; a separate method keeps both.
- **A queue in the capture node.** The ring replaces a waiting frame before the node sees it, so the node cannot keep frames it never got; the queue has to be in the ring.
- **Smoothing in each adapter's producer.** The same logic copied into five adapters, three of them testable only on devices; consumer-side pacing is written and tested once.
- **Resampling to the canvas rate (frame blending).** Costs GPU work every tick and blurs motion; not what OBS does.

## Review

Independent AI session, 2026-12-17, round 1: **changes requested**. The ring's memory ordering was found sound (publish orders never repeat, so no ABA; the compare-and-swap hands each waiting reference to exactly one party; the sequence-lock scan is correct; every loop bounded; no allocation, lock or wait; layering and rule 19 hold). Findings and how each was resolved:

1. Blocking: the safety rule fired only at the pending limit, so with `in_flight` frames held a delay above one period let every claim take back the frame about to be due (measured: half rate after one stall). Resolved: the rule also fires when no slot is free (decision 2); simulation `three_frames_held_and_one_stall_never_halve_the_rate`.
2. One stall raised the delay for the whole session. Resolved: second largest of a 32-to-64-frame window, slow decay (decision 5); unit tests and the stall simulation (delay back to 7 ms).
3. PipeWire screen casts were paced. Resolved: camera nodes only (decision 6).
4. The latency claim was wrong (up to one tick, phase dependent). Resolved in Consequences; the offset is a device-test item.
5. The spec claimed invariants the suite did not check, and invariant 9's text no longer matched. Resolved: `Options::paced_reads` and invariant 9 reworded.
6. The simulation could not show findings 1-3. Resolved: scenarios for held frames, stalls, missed ticks and a rate change; counts reported, asserts at the measured values.
7. Nit: `publish` could take back the frame it just published. Resolved: take-back only of older orders.
8. Nit: AVFoundation pixel buffer pool pressure. Added to the device check.
9. Nit: a skipped tick widened the hysteresis band. Resolved: the band uses the shortest tick interval seen.
10. Nit: semver. Stated in Consequences.

Independent AI session, 2026-12-17, round 2: **approve with minor changes**. All ten round 1 resolutions verified against the code; the simulation printed exactly the table's values. Remaining points and how each was resolved:

1. Above the delay cap pacing gives no benefit and the ADR did not say so. Resolved: Consequences say so, a simulation row above the cap, `capped` and `max_delay` counters, Media Foundation's stop log, and the SC-PC check reads it.
2. The synthetic adapter's paced conformance run never reaches `take_due`. Resolved: stated in Consequences and the spec.
3. Nit: `take_due`'s doc named only the pending limit. Fixed.
4. Nit: the hysteresis band kept the shortest tick interval forever. Fixed: 8 wide intervals in a row adopt the new one.
5. Process: rule 12 still needs the `hot-path-review` checklist and a human maintainer's approval (publish, take and release on every ring went from 30.7 to 43.2 ns), and the owner's approval of this ADR. Both are asked in the pull request.

### Owner approval

Salih approved the decision and its hot-path cost on 2026-12-17 (23:21 UTC, decision card): accept the ADR, merge after the SC-PC Cam Link device check.

### Device check (SC-PC, 2026-12-18)

Cam Link 4K with a 50p HDMI input, Media Foundation, read at 30 fps for 30 s per mode by the ignored device probe `rbs-capture-mf/tests/pacing_hw.rs` (release build, commit 16cfb09):

| Camera mode asked | Newest at tick: repeated ticks | Paced: repeated ticks |
| --- | --- | --- |
| 30 fps (the device converts 50p to 30), run 1 | 224 of 900 (24.9%) | 0 of 900, 0 dropped |
| 30 fps, run 2 | 269 of 900 (29.9%) | 0 of 900, 0 dropped |
| 50 fps, two runs | 0 | 0 |
| 60 fps (default mode, the device converts) | 0 | 0 |

The hardware conformance suite passed with paced reads.

### Correction (2026-12-18): ring size

Decision 3 said cameras use 3 of their 5 slots. That number was wrong: it left one slot for the producer and one for the consumer, but the consumer may hold `capture.frames.in_flight` = 3 frames, and on the Windows D3D11 path it does (the capture node's frame plus the GPU importer's delayed hand-back). With 3 held and 1 being filled, no frame could wait: the producer took the waiting frame back, and `take_due` showed frames before they were due. The SC-PC device build showed it with a Logitech BRIO at 30 fps: 153 of 1836 frames skipped and about one repeat in twelve frames, the same as the newest-frame read. The decision is unchanged; the ring size is now `rbs_capture::handoff::paced_ring_slots(in_flight)` = in-flight + 3 waiting + 1 being filled = 7 for the Media Foundation, AVFoundation and PipeWire camera rings. Costs: two more NV12 textures in the Media Foundation GPU ring (about 6 MB at 1080p), and the PipeWire stream keeps its buffer count. `publish+take_due+release` on a 7-slot ring: 58.3 ns, against 64.5 ns on 5 slots in the same session (noise); `take_due_none` 8.2 ns against 16.0 ns. Regression tests: `pacing_simulation::a_consumer_holding_its_in_flight_frames_still_gets_paced_frames` (5 slots: as bad as the newest read; 7 slots: 0 bad ticks) and `rbs-capture-mf` `frames_wait_for_their_tick_while_the_consumer_holds_its_in_flight_frames`.

Device check of the correction (SC-PC, 2026-12-18, commit 59441b1, Logitech BRIO at 30 fps read at 30 fps, 3 shown frames held as in the app, 30 s per mode, `rbs-capture-mf/tests/pacing_hw.rs`): with 5 slots the paced read repeated 75 of 900 ticks (8.33%, 76 dropped), the same as the newest read; with 7 slots it repeated 1 of 900 (0.11%, 1 dropped).
