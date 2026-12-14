# ADR-0248: Both sides of a virtual cable pair on Windows

- Status: Proposed
- Date: 2026-12-14
- Deciders: Salih (owner)
- Supersedes: ADR-0246 decision 8 in part (the sentences "WASAPI capture and render endpoints of one device have different ids, so on Windows only loopbacks are caught; a cable whose input and output are separate devices (VB-Cable) has different keys"). ADR-0246 decision 8 otherwise stays as it is.

## Context

The SC-PC device check of ADR-0246 (2026-12-14) sent the mix to VB-Cable's playback side (CABLE Input) and added an audio input source that records its other side (CABLE Output). The source was not left out of the send, so the mix fed back into itself. ADR-0246 decision 8 said this would happen on Windows: the WASAPI adapter gives capture endpoints no `device_key`, and a render and a capture endpoint never share an `IMMDevice` id. This is the most common Windows set-up (a call app listens to CABLE Output), so the owner asked for the guard to catch it (decision card, 2026-12-14 13:34 UTC: "Yes, for virtual cables").

Read-only checks on SC-PC (2026-12-14) showed what the two sides share:

- The PnP container id is the same, but it is `{00000000-0000-0000-FFFF-FFFFFFFFFFFF}`, the container Windows gives every built-in device. Pairing on it would pair a built-in microphone with built-in speakers.
- The parent device is the same, `ROOT\MEDIA\0000`, a device the OS enumerates itself (`ROOT`), which is how software audio drivers such as VB-Cable and Voicemeeter install. Hardware endpoints hang off `HDAUDIO\...` or `USB\...` parents.

## Decision

1. The WASAPI adapter reads, for every device endpoint it lists, the device id of the kernel-streaming filter that the endpoint's connector 0 connects to (`IDeviceTopology`, `IConnector::GetDeviceIdConnectedTo`). When the device instance in that id starts with `root#`, the endpoint's `device_key` is `swdevice:<instance>` (lower-case), on `Input`, `OutputLoopback` and `Output` endpoints alike. Otherwise nothing changes: render endpoints keep the `IMMDevice` id, capture endpoints keep none.
2. So every endpoint of one software device shares a key. A loopback and its playback endpoint still compare equal (ADR-0097 decision 8), and a send to a cable's playback side now leaves out an audio input that records the cable's other side, with the "Left out on its own" status of ADR-0246 decision 8.
3. Hardware devices never pair across directions, so a built-in or USB microphone is never left out of a send to the speakers of the same device. The rule tests how the OS enumerates a device, not a vendor or a name (P3).

## Consequences

- One more COM activation per listed endpoint when the adapter enumerates (the Settings picker and a send opening its device), none on a hot path.
- A software device with several endpoints (Voicemeeter's inputs and outputs) pairs all of them: a send to one of its inputs leaves out a recording of any of its outputs. Inside Voicemeeter those are normally routed to each other, so the guard errs toward no feedback; the user can still see why in the status.
- If the topology cannot be read, the endpoint keeps today's key, as before this change.
- Specs: audio I/O port (WASAPI endpoints, `device_key`). The owner check row of ADR-0246 gains the Windows case.

## Alternatives considered

- Pair on the container id: also pairs every built-in device (see Context). Rejected.
- Pair on the parent device for every device: pairs built-in and USB microphones with the speakers of the same device. The owner chose virtual cables only.
- Match device names ("CABLE"): breaks P3.
- Keep ADR-0246 as it was and rely on Leave out: the common Windows set-up then feeds back until the user notices.

## Review
