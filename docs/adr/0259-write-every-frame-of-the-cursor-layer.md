# ADR-0259: Write every frame of the cursor layer

- Status: Proposed
- Date: 2026-12-16
- Deciders: Salih (owner)
- Supersedes: [ADR-0247](0247-record-the-cursor-as-a-separate-track.md) in part: in decision 9's format bullet, "A new sample is written only when the layer's picture changes ... each sample lasts until the next one ... A sample is capped at 1 s and then repeated ... so a still cursor stores one frame per second, not 60". The rest of ADR-0247 is unchanged

## Context

ADR-0247 decision 9 wrote a sample of the cursor layer (`<master stem>.cursor.mov`, PNG in fragmented MOV) only when the picture changed, each lasting until the next one, at most 1 s. It named the variable sample durations as a risk for the first import test.

The test failed. The owner stacked a 20 s take (1080p30, Windows SC-PC, main build 2026-12-16) in DaVinci Resolve Studio: the layer showed "Media Offline" several times mid-clip and looked longer than the master. Measured on that take:

- `ffprobe`: the master has 599 samples, all 1/30 s. The layer has 286 samples over 20.000 s, `avg_frame_rate` 143/10.
- Resolve's own clip properties (scripting API): master 30 fps, 599 frames, 19:29 (seconds:frames); layer **14 fps, 286 frames**, 20:06. Resolve takes the sample count over the duration as a constant rate and reads sample *n* as frame *n*. So the layer plays at the wrong times, runs longer on a 30 fps timeline and has frames with no sample behind them (offline).
- The layer had 600 frames' worth of length against the master's 599: the length rounded the master's 19.978 s up to whole frames.

Editors expect a constant frame rate in an intermediate file. A layer whose every frame is a full PNG would be constant rate but large: a transparent 1080p frame is about 8.5 KB, so about 30 MB a minute at 60 fps (4 times that at 4K) where the changing pictures alone are a fraction of it.

## Decision

1. **One sample per frame.** The layer has exactly one sample for every frame of its length, at the master's frame rate, each one frame long. The renderer hands every frame to the MOV writer; a frame whose picture did not change is the same `Bytes` again and is not encoded again.
2. **A still picture is stored once.** In the MOV writer (`rbs-mux-fmp4`, `Kind::Image`), a sample whose bytes equal the sample before it in the fragment is a *repeat*: it gets its own `trun` with one row whose data offset points at the copy already in that fragment's `mdat`, and adds no bytes to `mdat`. Each picture track `traf` has one `trun` per sample (a data offset is per `trun`; the rows of one `trun` are laid end to end). A repeat stays in its copy's fragment when the picture track is the file's only track: neither the keyframe rule nor the interleaving bound ends the fragment before it; the sample-count bound (65 536) still does, and the next fragment then stores the picture again. A fragment therefore starts at each change. A repeat costs 36 bytes of `moof` per frame (about 7.8 MB for an hour at 60 fps).
3. **The layer's length is the master's frame count**: the master's duration in whole frames rounded to the nearest, not up.
4. `Rendered` reports `samples` (every frame) and `pictures` (encoded and stored).

Overlapping data references are allowed by ISO/IEC 14496-12 (a data offset is just a position) and read by FFmpeg. The fixed file imports in Resolve Studio on Windows as 30 fps with all its frames (Review). The full import check of ADR-0247 decision 9 (Resolve on macOS, Premiere, Final Cut) still runs before the feature is announced.

## Consequences

- Resolve lines the layer up with the master frame for frame. Players and editors that index frames by sample (most of them) see a constant-rate clip.
- File size stays close to the changing pictures; a still hour adds about 8 MB of `moof` rows at 60 fps.
- Render time is unchanged: equal pictures are compared by their state, not by pixels, and encoded once. The MOV writer compares a picture's bytes with the one before it only in an image track (a length check first, then a memory compare of a few kilobytes), off any hot path (offline render).
- A layer made before this change keeps the old layout; *Re-render cursor layer* (not built yet) or a new take makes the new one.
- Tests: `rbs-mux-fmp4` `a_constant_rate_picture_track_stores_a_still_picture_once` (60 frames, three pictures: 60 samples on the grid, each one frame, each picture stored once); `rbs-cursor-render` render tests (a still cursor writes every frame with one picture, motion encodes a picture per change) and the nearest-frame length (the owner's 599-frame take).

## Alternatives considered

- **Every frame a full PNG.** Simplest and certainly read everywhere, but about 30 MB a minute at 1080p60 and 120 MB at 4K60 for a layer that is mostly transparent.
- **QuickTime Animation (`qtrle`) instead of PNG.** Resolve reads it with alpha and an unchanged frame is a few bytes, but it needs a new codec and encoder, a change to a decision the owner made (one PNG-in-MOV file) and a new import test.
- **A non-fragmented MOV whose `stco` repeats chunk offsets.** Same idea with classic sample tables, but needs a second muxer mode; the fragmented writer already exists.
- **Keep variable durations and set an edit list or `mdhd` rate.** Resolve ignores both for the rate; it counts samples.

## Review

Pending: independent review (ADR-0014) and the owner's approval.

Import check on the owner's SC-PC, 2026-12-16 (Resolve Studio scripting API, file from this change's renderer, 1920 x 1080 at 30 fps, 20 s, 600 frames, 420 changed pictures): Resolve reports 30 fps, 600 frames, 00:00:20:00, Video Codec PNG, Alpha mode Straight, Online. `ffprobe -count_frames`: 600 frames, `avg_frame_rate` 30/1. The owner's visual check in a timeline is owed on the next device build.
