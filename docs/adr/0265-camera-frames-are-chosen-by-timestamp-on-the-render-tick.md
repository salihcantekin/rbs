# ADR-0265: Camera frames are chosen by timestamp on the render tick

- Status: Proposed
- Date: 2026-12-17
- Deciders: Salih (owner), independent reviewer

## Context

The capture source node takes the newest frame at each render tick (`CaptureSession::latest_frame`, capture port spec "Pull, not push", ADR-0038 decision 2). The adapters' rings keep one waiting frame: a second frame published before the tick replaces the first (`Ring::publish`, counted as dropped).

Salih's setup (2026-12-17): a Cam Link 4K fed 50p by a Sony ZV-E10 II, RBS at 30 fps, Media Foundation. Frames arrive 30 to 36 ms apart. When the camera's frame phase sits near the render tick, arrival jitter moves frames across the tick: one tick finds no new frame (the picture repeats) and the next finds two (one is never shown). Recordings showed about 13% repeated frames, while the same device opened directly gives 30 distinct pictures per second. In a 28-minute recording the bad stretches come and go (0-55 s, about 21-24 min): the slow phase beat between the camera clock and the render clock.

OBS avoids this for asynchronous video sources by keeping a short queue and showing the frame whose timestamp matches the render time (`obs-source.c`, `ready_async_frame`), with a small delay so the frame has arrived. Salih asked for the same in RBS (thread "Smooth camera frames with timestamp pacing", 2026-12-17). The need check is waived: the owner asked for it (rule 21).

Constraints: `latest_frame` and the node's `process` are hot paths (P6, [hot paths](../architecture/hot-paths.md)): no allocation, lock or wait. Every frame's timestamp is already its capture instant in master time (capture port invariant 2), but some devices and paths stamp close to delivery, so timestamps can carry the same jitter as arrival.

## Decision

1. **A paced read beside `latest_frame`.** `CaptureSession` gets `frame_for_tick(&mut self, tick: Timestamp) -> Result<Option<VideoFrame>, CaptureError>`, real-time under the `latest_frame` rules. The default calls `latest_frame`, so an adapter that does not pace keeps today's behaviour. `latest_frame` keeps "latest wins" (capture port invariant 5) and the conformance suite is unchanged; replay and other consumers that want the newest frame keep it.
2. **Which frame.** `frame_for_tick` returns the newest waiting frame whose paced time (decision 4) is at or before `tick - delay` (decision 5). Older waiting frames are released and counted in `dropped`. Newer ones stay waiting for a later tick. `None` keeps the last frame on the link, as today. Safety rule: when no frame is due and the ring already holds its limit of waiting frames (decision 3), the oldest is returned, so a wrong delay can never freeze the picture.
3. **The ring keeps a short queue.** `rbs_capture::handoff::Ring` keeps up to `pending_limit` published frames instead of one (each waiting slot tagged with a publish order number; a consumer takes a slot by compare-and-swap of that tag, so a slot the producer reused is never taken by mistake). The limit is 1 by default, which is today's "newest replaces the waiting one". An adapter that paces sets it at session start (`Ring::with_pending_limit`; cameras use 3 of their 5 slots). Publishing over the limit releases the oldest waiting frame (dropped). A `claim` that finds no free slot takes back the oldest waiting frame instead of dropping the new one (dropped either way; the newer frame wins). `take` keeps its contract: the newest waiting frame, older ones released and dropped. All of it stays lock-free and allocation-free; each call scans the fixed slots once, retries at most once per slot when the producer races it, and never waits.
4. **Paced time.** A `FramePacing` value held by the consumer (fixed size, no allocation) gives every frame a paced time from its timestamp: an alpha-beta tracker of the frame period (gain 1/8 on the phase, 1/128 on the period, the period measured as the mean interval over the first 16 frames). A gap of several periods (the OS dropped frames) advances by whole periods; a timestamp more than half a period from the prediction, or a gap over 8 periods, restarts the track at that timestamp. Paced times strictly increase. The frame's own timestamp is unchanged; the paced time is only used to choose.
5. **Delay.** `delay` starts at 0 when the session starts and grows, never shrinks, within the session: each frame first seen at a tick sets it to at least `previous tick - paced time + 2 ms` (the frame was not there at the previous tick, so its deadline must lie after it). It is capped at 100 ms and at `(pending_limit - 1)` frame periods, so waiting frames fit the ring. With device timestamps a few milliseconds behind arrival, the delay stays a few milliseconds plus the arrival jitter, below one frame. A frame is due at `tick - delay`, moved by a hysteresis band of an eighth of the tick interval while frames sit near a deadline: when the last frame taken was due by less than the band, a frame up to the band late is still taken; when it was due almost a whole tick early, a frame up to the band early still waits. So the small noise left in paced times cannot move a frame between two ticks when the camera's phase sits on the render tick.
6. **Where it applies.** The capture source node calls `frame_for_tick` with its tick time for every session. The camera adapters (Media Foundation, AVFoundation, PipeWire camera streams) implement it. Screen, window and application capture keep the default (newest frame): their content arrives only on change, and the lowest delay matters more there. A later change may pace them after measuring.
7. **Hot-path budget.** `frame_for_tick` with a due frame costs at most 2x the measured `take` cost and at most 100 ns per call more than the old `take` on the cloud bench (`cargo bench -p rbs-capture --bench handoff`); numbers below and in the capture port spec.

### Measurements

Cloud container (4 cores), `cargo bench -p rbs-capture --bench handoff`, the same machine before and after, 2026-12-17: publish, take and release 30.7 -> 43.8 ns (the waiting-frame scans in `publish` and `take`); take with nothing new 6.5 -> 5.7 ns; publish, `take_due` and release on a camera ring 51.4 ns; `take_due` with nothing due 10.4 ns. At 60 camera frames per second that is under 1 µs per second per camera.

Simulation (`cargo test -p rbs-capture --test pacing_simulation -- --nocapture`): a camera with 2 ms latency and 0-6 ms arrival jitter, 10 s per run, each phase between camera and render in 1 ms steps, counting ticks whose picture advanced by a number of frames the two rates cannot explain:

| Case | Newest at tick | Paced read | Learned delay |
| --- | --- | --- | --- |
| 30 on 30, device timestamps | 5.35% | 0.00% | 9.0 ms |
| 30 on 30, delivery timestamps | 5.35% | 0.00% | 4.4 ms |
| 60 on 30 | 11.37% | 0.00% | 9.0 ms |
| 30 on 60 | 0.00% | 0.00% | 9.3 ms |
| 25 on 30 | 0.00% | 0.00% | 9.7 ms |
| 30 on 30, 20-28 ms latency | 7.76% | 0.00% | 29.0 ms |
| 29.97 on 30, 60 s | 32 skips, 34 repeats | 0 skips, 2 repeats (the true beat) | |

The percentages average every phase, also those where the beat never hits; the device's 13% came from long stretches at an unlucky phase.

## Consequences

- Each tick gets exactly one new frame when the camera and the canvas run at the same rate, whatever their phase. A camera whose clock drifts from the render clock still gives one repeat or one skip per beat period (seconds to minutes), as in OBS; that cannot be removed without resampling.
- The camera picture is shown up to `delay` later than today, a few milliseconds in the common case; sound is not delayed, so the audio offset changes by that amount. Measured on the device test.
- Up to two more camera surfaces are held while waiting. Slot counts do not change; a full ring drops the oldest waiting frame instead of the newest.
- Tests: deterministic ring tests (queue, limit, take-back on claim, take, `take_due`, clear, a two-thread race test), `FramePacing` unit tests, and simulations on a virtual clock with seeded jitter (30 on 30, 60 on 30, 30 on 60, 25 on 30, clock drift, delivery-stamped timestamps, a phase sweep) that count repeated and lost frames for newest-at-tick and for the paced read.
- Spec updates (in this change): capture port (`frame_for_tick`, ring queue, pacing, "Pull, not push"), io-nodes (capture source node `process`), hot paths list. On acceptance, ADR-0038's status line names this ADR as amending decision 2 (the node takes `frame_for_tick`, not `latest_frame`).
- Device check owed: Salih's Cam Link setup on SC-PC, 30 fps, count repeated frames in a recording (before about 13%).

## Alternatives considered

- **Fixed one-frame delay.** Simple, but costs a full frame of latency on every camera and still repeats when timestamps carry delivery jitter.
- **Change `latest_frame` itself.** Breaks "latest wins" for replay and screen capture and the conformance checks built on it; a separate method keeps both.
- **A queue in the capture node.** The ring replaces a waiting frame before the node sees it, so the node cannot keep frames it never got; the queue has to be in the ring.
- **Smoothing in each adapter's producer.** The same logic copied into five adapters, three of them testable only on devices; consumer-side pacing is written and tested once.
- **Resampling to the canvas rate (frame blending).** Costs GPU work every tick and blurs motion; not what OBS does.

## Review

Pending: independent review per ADR-0014.
