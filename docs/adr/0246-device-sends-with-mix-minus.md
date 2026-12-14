# ADR-0246: Device sends: play a bus, minus chosen sources, on a playback device

- Status: Accepted (decision 8 superseded in part by ADR-0248)
- Date: 2026-12-13
- Deciders: Salih (owner)

## Context

People want RBS's mix inside another app: Discord, Zoom, Meet or a second recorder hears RBS through a virtual cable (VB-Cable on Windows, BlackHole on macOS) that it picks as its microphone. OBS users do this by pointing the monitoring device at the cable, which sends only the monitored sources, before the master, and takes away the headphones.

RBS already has every piece except the wiring:

- The audio output port, its WASAPI and CoreAudio adapters and the reference output ([ADR-0097](0097-audio-monitoring-and-buses.md) decisions 1 and 2, [audio I/O port](../specs/audio-io-port.md)). A cable's playback side is an ordinary playback endpoint; no new adapter is needed.
- `OutputNode` in `rbs-audio`: resampling to the device rate, drift steering, over- and underrun tolerance, volume ramp, channel matrix (ADR-0097 decision 3, [ADR-0220](0220-matched-rate-copy-mode-in-the-audio-resampler.md)).
- One monitor output, opened by the host on the control thread with back-off and failure containment (ADR-0097 decisions 4 and 7; `Studio::start_monitor`, host `monitor.rs`, `monitor.toml`).
- Mixer tap pins with their own per-strip sends and an exclusion mask: the guest return taps ([ADR-0206](0206-guest-return-feed.md) decision 5, [audio graph](../specs/audio-graph.md) "Return tap"). A source left out of a tap has send 0; nothing is subtracted from a rendered mix, so no residue remains after nonlinear stages.
- Buses by name ([ADR-0170](0170-multi-track-recording-and-six-buses.md)); pins linked only while read; the audio branch rests while nothing reads it ([ADR-0169](0169-audio-branch-rests-while-nothing-reads-it.md)).

What is missing: a second device output that carries a mix rather than the monitor sum; a way to leave sources out of it (mix-minus: Discord must not hear its own call back when RBS also captures Discord); a guard against feedback (RBS capturing the device it sends to); and a stored, per-computer choice of device.

Owner answers (Salih, 2026-12-13): a send runs whenever RBS runs, not only on air; at most two sends; the device is stored per computer, not in the profile; mix-minus is in the first version; a Mono switch is in the first version, and no limiter of its own (the bus's own processing applies).

## Decision

1. **A device send** plays one bus of the main canvas's mix (by name, default `main`), minus the sources left out of it, on one playback device, at its own volume, in stereo or mono. There are at most `MAX_DEVICE_SENDS = 2` sends, numbered 1 and 2. A send is independent of the monitor, the outputs and each other.

2. **Mixer: two send taps.** The mixer declares two more output pins, `send1` and `send2` (pins 11 and 12, sum slots 9 and 10), which work exactly like the return taps: summed only while the pin is read, one add-only pass per strip with a non-zero send, a first block at the current level, no allocation, ramped send and fader changes. Each strip has `Strip::device_sends[k]` (default 0, post-fader) and the mixer has `MixerParams::send_outputs[k]` (fader and meter). The studio, not the mixer, decides the levels: for a send on bus *b*, each strip's tap send is that strip's send to *b* (`main_send` for `main`, its bus slot send otherwise), and 0 for a left-out strip, a backstage guest (ADR-0233) or an `Only` strip while the monitor is read (as for every send). The tap's fader is *b*'s fader: the master's volume and mute for `main`. With nothing left out, a send on `main` carries exactly what the stream's `main` carries. This touches `MixerNode::process` (a hot path): staging carries the mixer bench with rows "no send read" (must equal today within noise) and "one send read", the `hot-path-review` checklist and the owner's approval (P15).

3. **Bus processing.** Bus filters are stored with a bus (ADR-0170) but not run by the engine yet, and `main` (`MasterAudio`) has no filter chain, so today a recording of bus *b* and a send on *b* carry the same sound. The rule for later is the one ADR-0206 decision 5 states for a whole-mix return, shared, not repeated: once a master or bus filter runs on the mix, a tap that stands for that mix runs the chain as its own instance, and until it does the host refuses the tap with the existing reason `mix_has_filters`. A send uses that reason; no second code is added.

4. **The device output.** Each playing send is an `OutputNode` on the audio partition linked to its tap, added and removed through the normal apply (`Studio::send_graph`), like the monitor. The host opens and closes the device on the control thread, never in the engine; a failed or lost device is closed and reopened with back-off (`MonitorControl`'s policy), and a failure is contained: the mix, the monitor, the outputs and the other send never wait for it. A device that is not present stays chosen and is retried; a send never falls back to the system default device. Mono: `OutputNode` takes a channel mix at construction (`OutputMix::Stereo`, the default, or `Mono`) and builds its channel matrix from it once: Stereo is today's `matrix(graph, device)`, Mono is `matrix(graph, Mono)` composed with `matrix(Mono, device)` (the channels averaged, then fed to the device's front left and right). `OutputNode::process` is unchanged in code; a Mono send takes the general matrix loop instead of the copy route, so the bench carries a "send read, mono" row. Switching Mono rebuilds the send. After a studio swap (a canvas change, `restart`) or a collection switch, playing sends are rebuilt on the new studio like the monitor; each send keeps its own back-off state (one `MonitorControl`-style state per send).

5. **When a send runs.** An enabled send plays whenever the studio has a mixer: before, during and after streaming or recording. It is a graph output, so it keeps the audio branch awake (ADR-0169) by itself: every input the program scene uses stays open, and on macOS the microphone indicator stays on, for as long as the send is enabled. That is the cost the user chose by enabling it (owner answer 1); the card's help says so. A disabled send, or no send, builds nothing: no device, no node, no linked pin, no host work beyond a flag read per round (P13).

6. **Stored per computer.** The sends are this computer's settings, in `device-sends.toml` in the config folder beside `monitor.toml`, with `format_version = 1` and the same rules as `monitor.toml` (a newer or unreadable file loads as no sends, says why in the log and is not overwritten until the user changes a send; a user-data spec row): per send `enabled`, `device` (a playback endpoint id), `bus` (a bus name, default `main`), `volume` (linear `0.0..=1.0`, default 1) and `mono` (default false). They are not in the Output profile or the collection, so a profile or collection moved to another computer never plays into a device that computer has not chosen. A send naming a bus the loaded collection does not have does not play and reports why; it never falls back to `main` (ADR-0097 decision 12).

7. **Leaving sources out (mix-minus).** Which sources a send leaves out is collection data, because sources exist only in their collection. It is stored on the main canvas next to the bus sends (ADR-0097 decision 9: per-source mix routing lives on the canvas), in the source's entry of `Canvas::sends` beside its bus send levels (`Sends::left_out`, written as the canvas's `left_out` list), where `LeftOut` is a `Copy` bitmask over `MAX_DEVICE_SENDS` (bit *k* = left out of send *k + 1*); an absent entry means "in every send", and removing a source removes its entry in that op. The key is written only while used, at scene format 36; an older build refuses such a file and never overwrites it (`bump-format`). A number with no enabled send on this computer is kept and ignored. Setting it is a live control like the monitor mode: it is sent to the mixer without rebinding and is not on the undo stack.

8. **Feedback guard.** While a send plays, a source that captures the send's own device is left out of that send automatically and named in the send's status (`feedback`); the stored set is not changed. A source captures the device when its endpoint's `device_key` equals the send device's (ADR-0097 decision 8) and it is either an audio input or an output loopback that cannot leave RBS's own sound out (`exclude_own_process` off or unsupported, ADR-0096; one that can carries no RBS sound back). CoreAudio `Input` endpoints carry the device UID as their `device_key` from this change on (adapter and audio I/O port spec; checked in the Mac device test, since the cloud cannot run CoreAudio), so a device that is both input and output (BlackHole) is caught; WASAPI capture and render endpoints of one device have different ids, so on Windows only loopbacks are caught; a cable whose input and output are separate devices (VB-Cable) has different keys, so the Settings card also says in its help which side to pick and which side the other app uses. The engine never matches device names or vendors (P3). Choosing the monitor's device for a send is allowed and shown as a warning in the status (`same_as_monitor`).

9. **Extension-ready (ADR-0162 decision 8, rule 19).** No output-kind registry exists yet (ADR-0162 decision 4 lists it as later). A device send has the type id `org.rbs.output.device-send` and declares its settings as an `rbs-params` schema (`enabled`, `device`, `bus`, `volume`, `mono`; option lists for `device` and `bus` come from the playback device list and the buses at the time they are asked for). The host validates `device_send.set` against that schema and the Settings card renders it with the shared field renderer, so the send joins the registry unchanged when it lands. The left-out set is a set of sources, a kind the schema does not have, and it lives in the collection (decision 7), so it is not a schema field. A send reaches the engine only through the audio output port, mixer parameters and `OutputNode`; no closed list or `match` on built-in types is added.

10. **Control API (protocol 1.149).** `device_send.list` (read: every send's settings, status and the schema), `device_send.set` (admin, like `monitor.set_device`, because the device belongs to the computer: creates or changes send 1 or 2, only the fields given), `device_send.remove` (admin), `device_send.set_left_out` (control: the sources a send leaves out), and topic `device_send.changed`. Playback devices come from the existing `monitor.devices`. Status per send: `playing`, `latency_ms`, `error`, `feedback` (source ids) and `same_as_monitor`.

11. **UI.** A new "Send to a device" card on the Settings › Audio page, built from library components and tokens, rendering the schema fields plus a left-out source list. It is a new card for a new feature, so it is merged without pre-approval and listed in `docs/ui/owner-checks.md` (ADR-0239). Any entry point in an existing window (a Mixer menu item) changes existing UI and is proposed with dark screenshots and approved before it merges (rule 16).

12. **Out of scope.** An RBS virtual microphone driver (no third-party cable needed) is a separate, later ADR. Echo cancellation and a send-specific limiter are not part of a send.

## Consequences

- Discord, Zoom and the like hear RBS's real mix, including the master, while the presenter keeps headphones on the monitor; mix-minus keeps a call from hearing itself.
- Two more tap pins add fixed-capacity ramp state per strip and two `is_linked` checks per block; the bench must show "no send read" equal to today within noise.
- An enabled send keeps the audio graph awake while RBS runs; the card's help says so.
- An enabled send keeps the inputs open and, on macOS, the microphone indicator on while RBS runs (decision 5).
- Scene format 36 for the canvas's `left_out` list; the API grows by four methods and a topic.
- Follow-up work: specs (audio graph "Send tap", recording "Device sends", user data "Scene format 36", control API "Protocol 1.149", hot paths), tests with the reference output (`rbs-audio-io-test`, no hardware), a device check on the Mac (BlackHole) and the Windows PC (VB-Cable) listed in owner-checks.md, and later the bus-filter instance on the tap (decision 3).

## Alternatives considered

- **Point the monitor at the cable (the OBS way).** Already possible; it sends the monitor sum before the master, cannot leave sources out and takes the headphones away.
- **Share the four return taps between guests and sends.** No mixer change, but a send could take a guest's tap and break ADR-0208's four-guest rule, and the two features would block each other.
- **Read `main` itself and subtract the left-out sources.** A subtraction leaves residue after any nonlinear stage and needs a second copy of each source; the exclusion mask (ADR-0206) has neither problem.
- **Store the sends in the Output profile.** A profile moved to another computer would play into a device that computer never chose (owner answer).
- **Store the left-out set per computer.** Source ids belong to a collection; a per-computer list would point at the wrong sources after a collection switch.
- **A separate downmix node for Mono.** One more node per send for a choice that is fixed for the send's life; folding it into the matrix `OutputNode` already applies costs nothing per block.

## Measurements (staging, P15)

`cargo bench -p rbs-audio --bench nodes`, cloud container (Xeon, 4 cores), criterion defaults, `main` (`origin/main` worktree) and this branch run alternately, two rounds:

| Row | main | branch |
| --- | --- | --- |
| Mixer, 16 stereo strips with meters, no send read | 10.20 / 10.46 µs | 10.09 / 10.19 µs |
| Mixer, 16 stereo strips without meters, no send read | 4.29 / 4.41 µs | 4.23 / 4.26 µs |
| Mixer, 16 strips, one device send read, without / with meters | (new row) | 6.54 / 13.25 µs |
| Mixer, 16 strips, one return tap read, without meters (first round, noisy) | 6.78 µs | 7.49 µs |
| Output node, 48 kHz stereo device, stereo / mono mix | 4.32 µs | 4.35 / 4.54 µs |

No send read is equal to `main` within noise, which decision 2 requires; a read send costs one more add-only pass per strip, as a return tap does. The return tap row moved in one noisy round only; it is to be measured again on the owner's machines with the release profile before merge.

Hot-path approval (P15): Salih approved these numbers in the project thread, 2026-12-14 09:53 UTC.

Release profile, SC-PC (Windows, owner's machine), 2026-12-14, `cargo bench -p rbs-audio --bench nodes`, `main` dc97e69 and branch 3c07b81 alternately, medians of round 2 (round 1 of `main` had outliers):

| Row | main | branch |
| --- | --- | --- |
| Mixer, 16 strips with / without meters | 6.46 / 3.22 µs | 6.74 / 3.04 µs |
| Mixer, 16 strips, return tap read, with / without meters | 7.85 / 4.56 µs | 8.26 / 4.70 µs |
| Mixer, 16 strips, device send read, with / without meters | (new row) | 8.52 / 4.73 µs |
| Mixer, one bus, with / without meters (both rounds) | 7.97-8.05 / 4.54 µs | 8.35-8.37 / 4.69-4.73 µs |
| Output node, 48 kHz stereo / mono mix | 3.64 µs | 3.74 / 4.52 µs |

The one-bus rows are 3-5 % slower on the branch in both rounds (two more tap pins to walk); the other rows are within round-to-round noise.

## Review

Reviewer: independent AI session (given only the ADR, principles, specs, cited ADRs and code)
Date: 2026-12-13
Verdict: changes requested; all concerns resolved in this revision
Concerns:
1. (blocking) No `Input` endpoint had a `device_key`, so the BlackHole case was not caught -> decision 8 now makes CoreAudio `Input` endpoints carry the device UID (adapter, audio I/O port spec, Mac device check) and says Windows catches loopbacks only.
2. (blocking) Bus filter chains are stored but not run; `bus_has_filters` differed from ADR-0206's `mix_has_filters` -> decision 3 states what is true now and shares ADR-0206's rule and reason code.
3. `SourceAudio` is `Copy` and per-source routing lives on the canvas -> decision 7 stores a `Copy` bitmask on the main canvas (in `Canvas::sends`).
4. Loopbacks that can exclude RBS's own sound carry no feedback -> decision 8 leaves out only loopbacks that cannot (ADR-0096, ADR-0097 decision 8).
5. Mono cost and definition -> decision 4 defines the composed matrix and adds a "send read, mono" bench row.
6. An enabled send keeps inputs and the macOS microphone indicator on -> stated in decision 5 and Consequences; owner answer 1 accepted running whenever RBS runs.
7. `device-sends.toml` needed a format version and newer-file rule -> decision 6.
8. Studio swap and per-send back-off -> decision 4.
9. Shared numbers -> taken with `cargo xtask next` on 2026-12-13: ADR-0246, protocol 1.149, scene format 36, reported to the coordinator.

Owner approval: Salih accepted ADR-0246 in the project thread, 2026-12-14 09:50 UTC.
