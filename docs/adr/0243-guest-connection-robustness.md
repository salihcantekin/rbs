# ADR-0243: Guest connection robustness: an optional relay, the guest thread class, an automatic delay, faster clock recovery

- Status: Accepted
- Date: 2026-12-12
- Deciders: Salih (owner)
- Builds on: ADR-0030 (thread policy port), ADR-0139 (remote guests), ADR-0159 decision 2 (secrets in the OS credential store through `KeyStore`), ADR-0203 (short pairing codes), ADR-0229 decision 7 (shared network timeline), ADR-0239 (UI approval)
- Supersedes in part:
  - ADR-0139 decision 7 ("no server of ours; STUN only"): a relay the user sets up is allowed. RBS still runs and ships no server.
  - ADR-0139 decision 11, for the jitter target only: a guest source with no saved `jitter_ms` uses the automatic target.
  - ADR-0203, the payload: an invite made while a relay is set is version 3, which gives each candidate a type (decision 1). Every other invite stays version 2.
- Related: robustness audit 2026-12-11 (`https://claude.ai/artifact/VkUtaSCaSPbkysKLEvVUmu`); ADR-0233 decision 6 and ADR-0234 (unchanged here, see decision 5)
- Review: independent AI reviews 2026-12-12 of version 1 (`/mnt/project-files/webrtc-guest/adr-0243-review.md`, rework) and version 2 (`adr-0243-review-v2.md`, rework, narrower). This is version 3. It takes the parts both reviews found buildable and moves the path-recovery parts to their own later ADR (decision 5). A review of version 3 (`adr-0243-review-v3.md`) said accept with changes; those changes are in this text. Accepted by the owner on 2026-12-12.

## Context

The owner asked on 2026-12-11 that the remote guest work "under any condition". An audit of every guest change listed what fails off a good home network. The cheap fixes are already on the branch: a 64 KiB receive buffer, RED for sound with a 2-packet sound reorder window, concealment and drift handling for the return sound, and the return picture's own chain. What is left changes a port, the code format or hot-path code:

1. **No relay.** Pairing works only when the two machines reach each other directly or through STUN-mapped addresses. A symmetric NAT, carrier-grade NAT, many mobile hotspots and strict company networks fail with "unreachable".
2. **Guest threads run at the default class.** The peer owner thread (socket, pacer, str0m), the guest worker (`rbs-guest-<n>`: jitter buffer, decode) and the guest's return playback feeder (`guest-return-play`) run at normal priority with the OS's default timer resolution. Under load (recording with NVENC, a busy CPU, Windows' 15.6 ms timer) they wake late. Only engine workers use the `ThreadPolicy` port, because `rbs-app` hands it only to the engine.
3. **A fixed jitter target.** The receiver waits a fixed 150 ms (`jitter_ms`, 40 to 1000). On a quiet wired network that is more delay than needed; on Wi-Fi with 200 ms spikes, sound arriving late is dropped.
4. **Slow clock jump detection.** The clock map finds a jump in the sender's clock only after the median of its recent per-second minimum gaps moves past the level threshold, about 6 s.
5. **Path changes.** A second interface, IPv6 and recovery after a network change do not work, because the owner thread has one IPv4 wildcard socket and tells str0m that every datagram arrived on one fixed address. Both reviews found that fixing this needs a multi-socket wait, per-interface routing, a str0m change (the check retry limit can only be set before a session is built) and a rule for the side that did not move. That is a design of its own.

## Decision

1. **An optional relay (TURN) that the user sets up.**
   - **Setting.** Settings › Guests gets a "Relay server" section (a new section: ADR-0239, checked by the owner after merge). It is off by default, or holds a `turn:` URL, a user name and a password. This fills the TURN entry ADR-0139 decision 7 kept for later. The password is kept in the OS credential store through the `KeyStore` trait, as the stream key is (ADR-0159 decision 2), under its own account. It is set only in the local Settings window, as the stream key is: no control API method sets it, so an API token cannot route a user's calls through a relay of its choice. It is never in a settings file, an API answer, a log line or a code. The STUN list stays the setting ADR-0139 decision 7 made.
   - **Port.** `rbs_peer::SideSettings` gains `relay: Option<RelaySettings>`: the URL, the user name, and the password as a secret type whose `Debug` prints `<redacted>` and which is registered with the crash reporter's secret list as ICE credentials are. `PeerState::Connected` gains a field `path: PeerPath` (`#[non_exhaustive]` enum: `Direct`, `Relayed`). `peer-port.md` gets both in the same change. There are no outside users, so the semver break is accepted (owner, 2026-12-06).
   - **Client.** The adapter (`rbs-peer-str0m`) gets a TURN client for UDP over IPv4 only, with long-term credentials (RFC 8656).
     - **Allocation.** Allocate with the 401 realm and nonce challenge, retried once on 438 (stale nonce). Refresh at half the lifetime.
     - **Peers.** CreatePermission for each address the other side's code names, and for every address ICE learns later (peer-reflexive). Permissions are refreshed every 4 minutes. ChannelBind for the selected peer, refreshed every 9 minutes.
     - **Framing.** Media uses ChannelData (4-byte header) once the channel is bound and Send indications (36 bytes) before that. str0m sets its MTU only when a session is built, so a session built while a relay is set gets an MTU 36 bytes lower and no packet is fragmented.
     - **Order and failure.** The allocation starts with STUN gathering. The code waits for it for at most 3 s. An allocation that fails or times out leaves the pairing without a relay candidate, and the status says "Relay server not reached" with the reason (wrong password, unreachable, refused).
     - **Key.** The integrity key is MD5 of `user:realm:password`. That needs the `md-5` crate (RustCrypto, MIT/Apache, no unsafe) in the adapter only, checked by `cargo deny`.
     - **Not supported.** `turns:`, TCP and IPv6 relays are refused with a clear message until a later change builds them. Short-lived hosted credentials (REST-API TURN secrets) are not supported; a user of such a service pastes current credentials.
   - **ICE and sockets.** The allocation is made from the existing owner socket. The relay address is offered as a relayed candidate (`Candidate::relayed`). When str0m names the relay address as a transmit's source, the owner thread wraps the datagram and sends it to the relay from the owner socket. A datagram from the relay is unwrapped and handed to str0m as received on the relay address.
   - **Code version 3.** Version 3 is a new payload version byte (the first byte of the compact payload, 3). It holds up to 5 candidates, at most 2 of them IPv6, each with a type byte (host, server-reflexive, relayed), and one slot always kept for the relay. The longest payload is 113 bytes before the code's text encoding (version 2: up to 4 untyped candidates). The other side adds each candidate with its type, so ICE prefers every direct pair to the relay. A side with a relay set writes version 3, whether it invites or answers: a host's relay must reach the guest's invite too. A side without one writes version 2, and older builds pair as before when neither side has a relay. Both versions are read.
   - **Cost and hot path.** With no relay set there is no allocation, timer or extra work. With a relay, wrapping runs on the owner thread, which is hot-path row 35. Before merge: criterion numbers for send and receive through the relay against direct (`--bench send` and a new receive case), and the owner's approval (P15). Status: "Connected through your relay" when the selected pair is relayed. A failed pairing says that a relay would help when none is set.
2. **Guest threads run in the Responsive class, through the policy `rbs-app` already builds.**
   - **Plumbing.** `rbs-app` builds one `OsThreadPolicy` (today inside the engine closure, `studio_start.rs`; it is built once before the closure and shared). The same `Arc<dyn ThreadPolicy>` goes to three places:
     - the peer factory. It is a process-wide instance built inside `rbs_platform::adapters()`, which `rbs-cli` also calls. So `rbs-platform` gets `set_guest_thread_policy(policy)`, a `OnceLock` that `rbs-app` sets before it asks for the adapters, and the factory reads it when it starts an owner thread. `rbs-cli` does not set it, and its threads keep the default class;
     - the guest decoding registration (`SourceTypes::guest_decoding().set_thread_policy`);
     - the return playback, which reads the same policy from the guest decoding registration (`SourceTypes::guest_thread_policy`), so the studio host needs no new field.

     `rbs-cli` sets none of them.
   - **At thread start.** Each of the three threads calls `policy.enter(ThreadRequest::new(name, ThreadClass::Responsive))` and keeps the guard for the thread's life. It runs at the default class when the call fails or no policy was given.
   - **What the class does.** Responsive is above-normal priority with a 1 ms timer on Windows, user-interactive QoS on macOS, and a lower nice value where allowed on Linux. It is not `Periodic`, because these threads wake on data, not on a period.
   - **Layering.** No global, and no change to the port in `rbs-core` (ADR-0030 unchanged): the adapter and the hosts receive the trait object as the engine does. Nothing runs while no guest pairing exists. Tests pass a fake policy and check one `enter` per guest thread.
3. **An automatic jitter target, used when no `jitter_ms` is saved.**
   - **Setting.** `jitter_ms` stays a number. An absent value means *Automatic*, the `rbs-params` convention for automatic values. A saved number keeps meaning a fixed target, so stored collections need no upgrade. The source settings card shows a choice, "Automatic" or "Fixed" with the number. Saving the card writes `jitter_ms` only for "Fixed" and removes it for "Automatic", so saving other fields never turns Automatic into a fixed 150 ms (today the card writes every field). That changes an existing card, so dark screenshots are approved before merge (ADR-0239 decision 3).
   - **What is measured.** The worker measures every frame's lateness against its mapped release time, both the frames it keeps and the ones it drops. It keeps the largest value per second for the last 10 s.
   - **The wanted target.** The maximum of those ten values plus 20 ms, between 60 and 400 ms.
   - **Rising.** When a second's lateness passes the current target, the target rises at once to the wanted value. Sound then has a gap of the difference (silence, counted); the sound aligner starts over by its jump rule, and video holds its picture longer. Repeated small drops become one gap.
   - **Falling.** The target falls at most 0.5 ms per second. It does not fall in a second in which the clock map's offset moved by more than 0.5 ms, which is the map slewing; a settled map moves less than that. The clock map's slew (1 ms/s) plus this fall stays under the aligner's 2 ms/s correction (`rbs-audio` `input.rs`), so a fall is never heard.
   - **No double counting.** For 3 s after a clock map resync, lateness samples are ignored, so one sender clock jump is not counted again as network delay.
   - **Sync.** Sound and picture of one source share one target, so lip sync holds; a change moves both release times together.
   - **Visible.** The status and the minute count line show the current target.
4. **The clock map finds a downward jump in 3 s, for guests only.**
   - **Change.** `ClockMapConfig` becomes `#[non_exhaustive]` with a constructor and gains `fast_drop_seconds`. NDI keeps today's behaviour (the default, `None`). The guest worker sets 3. When three per-second minimum gaps in a row are more than 50 ms *below* the current offset, the map resyncs to the mean of those three. It also replaces its history of recent minimums with them, so the next refit does not move back to the old level. That is one resync, as `guest-source.md` promises.
   - **Downward only.** Delay can only shrink through the sender's clock or a shorter path, never through congestion. Gaps that rise can be congestion, so they keep today's slower rule (about 6 s). That keeps a 3 s spike from being taken as a clock jump and then undone, which would be three audible jumps.
   - **Kept as today.** The slew stays 1 ms/s.
   - **Hot path.** `timeline/clock_map.rs` and the worker's per-frame lateness bookkeeping (decision 3) are on the shared-timeline hot path, called per received frame. Before merge: criterion numbers in release for the clock map update and the bookkeeping, on the Mac and the SC-PC, and the owner's approval (P15).
5. **Path changes and more interfaces: a separate ADR, after a spike.** One socket per local address, IPv6, a second interface, and recovery after a network change wait for a later ADR. ADR-0233 decision 6 stands until then: short drops heal within 30 s, and an address change ends the session and offers Pair again. That ADR first needs a spike that settles four things:
   - waiting on several sockets at once (`polling` or `mio`, both already in `Cargo.lock`);
   - pinning the outgoing interface on each OS;
   - a str0m change or patch that sets the check retry limit at run time;
   - what the side that did not move does.
6. **Not changed, with the reason.**
   - *Batch receive in the owner loop:* at 25 Mbit/s about 2,300 datagrams a second at about 10 µs each, roughly 2 % of one core. Not a bottleneck now.
   - *A cap on the bandwidth probe (3× the share bitrate):* the pacer needs that headroom to send a keyframe in about 100 ms (`sim_tests/pacing.rs`). A lower cap brings back the stutter of 2026-12-11. The estimate still settles at what the path carries.
   - *Deferring keyframe requests inside the 1 s window:* the receiver repeats its request every second while it waits, so a request dropped in the window is answered at most one window later.

## Protocol

Protocol 1.146 (the coordinator gave 1.144 on 2026-12-12; main took 1.145 for ADR-0242 before this merged, so it moved past it at the merge):

- `guest.status` share and source rows gain `path` (`direct` or `relayed`) and `jitter_target_ms` (the current value, automatic or fixed).
- `guest.status` gains `relay`: `off`, `ready` or `not_reached` with a reason, and never the URL's credentials or the password. The relay itself is set only in the local Settings window (decision 1), so the API gets no method that sets it.
- An older server sends none of these fields. An older client ignores them.

## Consequences

- **Specs updated in the same change:** `peer-port.md` (relay, `PeerPath`, version 3), `guest-source.md` (automatic target, the clock map's downward jump), `control-api/guests.md` (status fields), `user-data.md` (the relay settings and the credential store entry).
- **Relay.** Pairing works where at least one side can reach a relay the user set up (their own coturn, or a TURN service they pay for). Without a relay it fails as today on networks that block direct paths, and the failure text says that a relay would help.
- **Threads.** The guest threads get the scheduling the engine's own workers already have.
- **Delay.** Delay follows the network: lower on a good one, higher where the network needs it, with one gap instead of repeated drops.
- **Not yet.** Network changes and extra interfaces behave as today until the follow-up ADR.
- **New code and dependencies:**
  - a TURN client in the adapter (about 700 lines with tests, `md-5`);
  - code version 3;
  - two port fields;
  - the policy plumbing;
  - the automatic target in the worker;
  - the guest clock map setting.
- **UI.** A new Settings section (checked after merge) and changed rows on existing cards (the automatic target and the status texts: dark screenshots and approval before merge).
- **Tests** (simulated network, `TestClock`):
  - **Relay server.** A simulated TURN server: allocation, the 401 challenge, a 438 stale nonce, permissions (including one learned later), channel data, refresh and a wrong password.
  - **Paths.** Two peers behind symmetric NATs connect only through the relay. With a direct path available, the direct path wins.
  - **Codes.** A version 3 code round-trips with types. Without a relay the invite is still version 2.
  - **Automatic target.** It rises on simulated 200 ms spikes with one counted gap and falls on a quiet path without an aligner jump (its counters stay 0). A sender clock jump changes the clock map, not the target.
  - **Clock map.** The guest configuration resyncs a 100 ms jump in at most 3 s; NDI's default behaves as before.
  - **Thread class.** A fake policy sees one `enter` per guest thread. With no policy given, there is no call.

## Review

- **2026-12-12, owner:** accepted (Salih, decision card in the guest thread, 10:42 UTC).
- **2026-12-12, version 1** (independent AI session, `/mnt/project-files/webrtc-guest/adr-0243-review.md`): verdict rework. HIGH 1 to 3 (the socket model, a dead pair kept, overstated recovery) are answered by moving path changes to a later ADR (decision 5). HIGH 4 (relay priority, slots) is answered by code version 3 with types. HIGH 5 and 6 (aligner limits, a map shared with NDI) are answered by decisions 3 and 4. MEDIUM 7 to 12 are answered by decisions 2, 1, 1, 5, 3 and Consequences. LOW 13 and 14 belonged to the moved decision. LOW 15: the branch is merged with main before code is written.
- **2026-12-12, version 3** (`adr-0243-review-v3.md`): verdict accept with changes. HIGH 1 and 3 (a fast resync that refits back, congestion taken as a clock jump) are answered by decision 4: downward only, resync to the new mean, history replaced. HIGH 2 (a relay set only on the host) is answered: a side with a relay writes version 3 whether it invites or answers. MEDIUM 4 (the slewing rule) is defined in decision 3. MEDIUM 5 (saving the card) is answered by the Automatic/Fixed choice. MEDIUM 6 (the factory singleton) is answered by the `OnceLock` in `rbs-platform`. MEDIUM 7 (the version 3 layer and length) is answered in decision 1. MEDIUM 8 (an API token setting the relay; the namespace) is answered: the relay is local only and the fields are in `guest.status`. LOW 9 (MTU at build, order, failure) is answered in decision 1. LOW 10 (the reserved TURN entry, specs) is answered in decision 1 and Consequences.
- **2026-12-12, version 2** (`adr-0243-review-v2.md`): verdict rework, narrower.
  - **HIGH.** HIGH 1 (no run-time retry setter), 2 (the side that did not move) and 3 (one socket wait; relay source) are answered by decision 5 (moved) and by decision 1's relay framing on the owner socket. HIGH 4 (map slew plus fall above the aligner, double counting) is answered by decision 3: the fall is 0.5 ms/s and pauses while the map slews, and samples are ignored for 3 s after a resync.
  - **MEDIUM.** MEDIUM 5 is moved with the table. MEDIUM 6 is answered by decision 3: kept frames are measured, the gap is named, the maximum replaces a percentile, and the setting is `jitter_ms`. MEDIUM 7 is answered by decision 1's hot-path bullet. MEDIUM 8 is answered by decision 1's Port bullet. MEDIUM 9 is answered by version 3 only while a relay is set.
  - **LOW.** LOW 10 is answered by decision 2's places. LOW 11 is answered by decision 1's client bullets: stale nonce, channel refresh, later permissions, the 36-byte header and MTU, IPv4 only. LOW 12 is answered by about 6 s, the ADR-0159 precedent and the non-exhaustive config.

## Implementation note (2026-12-12)

- Decision 3, "Setting": the premise that "today the card writes every field" was wrong. The guest source's Properties card has no jitter row at all; `jitter_ms` is set only by `guest.source.add`. So no saved collection holds a `jitter_ms` the card wrote, and every guest source without one now gets the automatic target. The Automatic/Fixed row on the card is not built in this change; it is a later UI change to an existing card (proposal and dark screenshots first). The decision is unchanged.
- Decision 1, "Port": `path` is a provided method `PeerSession::path()` rather than a field of `PeerState::Connected`, and `PeerSession::relay()` / `PendingInvite::relay()` give the relay state; same information, no change to every match on `PeerState`. The relay password is registered as a crash-report secret by the owner thread. The longest version 3 payload is 118 bytes (5 candidates with 2 IPv6), not 113. Permissions are kept for the other side's code candidates and for a known peer's new port seen in a Data indication.
- Decision 1, "Setting": the card is **Settings › Guests › Relay server** (Expert level): address and user name in `guest-relay.toml`, the password only in the credential store (account `guest-relay`). One process-wide `GuestRelay` is shared by every studio the window starts, so a saved relay serves the next pairing without a restart. `guest.status` (protocol 1.146) gains `relay` `{state, reason?}`, share and source rows gain `path`, and source rows gain `jitter_target_ms`.
- Decision 1, 2026-12-12: the owner asked to hide the Relay server card for now. It is removed from Settings › Guests and from search (its markup stays in commit `a789c0d1`), and `guest-relay.toml` is not read while it is hidden, so no pairing uses a relay. The relay client, code version 3 and the `guest.status` fields stay built.
