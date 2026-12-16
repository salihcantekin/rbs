# ADR-0259: Write every frame of the cursor layer

- Status: Accepted
- Date: 2026-12-16
- Deciders: Salih (owner)
- Supersedes: [ADR-0247](0247-record-the-cursor-as-a-separate-track.md) in part: the click effect's default in decision 9's style (now off, decision 5), and in decision 9's format bullet, "A new sample is written only when the layer's picture changes ... each sample lasts until the next one ... A sample is capped at 1 s and then repeated ... so a still cursor stores one frame per second, not 60". The rest of ADR-0247 is unchanged

## Context

ADR-0247 decision 9 wrote a sample of the cursor layer (`<master stem>.cursor.mov`, PNG in fragmented MOV) only when the picture changed, each lasting until the next one, at most 1 s. It named the variable sample durations as a risk for the first import test.

The test failed. The owner stacked a 20 s take (1080p30, Windows SC-PC, main build 2026-12-16) in DaVinci Resolve Studio: the layer showed "Media Offline" several times mid-clip and looked longer than the master. Measured on that take:

- `ffprobe`: the master has 599 samples, all 1/30 s. The layer has 286 samples over 20.000 s, `avg_frame_rate` 143/10.
- Resolve's own clip properties (scripting API): master 30 fps, 599 frames, 19:29 (seconds:frames); layer **14 fps, 286 frames**, 20:06. Resolve takes the sample count over the duration as a constant rate and reads sample *n* as frame *n*. So the layer plays at the wrong times, runs longer on a 30 fps timeline and has frames with no sample behind them (offline).
- The layer had 600 frames' worth of length against the master's 599: the length rounded the master's 19.978 s up to whole frames.

Editors expect a constant frame rate in an intermediate file. A layer whose every frame is a whole RGBA PNG is constant rate but large: a transparent 1080p frame is about 8 KB (deflate cannot go much below 1/1032 of the 8.3 MB raw frame), about 15 MB a minute at 30 fps and 29 MB at 60 fps, 4 times that at 4K.

## Decision

1. **One sample per frame.** The layer has exactly one sample for every frame of its length, at the master's frame rate, each one frame long, and every sample holds its own copy of its picture. The renderer encodes a picture only when the layer's state changes; an unchanged frame hands the same `Bytes` to the MOV writer again, which writes it again. The MOV writer (`rbs-mux-fmp4`) is unchanged.
2. **Indexed PNG.** A picture with at most 256 colours (a cursor and its click rings nearly always) is written as PNG colour type 3: a palette with `tRNS` alpha, one byte a pixel, every fully transparent pixel index 0. A transparent 1080p frame is about 2 KB instead of about 8 KB. A picture with more colours is written as 8-bit RGBA as before. The decoded pixels are exactly the RGBA picture's (no quantising), except that a fully transparent pixel decodes as 0, 0, 0, 0 whatever colour it held, which shows the same with straight alpha. The `png ` sample entry keeps depth 32: it describes the decoded picture, and readers take the colour type from each PNG. It is still PNG in MOV, the owner's format decision.
3. **The layer's length is the master's frame count**: the master's duration in whole frames rounded to the nearest, not up.
4. `Rendered` reports `samples` (every frame) and `pictures` (encoded).
5. **No click rings by default** (owner, 2026-12-16). The layer's style keeps its click effect, but it is off by default: the Click rings filter already draws clicks when a user wants them, and a ring the user did not ask for looked like a mistake in the owner's takes.

## Consequences

- Resolve lines the layer up with the master frame for frame (timeline check, Review). Players and editors that index frames by sample see a constant-rate clip.
- Size: about 2.5 KB a frame at 1080p for a typical layer, so about 4.5 MB a minute at 30 fps, 9 MB at 60 fps (about 540 MB an hour at 1080p60), about 4 times that at 4K; small against a master (a 50 Mbit/s master is about 22 GB an hour).
- Render time is unchanged: equal pictures are compared by their state, not by pixels, and encoded once; building the palette scans only the drawn area. The renderer is offline on its own thread, off the hot paths.
- A layer made before this change keeps the old layout; *Re-render cursor layer* (not built yet) or a new take makes the new one.
- If a master drops or repeats frames (encoder overload), its sample count can differ from its duration times its rate; the layer still matches the master's time, which is what an editor uses after it conforms the master. A truly variable-rate master would need the master's own sample times; RBS masters are written at a nominal constant rate.
- Tests: `rbs-mux-fmp4` `a_constant_rate_picture_track_has_a_whole_sample_per_frame`; `rbs-cursor-render` render tests (a still cursor writes every frame with one picture, motion encodes a picture per change), the indexed and RGBA encodes (exact decode, buffer cleared between pictures), the nearest-frame length (the owner's 599-frame take) and the frame count of a paused take.

## Alternatives considered

- **Repeat samples that point at one stored copy** (one `trun` per sample with backward data offsets in fragmented MOV). Legal in ISO/IEC 14496-12 and read by FFmpeg, and Resolve's clip information showed 30 fps and 600 frames, but its timeline still showed Media Offline gaps (owner, 2026-12-16). Rejected.
- **A non-fragmented MOV whose `stco` repeats chunk offsets.** Same idea with classic sample tables; FFmpeg decoded it frame-identical, but Resolve's timeline showed gaps too (owner, 2026-12-16). Rejected.
- **Every frame a whole RGBA PNG.** Passed the timeline check, but about 4 times larger than indexed.
- **QuickTime Animation (`qtrle`).** An unchanged frame is a few bytes and Resolve reads it with alpha, but it needs a new codec and encoder and changes the owner's PNG-in-MOV decision: a separate ADR if size ever matters more.
- **Keep variable durations and set an edit list or `mdhd` rate.** Resolve ignores both for the rate; it counts samples.

## Review

Independent review round 1 (independent AI session, 2026-12-16, `/mnt/project-files/cursor-track/adr-0259-review.md`): changes requested. Decisions on constant rate and nearest-frame length approved; shared samples to be dropped unless they pass a Resolve timeline check; recommended indexed PNG; spec and a paused-take count test. All applied: shared samples dropped (both layouts failed the timeline check below), indexed PNG is decision 2, spec updated, test added. Round 2 (same reviewer, 2026-12-16): approve; notes on transparent-pixel wording and the sample entry depth folded into decision 2 and the spec. Owner (Salih) accepted 2026-12-16, after his SC-PC test of the build (Resolve timeline without gaps).

Checks on the owner's SC-PC, Resolve Studio 21, 2026-12-16, a renderer test file of 1920 x 1080 at 30 fps, 20 s, 600 frames, 420 changed pictures, stacked over a master in a timeline:

| File | Clip information (scripting API, metadata only) | Timeline playback (owner) |
| --- | --- | --- |
| The take as built before this change (286 samples) | 14 fps, 286 frames | Media Offline gaps |
| Repeat samples, fragmented MOV | 30 fps, 600 frames | Media Offline gaps |
| Repeat chunk offsets, classic MOV | not read | Media Offline gaps |
| Whole RGBA PNG per frame | not read | no gaps |
| Whole indexed PNG per frame (decision 2) | not read | no gaps |

`ffprobe -count_frames` on the indexed file: 600 frames, `avg_frame_rate` 30/1; its decoded RGBA frames are identical (framemd5) to the whole RGBA file's. 1.5 MB against 5.1 MB.
