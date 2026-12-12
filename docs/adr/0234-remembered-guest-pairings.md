# ADR-0234: Remembered guest pairings: reconnect without codes or a check

- Status: Accepted
- Date: 2026-12-09
- Deciders: Salih (owner)
- Extends: ADR-0203 decision 1 (same-network discovery) with a reconnect run; ADR-0206 decision 4 (the host's check gate) with a remembered-pair run.
- Builds on: ADR-0139, ADR-0203, ADR-0208, ADR-0230
- Related: ADR-0233 (guest call experience)
- Review: independent review 2026-12-09, `/mnt/project-files/webrtc-guest/adr-0233-0234-review.md` (verdict "rework"; this version answers it, see Review). Owner approved this version on 2026-12-09 (decision card). Code waits for the second security review of the message layout in `peer-port.md` (decision 8 tests, test vectors).

## Context

Every pairing today is new: the two people exchange a number (same network) or two codes (internet) and, for codes, compare a check number. When a call drops, or the host disconnects a guest by mistake, both people do it all again. The owner asked (2026-12-09) for a smoother way back. Bluetooth and SSH remember the other side after one confirmed pairing.

## Decision

1. **Each RBS has a static key.** On first use of guests, RBS makes one X25519 key pair. The private key is kept in the OS credential store (macOS Keychain, Windows Credential Manager) under the service of this copy (`RBS`, or `RBS Second Copy`, ADR-0230), like the stream key; never in a settings file, a log line, a crash report, RBS's export or `UserData`'s `.bak` copies. It is read only when a pairing needs it and wiped from memory after use. A second copy or another `RBS_CONFIG_DIR` has its own key. Settings › Guests has **Reset this computer's identity**: a new key; every peer's entry for this computer stops working.
2. **A confirmed pairing remembers the other side, per side.** Each side remembers the other only if **that side** confirmed the check (the check number, or the phrase for `rbs-guest:1:`) or the PAKE of ADR-0203 succeeded; a side that skipped its check stores nothing. Then both send one new check-channel message `IDENTITY` (number after 6, `ON_AIR`): own role, own static public key, display name. The channel is already authenticated by the confirmed check, so no signature is needed. Each side stores: the full public key, a 32-byte pairwise secret `K_pair` from HKDF over the session's DTLS exporter (label `rbs-guest-pair-memory-v1`), the display name (user-chosen in Settings › Guests, default "RBS"; control and bidi characters stripped, 32 characters at most, never logged), role, first and last seen. A known name with a new key is stored as a new entry only after a confirmed pairing, and the user is told "This computer has a new identity".
3. **The remembered-peer file.** `guest-peers.toml` in the settings folder (`format = 1`, `bump-format` skill, a row in `user-data.md`): machine data, never exported, imported or synced; at most 64 entries, least recently seen dropped first. `K_pair` is stored in the credential store beside the key, not in the file. Lookups always compare the full public key; a short fingerprint is only shown to the user.
4. **Reconnect on the same network.** The host starts it; the guest's Share starts announcing as today, with nothing new in the announcement (ADR-0203 decision 1 keeps its rule: only a random announcement id, nothing stable on the network).
   - While the Guests panel or Settings › Guests is shown, and only then, the host queries for announcements at most once every 5 seconds. For each answer it runs **Noise KK** (`Noise_KK_25519_ChaChaPoly_SHA256`, both static keys known in advance) to the share's listener, with the prologue `"rbs-guest-reconnect-v1" ‖ announcement id ‖ roles`. The share tries its remembered host keys (at most 64) on the first message until one decrypts; a share that remembers none of them fails the handshake there, and nothing is learned by either side.
   - On success the host shows **Reconnect** for that peer. Pressing it sends the offer and answer payloads of ADR-0203 under the Noise transport keys; the guest sees "Salih's RBS wants to reconnect" and accepts with one click. Both sides report `Connected { confirmed: true }`, which satisfies ADR-0206 decision 4's gate.
   - A failed or aborted run counts against ADR-0203's attempt limits. No automatic fallback to the unremembered flow: the user picks Pair again.
   - There is no guest-initiated reconnect and no listener on the host.
5. **Reconnect over the internet: one code each way, no check.** Without a server the two sides still swap connection details. In **Reconnect with X** mode, each code carries a 16-byte `HMAC-SHA256(K_pair, domain ‖ code version ‖ kind ‖ session id ‖ expiry ‖ whole payload)` truncated tag, about 26 more characters (code version `RBS3`; old builds refuse it as newer). The receiver requires the tag because the user chose X, not because the code says so: an untagged code or a wrong tag is refused with `guest_not_that_peer`, never treated as a fresh pairing. In the fresh flow a tagged code is treated as untagged and the check stays. Replay is already refused by ADR-0139 decision 4 (single use, answer bound to its invite); the tag never extends a code's life.
6. **Forget.** Settings › Guests lists remembered peers with **Forget**: it deletes the entry and its `K_pair` on this side only, and does not end a live session. When the other side then tries to reconnect, its run fails and its UI says "This computer no longer remembers you. Pair again." with an option to forget the entry there; nothing is deleted automatically.
7. **Control API** (one protocol number): `guest.peers` (scope `admin`, effect `read`; names and roles, no keys or addresses), `guest.peers.forget` (`admin`, `edit`), `guest.identity.reset` (`admin`, `edit`), and a `peer` parameter on `guest.source.pair` (needs the `network` permission, ADR-0139 decision 14).
8. **Tests.** A reconnect with a forgotten key fails; a substituted static key fails; an untagged or wrongly tagged code in Reconnect mode is refused; a tagged invite replayed after its session is refused; two announcements carry no common value; a failed run counts as an attempt; the static key and `K_pair` never appear in a log, crash report or `Debug` print; a fuzz target for the `IDENTITY` message and the Noise frames.
9. **Not now.** A rendezvous or relay server, guest-initiated reconnect, key rotation beyond Reset, syncing peers between machines.

## Consequences

- After one confirmed pairing, a same-network call is Reconnect on the host and Accept on the guest. Over the internet one code each way stays, but no check.
- Nothing new runs while no guest page is shown (P13); nothing stable is broadcast.
- A long-lived secret lives in the credential store. Someone who takes it can pose as this computer to the peers that remember it until the owner resets the identity or those peers forget it.
- Dependencies: a Noise implementation in `rbs-peer-str0m` only (`snow`, pinned exactly, on the `ring` or `curve25519-dalek` already in the tree), checked against `deny.toml`. `rbs-peer` gains no dependency. Credential-store access goes through the same adapter as the stream key.

## Review

The independent review of 2026-12-09 found the key exchange unspecified, a stable peer id in the LAN announcement (against ADR-0203 decision 1), no rule for who listens, signed codes without content, binding or size, a plain key file in a roaming folder, the 30-second healing out of place, confirmation not per side, and no remedy after key theft. This version answers each: Noise KK with a prologue and no announcement change; host-initiated runs only while a guest page is shown; HMAC-tagged codes required by the user's choice; the key in the credential store; healing moved to ADR-0233; remembering per side after its own check; Reset identity and Forget semantics.
