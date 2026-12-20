# ADR-0276: Live decode keeps going after a decode error when the sender cannot send a keyframe

- Status: Accepted
- Date: 2026-12-20
- Deciders: Salih (owner)
- Builds on: ADR-0139 (live video decode port), ADR-0275 (SRT input source)
- Supersedes in part: ADR-0275 decision 7, "Damaged access units" ("The adapters gate again only after a platform decode error, as today"), for the SRT source
- Amends: invariants 3 and 6 of the live video decode port (`docs/specs/backend-ports.md`, "Live video decode")

## Context

The live video decode port gates on the next keyframe after a platform decode error on a packet (invariants 3 and 6). For the guest source this is right: the caller sends a PLI and the sender answers with a keyframe within a round trip, so the picture is back in a fraction of a second.

An SRT sender cannot be asked for a keyframe. The SRT source submits damaged access units on purpose (`docs/specs/srt-source.md` step 7, as OBS and vMix do), so a lost TS packet usually decodes with a small smear. But when the platform decoder rejects one such access unit, the adapter gates and every picture is dropped until the next IDR. A sender's IDR interval is its own choice: ffmpeg's libx264 default is 250 frames (8 s at 30 fps), and some encoders send one only every 10 s or more. The owner saw this on the Mac on 2026-12-20: a stream with 1073 damaged access units gave 19 VideoToolbox decode errors (status -12909, bad data), and the picture froze after each one until the next IDR. OBS (FFmpeg) and vMix keep decoding with error concealment in the same situation. The owner chose to fix it ("keep decoding after a damaged frame", decision card, 2026-12-20).

## Decision

1. **Config.** `rbs_codec::VideoDecoderConfig` gets `after_error: AfterDecodeError`, a `#[non_exhaustive]` enum with `WaitForKeyframe` (the default, today's behaviour) and `KeepDecoding`, set with the builder `with_after_error(..)` (like `with_target` and `with_min_surfaces`).
2. **Which errors.** The new rule applies only to a failure the platform decoder reports for a packet's data while the adapter keeps its platform session: Media Foundation, a decode failure from `ProcessInput` or `ProcessOutput` (`mft::decode_failed`); VideoToolbox, a `Failure` with `drop_session` false from the decode call or the output callback's status. Everything else gates as today, in both modes: a packet the adapter refuses before the platform sees it (invariant 2), the adapter's own failures (Media Foundation `failed("input")`, `failed("output type")`, a GPU or system copy; VideoToolbox picture and copy errors), a failure that costs the platform session (VideoToolbox `drop_session`, `DeviceLost`), an unrecoverable failure, `reset` and `flush`.
3. **Behaviour with `KeepDecoding`.** For such an error the adapter returns the error (the caller counts it) and hands out no picture for that packet, but does not gate, does not flush or reset the platform session and keeps its pending stamps and ready pictures, so a picture still in the platform (lookahead 1) gets its own stamp. The errored packet's stamp entry ages out through the adapter's existing bound and is counted in `stale_stamps()` (Media Foundation); VideoToolbox decodes synchronously and already drops it. Concealment is the platform's own; the adapter adds none. `stats.need_keyframe` stays false.
4. **Way back.** The shared helper `rbs_codec::ErrorGate` decides per error. With `KeepDecoding` it still answers "gate" (the adapter then does what it did before: flush and wait for a keyframe) when the failed packet was a keyframe, or after `ErrorGate::IN_A_ROW` (30, about one second at 30 fps) platform errors in a row without a decoded packet between, so a platform decoder stuck in a bad state is flushed as today. The gate lifts only when a keyframe's `submit` returns `Ok` (Media Foundation lifted it after the feed, before the output was pulled; it now lifts after both).
5. **Callers.** The SRT source creates its decoder with `KeepDecoding` (a worker test checks the config it passes). The guest source keeps the default: its sender answers a PLI.
6. **Conformance.** A new suite case `keeps-decoding-after-damage` runs on a fresh `KeepDecoding` session with the suite's real H.264 clip (`b_frame_clip`): access unit 1 (the P picture after the IDR) has every byte of its last NAL unit after byte 16 set to `0xFF` (`conformance::damaged`). The case is conditional: if the platform returned a recoverable `Failed` for that unit, no later packet may return `NeedKeyframe` and `stats.need_keyframe` must stay false: every later packet reaches the platform decoder. Whether the platform makes a picture from a packet that refers to the damaged one is its own concealment, not part of the contract (on the 2026-12-20 CI run, the macOS runner's decoder failed every later picture of this clip, all of which refer to the damaged one); if the platform decoded the unit without an error (it conceals), the case is recorded as skipped with that reason. The fake decoder in `rbs-codec/tests/decoder_suite.rs` returns `Failed` on the damaged unit and passes; a fault that gates anyway fails the case, and one that conceals skips it. `ErrorGate` has its own unit tests.
7. **Hot path (rule 12).** The change sits on the error path of `submit` and `drain` in each adapter, which hot-paths.md lists, so the `hot-path-review` checklist and the owner's approval apply. The success path does no new work (one counter reset per decoded packet). After an error, packets that `NeedKeyframe` used to refuse without a platform call now go through the platform decoder until the next IDR: that is the point of the change, and costs what decoding them costs (about 1 ms per 1080p picture in hardware, ADR-0275's measurement). Before/after numbers come from `examples/decode_1080p.rs` (VideoToolbox) and `mf_live_decode_bench` (Media Foundation) on the next device build.

## Consequences

- A damaged SRT stream shows smeared pictures until the next IDR instead of a frozen one, as in OBS and vMix. The smear may spread to later pictures that reference the damaged one; the next IDR clears it.
- How much this helps depends on the platform's concealment. A decoder that cannot decode a picture whose reference failed (the macOS CI runner's decoder, on the suite clip) still shows a frozen picture until the next IDR. The owner's Mac test with a real damaged stream (hardware decoder, long GOP) decides whether VideoToolbox gains; if it does not, the next step is a separate decision, not this ADR.
- A platform decoder that keeps failing after an error is flushed and gated after 30 errors in a row, or at the next keyframe that fails, so it is never worse than today by more than about one second.
- Specs: invariants 3 and 6 and the conformance list in `docs/specs/backend-ports.md`; step 7 and the test list in `docs/specs/srt-source.md`; a CHANGELOG line.
- The real decoders run the new case on their own machines through `device-check` (Mac and SC-PC). CI runs the adapter suites only where a pull request touches them and on hosted runners, which may lack a hardware decoder, so CI is not the evidence.

## Alternatives considered

- **Reset the decoder after an error and keep feeding deltas.** A reset drops the references, so the following deltas decode into garbage or fail; no better than keeping the session, and it costs a flush.
- **Drop damaged access units in the SRT worker instead of submitting them.** Turns every lost TS packet into a missing reference, which damages far more pictures than the 19 of 1073 that failed on the Mac.
- **Make keep-decoding the default for every caller.** The guest source gets a fresh keyframe within a round trip and would show a smear instead of one held picture; the default stays as it is, and a caller opts in.
- **Gate only after an error on a reference picture** (`nal_ref_idc` not 0). An error on a non-reference B picture damages nothing later, so this is right as far as it goes, but the Mac errors were on reference pictures (the freeze lasted until the next IDR), so it does not fix the problem. `KeepDecoding` covers both.
- **Ask the sender for a keyframe.** SRT has no such message; some senders take one through a side channel (vMix, hardware encoders' own APIs), but nothing common to all senders.

## Review

First independent review (independent AI session, 2026-12-20): **changes requested**, 9 concerns. Resolutions:

1. Rule 9: the header now supersedes ADR-0275 decision 7 "Damaged access units" in part, and ADR-0275 has a record line.
2. Hot path: decision 7 now applies the checklist and owner approval, with the device benches named, instead of claiming an exemption.
3. Wedged decoder: decision 4 adds the way back (an error on a keyframe, or 30 in a row, flushes and gates as today).
4. Pending stamps: decision 3 keeps pending entries and ready pictures and says how the errored entry ages out.
5. Which errors: decision 2 names them in adapter terms.
6. Failed IDR: decision 4 lifts the gate only on a keyframe's `Ok`.
7. Conformance: decision 6 names the unit and the damage exactly, makes the case conditional with a skip reason, and gives the fake a correct error path and two faults. `ErrorGate` is unit-tested in `rbs-codec` (Linux), so the decision logic is tested where the platform decoders cannot run.
8. Alternatives: the reference-picture option is added; the builder is `with_after_error`.
9. Consequences: CI is not claimed as evidence; the worker test, spec lines and CHANGELOG are listed.

Owner approval: Salih accepted the ADR on 2026-12-20 (thread message, 22:06 UTC).
