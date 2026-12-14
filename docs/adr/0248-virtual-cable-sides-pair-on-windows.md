# ADR-0248: Both sides of a virtual cable pair on Windows

- Status: Accepted
- Date: 2026-12-14
- Deciders: Salih (owner)
- Supersedes: ADR-0246 decision 8 in part (the sentences "WASAPI capture and render endpoints of one device have different ids, so on Windows only loopbacks are caught; a cable whose input and output are separate devices (VB-Cable) has different keys"). ADR-0246 decision 8 otherwise stays as it is.

## Context

The SC-PC device check of ADR-0246 (2026-12-14) sent the mix to VB-Cable's playback side (CABLE Input) and added an audio input source that records its other side (CABLE Output). The source was not left out of the send, so the mix fed back into itself. ADR-0246 decision 8 said this would happen on Windows: the WASAPI adapter gives capture endpoints no `device_key`, and a render and a capture endpoint never share an `IMMDevice` id. This is the most common Windows set-up (a call app listens to CABLE Output), so the owner asked for the guard to catch it (decision card, 2026-12-14 13:34 UTC: "Yes, for virtual cables").

Read-only checks on SC-PC (2026-12-14) showed what the two sides share:

- The PnP container id is the same, but it is `{00000000-0000-0000-FFFF-FFFFFFFFFFFF}`, the container Windows gives every built-in device. Pairing on it would pair a built-in microphone with built-in speakers.
- The filter each endpoint's connector 0 connects to (`IConnector::GetDeviceIdConnectedTo`) lies on the same device instance for both sides: CABLE Input gives `{2}.\\?\root#media#0000#{6994ad04-...}\vbaudiovacwdm2022_out1_topo_...`, CABLE Output `{2}.\\?\root#media#0000#{6994ad04-...}\vbaudiovacwdm2022_in1_topo_...`; the HDMI output gives `hdaudio#func_01&ven_10de...`, the USB microphones `usb#vid_...` instances. With the code built on SC-PC, CABLE Input (playback and loopback), CABLE In 16 Ch and CABLE Output all list `rootdevice:root#media#0000`; the HDMI output keeps its endpoint id and the USB microphones keep no key.
- The parent device is the same, `ROOT\MEDIA\0000`, a device the OS enumerates itself (`ROOT`), which is how software audio drivers such as VB-Cable and Voicemeeter install. Hardware endpoints hang off `HDAUDIO\...` or `USB\...` parents.

## Decision

1. The WASAPI adapter reads, for every device endpoint it lists, the device id of the kernel-streaming filter that the endpoint's connector 0 connects to (`IDeviceTopology`, `IConnector::GetDeviceIdConnectedTo`). When the device instance in that id starts with `root#`, the endpoint's `device_key` is `rootdevice:<instance>` (lower-case), on `Input`, `OutputLoopback` and `Output` endpoints alike. Otherwise nothing changes: render endpoints keep the `IMMDevice` id, capture endpoints keep none.
2. So every endpoint of one software device shares a key. A loopback and its playback endpoint still compare equal (ADR-0097 decision 8), and a send to a cable's playback side now leaves out an audio input that records the cable's other side, with the "Left out on its own" status of ADR-0246 decision 8.
3. Hardware devices never pair across directions, so a built-in or USB microphone is never left out of a send to the speakers of the same device. The rule tests how the OS enumerates a device, not a vendor or a name (P3).

## Consequences

- One more COM activation per listed endpoint when the adapter enumerates (the Settings picker and a send opening its device), none on a hot path.
- A software device with several endpoints (Voicemeeter's inputs and outputs) pairs all of them: a send to one of its inputs leaves out a recording of any of its outputs. Inside Voicemeeter those are normally routed to each other, so the guard errs toward no feedback; the user can still see why in the status.
- If the topology cannot be read, the endpoint keeps today's key, as before this change.
- There is no per-send override: a source the guard pairs is left out until the send's device or the source changes, and the status line is the only sign. A driver that puts several independent lines under one root instance (Voicemeeter, Virtual Audio Cable's "Line N" cables) pairs them all, so a microphone recorded through one line is left out of a send to another line of the same driver. The owner accepted this cost on the decision card; a "keep anyway" switch would change ADR-0246 and is not part of this decision.
- Virtual audio devices created with `SwDeviceCreate` (listed under `SWD\`) are not matched and keep today's keys; only `root#` instances pair.
- ADR-0097 decision 8 is unchanged (a render endpoint and its loopback share a key); only its WASAPI example ("the IMMDevice id", "virtual devices will not compare equal") no longer holds for root-enumerated devices.
- Specs: audio I/O port (WASAPI endpoints, `device_key`). The owner check row of ADR-0246 gains the Windows case.

## Alternatives considered

- Pair on the container id: also pairs every built-in device (see Context). Rejected.
- Pair on the parent device for every device: pairs built-in and USB microphones with the speakers of the same device. The owner chose virtual cables only.
- Match device names ("CABLE"): breaks P3.
- Keep ADR-0246 as it was and rely on Leave out: the common Windows set-up then feeds back until the user notices.

## Review

Reviewer: independent AI session (fresh Claude session, given only the proposal, specs and code), 2026-12-14. Verdict: accept with changes.

1. (blocking) The connected-to ids the code parses were not recorded on a real machine and the Windows code was not compiled -> fixed: built on SC-PC (wasapi tests 18/18 and conformance 2/2, workspace clippy clean), the real ids are in Context and are the parser fixtures, and the listed keys match decision 1.
2. (blocking) The code named ADR-0247 -> fixed (ADR-0248).
3. False positives have no override; Virtual Audio Cable lines pair like Voicemeeter -> Consequences now says so; the owner chose this scope on the decision card.
4. `swdevice:` suggested `SWD\` devices, which the rule does not match -> key renamed `rootdevice:`; Consequences and the port spec say `SWD\` devices are not matched.
5. No consumer breaks: keys are compared only within one enumeration pass, never stored; device sync keys on (type, adapter, target); nothing reads the key for the ADR-0097 monitor warning yet -> no change.
6. Rule 9: on acceptance ADR-0246's status line names the partial supersession; ADR-0097's WASAPI example no longer holds for root devices -> Consequences says so.
7. Stale wording in `SourceTypes::capture_device_keys` ("physical device") -> fixed. `implementation.toml` stays "not started" while Proposed (check-docs); the code merges only after acceptance.
8. P3, P13 and the failure path are met -> no change.
9. Only the parser is tested -> the host layer is covered by `captures_device`'s unit test (an audio input whose target is in the send's capture list counts) and `capture_device_keys` lists `Input` endpoints by key; no reference-adapter endpoint was added, since the reference endpoint list is shared by the conformance suite.

Owner approval: Salih accepted ADR-0248 in the project thread, 2026-12-14 15:46 UTC, after the SC-PC check passed (a CABLE Output audio input was left out of a send to CABLE Input on its own).
