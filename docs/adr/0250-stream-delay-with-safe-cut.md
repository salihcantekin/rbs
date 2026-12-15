# ADR-0250: Stream delay with a safe cut

- Status: Proposed
- Date: 2026-12-15
- Deciders: Salih (owner)
- Builds on: [ADR-0013](0013-zero-cost-when-unused.md), [ADR-0019](0019-encode-mux-transport-ports.md), [ADR-0047](0047-several-outputs-per-canvas.md), [ADR-0060](0060-shortcuts-in-app-and-global.md), [ADR-0087](0087-output-cost-estimate-and-hardware-limits.md), [ADR-0088](0088-replay-buffer-and-retroactive-recording.md), [ADR-0124](0124-pause-recording-and-hold-stream.md), [ADR-0127](0127-multistreaming-to-several-destinations.md)
- Spec: [recording](../specs/recording.md), [output-ports](../specs/output-ports.md), [control-api](../specs/control-api.md), [shortcuts](../specs/shortcuts.md), [output-estimate](../specs/output-estimate.md)

## Context

The owner wants a live stream to reach viewers a fixed time late (5 to 60 seconds), so that when something goes wrong on air (a private window, a phone number, a guest saying something they should not) the streamer can act before viewers see it. OBS has a stream delay (Settings, Advanced) that only delays: it has no way to remove what is already in the delay, so the streamer must end the stream to stop the accident. Broadcast radio solves the same problem with a "dump" button that drops the delayed audio and then slowly rebuilds the delay. RBS should offer the delay and the dump together: one command that throws away what viewers have not seen yet and puts a safe picture on air at once.

Facts that shape the design:

- Raw frames cannot be delayed (ADR-0088: about 186 MB/s at 1080p60). Encoded packets can: a 6 Mbit/s stream delayed 60 s needs about 45 MB plus audio. The delay sits **after the encoder**.
- The replay buffer (ADR-0088) already keeps encoded packets in a preallocated ring inside the output partitions, with shared packet references, a reaper thread for frees and no lock in `process`. A delay is the same kind of store with a different rule: packets **leave when due** instead of being evicted when old.
- Hold stream (ADR-0124 decisions 12 to 14) already makes the stream's own encoder send a hold picture (freeze, black or a chosen scene) with silence or the scene's sound, keeps timestamps running, asks the encoder for a keyframe at the join, and pauses a recording that shares the encoder so the hold never reaches its file.
- One stream can go to several destinations from one encoder (ADR-0127).
- The output node and its transport are a hot path (`hot-paths.md`, mux and transport send loops). Anything added there needs numbers and the owner's sign-off (P15).
- Zero cost when unused (P13): a stream with no delay must not pay for it.

## Decision

1. **What is delayed.** Only live streams. A recording, the replay buffer, the virtual camera, projectors, the guest return feed and every preview stay undelayed: the studio always sees and records the program live. Each stream output (main and vertical canvas) has its own setting; every destination of one stream (ADR-0127) gets the same delayed packets, because the delay sits before the fan-out.
2. **Setting.** `Stream delay` in Settings, Stream: off (default) or a whole number of seconds from 1 to 120 (Q1). It is saved in the output profile's stream section (a stored key: `bump-format`). It can only change while that stream is not live; the next Go live uses it.
3. **Where it runs.** A delay stage in the stream's output node, between the packets it receives and the muxer, built only when the delay is on: the output node gets a type parameter for it, like the pause gates (ADR-0124 decision 8), and `NoDelay`, the default, compiles to nothing. A stream with the delay off builds the node exactly as today.
4. **The queue.** The stage holds shared packet references in a ring preallocated at Go live, sized from the stream's maximum bitrate (VBV peak) times the delay, plus audio and headroom; no growth allocation in `process`. Packets that leave are written and released exactly as the output node does today; packets dropped in bulk (a safe cut, a reconnect skip) go to a reaper thread in batches, as in ADR-0088 decision 6, so no burst of frees runs in `process`. A packet leaves when its master-clock time plus the delay is reached, read from the output node's existing wait clock (`TestClock` in tests). The ring storage and reaper of `rbs-nodes` `replay.rs` are shared with the replay buffer where their rules allow; the release rule is new code. If a bitrate spike fills the ring, the oldest packets leave early (the delay shrinks for a moment), never dropped, and the stream's status says so.
5. **Starting.** On Go live the encoder starts at once; the connection to the destination opens when the first packet is due, so the destination never waits on an idle connection. Until then the live indicator shows "Starts in 0:08". A connection failure is reported at that point.
6. **Safe cut.** The command `stream.safe_cut` ("Cut to safe") acts at once on the stream it names (default: every delayed stream):
    - It starts a hold of that stream (ADR-0124 decision 12) with the safe picture (below), so the encoder makes a keyframe at the hold join `J`.
    - **The safe picture is always a still.** It comes from the Hold stream picture setting (ADR-0124 decision 13), limited to a still: `black`, or the chosen hold scene drawn once at the cut and then held as a still (its moving parts stop). `freeze` is never used for a safe cut, because the last frame encoded before `J` is live program, possibly the accident itself; when the hold setting is `freeze`, the safe cut sends `black`. Its sound is silence. A moving or sounding safe picture is not offered.
    - The delay stage drops every queued packet not yet sent that comes before `J`. Viewers never see them.
    - From `J` the hold's packets are sent without waiting, re-stamped back by the time dropped, so the destination's timeline stays continuous and has no gap. While the safe picture is on air the delay is zero.
    - When the stream shares its encoder with a recording, ADR-0124 decision 14 applies unchanged: the recording pauses while the safe picture is on air. The accident itself is already in the recording, which is not delayed.
    - The command is a registry command (ADR-0050) with a shortcut and a global shortcut allowed (ADR-0060), so it reaches the RBS menu, Stream Deck and MCP.
7. **Back to program, and cutting again.** The command `stream.safe_return` returns the program to the stream with the full delay rebuilt: the encoder switches back to the program and its packets fill the queue for one delay length; meanwhile the stage keeps the destination fed with the still safe picture by repeating its last closed group of pictures and its silent audio, re-stamped (no encoder, no new frames). Because the safe picture is a still and silent, viewers cannot tell the repeat from the hold. When the queue is full again, the program goes out with the full delay. Viewers therefore see the safe picture for one delay length after Back to program. The stream is then protected as before, so Cut to safe can be used as many times as needed in one stream. A safe cut during the rebuild drops the program packets queued so far and stays on the safe picture.
8. **Ending.** End stream sends what is still in the queue and then ends (Q4), so viewers see the end exactly as live; the live indicator counts down "Ends in 0:07", and *End now* drops the queue and ends at once. A safe cut during the countdown works as in decision 6 and then ends.
9. **Reconnect.** When the connection drops and comes back, sending continues from the first packet not sent (the delay grows by the outage). If the queue fills during the outage, it skips forward to the next keyframe so the delay returns to the setting.
10. **Cost first.** The output estimate (ADR-0087) adds the queue's memory (bitrate times delay) to the stream. The stage adds one idle reaper thread only while a delayed stream is live, no encoder session and no GPU work. Hot path: before/after measurements of the output node with the delay off and on, the `hot-path-review` checklist and Salih's sign-off before merge (P15). What a stream with the delay off pays must be zero (decision 3), measured.
11. **Control API** (next free minor at merge time). `stream.safe_cut {canvas?}`, `stream.safe_return {canvas?}`, `stream.end_now {canvas?}`; `stream.state` and `stream.canvas_state` add `delay_ms` (setting), `delay_state` (`filling`, `full`, `safe`, `rebuilding`, `ending`) and `delay_held_ms` (what is queued now). The setting in `settings.get/set`. All `control` scope, live class, with the on-air permission check. `conflict` when the stream is not live or has no delay.
12. **UI** (rule 16: a change to existing UI, so proposal and dark screenshots before merge). Settings, Stream: the delay row and the safe picture row. Live controls and the stream button: a *Cut to safe* button only while a delayed stream is live; *Back to program* while safe; the live indicator shows the delay ("LIVE · 10 s delay"), the start and end countdowns and the safe state in the warning colour, never mistaken for On air. Glossary: Stream delay, Cut to safe, Back to program.
13. **Order of work.** 1) this ADR, specs and estimate; 2) the delay stage with `TestClock` tests (release, overflow, safe cut drop and re-stamp, rebuild loop, end flush, reconnect) and its hot-path numbers; 3) host, settings, API; 4) UI after visual approval; 5) a device test streaming to a test destination on Mac and SC-PC.

### Questions for the owner (with the recommendation)

Owner (need check, 2026-12-15): build it with the recommendations below, except Q2 and Q3, which are decided as decisions 6 and 7 say (a still safe picture; the delay is rebuilt after Back to program, so a stream can be cut as many times as needed).

- **Q1 Range.** Recommended: off by default, 1 to 120 seconds, 10 s offered when turned on. Alternative: the 5 to 60 s first mentioned.
- **Q2 Safe picture.** Decided: the Hold stream picture setting, still only (black, or the hold scene held as a still; never freeze, which would show the live accident), silent (decision 6).
- **Q3 Back to program.** Decided: the delay is rebuilt; viewers see the still safe picture for one delay length, then the program with the full delay (decision 7).
- **Q4 Ending.** Recommended: End stream sends the rest of the queue (viewers see the real end), with *End now* to cut. Alternative: End stream always cuts at once.
- **Q5 Delayed monitor.** Recommended: not in v1 (it needs a decoder); the indicator shows the delay and state. Later, a projector option could show what viewers see.

## Consequences

- A streamer can stop an accident before viewers see it, without ending the stream, and the protection returns after Back to program.
- Viewer chat and interaction lag by the delay; that is the user's choice, stated in the setting's help text.
- The recording keeps the program live; the accident is in the file, which is the safer default for evidence and editing.
- After Back to program, viewers see the safe picture for one more delay length; that is the price of getting the protection back at once. A moving or sounding safe scene is not possible.
- New: a delay stage type in `rbs-nodes`, stream settings key, API methods and fields, estimate line, UI. `recording.md`, `output-ports.md`, `control-api.md`, `shortcuts.md`, `output-estimate.md` and the glossary change in the implementing PRs.
- The output node is a hot path, so the stage needs measurements and the owner's sign-off; the delay-off path must stay unchanged.

## Alternatives considered

- **Delay raw frames before the encoder.** Gigabytes of memory; not possible.
- **Delay only (OBS).** Leaves the streamer no way to stop an accident except ending the stream.
- **Safe cut by a second encoder for the safe picture.** Its parameter sets differ from the stream's, which many destinations reject mid-stream, and it costs a session; the hold on the stream's own encoder avoids both.
- **Leave a gap after the safe cut** (send nothing until the safe picture's packets are due). Destinations show buffering or drop the connection; the re-stamp keeps the timeline continuous.
- **Delay the recording too.** Hides the incident from the studio's own file and adds memory for no gain.
- **Rebuild the delay by time-stretching (radio).** Needs re-encoding; not worth it for video.

## Review

Independent review per ADR-0014. Record: reviewer (human handle, or "independent AI session"), date, verdict (approve / changes requested), main concerns and how each was resolved.
