# ADR-0271: The leveler carries its own target, and a Limiter after it guards its peaks

- Status: Accepted
- Date: 2026-12-18
- Deciders: Salih (owner; chose this on 2026-12-18 in the audio buses thread)

## Context

ADR-0092 stage 3 adds the leveler, a slow gain ride on the master chain toward a loudness target. Two of its decisions no longer fit the code as it stands:

- Decision 5 makes *Target* an app setting (Settings › Audio › Loudness, `loudness.toml`) and lists only the other leveler controls as filter values. A filter's DSP is made from its own `rbs-params` values alone (ADR-0082, ADR-0213). It gets nothing else a plugin could not also be given (P16). So the leveler following the app setting would need the host to push a value into the filter from outside its schema. No filter does that today, and the schema has no hidden fields.
- Decision 6 gives the leveler a *Ceiling* that is only *monitored* (a warning lamp). The reason was that no look-ahead limiter existed and nodes could not report latency. ADR-0130 has since built both: `AudioDsp::latency_frames`, and the Limiter (`org.rbs.audio-filter.limiter`), whose ceiling is a guarantee. The master chain (ADR-0092 decision 2, `Canvas::master_filters`) holds any audio filter in order.

## Decision

1. **Target is a leveler field.** `org.rbs.audio-filter.leveler` has a *Target* field: −40 to −5 LUFS, default −14 LUFS, the first preset of Settings › Audio › Loudness. The app setting stays what the loudness meter's mark shows. A new leveler starts at the field's default; the window does not copy the setting into it, and changing the setting never changes a leveler. This replaces the part of ADR-0092 decision 5 that makes the app setting the leveler's target.
2. **No Ceiling field; a Limiter after it.** The leveler has *Target*, *Max boost* (0 to 20 dB, default 0), *Max reduction* (0 to 30 dB, default 12), *Speed* (slow, medium or fast, as ADR-0092 decision 5) and *Gate* (−70 to −20 LUFS, default −50). A Limiter placed after the leveler in the same chain bounds the peaks. That bound is a *sample*-peak bound, and only at 48 kHz (ADR-0130 decision 7; at other rates the Limiter is a pass-through reported as unavailable). The true peak can still pass it by up to about 1 dB, so the help suggests a Limiter ceiling 1 dB under the true-peak limit. *Max boost*'s help says to add the Limiter.

   This replaces four things in ADR-0092: decision 6's monitored ceiling and its two-part delivery, step (4) of decision 10 (the look-ahead limiter "after the latency decision"), and review note (a)'s Ceiling defaulting to the True-peak limit. The loudness meter's true-peak dot still lights once the true peak passes the Settings limit.
3. **A Limiter on the master is not compensated.** A filter's latency on the master chain or any bus chain is not compensated. The chain has no input node to advance, so the 2 ms of a Limiter there leaves that mix's audio 2 ms behind its picture. It is reported as `latency_ms` on `bus.list` (protocol 1.166) and in the Filters window's latency line. ADR-0130 decision 4 left this open for the master ("advance every input, or delay the video"). This ADR takes "accept and report": 2 ms is far under what viewers notice (ITU-R BT.1359 puts the detectability threshold at about 125 ms of audio lag), and neither compensation is worth its cost for it.
4. **Behaviour as ADR-0092 decision 6.** The leveler keeps the rest of that decision:
   - It estimates its own input loudness with BS.1770 short-term loudness: K-weighting, 100 ms steps, a 3 s window.
   - It smooths the gain error with the *Speed* time constant and moves the gain no faster than the slew limit, within its limits.
   - It holds the smoothed value while the momentary loudness (400 ms) is below the gate. The gain still finishes its slew toward that value. The gate reads the momentary loudness, not the 3 s value, so the gain does not swell while the 3 s window falls after the programme stops.
   - It ramps the gain linearly in dB per sample.
   - It has no latency.

   The K-weighting code is a copy of `rbs-audio`'s, with the same constants and derivation. ADR-0082 decision 3 keeps `rbs-audio-filters` off `rbs-audio`. A test pins the published 48 kHz coefficients. Every channel is weighted 1. That is BS.1770's weighting for mono and stereo. On surround layouts it differs from the meter, which weights the surround channels 1.41 and leaves out the LFE.
5. **Its gain is reported.** The leveler's filter meter stores its gain negated as the "reduction", so a boost is negative there. That is the one exception to the `FilterMeter` contract (`reduction >= 0`), and the contract says so. The filter editor's reduction bar clamps at 0, so it shows the leveler's cuts and not its boosts; the boost is read from `leveler_gain`. `loudness.status` gains `leveler_gain` (dB, positive a boost) from the first turned-on leveler of the main canvas's master chain, and leaves it out when there is none (protocol 1.166; ADR-0092 decision 8 named the field).
6. **Hot path.** The leveler is an audio filter node (ADR-0082). Its ceiling is 20 µs per 480-frame stereo block at 48 kHz (0.2 % of the block). `cargo bench --workspace --bench dsp -- leveler` measures it, and its test file holds the allocation guard. The owner signs off as for every hot-path change (P15).

## Consequences

- The leveler is an ordinary filter: it can be saved, copied, exported to a plugin host and run on a track or a source as well as on the master. The Add filter menus list it.
- A user who changes the Settings target must change the leveler's Target too. The help text and the spec say so.
- Without a Limiter after it, a raised passage can peak over the limit. The default *Max boost* of 0 dB keeps the leveler cut-only until the user raises it. With a Limiter the sample peak is bounded at 48 kHz. The true peak can still pass by up to about 1 dB.
- A Limiter on the master leaves the main mix's audio 2 ms behind its picture, uncompensated and reported.

## Alternatives considered

- **Follow the Settings target (ADR-0092 as written).** This needs a host-side channel into one filter type's values, or a hidden field. It also breaks the filter-only-from-its-schema rule for one type. Not chosen by the owner.
- **Keep a monitored Ceiling field.** A control that does nothing to the sound but light a lamp confuses. The Limiter already does the job properly.
- **A built-in limiter stage inside the leveler.** This duplicates the Limiter and adds latency to a filter that needs none.

## Review

- 2026-12-18, independent AI session (given the ADR, ADR-0092, ADR-0130, ADR-0082 decision 3, the specs and the code): changes requested, 3 blocking, 5 should-fix, 5 nits.
  - Blocking:
    1. The master Limiter's uncompensated latency was not decided. This is now decision 3.
    2. "Peaks are guaranteed" overstated a sample-peak bound that holds at 48 kHz only. Decision 2 and the Consequences now say so.
    3. The ADR is built while Proposed, and the implementation rows disagreed. The rows now agree, and the branch waits for acceptance before merge.
  - Should-fix:
    1. The meter's sign broke the `FilterMeter` contract. The contract now names the exception, and decision 5 says what the editor shows.
    2. The gate read the lagging 3 s value. It now reads the momentary 400 ms value.
    3. A NaN could latch in the K-weighting state. The state is now zeroed when it is not finite.
    4. Decision 1 was vague about the window. It is now decided: no copy.
    5. The list of superseded text was incomplete. Decision 2 now lists the rest.
  - Nits: the ramp now advances by the part's frames, not by a channel's length; the step-end re-anchor is in f64; `reset` clears the meter; the spec states the channel weighting and the step length at rates not divisible by 10. 
- 2026-12-18: Salih (owner) accepted the ADR after the review changes, and signed off the leveler's hot-path cost (P15: 7.8 µs per 10 ms block on the cloud machine against a 20 µs budget, nothing when no leveler is in a chain).
