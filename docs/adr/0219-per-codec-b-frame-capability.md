# ADR-0219: B-frame capability per codec

- Status: Accepted
- Date: 2026-12-04
- Deciders: Salih (owner)
- Refines: [ADR-0211](0211-b-frames-in-hardware-encoder-sessions.md) decision 6 (what `codec.video.b_frames.max` declares); the key keeps its meaning

## Context

An encoder adapter declares one `codec.video.b_frames.max` for all the codecs it lists (`docs/specs/output-ports.md`, capability table). ADR-0211 decision 6 makes it the smallest value of the listed codecs, so that it is an upper bound every codec honours. Its consequences already name the cost: a GPU without HEVC B-frames declares none for H.264 either, and "a per-codec capability is a port change of its own".

That cost now blocks a whole adapter. AMD's AMF has B-frames for H.264 (`BPicturesPattern`, `MaxConsecutiveBPictures`, cap `BFrames`) and for AV1 (`Av1BPicturesPattern`, cap `AV1BFrames`), but none for HEVC: the HEVC encoder header (`VideoEncoderHEVC.h`, AMF SDK master, read 2026-12-04) has no B-picture property. Every AMD GPU new enough for the RBS AMF adapter to matter lists HEVC beside H.264 (only VCE 1.0 and 2.0 GPUs are H.264 only), so the minimum is 0 and AMF cannot offer B-frames, whatever its engine does. NVENC on Pascal has H.264 B-frames but none for HEVC, and declares 0 for both today. The planner (`rbs_codec_hw::plan`) already takes each codec's own bound (`Plan::b_frames` = the smaller of `max_b_frames` and that codec's `CodecCaps::b_frames`); only the declaration and its readers lose the detail.

Readers of the key today: Settings › Recording (`EncoderOptions::from_caps` and `EncoderOptions::union` in `rbs-studio-host`, the B-frames choice built in `rbs-app/src/encoder_form.rs`), the control API's `EncoderInfo.b_frames_max` (`studio.get`), the encoder conformance suite (`rbs_codec::conformance`, `max_b_frames` for every case) and the NVENC hardware test (`rbs-codec-nvenc/tests/hardware.rs`). The B-frames setting is stored per profile, beside the profile's codec (ADR-0085).

Forces: no change for readers that only know the old key (P2, P9); no vendor name in engine code (P3); capabilities stay read once from the probe, nothing new per frame (P13).

## Decision

1. **One optional key per codec.** An adapter may declare `codec.video.b_frames.max.<codec>` (Int) for a codec it lists in `codec.video.encode`, where `<codec>` is that codec's name in that set (`h264`, `hevc`, `av1`). It is the most B-frames a session of that codec uses. It must not be above the adapter's real bound for that codec, and must not be declared for a codec the adapter does not list. Readers and adapters build the key with one helper in `rbs_codec::caps` (`video_b_frames_max_for(codec)`), never by hand.
2. **The old key keeps its meaning.** `codec.video.b_frames.max` stays an upper bound every listed codec honours (ADR-0211 decision 6): it must not be above any per-codec key, and it equals their minimum when every listed codec has its own key. A reader that knows only the old key therefore never asks any codec for more than it does.
3. **Readers take the codec's key first.** The B-frame bound for codec `c` is `codec.video.b_frames.max.c` when declared, else `codec.video.b_frames.max`, else 0. Settings offers 0 to that bound for the profile's codec, and keeps a stored value above it (the encoder uses fewer, as today). When the encoder is picked automatically, the bound for `c` is the largest of each listed encoder's resolved bound for `c` (`EncoderOptions::union` resolves per encoder first, then takes the maximum per codec).
4. **The conformance suite checks the rules for every adapter.** It runs each codec's cases with that codec's bound (clamped to 3 as today), and fails an adapter that declares a per-codec key for a codec it does not list, or an old key above any per-codec key. VideoToolbox, Media Foundation, FFmpeg and plugin encoders are checked the same way as `rbs-codec-hw` adapters.
5. **`rbs-codec-hw` declares both.** `capability_set` declares one per-codec key for every listed codec from `CodecCaps::b_frames` (already capped by `max_b_frames_for_slots`), and the minimum as the old key. Adapters outside `rbs-codec-hw` (VideoToolbox, Media Foundation, FFmpeg) may stay with the old key alone.
6. **Control API.** `EncoderInfo` gains `b_frames_max_by_codec`, a map with the resolved bound (decision 3) for every codec the encoder lists, so a client needs no fallback rule; `b_frames_max` keeps the old key's value. This is a minor protocol version, its number taken from the coordinator when it is built. An old client reads `b_frames_max` and stays correct (it may offer fewer B-frames than a codec has). `EncoderInfo` is built with struct literals and is not `#[non_exhaustive]`, so the new field is a breaking change for Rust users of `rbs-api`; it is made `#[non_exhaustive]` with a constructor in the same change.
7. **Nothing changes per frame.** Keys are read from the probed capability set when encoders are listed and when a session is planned; no session, engine or hot-path code reads them.

## Consequences

- The first visible effect is on Pascal NVENC, whose H.264 can then use B-frames while HEVC stays at 0; a Pascal-shaped test set (H.264 3, HEVC 0) is the reference for the tests below.
- AMF still has no B-frames after this ADR alone. It can offer H.264 B-frames once its engine declares a reorder depth (ADR-0211 "AMF and QSV can declare B-frames later"), and HEVC on AMF then stays at 0 without hiding H.264's. That engine work is a separate change: more than its 4 slots for 3 B-frames (`max_b_frames_for_slots(4)` is 1), H.264 `BReferenceEnable` off so the depth equals the count, `QPB` for constant quality, and hardware numbers on an AMD GPU (rule 12). The file-size saving on AMF H.264 is unmeasured (ADR-0211's 8 to 17 % is NVENC AV1). The RBS AMF adapter does not list AV1 yet.
- Settings and the API carry one more value per encoder. The B-frames choice may now differ when the profile's codec changes; that is a visible change and follows rule 16 (proposal and dark screenshots) when built.
- Tests: `capability_set` declares the per-codec keys and their minimum; `EncoderOptions` picks the codec's key, falls back to the old key, then 0, and `union` resolves per encoder before the maximum; the conformance suite uses each codec's bound and fails a key for an unlisted codec or an old key above a per-codec key; the NVENC hardware test reads the per-codec key; an API JSON test with the map; the generated schema snapshot.
- Specs: `output-ports.md` capability table and invariant text, `hardware-encoders.md` (`capability_set`, and the stale "no B-frames" line of the shared session section), the control API encoder section, `docs/adr/implementation.toml`.

## Alternatives considered

- **Declare the maximum over codecs in the old key.** One key, no API change, but a reader that knows only that key asks HEVC on AMF for B-frames it cannot make, and the bound stops being a bound. Rejected: it changes ADR-0211 decision 6's meaning for every existing reader.
- **A map value** (`codec.video.b_frames = {h264:3, hevc:0}`). The capability model has no map value; adding one is a larger change to `rbs-core` for one use. Rejected.
- **A Set in the `<codec>.<value>` style of `codec.video.profiles`** (`codec.video.b_frames = {h264.3, hevc.0}`). Needs no `rbs-core` change either, but every reader parses numbers out of strings and a malformed entry is only caught at run time; a typed Int key per codec is checked by the type of its value. Rejected for the typed key and its helper.
- **Separate adapters per codec** (an AMF H.264 adapter and an AMF HEVC adapter). Doubles probing and the encoder list the user picks from; a vendor split in the composition root. Rejected.
- **Leave AMF and Pascal without B-frames.** Keeps their files larger at the same quality (by how much on AMF H.264 is unmeasured). Possible, but the owner asked to close the gap (package K8, 2026-12-04).

## Review

- 2026-12-04, independent AI session (`architecture-review`), verdict approve with changes, no blockers (full note: project file `code-health/k8/adr-0219-review.md`). Resolutions, all in the text above: (1, major) conformance checks the rules for every adapter, decision 4; (2, major) automatic encoder choice resolves per encoder then takes the maximum, decision 3; (3) readers list completed (`encoder_form.rs`, NVENC hardware test); (4) the API map always holds the resolved bound per listed codec, and `EncoderInfo` becomes `#[non_exhaustive]`; (5) the `<codec>.<value>` Set alternative added, plus one key helper in `rbs_codec::caps`; (6) decision 2 restated without the circular wording; (7) facts fixed: VCE 1.0/2.0 are H.264 only, P2 and P9, the saving on AMF is unmeasured, AMF lists no AV1, Pascal never had B-frames in RBS, the stale spec line listed; (8) Consequences say AMF stays at 0 until its engine change and the first effect is Pascal.
- 2026-12-04: Owner (Salih) accepts this ADR and asks for it to be built, AMF H.264 engine work included. Status: Accepted.
