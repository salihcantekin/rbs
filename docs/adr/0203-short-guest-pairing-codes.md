# ADR-0203: Short guest pairing codes

- Status: Accepted
- Date: 2026-11-28
- Deciders: Salih (owner)
- Supersedes: [ADR-0139](0139-remote-guests-rbs-to-rbs-over-webrtc.md) decision 4's code text (`rbs-guest:1:` with base64url, up to 4 KiB) and decision 6's six-word check phrase. Everything else in ADR-0139 stays: live sessions as the authority, single use, expiry, no TURN, no media before confirmation, the cap, decision 2's layering and decision 14's scopes. It extends decision 7: on one local network a short number needs no STUN and no server.

## Context

The first two-machine test (owner, 2026-11-28) showed that the codes do not work for people:

- **Codes are too long.** A code is the deflated SDP in base64url, 1 to 2 KB of text. Chat apps wrap it, cut it or change characters, and users copy part of it.
- **Too many steps.** There are two codes (invite, then answer) and then six words that both sides compare and confirm.
- **The owner's direction:** on one local network, digits only. Between networks, a code of about 150 letters and digits is acceptable. A number instead of six words.

Forces:

- **A few digits cannot carry a connection.** ICE credentials, the DTLS fingerprint and candidates must then travel another way. ADR-0139 decision 7 has no server, so that way is the local network.
- **A short secret can still authenticate.** With a password-authenticated key exchange (PAKE), a party in the middle who lacks the digits gets one guess per run it takes part in. A compared short number has that property only if both sides commit to their random values before either reveals its own. Without that, a party in the middle generates certificates until the two legs match (why decision 6 asked for 66 bits).
- **Old builds.** Codes are a versioned contract (ADR-0139 decision 5). No build with guest pairing has been released yet: 1.116 and 1.117 exist only as development builds.
- **No names on the network.** No code or announcement may carry a user, device or scene name.

## Decision

1. **Local network: one 6-digit share number.**
   - *Share* in *Same network* mode shows a **share number**: 6 random digits, shown as `482 913`. The host types it into *Add guest*, and that is the only thing anyone types. It is single use and lives as long as the invite (ADR-0139 decision 4).
   - **Discovery.** While a number is shown, the share answers queries on UDP port 47815 (IPv4 broadcast, plus IPv6 `ff02::1` where the OS allows), with `SO_REUSEADDR` so two shares on one machine can both answer.
     - A query and an answer each carry only a random 8-byte announcement id (new for each number) and a TCP port. No names, no digits and no hash of the digits.
     - Only private, link-local and loopback senders are answered, and the TCP listener accepts connections only from those addresses.
     - TTL and hop limit are 1.
     - An answer is never larger than its query.
     - The host sends the query at most 3 times, 500 ms apart.
     - Anyone on the network learns that this address is sharing, and the Share dialog says so.
   - **PAKE.** SPAKE2 (`spake2`, Ed25519 group, identities `rbs-guest-host` and `rbs-guest-share`) over a TCP connection to the share's listener, with the typed digits as the password.
     - The session context `"rbs-guest-pair-v2" ‖ announcement id ‖ both identities` is bound through HKDF-SHA256 over the SPAKE2 key, and into a confirmation MAC over the whole transcript.
     - The **host sends its confirmation MAC first**. The share checks it before it sends its own, so an attacker posing as the host learns nothing it can test offline.
     - HKDF gives one ChaCha20-Poly1305 key per direction, each with a counter nonce. Frames are a 2-byte length and at most 2 KiB of ciphertext. Each run has a 5 s timeout.
   - **Exchange.** Under those keys the share sends its offer payload and the host its answer payload: the compact body of decision 2, not SDP text. The share stays the `Offerer`, as in ADR-0139, so the gates and media direction are unchanged. The DTLS fingerprints they carry are authenticated by the PAKE, so the session reports `Connected { confirmed: true }` on both sides and **no check number is shown**. The per-side skip setting has nothing to skip in this mode.
   - **Guess limits.**
     - Every run the share answers that does not succeed counts as an attempt: a wrong MAC, an abort or a timeout. Runs are answered one at a time.
     - After 3 attempts the number is retired and a new one is shown.
     - After 10 attempts in all, the share stops with reason `guest_pairing_attacked`. That bounds a party in the middle at about 1 in 10⁵ per share. It also lets anyone on the network stop a share with 10 bad runs; that denial of service is accepted, and the UI then offers *Over the internet*.
     - The host runs at most 3 PAKE runs for one typed number. When more than one share answers, it says "Several shares answered. Ask the guest to share again." (`guest_several_shares`) rather than guessing. After a failed run *Add guest* says "Ask the guest for a new number" and refuses the same number again while the dialog is open, so a fake share cannot gather guesses at it through retries.
   - **Lifetime (P13).** The UDP responder and the TCP listener exist only while a number is shown, on the adapter's existing owner thread, with no new thread. *Add guest*'s query socket exists only during discovery. A blocked port gives `guest_no_share_found`, and the UI suggests *Over the internet*.

2. **Other networks: one compact code each way, letters and digits only.**
   - The text is `RBS` and exactly one version character (`2` now; `3` to `9`, then the letters of the same alphabet for later versions), then Crockford base32 (digits and letters without I, L, O, U), then two check characters: the top 10 bits of CRC-16/CCITT-FALSE over the version character and the body, in the same alphabet. They catch typos (about 1 in 1024 slips through), and they are not a security measure. It is case-insensitive; spaces, dashes and line breaks are ignored. It is shown in groups of 5. Only letters and digits appear.
   - The **port** (`rbs-peer`) keeps the envelope: kind, transport, the 16-byte session id and the expiry as absolute Unix minutes (advisory, with ADR-0139's 2-minute tolerance), plus an opaque payload.
   - The **adapter** (`rbs-peer-str0m`) defines payload version 2: the 32-byte SHA-256 fingerprint, ICE credentials as random bytes (4 and 16), and at most 4 candidates, of which at most one is IPv6. The receiver rebuilds the SDP from a fixed template, which both sides share because both are RBS and decision 9 fixes the codecs. So no ICE or WebRTC name enters the port (ADR-0139 decision 2).
   - A code is about 165 characters, and about 185 with an IPv6 candidate. Wrong check characters give "Check the code" before any network work.
   - The two-code flow of ADR-0139 decision 4 stays.

3. **The check number replaces the six words** (other networks only).
   - **Channel.** A str0m data channel: an `m=application` line in the fixed template, and an SCTP association used only for the check and closed after it. No media flows before the check ends. A spike must prove this on str0m 0.26 and measure its cost before the rest is built. If the spike fails, this decision comes back to the owner. Spike result (2026-11-28, `spike_tests.rs` `a_data_channel_carries_the_check_messages`): a str0m 0.26 data channel opens on both sides over the pure-Rust provider and carries the three messages; the channel opens 70 ms after start in the simulated network and the exchange ends at 120 ms; SCTP is already a str0m dependency, so nothing new is added.
   - **Protocol.** First the answerer sends `c = H("rbs-guest-commit-v2" ‖ session id ‖ both fingerprints ‖ nonce_b)`. Then the offerer sends nonce_a. Then the answerer reveals nonce_b. Each nonce is 32 random bytes, and all hash inputs are fixed before `c` is sent.
   - **The number.** Both sides show the first 8 bytes of H("rbs-guest-check-v2" ‖ session id ‖ both fingerprints ‖ nonce_a ‖ nonce_b), read as a big-endian u64, mod 10⁶.
   - **Failure.** A missing reveal, or a reveal that does not match `c`, fails the session for good. It is never retried automatically.
   - **Strength.** A party in the middle is bound on each leg before it sees the honest nonce, so it matches both legs with probability 10⁻⁶ per pairing attempt, and every attempt is visible to the users. This is about 20 bits where decision 6 had 66, and that is safe only because of the commitment.
   - The gates of ADR-0139 decision 6 stay, and so does the per-side skip setting.

4. **Versions and contract.**
   - A new build reads `rbs-guest:1:` and answers it in version 1, with the six words, until a later cleanup.
   - A 1.116 or 1.117 development build reads `RBS2…` as "not a guest code" (`NotACode`), not "newer RBS". This does not meet ADR-0139 decision 5's clean refusal, and it is accepted because those builds were never released. From now on, the parser reads exactly one version character after `RBS` and reports a higher one as a newer version.
   - **Port.** `PeerFactory` gains `create_local_share(settings)` and `pair_local(number)`. New states are `Discovering` and `Pairing`. New failure reasons are `guest_wrong_number`, `guest_no_share_found`, `guest_several_shares`, `guest_number_retired` and `guest_pairing_attacked`.
   - **Control API (protocol 1.119).** `guest.share` gains `mode: "same_network" | "internet"` (default `same_network`; a client that omits it gets a share number instead of an invite code, accepted because no build with guest pairing was released), and its status gains `share_number`. That field goes to `admin` tokens only, is never in events or logs, and is registered with `rbs_crash::add_secret`, so equal digit runs in crash reports are masked too. `guest.source.add` accepts `number` in place of `invite`. Every path that opens a socket needs the `network` permission, as in decision 14.

## Consequences

- The common case is one 6-digit number, with no codes to paste and no phrase. The internet case is two codes of about 165 characters and a 6-digit number instead of six words.
- New dependencies go in the adapter `rbs-peer-str0m` only: `spake2` (pulls `curve25519-dalek`), `hkdf`, `chacha20poly1305` and `socket2` (`SO_REUSEADDR` and `SO_REUSEPORT` on the responder), pinned exactly and checked against `deny.toml`. `spake2` has had no formal audit, and that risk is recorded in the PR. `rbs-peer` gains no dependency.
- `peer-port.md` gains the envelope v2, the share number, discovery, the PAKE and the check number. The guest share and guest source specs and `control-api.md` follow.
- **Tests** (all on `TestClock` and an in-memory network unless named `slow_*`):
  - right digits pair; wrong digits fail, and so do aborts and timeouts, all counting as attempts;
  - 3 attempts retire the number, and 10 stop the share;
  - the host cap holds against 100 fake announcements;
  - a stalled TCP peer times out and the next run succeeds;
  - two shares on one machine both answer (also a `device-check` run on Windows and macOS, since `SO_REUSEADDR` differs by OS and the in-memory network cannot show it);
  - a substituted announcement id fails;
  - direction keys and nonces never repeat;
  - discovery packets carry no name or digits, and answers are no larger than queries;
  - nothing listens before *Share* or after the pairing ends;
  - a version-1 code still pairs, a future `RBS3…` is refused as newer, and a v2 body that starts with a digit parses;
  - a missing or wrong reveal fails the session for good;
  - check numbers are equal on both sides and differ under a substituted invite.
- **Fuzz targets:** the v2 code parser, the discovery packets and the PAKE frames.
- The *Share* dialog and *Add guest* change visibly. That follows rule 16: a proposal, then dark and light screenshots, then the owner's approval.

## Alternatives considered

- **A small relay server for short codes everywhere** (magic-wormhole style). This gives short codes across networks too, but it means hosting a server, which ADR-0139 decision 7 rules out for now. A later ADR may take it up.
- **Comparing 6 digits without a commitment.** A party in the middle can grind certificates until the two legs match, about 10⁶ tries, which is seconds of work.
- **A check number from DTLS exporter keys.** The party in the middle can choose the DTLS role on each leg and grind its own handshake values after it sees the honest side's, so this has the same weakness.
- **mDNS service names for discovery.** These are often slow or blocked on Windows, and they would put a service name on the network.

## Review

Independent review per ADR-0014.

### Round 1 (independent AI session, 2026-11-28): changes requested

1. Aborted PAKE runs were not counted, which gave unlimited guesses. Now every unsuccessful run counts, and the host confirms first (decision 1).
2. The host had no cap against fake announcements. Now there are at most 3 runs per typed number, plus `guest_several_shares` (decision 1).
3. Number rotation was unbounded. Now the share stops after 10 attempts, with a 5 s run timeout (decision 1).
4. The internet check had no channel. It is now a str0m data channel, with a spike gate (decision 3).
5. The conditions behind the 1-in-10⁶ figure were not stated. The reduction, the terminal failure, the domain tags and the bit drop are now stated (decision 3).
6. Old builds do not refuse `RBS2` as newer. This is now stated, accepted because those builds were unreleased, and future prefixes are handled (decision 4).
7. The v2 body put WebRTC fields into the port. The envelope now stays in the port, the body is an adapter payload, and the 16-byte session id and absolute expiry are kept (decision 2).
8. The length was wrong with IPv6. It now allows one IPv6 candidate, gives corrected figures, and adds a check symbol (decision 2).
9. Port and control API changes were not specified. Decision 4 now specifies them.
10. The PAKE details were underspecified. Decision 1 now gives the HKDF context, the direction keys, framing and pinning.
11. Discovery exposure was not covered. Decision 1 now covers private senders only, TTL 1, no amplification, `SO_REUSEADDR`, the presence leak and the firewall reason.
12. Tests were missing. They are added under Consequences.
13. P13 and the thread were not stated. Decision 1 now states that it uses the owner thread, and Decision 4 notes the crash-report masking.

### Round 2 (same reviewer, 2026-11-28): changes requested, all resolved

1. An ambiguous version prefix: now exactly one version character (decision 2), with a test.
2. Crockford's check symbol uses non-alphanumerics: replaced by two base32 characters of SHA-256 (decision 2).
3. Roles swapped in LAN mode: the share stays the offerer (decision 1).
4. The host cap reset on retry: the same number is refused after a failed run (decision 1).
5. The TCP listener had no sender filter: now private, link-local and loopback only (decision 1).
6. Denial of service by 10 bad runs: stated as accepted, with *Over the internet* offered (decision 1).
7. The `mode` default changes `guest.share`: accepted, nothing released (decision 4).
8. `SO_REUSEADDR` differs by OS: `device-check` run with two shares added to the tests.

Verdict after round 2 (independent AI session, 2026-11-28): approve. All round 1 and round 2 concerns are resolved in the text. Open items: the data-channel spike gate (decision 3), and two nits (later version letters skip I, L, O, U; the check characters cover the version and are for typos only), both applied. Approval pending the owner.

Owner approval: Salih accepted the ADR on 2026-11-28 at 18:33 UTC, in the guest source thread.

### Fix in place (2026-11-28, author, decision unchanged)

The check characters were written as "the first 10 bits of SHA-256". The port crate `rbs-peer` has no dependencies and no hash, and the check is only for typos, so they are the top 10 bits of CRC-16/CCITT-FALSE. A test shows that every single-character change in a code is caught.

### Fix in place (2026-11-29, author, decision unchanged): implementation review

An independent review of the implementation (`/mnt/project-files/webrtc-guest/adr-0203-impl-review.md`) found that the share's responder needs `socket2`, which was missing from the dependency list above; it is now listed. All four crates are pinned exactly. `spake2` is `=0.5.0-pre.0`, a pre-release: it is the first `spake2` release on the `curve25519-dalek` 5, `sha2` 0.11 and `rand_core` 0.10 versions already in the tree, and like every `spake2` release it has had no formal audit. That risk is recorded in the merge commit.

