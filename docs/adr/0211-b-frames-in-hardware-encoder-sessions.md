# ADR-0211: B-frames in hardware encoder sessions (NVENC first)

- Status: Accepted (2026-12-02, owner, after review round 1; resolutions below)
- Date: 2026-12-02
- Deciders: Salih (owner)
- Builds on: ADR-0031 (shared hardware session `rbs-codec-hw`), ADR-0146 (input reuse), ADR-0147 (native encoder input), ADR-0085 (advanced encoder settings)
- Touches: `rbs-codec-hw` (`Engine`, `Session`, `Plan`, `capability_set`), `rbs-codec-nvenc`, the recording profile default, `output-ports.md`. No port trait, control API or file format change.

## Context

Every hardware session encodes P frames only: NVENC sets `frameIntervalP = 1`, and `rbs_codec_hw::Session` reads slots strictly in submission order, labels each packet `pts = dts` and ends the session on a picture out of order. Every hardware adapter declares `codec.video.b_frames.max = 0`, so the B-frames setting in Settings › Recording (ADR-0085) shows only "0".

Salih measured NVENC AV1 on an RTX 4090 with a 78 s capture at constant quality 23 (thread "Compare RBS and OBS AV1 file sizes", 2026-12-02): 2 B-frames give an 8 % smaller file, 3 give 17 %, with equal or better SSIM. Preset P7 gave nothing over P4.

The port contract already allows reordering: `EncodedPacket` has its own `dts` with `dts <= pts`, the encoder suite checks that `dts` never decreases and that a requested keyframe comes within `max_b_frames + 1` frames, and `max_b_frames` is an upper bound (an encoder with a lower `codec.video.b_frames.max` uses fewer). The muxers already take `dts < pts`: Matroska writes pts per block relative to the cluster (signed), fragmented MP4 and MOV write composition offsets in `trun` with a media-time origin one interleaving bound before the first dts, MPEG-TS and FLV write their own offsets. What is missing is the session and the engine.

Two facts of NVENC in synchronous mode shape the design. With `frameIntervalP > 1`, `nvEncEncodePicture` returns `NV_ENC_ERR_NEED_MORE_INPUT` for frames it holds back; the bitstream buffers passed with those calls are filled later, in the order they were queued, each with the next picture in coding order, and `nvEncLockBitstream` reports in `outputTimeStamp` which input that picture is. So the bitstream buffer of slot `n` can hold the picture of another slot's frame, and that frame's input may still be read after slot `n` was read. Locking a buffer that is still held back would block. For AV1, each output is a temporal unit with exactly one shown frame, in display order (a future frame is coded hidden and later shown by reference), so AV1 output is not reordered and `dts = pts`.

## Decision

1. **Engines may reorder.** `rbs_codec_hw::Engine` gets `fn reorder_depth(&self) -> u32 { 0 }`: how many frames a picture's output may come after a later-submitted frame's output. It is read once at creation. 0 keeps today's behaviour exactly (AMF, QSV, VA-API do not change). NVENC returns the plan's B-frame count for H.264 and HEVC and 0 for AV1.
2. **Output by token.** With depth `D > 0`, the session reads bitstreams in slot order as before, and each output's token must name a frame that is in flight and has not come out yet, else the session ends (`encoder output out of order`, as today). With `D = 0` the token must be the oldest frame's, as today.
3. **Timestamps.** A packet's `pts` is its token's frame timestamp. The `n`-th packet of the session (0-based, counted across flushes) has `dts` = the timestamp of the frame submitted `D` frames before frame `n`; for `n < D` it is the first frame's timestamp minus `D - n` frame intervals of the configured rate, saturating at zero (equal dts only for a first frame within `D` intervals of the clock's origin, which a recording never has). The session keeps the timestamps of the last `2 x slots` submitted frames for this, because the slot of frame `n - D` may already be reused. This is never above `pts` for an encoder whose pictures come out at most `D` places after their submission place, and it never decreases. A packet whose `dts` would be above its `pts` ends the session instead of being mislabelled. With `D = 0`, `dts = pts`, as today.
4. **A slot is free only when both its parts are done.** A slot's bitstream is free once read; its input (and the native frame the session holds for it, ADR-0147) is free only once the picture of its own frame came out. The session reuses a slot only when both hold. The engine releases a native input by the output's token, not by the bitstream slot. Input reuse (ADR-0146) is unchanged: a slot's input is written only when the slot is free.
5. **No waiting on held-back pictures.** An engine never blocks in `output` on a picture it still holds back for reordering: with `wait == false` it answers `Ok(None)`; with `wait == true` it returns `Broken` instead of hanging. NVENC marks a slot ready when the encode call that queued it, or a later one, or end-of-stream, returned success. The session waits only on a slot that must be ready (rule 6).
6. **Bound.** The plan uses `b = min(config.max_b_frames, the codec's maximum, (slots - 2) / 2)` B-frames, so `D + 1` submissions after any frame make its picture ready while slots remain free. With NVENC's 8 slots that is at most 3. H.264 Baseline gets 0. `codec.video.b_frames.max` declares the smallest such value of the listed codecs. `low_latency` does not change it; streams and guest shares already set 0.
7. **NVENC mapping.** `frameIntervalP = b + 1`; B-frames are not used as references (`useBFramesAsRef` disabled, as AV1 has today); look-ahead stays off; `NEED_MORE_INPUT` is a normal result. Preset stays P4 for Quality (the measurement found nothing in P7).
8. **Recording default.** New recording profiles start with 3 B-frames (owner, 2026-12-02); an encoder with a lower `codec.video.b_frames.max` uses fewer. Saved profiles keep their value. Streams and guest shares keep 0.
9. **Hot path.** `submit` and `drain` run per frame on the encoder thread: no allocation, no lock, no new per-frame log line. The per-slot bookkeeping is fixed arrays sized at creation. Before/after numbers of `submit` + `drain` (`cargo bench -p rbs-codec-nvenc --bench encode`) on the RTX 4090 go into the commit.

## Consequences

- Recordings with H.264, HEVC and AV1 on NVENC can use up to 3 B-frames; the Settings choice lists them. Files are smaller at the same quality (8 to 17 % measured for AV1 with FFmpeg's encoder; through this adapter, 60 s of a 1080p30 screen recording at quality 23 on the RTX 4090: 53.8 MB with 0, 47.8 MB with 3 B-frames, 11.1 % smaller, SSIM 0.99676 and 0.99723, `examples/b_frames_compare.rs`).
- One to three frames more encoder delay (33 to 100 ms at 30 fps) for a session with B-frames. Recording does not care; that is why streams and guest shares keep 0.
- The fake engine in `rbs-codec-hw` gains a reordering script (I P B B order for H.264/HEVC, held-back output for AV1) and the encoder conformance suite runs over it at `max_b_frames` 1 to 3, so the contract is checked on every runner. New tests: dts never above pts, dts non-decreasing, a native frame held until its own picture came out, no wait on a held-back picture, flush mid mini-GOP.
- A recording paused on a shared encoder (cut on packets, `output_cut.rs`) loses up to `b` frames before the pause: the reference frame after the pause point comes before the B-frames that need it and is cut with them. An owned chain is cut before the encoder and loses nothing.
- The replay buffer cuts audio from the keyframe's pts, not its dts (`replay.rs`), so a clip's audio does not lead its first picture by up to `D` frames.
- Measured on the RTX 4090 (1080p60, quality 23, release, `slow_drain_time_with_b_frames`): reading a group (a reference and its B-frames) as soon as it was ready, or as soon as the next group was queued, made every 4th `drain` wait 8 to 14 ms (max 24 ms paced at 60 fps). An NVENC session with B-frames therefore has 16 slots instead of 8 and reads a group once two later groups were queued; `drain` p99 is then 100 to 190 µs, max 268 µs, against 70 to 100 µs without B-frames. Cost: 8 more input buffers in a system-memory session (24 MB at 1080p, 96 MB at 4K) and two groups (8 frames, 133 ms at 60 fps) more encoder delay; none for sessions without B-frames.
- The capability is the minimum over the device's codecs: a GPU without HEVC B-frames (Pascal) declares none for H.264 either. Accepted for now; a per-codec capability is a port change of its own.
- End-to-end tests (seconds): reordered packets with these timestamps muxed to Matroska and fragmented MP4 open in FFmpeg with every frame decoded, pts in display order, a seek to the middle starting at a keyframe, and audio and video starts within one frame. On the RTX 4090, `tests/hardware.rs` encodes a moving clip per codec with 3 B-frames (system memory and D3D12 input) and checks that every frame comes out once with `dts <= pts`, that each AV1 packet holds exactly one shown frame, and that FFmpeg decodes the stream; `rbs-cli record` with `--b-frames 3` to MKV and MP4 is checked with `ffprobe` for frame count, order, seek and A/V start.
- AMF and QSV can declare B-frames later by implementing `reorder_depth` with their own engine rules; nothing in the session is NVENC-specific.
- `output-ports.md` (hardware sessions and NVENC sections) is updated in the same change.

## Alternatives considered

- **Let the encoder report dts.** NVENC does not report a decode time; FFmpeg computes it the same way (pts of an earlier input minus the delay). Rejected as not available.
- **`dts = pts - D` frame intervals.** Breaks when frames are dropped or late (the timestamps are not evenly spaced), giving `dts > pts` after a gap. Rejected.
- **More slots instead of the `(slots - 2) / 2` bound.** Possible later (4 B-frames would need 10 slots); the measurement shows 3 is enough, and more slots cost GPU memory in every session.
- **B-frames as references (`MIDDLE`).** May save a little more; it changes the reorder pattern and needs its own hardware measurement. Left for a later change.

## Review

Round 1, independent AI session, 2026-12-02: changes requested (full note: project file `b-frames/adr-0211-review.md`). Resolutions:

1. dts read from a reused slot (major): fixed before the review finished; timestamps are kept in a separate ring of `2 x slots` (decision 3), and `drain_never_waits_on_a_held_back_picture` submits until `Busy` at depths 1 to 3.
2. AV1 not reordered is an NVENC behaviour, not a documented fact (major): checked on the RTX 4090 before merge by the AV1 hardware test above; if it fails, AV1 declares 0 B-frames.
3. `drain` blocking (major, rule 12): confirmed by measurement (8 to 14 ms every 4th drain) and fixed with 16 slots and a two-group read delay; numbers in Consequences. A human approves them.
4. dts saturating at zero: documented in decision 3; recordings never start that close to the clock origin.
5. "before" for "after" in decision 2: the window clause was removed; the token rule is "in flight, not out yet".
6. Pause cut and replay cut: replay fixed; the pause loss is documented (Consequences).
7. Recording default 3 against the stream's 0 stops "record when the stream starts" from sharing one encoder: already the case since new profiles use constant quality (2026-12-02); noted to the owner.
8. Minimum over codecs: accepted (Consequences).
9. Native D3D12 input: the hardware test runs with D3D12 input too; look-ahead stays off by code (`enableLookahead(0)`), temporal AQ is not set.
10. Conformance clamp: raised from 2 to 3; forced IDR inside a B-frame group and flush inside a group are fake-engine tests; MOV and MPEG-TS end to end are left as follow-ups.
11. Spec sync: `output-ports.md` and `recording.md` updated in the same change.

Owner approval: Salih, 2026-12-02, ADR and hot-path numbers (drain p99 under 0.2 ms with 16 slots; 11.1 % smaller AV1 at quality 23).
