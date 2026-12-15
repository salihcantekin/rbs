# Echo canceller port

- Status: Accepted with ADR-0207 (2026-11-29); port, one adapter and the filter implemented. The filter is registered hidden (found by id, not listed) and is added to the microphones when the guest says it is not on headphones; it is bound only while a return plays (see "When it runs").
- Owner crates: `rbs-aec` (port, no dependencies), `rbs-aec-sonora` (adapter).
- Decisions: [ADR-0207](../adr/0207-echo-cancellation-for-the-guest-return.md), [ADR-0206](../adr/0206-guest-return-feed.md) decision 8.

## What it is

An echo canceller takes the microphone signal and the signal that was played (the reference) and returns the microphone signal with the played sound removed. It is used on the guest's microphone while the return sound plays on speakers.

## Contract

- **Audio:** mono `f32` in `-1.0..=1.0`, blocks of exactly 10 ms (`block_len(rate)`: 160, 320 or 480 samples). Rates: 16000, 32000, 48000 Hz (`SUPPORTED_RATES`). A stereo microphone is mixed to mono before the call.
- **Calls per block, in this order:** `analyze_reference(reference)`, then `cancel(mic, out)`. The reference is what the output device was given for the same 10 ms (the delay to the microphone is found by the adapter).
- **Real time:** `analyze_reference` and `cancel` never allocate, lock, block or panic; they return `AecError` (a wrong block length is `BadBlock`). `create` and `stats` allocate and run on a cold thread.
- **Factory:** `EchoCancellerFactory` has a type id (`org.rbs.aec.webrtc` for the sonora adapter) and `create(&AecSettings)`; an unsupported rate is `UnsupportedRate`.
- **Stats:** `AecStats` (ERLE in dB, delay in ms, residual echo likelihood), each optional; read for the ADR-0206 warning and the host's UI.
- `rbs_aec::conformance::run_all(&factory)` (feature `conformance`) checks the rate and block rules, every rate, and that silence stays silent.

## Adapter `rbs-aec-sonora`

- Built on `sonora` 0.3.0 (pure Rust port of WebRTC audio processing, BSD-3-Clause), exact pin. Only its echo canceller is on: no noise suppression, gain control or high-pass filter.
- Tests: conformance; the microphone alone passes within 3 dB; no allocation per block after warm-up (`allocation-counter`); `slow_echo_is_cancelled_after_convergence` (at least 25 dB on a synthetic room, `#[ignore]`, run in release).
- Measured (cloud VM, Xeon 2.1 GHz, release, `cargo bench -p rbs-aec-sonora`): about 64 µs per 10 ms block, 0.64 % of one core, mono 48 kHz; 45.8 dB echo loss enhancement on the synthetic room.
- **Latency:** the library delays the microphone by about 436 samples (9 ms at 48 kHz, measured with an impulse). The audio filter that uses this adapter must report it (ADR-0130's filter latency).
- **Panics (rule 8):** the library has `unwrap`, `assert!` and SIMD `unsafe` on its frame path. Each call runs under `catch_unwind`; a panic poisons the canceller, which then copies the microphone to the output and returns `AecError::Adapter` (test: `a_poisoned_canceller_passes_the_microphone_through`).
- **Double talk with speech (2026-11-29, cloud, release, `espeak-ng` voices, 60 s far end, near end from 20 s, a room with a direct path and a 250 ms reverberant tail):** compared with the same run without echo, the output energy during double talk is 2.1 to 3.1 dB lower with the default settings (4 dB with subband near-end detection, 0.1 dB more with HMM transparent mode), including residual echo; far-end-only echo loss enhancement 23 dB at a strong echo and 13 dB at a weak one. So the near end loses about 3 dB at most, below the 6 dB limit. An earlier probe with stationary noise as the near end lost 22 to 33 dB; it was a bad signal (and a bad metric), not a verdict. The default configuration is used.
- **Open:** real rooms and real speakers (device test).

## The filter (`rbs-audio-filters::echo`)

- Type `org.rbs.audio-filter.echo-cancel`, one setting `reference` (a number naming a registered reference). Registered hidden: found by id, not listed in the filter menu.
- The reference is a lock-free ring of mono samples: the playback calls `register_reference(id)` and pushes what it gave the output device with `ReferenceProducer::push` (no allocation, no lock); the filter reads one 10 ms block per microphone block, silence when none is queued, and skips reference older than 8 blocks. The registry and the canceller factory (`install_canceller_factory`, set by the composition root) are touched only in `make`.
- The channels of the graph are mixed to mono, cancelled, and written to every channel: it is for a microphone. 48 kHz graphs with a block that is a multiple of 480 frames only; other setups are refused by `make`.
- Latency: the canceller's (`EchoCanceller::latency_samples`, 436 frames for the sonora adapter), reported through `AudioDsp::latency_frames`.
- Measured (cloud Xeon 2.1 GHz, release, `cargo bench -p rbs-audio-filters --bench echo`): about 64 µs per 480-frame stereo block including the reference push, 0.64 % of one core. `process` allocates nothing (test). The existing filters and the node are untouched, so their numbers do not change.

### When it runs (ADR-0207 decision 2)

- `guest.host_feed.set` with `headphones: false` saves the filter on every audio input source that has none, one undo step (owner, 2026-12-01). It stays saved, enabled, between calls.
- It is bound only while it has something to do: a return plays on this RBS (a playback exists for a live share) and nobody said headphones. Otherwise the studio host gives the studio the type in `Studio::set_resting_filter_types` (scene model spec, `SceneBinder::set_resting_filter_types`): the filter gets no node, is not in its source's chain and is never scheduled, so no canceller is made and nothing runs on silence (P13, rule 10).
- The control thread decides (`Host::sync_echo_rest`, a bool compare per round; one studio update when the answer changes). The audio path checks nothing. A studio start or restart begins resting.
- A change wakes or rests the filter by changing the microphone's chain tail: a 10 to 20 ms dip in that strip at call start and end (ADR-0082 decision 6).
- Tests: `rbs-scene` `resting_filters.rs` (no node, not scheduled, rebound and retired again, still saved), `rbs-studio-host` `echo_rest_tests.rs` (a finished call, headphones and a restart leave no canceller node).
