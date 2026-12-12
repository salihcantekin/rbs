# ADR-0208: Fixed rules for guest sessions (who mixes, who sees what, who hears whom)

- Status: Accepted
- Date: 2026-11-29
- Deciders: Salih (owner)
- Extends: [ADR-0139](0139-remote-guests-rbs-to-rbs-over-webrtc.md), [ADR-0201](0201-guest-share-of-several-scenes.md), [ADR-0206](0206-guest-return-feed.md), [ADR-0207](0207-echo-cancellation-for-the-guest-return.md). It changes one detail of ADR-0206 decision 5 (rule 4b below). 

## Context

ADR-0139 to 0207 define the parts of a guest session: the share (guest to host), the guest source, several pictures, short codes, the return feed with mix-minus, and echo cancellation. The owner asked (2026-11-29) whether the parts add up to one clear model that supports talking, recording and streaming with several guests, like the guest features of Streamlabs or StreamYard, but no more than RBS needs, without sync trouble and without a confusing set of options.

This ADR adds no feature. It states the rules the existing ADRs already imply, closes the gaps found in them, and lists what is out of scope so later work knows where to attach.

## Decision

1. **Star, host is the only hub.** Every guest connects to the host and to nobody else. There is no guest-to-guest connection. Everything a guest sees or hears is made by the host's RBS. The host mixes, records and streams; a guest never does so for the host.
2. **Two roles, fixed.** *Host* (the RBS that accepted the guest and runs the show) and *guest* (the RBS that pressed Share). A pairing carries no control rights (ADR-0139 decision 14). There is no co-host or moderator. The role is a `#[non_exhaustive]` value in the port, so a later role needs no format change.
3. **Connected, placed and audible are three separate states, all set by the host.** *Connected* = the pairing is up. *Placed* = the guest's slot is drawn in a scene. *Audible* = its mixer row is not muted. A connected guest who is not in the program is "backstage": the audience sees and hears nothing, the guest still gets the return. A guest only controls their own side: stop sharing, mute their own microphone, turn their own picture off.
3a. **Slots, prepared before the show.** The host builds scenes with placeholder guest sources (ADR-0201, `guest.source.add` empty). When a guest pairs, the host assigns the pairing to a placeholder; it replaces that placeholder in every scene (`guest.source.use`, protocol 1.125). A reconnect returns to the same slot. A guest template is an ordinary scene copy that carries its placeholders; no new type.
3b. **Going on air is classic studio work.** The Guests panel (one dock, live control only; pairing stays in Settings > Output > Guests) lists each guest with status, meters and quality. Clicking a guest offers "Scenes with this guest" and "Add to Preview"; the host edits the scene in Preview and takes it to the program with the normal transition. The panel needs Studio mode: when it is off, the panel shows a one-click "Turn on Studio mode" notice. Studio mode is not forced on the rest of the app.
3c. **Safe defaults.** A new pairing's mixer row starts **muted** (nobody on air hears a guest until the host unmutes). Sound has no preview, so Mute is a direct toggle in the panel. If the slot is already visible in the program scene when a guest is assigned, the host is asked once before the placeholder is replaced.
4. **What the guest hears.** One rule for every guest, computed by the host (ADR-0206):
   - a. Choices stay: off (default), chosen sources (default the host microphone), or **everything the audience hears minus you**.
   - b. *Change to ADR-0206 decision 5:* in the whole-mix choice, other guests are **included** when they are audible in the mix. Reason: the audience hears them, so hiding them from each other makes a group conversation impossible, and "minus you" is the only exclusion. The per-return switch *include other guests* is removed; a host who wants a guest not to hear another mutes that strip in the return's chosen sources instead. A muted or backstage guest is heard by nobody.
5. **What the guest sees.** One picture for all guests, one encode ([ADR-0206](0206-guest-return-feed.md) decisions 6 and 7; not repeated here): the program, or one fixed scene the host calls the guest view. Never another guest's raw feed, and the guest cannot choose. If the chosen scene shows the guest, they see themself delayed; the host panel says so and suggests a fixed scene without them. Per-guest pictures (program minus this guest) stay a later change with a measurement.
6. **One clock, host's master clock.**
   - a. *Guest to host* (recorded and streamed): as [ADR-0139](0139-remote-guests-rbs-to-rbs-over-webrtc.md) decision 11 and `guest-source.md` say (one clock map per pairing). The levers are the guest source's jitter buffer and its existing sync offset. Nothing else is offered (no sync wizard).
   - b. *Host to guest* (the return): monitoring only. Low latency, not aligned to anything, never recorded, never mixed back into the program. The guest's own microphone must not carry it back: headphones or echo cancellation (ADR-0206 decision 8, ADR-0207).
   - c. *Guest to guest*: always through the host, so latency is the sum of two hops and there is nothing to align. Documented in the user guide, not a setting.
   - d. Sync is judged only with the other machine's microphone muted or with headphones (measurement artifact, 2026-11-29).
7. **Limits.** At most **4 guests (pairings)** per host, each with 1 to 3 pictures (ADR-0201). The cap of 4 in `guest-source.md` counts guest sources today; it is changed to count pairings, and pictures are limited by the decode budget (ADR-0087 estimate), with numbers from measurement, not guessed here. A machine is a guest of one host at a time while a return is on (one return playback node). Returns: at most 4 (ADR-0206). User outputs win slots.
8. **Recording.** The host records what it always records: the program plus tracks (ADR-0170). Each guest source is its own mixer row, so a guest can be routed to its own track. Recording a guest's local file (a "double-ender") is out of scope.
9. **Consent and exit.** The guest is told when the host records or streams: the host sends an `on_air` value (`none`, `recording`, `live`) over the existing `rbs-check` channel with the return capability message, and the guest's window shows it. The guest can leave at any time; the host can remove a guest at any time. The host's check stays required for any return ([ADR-0206](0206-guest-return-feed.md) decision 4, not repeated here).
10. **Extension points (plugin-ready, ADR-0006).** A future transport (browser guest, SFU, TURN, NDI) only has to supply a pairing through the `rbs-peer` port. Roles, the return output and the guest source are registered types with `rbs-params` schemas (ADR-0162). The mix-minus is defined by the host's mixer and the pairing set, not by the transport, so any transport reuses it.

## Out of scope (each needs its own ADR)

Mesh between guests; browser guests and invite links; a guest's per-guest picture choice; private talkback to one guest; co-host or moderation roles; text chat; guest-side local recording; more than 4 guests; SFU or TURN.

## Gap list (what the existing ADRs left open)

| # | Gap | Where closed |
| --- | --- | --- |
| 1 | No single statement of topology or roles | Rules 1, 2 |
| 2 | "Connected", "on air" and "heard" were mixed up | Rule 3 |
| 3 | ADR-0206 hides other guests from each other by default, which breaks group talk | Rule 4b |
| 4 | Default return picture shows the guest to themself, delayed | Rule 5 (warning and fixed scene) |
| 5 | Sync rules scattered over four ADRs; return sync never stated | Rule 6 |
| 6 | Cap of 4 counts sources, so one guest with 3 scenes uses 3 of 4 slots | Rule 7 |
| 7 | Guest cannot know the host is recording or live | Rule 9 |
| 8 | Per-guest recording and double-ender unmentioned | Rule 8 and out of scope |
| 9 | Guest-side mute and picture-off need the stop signal that ADR-0201 decision 8 still waits for | Existing item, unchanged |

## Consequences

- Positive: one sentence per question ("host mixes; guests hear the audience minus themselves; guests see one host picture"); no per-guest options to get wrong; no new sync path.
- Negative: guests cannot be isolated from each other without muting a strip; every guest sees the same picture; no private talkback.
- Work: a small change to the ADR-0206 tap (drop the include-others switch, default exclusion only of the pairing's own strips), the `on_air` field, the cap wording in `guest-source.md`, a user guide page, and the host panel hint of rule 5. None touches a hot path beyond ADR-0206's own stages.

## Alternatives considered

- **Mesh (every guest sees every guest).** N^2 connections and clocks; rejected.
- **Per-guest picture and per-guest sound sets.** Powerful, many options, many encodes; rejected for now.
- **Keep 0206's "other guests off by default".** Safer for consent, but a three-way talk then needs a per-guest switch on every return.

## Review

Owner: accepted by Salih on 2026-11-29 ("duysun. Tamamdır bu adr'ı onaylayabiliriz"), including rule 4b (guests hear each other in the whole-mix return) and the placeholder and Studio mode flow of rules 3a to 3c. No separate independent review was run (as for ADR-0207, the owner's approval is the gate for now); the first implementation change should get one.
- 2026-11-30, cleanup (no decision changed): rules 5, 6a and 9 now link to the ADR-0206 and ADR-0139 decisions that own the text instead of repeating it.
