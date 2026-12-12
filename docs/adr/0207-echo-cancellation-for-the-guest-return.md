# ADR-0207: Echo cancellation on the guest's microphone

- Status: Accepted
- Date: 2026-11-29
- Deciders: Salih (owner)
- Extends: [ADR-0206](0206-guest-return-feed.md) decision 8 (which names this ADR as stage 0 of the return feed), [ADR-0130](0130-voice-filters-noise-suppression-compressor-limiter-eq.md) (audio filters).

## Context

With a return feed (ADR-0206) the guest hears the host through their speakers. Their microphone picks it up again and it travels back in their share, so the host hears themselves and the stream's audience hears the host twice. The owner asked (2026-11-29): not everyone wears headphones, so RBS must cancel this echo. ADR-0206 allows return sound without headphones only after this ADR is accepted and built.

Facts:

- RBS has no acoustic echo cancellation (AEC). `rbs-denoise` is a noise suppressor, not an AEC.
- The reference signal is known exactly: the guest's return playback is RBS's own output node (ADR-0206 decision 9). A software AEC can use it directly; no loopback capture is needed.
- The graph runs at 48 kHz in 10 ms (480-frame) blocks by default. A microphone filter runs inside the audio graph (real-time path, rule 5).
- Every dependency must be GPL-3.0-or-later compatible (`deny.toml`, ADR-0010). Core and port crates must not depend on vendor code (P1); C or C++ code belongs in an adapter crate with `// SAFETY:` comments (rule 7).
- The playback device and the microphone usually run on different clocks, so the reference drifts against the capture by tens of ppm; the AEC must tolerate it or be fed a drift-corrected reference.

## Options

| | Option | Quality | Cost and build | Licence |
| --- | --- | --- | --- | --- |
| A | **WebRTC AEC3** (the echo canceller of Chrome and WebRTC). A1: the pure-Rust port `sonora-aec3` (crate `sonora` 0.3.0, BSD-3-Clause, port of WebRTC M145 with later fixes, CI on Linux, macOS ARM and Windows, SSE2/AVX2/NEON, about 1.5 M downloads). A2: the C++ library through `webrtc-audio-processing` (a native build; its crate licence field is non-standard and must be read) | Best of the open ones: delay estimation, drift tolerance, non-linear suppression, double talk (the experimental neural residual estimator is not ported) | A1: no C++ toolchain, builds with cargo; **measured 0.61 % of one core** (see Spike). A2: C++ build on Windows and Mac | BSD-3-Clause, compatible |
| B | **speexdsp** echo canceller (MDF) | Fair on a quiet room; weak on non-linear speakers and drift; no delay estimator, so a fixed delay must be supplied | Small C library, easy build; well under 1 % of a core | BSD-3-Clause, compatible |
| C | **Our own** adaptive filter (frequency-domain NLMS plus a suppressor) | Unknown until measured; months to match A | Pure Rust, no FFI, full control | Ours |
| D | **The operating system's** voice processing (Windows communications capture effects, macOS voice processing audio unit) | Good, tuned per device | No dependency, near-zero cost; but a different behaviour per OS, it changes the capture format and on macOS lowers other apps' sound, and its reference is the system output, not RBS's own node; no Linux path today | OS API |

## Decision

1. **Chosen: option A1 (`sonora-aec3`)**, as an adapter behind a new port `EchoCanceller` (a backend port, ADR-0162 registry, type id such as `org.rbs.aec.webrtc`). The port takes 10 ms frames of microphone and reference and returns cleaned microphone frames; the engine knows no vendor (P1, P3). Because it is pure Rust it needs no native build; if a device test shows that A1 is not good enough on Windows or Mac, take A2 or **B** behind the same port; the port keeps the choice open and a plugin could add D later.
2. **Where it runs.** As an audio filter type on the guest's microphone strips (ADR-0130 style), with a second input, the reference, taken from the return playback node. The filter is added automatically to the strips the guest marks as microphones when the return plays on speakers, and costs nothing otherwise: no filter in the schedule, no thread, no memory (P13, rule 10).
3. **Reference and drift.** The reference is the return playback's samples as they leave the output node, resampled by the existing aligner to the capture clock (ADR-0206 decision 9). The AEC's delay estimator finds the rest. The library adds about 9 ms to the microphone (measured: 436 samples at 48 kHz), so the filter reports that latency like ADR-0130's filters, and the guest's microphone offset is compensated.
4. **Capability, not guessing.** The guest reports to the host whether echo cancellation is active on its microphone (the ADR-0206 `return` message), so the host's headphones check becomes "headphones or echo cancellation active". The host never branches on a vendor or device.
5. **Hot path (P15).** The filter runs in `Node::process` of the audio graph, so it needs before/after numbers (CPU per 10 ms block on the Mac M4 Pro and the SC-PC, no allocation after `new`) and the owner's sign-off.
6. **Tests.** A deterministic echo test on `TestClock`: a speech-like signal played through a simulated room (a recorded impulse response and a small non-linearity) into the microphone, with and without double talk and with 50 ppm drift; the residual echo must be at least 25 dB below the reference (echo return loss enhancement), and the near-end speech must stay within 3 dB. A test that nothing is allocated per block, and that the filter is absent from the schedule while the return is off.

## Spike (2026-11-29, cloud VM, Xeon 2.1 GHz, 4 vCPU, release build)

`sonora` 0.3.0, AEC3 only, mono 48 kHz, 10 ms frames (480 samples), 30 s of a speech-like render signal through a 50 ms delay and a decaying room response, no near-end speech:

- CPU: **60.5 µs per 10 ms frame, 0.61 % of one core** (render and capture together).
- Echo return loss enhancement over the last 5 s: **45.8 dB**.

This is a synthetic, linear and double-talk-free case, so it shows cost and convergence only, not real-room quality. The tests of decision 6 and a device test on the Mac and the SC-PC (a real room, speakers, two clocks) are still needed before acceptance. Stage 0 (commit on the branch, spec `echo-canceller-port.md`) adds the port and adapter: no allocation per block (test), the library's panic paths fenced by `catch_unwind` with passthrough on failure, about 64 µs per block (0.64 % of one core), and a double-talk run with speech (espeak-ng voices, a reverberant room) that loses about 3 dB of the near end at most (below the 6 dB limit). Real rooms are still open.

The ADR-0206 decision 8 text about AEC is only a pointer to this ADR.

## Consequences

- Positive: a guest on speakers works; the host's voice does not reach the program twice; one port keeps the library swappable.
- Negative: a new dependency (option A2) or weaker cancellation (option B); with A1 the cost is a new dependency tree of eight small crates that `cargo deny` must accept (BSD-3-Clause); the filter costs a few percent of a core while a guest uses speakers; AEC quality varies with the room, so the host warning of ADR-0206 decision 8 stays.
- Follow-up (the spike on one VM is done, see Spike; a Windows and Mac numbers table is still open): the port and its conformance test, the adapter crate, the filter, the guest's UI text (with a proposal, rule 16), the control API field, `audio-graph.md` and `backend-ports.md`.

## Alternatives considered

See the table: C is the largest effort and risk; D differs per OS and does not use our reference signal. Requiring headphones only is the fallback already in ADR-0206 and is what the owner wants to avoid.

## Review

Owner: accepted by Salih on a card, 2026-11-29 ("Kabul et"), after the spike. No separate independent review was run (coordinator, 2026-11-29: the owner's approval is the gate for now). Open before the adapter lands: crate facts come from crates.io and the crate's README on 2026-11-29; the licence check by `cargo deny` and the device test are still open.
- 2026-11-30, cleanup (no decision changed): the heading *Decision (proposed)* and the word *Recommended* were left over from the proposal and now read as accepted; the spike follow-up is marked done.
