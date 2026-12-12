# ADR-0218: Media source: the probe's decoder kept for the first run, and kept animation frames

- Status: Accepted 2026-12-04 (owner approved, decision card; independent review rounds 1 and 2, see Review)
- Date: 2026-12-04
- Deciders: Salih (owner)
- Amends: [ADR-0108](0108-media-file-source.md) decision 3 (the probe drops its decoder) and the `rbs-media-decode` port of decision 4 (one payload kind and one factory method added)
- Builds on: [ADR-0013](0013-zero-cost-when-unused.md), [ADR-0140](0140-stinger-transition.md) (`keep_alpha`)
- Findings: perf audit C-16, C-23 ([capture-sources.md](../perf/audit-2026-11/capture-sources.md)); K9-c in [plan-2026-11.md](../perf/plan-2026-11.md#k9-action-list-2026-12-04). C-10 (a shorter picture lead) was in the first draft and is left out, see Alternatives.

## Context

- **C-23.** Decision 3 has the probe open the file, read one picture, and drop the decoder and file handle; the first worker run opens the file again (`rbs-sources` `probe_media`, `rbs-nodes` `worker::run`). On macOS an `AVURLAsset` load costs tens of milliseconds for a large `moov` or a slow disk; `AvfDecoder::seek` rebuilds only the reader and keeps the asset, so a kept decoder saves that load. Media Foundation's decoder is bound to a COM apartment and, for native pictures, to the render adapter's LUID, which the probe does not know.
- **C-16.** `rbs-media-anim` decodes every frame of a looping GIF, APNG or animated WebP again on every pass (LZW, deflate or VP8L, then composing), and hands out a newly filled `Vec<u8>` per picture, because the port's only system payload is an owned `Vec<u8>` (`PictureData::System`). An overlay GIF loops for the whole show. Measured in the cloud container (`cargo bench -p rbs-media-anim --bench loop_pass`, main 3feaf0f): one pass of a 30-frame 480x270 GIF 25 ms, of a 10-frame 1280x720 GIF 65 ms of CPU, plus a new 0.5 to 3.7 MB buffer per picture.

## Decision

1. **Shared system pictures (port, additive).** `PictureData` gains `Shared { layout, color, bytes: bytes::Bytes }`, built with `Picture::shared`, for a system picture an adapter keeps and hands out again. It follows every rule of `System` (layouts, the 8192-pixel and 128 MiB limits, `system_bytes`). `Picture::system_pixels()` returns layout, colour and bytes for both kinds; code that reads system pixels uses it instead of matching variants (the worker, the stinger cover search, tests). The worker turns either kind into the frame's `Bytes` without a copy. `PictureData` is `#[non_exhaustive]`, so the change is additive (minor version); `bytes` becomes a dependency of the port crate, the same crate and version `rbs-core` already uses for `SystemFrame`.
2. **`rbs-media-anim` keeps the animation.** At `open` the decoder knows the frame count and size (the headers it already reads for the length). When `count x width x height x 4` is at most 64 MiB (`KEEP_BUDGET`: 16 frames of 1080p, 240 of 480x270), it keeps every composed frame it produces, from frame 0 on and in order, as `Bytes`, including the frames `seek` composes on its way forward, and hands each out as `Picture::shared`. A read or a seek inside the kept frames serves them: no file read, decode, compose, allocation or copy. A read past them reopens the file if needed, composes forward to the first frame not kept, and keeps on from there. When the file ends, every frame is kept and the file decoder is closed. So a ranged loop (a start after frame 0, an end before the last frame) is served from memory after its first pass too. Over the budget, or when the file has more frames than its headers said, nothing more is kept and every pass decodes as before. The kept frames belong to the decoder, so they go when the worker drops it (pause release, end hold, Standby): an idle source holds none. Each picture is still uploaded to the GPU per showing; keeping textures is a later step in the picture node.
3. **The probe's decoder is kept for the first run (replaces "then drops the decoder and the file handle" in decision 3).**
   - `MediaDecoderFactory::reusable_after_probe()` (default false) says that a decoder from `open` has no thread affinity and is the decoder `open_for(DecodeTarget::none())` would give. `rbs-media-anim` and `rbs-media-avf` say true; `rbs-media-mf` keeps the default (COM apartment, render LUID).
   - For such an adapter the probe hands its decoder to the new source (`MediaControl::keep_probe_decoder`), stamped with the master time. The first worker run whose target is `DecodeTarget::none()` and that starts within 2 s (`SPARE_GRACE`) takes it instead of opening, and seeks it to the cursor as it seeks a new one (the probe's one read does not matter). Any other run drops it and opens as before.
   - At most 4 probe decoders (`MAX_SPARES`) are alive in the process; past that the probe drops its decoder as today. Loading a collection of many files keeps at most 4 decoders and file handles for at most 2 s.
   - `MediaControl::service` (control path, about every 100 ms) drops a decoder past its grace before any of its early returns, so a source that stays Standby (held until Play, not shown) holds no decoder or file handle 2 s after the probe. The 2 s limit relies on the host calling `service` (the studio does for every media source); an instance nobody services keeps its decoder until it is dropped. This 2 s window, at most 4 decoders, is a deliberate exception to ADR-0013's "nothing while Standby". The drop happens outside the source's locks on the studio's control thread, not the UI thread. Removing the source drops its decoder.

## Consequences

- A looping animated picture costs no decode CPU and no allocation after its first pass (bench above: 25 ms to 1.4 us and 65 ms to 0.5 us per pass), at the price of up to 64 MiB of system memory per Active source; before, a 1080p animation already held up to 16 decoded pictures in flight.
- On a Mac a newly added or shown video file reaches its first picture one `AVURLAsset` load sooner; an animated picture saves the sniff and the header scans. Windows video is unchanged: carrying the render target into the probe is a follow-up (it would also need Media Foundation to state where its decoder may run).
- The probe path is not a hot path; decision 2 changes the media worker's input (P15: numbers above, owner's sign-off before merge).
- Specs in the same change: `media-decode-port.md` (payload kind, `reusable_after_probe`, the anim adapter's kept frames), `scene-sources/media.md` (the probe's decoder). ADR-0108's status line names this ADR once it is accepted; `implementation.toml`.
- Tests: kept frames serve later passes with the file deleted and with the same buffers (`rbs-media-anim` `a_gif_apng_or_webp_loops_from_its_kept_frames`), a ranged loop (`a_ranged_loop_reads_its_kept_frames`), over the budget (`an_animation_over_the_keep_budget_decodes_every_pass`); `system_pixels` reads both kinds (`rbs-media-decode`); the worker builds the frame from shared bytes without a copy (`rbs-nodes` `a_shared_picture_becomes_the_frame_without_a_copy`); the first run takes the probe decoder and seeks it, a stale one is dropped by `service`, the cap holds (`rbs-nodes/tests/media_probe_spare.rs`); the registry keeps it only for an adapter that allows it (`rbs-sources/tests/media_path.rs`).

## Alternatives considered

- **A shorter picture lead (C-10).** Pacing pictures by `P = max(3 frames, 50 ms)` instead of the 150 ms sound lead would hold about 6 instead of 12 surfaces at 60 fps. Not now: the worker seeks both streams together, so at a loop the seek waits for the picture stream to end, which would give the next pass's sound only `P` minus the seek; and a play or seek would have `P` for a first decode from a keyframe (long-GOP 4K HEVC). Both need a device measurement of seek and first-decode times and probably a per-stream seek in the port. Recorded in the perf plan's K9-c row.
- **Cache the animation in the adapter as `Vec<u8>` and clone it.** No decode, but still an allocation and copy per picture. The `Bytes` payload removes both with one additive port change.
- **Decide the budget while decoding.** It would keep frames and throw them away when the total grows past the budget; the headers already give count and size at `open`.
- **Keep animation textures on the GPU in the picture node.** Saves the upload too, but needs a texture cache with eviction on the render path and a picture identity across passes. The next step once this one is measured on a device.
- **Keep the probe's decoder until the first run however long it takes, or for every source.** A collection of many files would hold that many decoders and file handles while Standby (P13). Rejected for the 2 s grace and the cap of 4.

## Review

Round 1 (independent AI session, 2026-12-04, on the first draft): changes requested. Concerns and how the draft changed:
1. Readers of `PictureData::System` (worker, stinger, tests) would fail or skip `Shared`: `system_pixels()` added and every reader moved to it (decision 1).
2. `bytes` as a new port dependency not named: named and justified (decision 1).
3. and 4. The shorter lead shortens the first decode after play or seek and the sound's margin at a loop: C-10 taken out (Alternatives).
5. `settled_at` wording per stream: moot with C-10 out.
6. Many spares on collection load: cap of 4 process-wide and the Standby exception stated (decision 3).
7. `service` returns early for a held source: the drop runs before the early returns (decision 3).
8. Port doc, `SAFETY` comments and COM apartments: `reusable_after_probe` opt-in, default false, Media Foundation stays out; the port doc and the AVFoundation `SAFETY` comment updated.
9. The cache never filled for ranged loops or seeks, and the budget was found late: kept frames from frame 0 serve any read inside them, seek's forward compose is kept, the budget is decided at `open` (decision 2).
10. Number fixes: taken with C-10's removal; the anim saving restated.
11. Tests added as listed in Consequences.

Round 2 (independent AI session, 2026-12-04, on this text and commit d345d482): approve with minor changes, nothing blocking. Taken: a seek that reached a frame past the headers' count lost that frame (fixed, unit test `a_seek_past_the_stated_frame_count_keeps_the_covering_frame`); the kept-frame record counts in the budget and the reserve is capped at 256, so a crafted APNG count cannot reserve memory; decision numbers in code comments fixed and `Picture::shared` named in the `Picture` doc; the registry test notes the process-wide cap; a debug line when the cap refuses a decoder; decision 3 says the 2 s limit relies on `service`. Left: one player lock read twice in `service` (cold path, safe lock order).

Owner: Salih approved the ADR and the hot-path numbers on 2026-12-04 (decision card in the K9-c thread).
