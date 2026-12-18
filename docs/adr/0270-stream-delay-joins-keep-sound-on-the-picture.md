# ADR-0270: Stream delay joins keep sound on the picture

- Status: Accepted
- Date: 2026-12-18
- Deciders: Salih (owner)
- Supersedes in part: [ADR-0250](0250-stream-delay-with-safe-cut.md) decision 8 ("Re-stamp", the audio sentence) and decision 9 (the audio of the safe-run loop)
- Spec: [recording outputs](../specs/recording/outputs.md) ("Stream delay")

## Context

ADR-0250 decision 8 stamps audio after a join by its own running clock: "the first audio packet after each join starts at or after the end of the last one sent", and expects the A/V error to stay under one audio packet. Decision 9 repeats the safe run's encoded silence back to back during a rebuild.

The device check on SC-PC (2026-12-18, build `dc336509`, SRT to a local receiver, 10 s delay) showed that this does not hold:

- At a join the delay stage drops audio until `J` plus the codec delay (`AUDIO_JOIN_LEAD`, 50 ms), and the last packets sent before the join differ by the gap between the encoders' latencies. Starting the first packet back to back removes that time from the sound but not from the picture: the received stream's sound led the picture by about 70 ms for the rest of the stream, against a test clip with no offset.
- Restore delay returns as soon as the safe run holds two pictures, before the run's sound has left the audio encoder. The loop then had no sound at all: no audio reached the destination for 10.2 s.
- When the join keyframe came later than `J`, the sound queued meanwhile left first; the picture then caught up to it with a jump of about 2 s.

## Decision

1. **Sound joins on the picture's offset.** At a join of program (a safe cut's join, the end of a rebuild) each audio stream takes the video's offset for that join, so sound and picture keep the sync they had at the encoders. The time cut away at the join becomes a short gap in the sound (about the codec delay), not a lead over the picture. Only where the video's offset would place the first packet before the end of the last audio packet sent does it start there instead (the muxer never sees `NonMonotonic`). When the video join keyframe is queued but not yet sent, the video join is fixed first. ADR-0250's half-second catch-up rule (no kind joins more than 0.5 s behind the other) stays.
2. **Sound never waits ahead of a late keyframe.** When the join keyframe has pts after `J`, audio queued for that join with pts before the keyframe plus the codec delay is dropped, as the pictures of that time are. During a rebuild, queued program sound does not end the loop before the program's join keyframe has arrived.
3. **The loop has the run's sound.** Back to program first sends the safe packets still queued, so none is taken for program. The safe run takes its sound from packets that arrive after Back to program or Restore delay as well, up to `R` less the codec delay when the return came while the run was still being taken; each audio stream completes its own run sound at its first packet past the run's end, and takes that packet when it has none yet (a fast encoder returns before `J` plus the codec delay has passed `R` less it). The audio loop starts once every audio stream's run sound is complete (or the run is full), and each pass starts at the end of the last audio packet sent or at the last video dts sent, whichever is later, so the loop's silence keeps pace with the picture and the program's sound joins it without a jump.

4. **The rebuild always ends.** The loop also ends when the stream is ending (End stream) or when the queue is full before the program is due, so the queue drains and the tail finishes even if the program's keyframe never arrives.
5. **`full` means the delay is whole.** `stream.state` `delay_state` is `full` from the first packet that left on time after the queue started to fill, until the next cut or return. ADR-0250 decision 4's "within one 100 ms release step" test of the time held swung with the encoders' latency gap (59 flips in two short streams on the device).

## Consequences

- After a cut, a rebuild or Restore delay the received sound and picture are in sync as at the encoders; destinations see a gap of a few tens of milliseconds in the audio timeline at each join instead of a lasting offset (about 120 ms once at a rebuild's end with B-frames, where the loop stops at the program keyframe's dts). ADR-0250's "the timeline runs on with no gap" now holds for the picture only; no A/V join error is reported for these joins (none was built), the tests check that sound and picture share one offset. RTMP and SRT receivers accept such gaps (players fill silence).
- The loop's sound starts up to one audio encoder latency after the return (a few tens of milliseconds on real encoders).
- Tests in `rbs-nodes` `delay::tests` simulate the Restore flow with real-looking encoder latencies, with and without the requested keyframe, and check continuous picture times, sound through the rebuild and one offset for sound and picture after it.
- Hot path (P15): `DelayQueue::push` gains a mode check; the rest runs at joins only. Numbers are in PR #86; a human maintainer signs off.

## Alternatives considered

- **Keep back to back and shorten `AUDIO_JOIN_LEAD`.** Reduces the lead but not the encoder-gap part, and a lead returns whenever the encoders' latencies differ.
- **Let the host wait for the run's sound before Restore returns.** Fixes only Restore; the stage would still depend on host timing, and the lead and the late-keyframe jump would remain.
- **Stretch or drop video to meet the sound.** Visible to viewers and needs re-encoding; sound is cheaper to leave a gap in.

## Review

- 2026-12-18, independent AI session (given the ADR, ADR-0250, the spec and the code): changes requested. Blocking: the node applies Back to program between a tick's pushes and its release, so safe packets pushed in that tick stayed queued into the rebuild and could be stamped as program (with the early video join, dts could go back); the tests released first. Should fix: one run-sound flag for every audio stream; an empty run sound when `R` less the codec delay is before `J` plus it (fast encoders); End stream or a full queue during a rebuild without the program keyframe could hang; no B-frame or AAC-sized case in the tests; name the `full` state change. Resolved: decision 3 (queued safe packets sent first; per-stream completion; one packet taken when none), decision 4, decision 5; the simulation now runs in the node's order, with a 60 fps B-frame AAC case, a two-stream case and an end during a rebuild.
- 2026-12-18 17:02Z, Salih (owner): approved ADR-0270 and the hot-path numbers of PR #86, after the Mac device check passed (two rounds: longest audio step 97 ms, video steps one frame, no state flapping, A/V offset unchanged across the cut and rebuild).
