# ADR-0250: Stream delay with a safe cut

- Status: Proposed
- Date: 2026-12-15
- Deciders: Salih (owner)
- Builds on: [ADR-0013](0013-zero-cost-when-unused.md), [ADR-0019](0019-encode-mux-transport-ports.md), [ADR-0045](0045-recording-tail-on-stop.md), [ADR-0047](0047-several-outputs-per-canvas.md), [ADR-0060](0060-shortcuts-in-app-and-global.md), [ADR-0087](0087-output-cost-estimate-and-hardware-limits.md), [ADR-0088](0088-replay-buffer-and-retroactive-recording.md), [ADR-0124](0124-pause-recording-and-hold-stream.md), [ADR-0127](0127-multistreaming-to-several-destinations.md)
- Spec: [recording](../specs/recording.md), [recording outputs](../specs/recording/outputs.md), [output-ports](../specs/output-ports.md), [control-api](../specs/control-api.md), [shortcuts](../specs/shortcuts.md), [output-estimate](../specs/output-estimate.md)

## Context

The owner wants a live stream to reach viewers a fixed time late, so that when something goes wrong on air (a private window, a phone number, a guest saying something they should not) the streamer can act before viewers see it. OBS has a stream delay that only delays: nothing already in the delay can be removed, so the streamer must end the stream to stop the accident. Broadcast radio pairs its delay with a "dump" button that drops the delayed part. RBS should offer the delay and the dump together: one command that throws away what viewers have not seen yet and puts a safe picture on air at once, and that can be used again later in the same stream.

Facts that shape the design:

- Raw frames cannot be delayed (ADR-0088: about 186 MB/s at 1080p60). Encoded packets can: a 6 Mbit/s stream delayed 60 s needs about 45 MB plus audio. The delay sits **after the encoder**.
- The replay buffer (ADR-0088, `rbs-nodes` `replay.rs`, `replay_node.rs`) keeps encoded packets as shared references in a ring preallocated at arm time, hands evicted packets to a reaper thread in batches and takes no lock in `process`.
- Hold stream (ADR-0124 decisions 12 to 14, `rbs-record` `studio/hold.rs`, spec `recording/outputs.md`) makes a stream's chain send a hold picture with silence or a scene's sound while timestamps run on. As built, the hold's first tick sends the newest program readback and pins it as the frozen picture, a black hold sends black only from the next tick, and a scene hold sends the frozen frame until the first scene readback (up to `HOLD_SCENE_TIMEOUT`, 2 s) and falls back to `Freeze`. A hold does **not** request a keyframe at its join; only a pause does (ADR-0124 decision 7). The hold is on the chain: every stream sharing the chain is held with it, and a recording sharing it must pause first (decision 14).
- Each destination of a multistream (ADR-0127) is its own output with its own output node and transport; the destinations share one encoder chain through separate packet links, and the payloads are shared `Bytes`.
- The output node (`rbs-nodes` `output.rs`) creates and starts its transport and writes the muxer header in `prepare` (blocking), writes packets in `process` by the tick time (`ctx.tick().time`), and drains for at most `DEFAULT_FINISH_TIMEOUT` (5 s) in `release`. Its `WaitClock` serves only the blocking waits of `prepare` and `release`. It forwards transport feedback (`KeyframeRequested`, `BitrateHint`) to the encoder.
- The RTMP transport reconnects by itself; while unlinked it keeps staged items within its own limits, keeping the newest groups of pictures (`rbs-transport-rtmp` `session.rs`).
- `RateControl` bounds a stream's rate for CBR and VBR (peak); constant quality has no bound.
- The output node and transports are a hot path (`hot-paths.md`), and so is the export. Zero cost when unused (P13).

## Decision

### The delay

1. **What is delayed.** Only live streams. A recording, the replay buffer, the virtual camera, projectors, the guest return feed and every preview stay undelayed: the studio always sees and records the program live. The setting is per stream output (main and vertical canvas); every destination of that stream uses it.
2. **Setting.** `Stream delay` in Settings, Stream: off (default) or whole seconds from 1 to 120, with 10 s offered when turned on (Q1). It is a key of the output profile's stream section, added following `bump-format` (an optional key may keep the section's format version, as earlier stream keys did). It changes only while that stream is not live; the next Go live uses it. A delayed stream must use CBR or VBR; with constant quality the delay row is disabled with that reason and Go live with a delay is refused.
3. **One delay stage per destination output node.** The output node gains a type parameter beside `S: SpanPolicy` and `G: PacketGate`: `NoDelay`, the default, compiles to nothing, and `PacketDelay` is built only for a stream with the delay on. Each destination's node has its own stage; payloads are shared `Bytes`, so the memory is counted once and only ring slots repeat. A destination that joins a running delayed stream starts with an empty queue and sends its first packet one delay later; a destination that fails leaves the others alone (ADR-0127).
4. **The queue.** The stage holds shared packet references in a ring preallocated in `prepare`, sized from the rate control's bound (CBR rate or VBR peak) times the delay, plus audio and headroom, and never more than a memory limit (default 512 MiB, shown with the setting). A packet is released when the tick time `ctx.tick().time` reaches its master-clock time plus the delay (tests drive time through the engine's `TestClock`). Released packets are written and freed exactly as the output node does today. Packets dropped in bulk (a safe cut) go to a reaper thread in batches as in ADR-0088 decision 6, so no burst of frees runs in `process`; that thread exists only while a delayed stream is live. No growth allocation and no lock in `process`. If a spike fills the ring, the oldest packets are released early (the delay shrinks for a moment), never dropped, and the stream's state says so.
5. **Starting.** The transport connects and writes its header in `prepare`, as today, so a wrong key or address fails at Go live. No media is written until the first packet is due; the live indicator shows "Starts in 0:08". The device test (decision 15) checks that YouTube and Twitch keep an idle publish for the largest delay; if a destination drops it, the range's maximum is lowered to what it accepts before merge.
6. **Ending.** End stream sets the stream's end time (ADR-0045); the stage keeps releasing on its ticks until the queue is empty, and only then is the output's tail done and `release` runs, so its 5 s drain covers only the transport's own flush. The live indicator counts down "Ends in 0:07". *End now* (`stream.end_now`) drops the queue and ends at once. A safe cut during the countdown works as in decision 8 and then ends.
7. **Reconnect and feedback.** The transport's own reconnect policy applies unchanged: the stage keeps releasing by time, the transport keeps or drops staged items as it does today, and the delay stays at its setting. While a stream is delayed, transport feedback to the encoder is turned off: a keyframe or bitrate change made now would reach viewers one delay late, after the condition has changed. The stream's state reports the feedback it ignored.

### The safe cut

8. **Cut to safe.** The command `stream.safe_cut` ("Cut to safe") acts on the stream it names (default: every delayed stream):
    - The host starts a **safe hold** on the stream's chain and requests a keyframe (ADR-0124 decision 7) at `J`, the time of the first safe frame, at least two render periods after the request (ADR-0124 decision 2). The keyframe must start a closed group of pictures, as ADR-0124 decision 5 already requires; a chain whose encoder lacks `codec.reconfigure: keyframe` cannot be cut, and Go live with a delay on it is refused with that reason. When a recording shares the chain, its pause must begin first (ADR-0124 decision 14), so the cut takes effect within two render periods plus that wait.
    - **The safe picture is a still and silent.** The safe hold never sends program: from its first tick the export sends black (the newest program readback is not sent or pinned). With the hold scene setting, it sends black until the first scene readback, pins that frame and repeats it (the scene's moving parts stop); on a scene fallback it sends black, never `Freeze`. A hold picture of `freeze` sends black for a safe cut. Sound is silence. This new export hold mode is a hot-path change: measured, reviewed and signed off like ADR-0124 phase 2.
    - **Drop by time.** Each delay stage drops, in decode order, every video packet not yet sent whose pts is before `J`, until the keyframe at `J`, including packets that arrive after the command (encoder latency, B-frames), with the rules of `CutGate` (`output_cut.rs`) reused. Audio packets with pts before `J` are dropped; audio joins at the first packet at or after `J`, with a join error under one packet, recorded like ADR-0124's `join_error_ns`.
    - **Re-stamp.** Packets from `J` are released without waiting, shifted back by one shift for video and audio: the keyframe's new dts is one frame after the last dts sent, every new pts stays above the highest pts sent (B-frames), and each later dts is clamped to stay above the last one written while at or below its pts, as `CutGate` does. The destination's timeline runs on with no gap. While safe, the delay is zero.
    - The hold is on the chain, so every stream sharing it (delayed or not) shows the safe picture.
    - It is a registry command (ADR-0050) with a shortcut and a global shortcut allowed (ADR-0060), so the RBS menu, Stream Deck and MCP reach it.
9. **Back to program, and cutting again.** `stream.safe_return` ends the safe hold with a keyframe requested at the first program frame, and the full delay is rebuilt: the program's packets fill the queue for one delay length, while the stage keeps the destination fed by looping the **safe run**, the decode-order packets from the safe cut's keyframe up to one keyframe interval (any decode-order run from a closed keyframe decodes on its own), re-stamped each pass with the same rules as decision 8, with silent audio. Because the safe picture is a still, viewers cannot tell the loop from the hold. If Back to program comes before the safe keyframe has arrived, the return waits for it. When the queue is full, the program goes out with the full delay; the shift falls by the delay. Viewers see the safe picture for one delay length after Back to program; then the stream is protected again, so Cut to safe can be used as many times as needed in one stream. A safe cut during the rebuild drops the queued program packets and stays on the safe picture.
10. **Other commands.** Hold stream and Resume stream on a stream that is safe or rebuilding are `conflict`. Break holds and pauses the other outputs and leaves a safe stream safe; ending a Break does not return a safe stream to program.

### Cost, API, UI, order

11. **Cost first.** The output estimate (ADR-0087) adds the queue's memory to the stream. No encoder session and no GPU work are added; a stream with the delay off builds the node as today and pays nothing, measured.
12. **Hot paths.** The delay stage (output node), the safe-hold export mode and the drop and re-stamp code need before/after measurements (delay off, on, during a safe cut and a rebuild), the `hot-path-review` checklist and Salih's sign-off before merge (P15).
13. **Control API** (next free minor at merge time). `stream.safe_cut {canvas?}`, `stream.safe_return {canvas?}`, `stream.end_now {canvas?}`; `stream.state` and `stream.canvas_state` add `delay_ms` (setting), `delay_state` (`filling`, `full`, `safe`, `rebuilding`, `ending`), `delay_held_ms` (queued now) and `delay_shrunk` (decision 4). The setting in `settings.get/set`. `control` scope, live class, with the on-air permission check. `conflict` when the stream is not live, has no delay, or is already in the asked state.
14. **UI** (rule 16: a change to existing UI, so a proposal and dark screenshots before merge). Settings, Stream: the delay row (with its memory) beside the existing hold picture rows. Live controls and the stream button: *Cut to safe* only while a delayed stream is live, *Back to program* while safe; the live indicator shows the delay ("LIVE · 10 s delay"), the start and end countdowns and the safe and rebuilding states in the warning colour, never mistaken for On air. Glossary: Stream delay, Cut to safe, Back to program.
15. **Order of work.** 1) this ADR, specs and estimate; 2) the delay stage with `TestClock` tests (release, spike, end flush, late destination), then the safe-hold export mode, drop, re-stamp and safe-run loop, with muxer tests for FLV over RTMP and MPEG-TS over SRT (re-stamped and repeated packets, the muxer's own PCR and continuity counters), and the hot-path numbers; 3) host, settings, API; 4) UI after visual approval; 5) a device test streaming to a test destination on Mac (VideoToolbox) and SC-PC (NVENC), including the idle-publish check of decision 5.

### Owner answers

Owner (need check, 2026-12-15): build it with the recommendations, with a still safe picture and the delay rebuilt after Back to program, so a stream can be cut as many times as needed.

- **Q1 Range.** Off by default, 1 to 120 s, 10 s when turned on (recommended; decision 5 may lower the maximum).
- **Q2 Safe picture.** Decided: still and silent only (decision 8).
- **Q3 Back to program.** Decided: the delay is rebuilt; viewers see the safe picture for one delay length, then the program with the full delay (decision 9).
- **Q4 Ending.** End stream sends the rest of the queue, with *End now* (recommended).
- **Q5 Delayed monitor.** Not in v1; a projector option later could show what viewers see (recommended).

## Consequences

- A streamer can stop an accident before viewers see it, without ending the stream, and the protection returns after Back to program.
- Viewer chat lags by the delay; the setting's help text says so.
- The recording keeps the program live; the accident is in the file.
- After Back to program viewers see the safe picture for one more delay length. A moving or sounding safe scene is not possible.
- A non-delayed stream that shares the chain also shows the safe picture during a cut.
- Delayed streams lose transport feedback (keyframe requests, bitrate hints) and need CBR or VBR.
- New: a delay stage type and a safe-hold export mode in `rbs-nodes`, host changes in `rbs-record`, a stream settings key, API methods and fields, an estimate line, UI. `recording.md`, `recording/outputs.md`, `output-ports.md`, `control-api.md`, `shortcuts.md`, `output-estimate.md` and the glossary change in the implementing PRs.

## Alternatives considered

- **Delay raw frames before the encoder.** Gigabytes of memory; not possible.
- **Delay only (OBS).** Leaves no way to stop an accident except ending the stream.
- **Use the existing hold as is for the cut.** Its first tick sends and pins the newest program frame, and a scene hold shows that frame until the scene arrives, so the accident could reach viewers.
- **A second encoder for the safe picture.** Its parameter sets differ from the stream's, which many destinations reject mid-stream, and it costs a session.
- **Leave a gap after the cut or during the rebuild.** Destinations show buffering or drop the connection; the re-stamp and the safe-run loop keep the timeline continuous.
- **Return to program with no delay.** Simpler, but the stream stays unprotected until the next Go live; the owner chose the rebuild.
- **Connect only when the first packet is due.** Would need a transport start from `process` or a late node insertion; connecting in `prepare` keeps today's code and reports errors at Go live.
- **One delay stage before the fan-out.** There is no shared node there today; one stage per destination costs only ring slots because payloads are shared.

## Review

- 2026-12-15, independent AI session (round 1, given only the ADR, specs, principles and code): changes requested. Blocking: a hold requests no keyframe and its first tick sends the program frame (fixed by the safe-hold mode and a keyframe at `J`, decision 8); "scene held as a still" did not exist and falls back to freeze (now a defined mode with black before the first scene frame and on fallback); the delay is not before the fan-out (one stage per destination, decision 3); the rebuild repeat was under-specified (the safe run from a closed keyframe, decision 9). Should fix: release by tick time, not `WaitClock` (decision 4); re-stamp rules (decision 8); reconnect follows the transport's policy (decision 7); start and end fit today's node (decisions 5 and 6); sizing needs a rate bound (decisions 2 and 4); transport feedback is turned off while delayed (decision 7). Notes: other commands (decision 10), settings format via `bump-format` (decision 2). A second round by a different fresh reviewer and the owner's approval are still open.
