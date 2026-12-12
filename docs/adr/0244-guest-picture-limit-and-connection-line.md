# ADR-0244: The host sets a guest's picture limit, the guest says what it sends, and both sides show a connection line

- Status: Accepted
- Date: 2026-12-12
- Deciders: Salih (owner)
- Builds on: ADR-0139 (remote guests), ADR-0205 (a guest share follows its canvas), ADR-0206 (return feed), ADR-0233 (call experience, Host view), ADR-0239 (UI approval)
- Supersedes in part: ADR-0205 decisions 1 and 2, for a share whose host sends a limit: the picture follows the shared canvas **and** fits the host's limit (decision 3 here). Everything else in ADR-0205 stands, decision 9 (no size step-down mid-share) included.
- Related: owner's request 2026-12-12 in the guest thread ("host tarafı client'ın hangi çözünürlük ve fps de bilgi gönderdiğini bilemiyor ... Client host'a bağlanmak istediğinde host'un o anki bilgilerini de veririz ... 4K ya çıkartamaz"; "Client ne kadar internet bağlantısı hızı ile gönderim yaptığını, hangi çözünürlük olduğunu falan görsün host view ekranında")
- Review: independent AI review 2026-12-12 of version 1 (`/mnt/project-files/webrtc-guest/adr-0244-review.md`): accept with changes. This is version 2; the Review section says where each finding is answered.

## Context

A guest share sends its own canvas, fitted in 4K, at the canvas's frame rate up to 60 fps (ADR-0205). The host does not know what arrives until it is decoded: the guest source's row shows `Live · 1920×1080` and nothing about the frame rate or the bitrate. The guest does not know what the host needs, so a 1080p60 guest sends 1080p60 to a 720p30 host. The extra pixels and frames cross the network, are decoded on the host and are then scaled down and dropped by the host's compositor.

Facts in the code today:

- The share's picture (`ShareVideo`: size and bitrate) is chosen at *Share* and checked against the encoders there (`ShareStudio::picture`). The output and its encoder start only when this side is confirmed (`Share::follow`, `PeerState::Connected { confirmed: true }`): after the check exchange and, when the check phrase is on, after the user compared it. The output's frame divisor is computed from the canvas in `Slots::start` and `guest_planned` (`guest_host.rs`); `ShareVideo` has no rate.
- After the check exchange the two sides talk on the pairing's check channel: return caps `[5, version, flags]` (guest to host) and on-air `[6, value]` (host to guest). Both reach the studio through `ReturnLink`, not `PeerSession`. While the exchange object exists, every message on that channel goes to it (`Engine::on_event`), and the exchange drops anything once it has a result (`CheckExchange::receive`). So a message that arrives in the same input as the exchange's last message is lost. This already threatens `[6]` when the check phrase is off.
- A share above 60 fps already sends one canvas frame in N (`rate_divisor`).
- The worker's `TokenBucket` already counts received bytes for its rate limit; the share send path, the receive push and that bucket are hot paths (`hot-paths.md`).
- The host's main canvas cannot change while a pairing runs (ADR-0205 decision 8). Its vertical canvas can be added, resized or removed while a guest pairing runs; only a share of the vertical canvas blocks that.

## Decision

1. **The check channel delivers every message after the exchange.** `Engine::on_event` gives a message to the check exchange only while the exchange has no result; after that, the same input's remaining messages go to the normal parsing (caps, on-air and the two below). This fixes the loss described above for `[6]` as well. A test delivers the exchange's last message and a following message in one input.
2. **The host sends its picture limit once.** When the host side's check exchange has a result, the host writes `[7, w_hi, w_lo, h_hi, h_lo, fps]` (`compact::PictureLimit`): the width and height of the box that holds every canvas of the host at that moment (each side the largest of its canvases: main 1920×1080 and vertical 1080×1920 give 1920×1920), and the highest of their frame rates rounded up to whole frames per second (29.97 → 30), at most 60. Sent once per pairing. A vertical canvas added or resized later does not send a new limit: the share keeps the limit it started with (stated, not blocked). Only the sharing side reads it. Parsing refuses a width or height outside 2 to 7680 and an fps outside 1 to 240, and such a message counts as no limit.
3. **The guest's share fits the limit.** When the limit arrives before the output starts, the share's planned picture `(w, h)` becomes:
   - **Size:** scale `s = min(1, Lw / w, Lh / h)` for the limit `(Lw, Lh)` (a box, not long and short sides), then `max_short_side` (decision 5) as `s = min(s, M / min(w, h))`; the new size is `(floor(w·s), floor(h·s))` rounded down to even. When that puts the long side under 320 or the short side under 180, the smallest size with the planned aspect that meets both minimums is used instead (the minimums win over the box; the host scales it down further in its scene). Examples: 1920×1080 to 1280×720 gives 1280×720; 1080×1920 to 1920×1080 gives 606×1080.
   - **Encoder check:** the new size goes through the same encoder check as at *Share* (`ShareStudio::picture` with the size as a request, stepping down as ADR-0205 decision 5 does). When no smaller size fits, the planned size stays.
   - **Frame rate:** one canvas frame in N, with `r` the guest's canvas rate and `L` the limit's fps: `N = max(rate_divisor(r), floor(r · 1.01 / L))`, at least 1. 60 to 30 sends 30; 30 to 29.97 or 30 sends 30; 30 to 25 sends 30 (the host drops what it does not use; 15 fps would look worse); 144 to 30 sends 36. So the size always fits the limit; the rate can stay above it when the ratio is not whole.
   - **Bitrate:** the default bitrate of the new size at the rate after the divisor (ADR-0205 decision 4). A share made with an explicit `video` keeps its bitrate when that is lower.
   - **Carried to the output:** `ShareVideo` gains `step` (the divisor N). `Slots::start` and `guest_planned` use it instead of computing their own from the canvas.
   - **Every kind of share:** the same rules apply to every picture a share sends, so the camera share of ADR-0233 decision 3 (not built) fits the limit the same way when it comes.
4. **The output waits for the limit, at most 2 s.** A confirmed share whose limit has not arrived stays in its confirmed, not-yet-live state (the share row shows `connecting`). It starts its output when the limit arrives, or 2 s after this side's check exchange had its result, measured with the injected clock. The 2 s covers one SCTP retransmission (minimum retransmit time 1 s). A limit that arrives after the output started is logged once and not applied: changing the encoder's size mid-share stays out (ADR-0205 decision 9). An older host sends no limit, so its guest waits 2 s once per pairing. The wait adds nothing to a running share.
5. **The guest may send less: `max_short_side`.** A share takes `max_short_side`: 360, 540, 720 or 1080 (`guest.share`). It limits the picture's shorter side, after the host's limit (decision 3). Absent: no extra limit. The Settings › Guests share card gains the choice *Send at most* (Host's limit / 1080p / 720p / 540p / 360p), stored in `guest.toml` as `max_short_side` (absent: the host's limit). It is the guest's choice for a slow uplink; a mid-share step-down when the network gets worse is not built (ADR-0205 decision 9).
6. **The guest says once what it sends.** When its output starts, the sharing side writes `[8, w_hi, w_lo, h_hi, h_lo, num_hi, num_lo, den_hi, den_lo, kbps_hi, kbps_lo]` (`compact::PictureInfo`): the encoded size, the frame rate after the divisor as a reduced fraction with a 16-bit numerator and denominator (30000/1001 for 29.97), and the start bitrate in kbit/s. Only the host reads it; parsing refuses zero or out-of-range values. It does not repeat; size and rate do not change during a share. Message 9 is left for the latency probe of ADR-0233 decision 5 ("after 6"); `peer-port.md` gets a table of the check channel's messages 1 to 9.
7. **Through `ReturnLink`, like `[5]` and `[6]`.** The two messages reach the studio the way the return caps and on-air do: the host side gives the limit to the adapter when the session is created (`ReturnLink`'s session setup gains the limit), and the sharing side reads `picture_limit()` and writes `set_picture_info(...)` on the same link; the host reads `peer_picture()`. New trait methods have default bodies (no limit, no info), so other adapters keep building. No `PeerSession` method is added.
8. **The rates come from counters that already run, sampled on a cold path.**
   - **Host, received:** the worker publishes its `TokenBucket`'s byte total once per worker turn into the worker flags (one relaxed store per turn, beside the existing `target_ms` store), not per frame.
   - **Guest, sent:** the share's send rate comes from the adapter's send statistics (str0m's own counters), read on the share's existing 500 ms live look.
   - Both sides keep the last five samples (2 s) in a small ring on that 500 ms look and compute the rate from it; `guest.status` reads the ring. No per-frame work is added on any hot path; the one store per worker turn is listed for the `hot-path-review` checklist with before and after numbers of the worker loop.
9. **The connection line.** Both sides show one line, read from `guest.status` (decision 10):
   - **Host, Guests panel row** (one line under the guest's name, while live): `1920×1080 · 30 fps · 4.8 Mbit/s`. Size and rate come from decision 6; from an older guest, the decoded picture's size and no rate. The bitrate is the received rate of decision 8.
   - **Guest, Host view strip** (the control strip under the picture, ADR-0233 decision 2): `Sending 1280×720 · 30 fps · 2.4 Mbit/s`, and when the host's limit made it smaller, `· host asks at most 1920×1080, 30 fps`. The bitrate is the current send rate (the congestion limiter moves it; ADR-0139 decision 9).
   - **Guest, share card** while live (Settings › Guests): the share's status line gets the same text.
   These change existing UI (rule 16): proposal and dark screenshots before merge.
10. **Control API 1.147.**
    - `guest.status` share rows: `width`, `height` and `bitrate_kbps` are now the size and start bitrate actually encoded (after the limit) rather than the size planned at *Share*; listed as a change of meaning. New: `fps_num`, `fps_den` (after the divisor), `host_limit` `{width, height, fps}` (absent until it arrived, or from an older host) and `send_kbps` (while live).
    - Guest source rows: new `picture` `{width, height, fps_num, fps_den, kbps}` (what the guest said; absent from an older guest) and `receive_kbps` (while live). The existing `width`, `height` stay the decoded size; the window shows `picture` when present, else those.
    - `guest.share` takes `max_short_side` (360, 540, 720, 1080; another value is `invalid_params`).
    - An older server sends none of the new fields; an older client ignores them.
11. **Older sides.** An older guest drops `[7]` (an unknown message after the exchange) and sends what it did before; the host shows the decoded size. An older host sends no limit; its guest waits 2 s once. No user has an older build (owner, 2026-12-06: breaking changes are fine), so this matters only for mixed test machines.

## Consequences

- A 1080p60 guest to a 720p30 host sends 1280×720 at 30 fps at 2.5 Mbit/s instead of 1920×1080 at 60 fps at 7.5 Mbit/s: a third of the bandwidth and about a quarter of the decode work.
- The limit is the largest canvas box, so a guest whose picture is used small still sends up to the canvas size. A host that crops and zooms into a guest gets fewer pixels than before: a 4K guest zoomed 2× on a 1080p host now looks softer. A per-placement limit would follow every scene change; not done.
- The first picture of a share comes up to 2 s later when the host is older or the limit was lost.
- Tests: the fit and divisor formulas (property test over sizes and rates, the examples above); the message parse round trip and refused values; the engine delivering a message in the same input as the exchange's end; a sim test where the host's limit shrinks the guest's encoded size; the 2 s wait with `TestClock`; the API rows.
- Specs: `guest-source.md` (the info message, the received rate), `peer-port.md` (the message table, `ReturnLink` additions), `control-api/guests.md` (1.147), the `ShareVideo` docs.

## Alternatives considered

- **The limit in the answer code.** The guest would know it before anything connects and would need no wait. It changes both code formats (internet and same-network) and their size for a value the check channel carries anyway.
- **Measure everything on the host.** The measured rate swings with jitter, and the guest's choice (`max_short_side`, the host's limit) would stay invisible. The guest's own word is exact and costs one message; the measured bitrate stays because it is what the network really carries.
- **Change the guest's canvas to the host's.** It would change the guest's own recording and scenes. Only the share's encoding follows the host.
- **Per-frame byte counters.** Simplest to write, but they put an atomic add on three hot paths. The existing bucket and str0m counters give the same numbers on a cold path.

## Review

- **2026-12-12, owner:** accepted (Salih, decision card in the guest thread, 11:58 UTC).
- **2026-12-12, version 1** (independent AI session, `/mnt/project-files/webrtc-guest/adr-0244-review.md`): accept with changes. HIGH 1 (a message lost in the same input as the exchange's end) → decision 1. HIGH 2 (per-frame counters on hot paths) → decision 8. MEDIUM 3 (the wait vs. SCTP retransmission, its start, the state) → decision 4. MEDIUM 4 (the divisor never reaching the encoder) and 5 (no encoder re-check) → decision 3. MEDIUM 6 (the vertical canvas can change) → Context and decision 2. MEDIUM 7 (a one-byte denominator) and 8 (unchecked peer values) → decisions 2 and 6. MEDIUM 9 (message numbers vs. the latency probe) → decision 6: ADR-0233 says only "after 6", so it needs no change. MEDIUM 10 (camera share) → decision 3. LOW 11 and 12 (exact formulas, the 606 example, the minimums) → decision 3. LOW 13 (sampling) → decision 8. LOW 14 (`max_height` naming, storage, UI) → decision 5. LOW 15 (change of meaning, number 1.147 confirmed by the coordinator on 2026-12-12) → decision 10. LOW 16 (`ReturnLink` precedent, default bodies) → decision 7. LOW 17 (crop and zoom, test plan) → Consequences.

### Correction, 2026-12-12 (implementation)

Decision 3's frame-rate formula was written as `floor(r / (L · 1.01))`, which gives 1 for 60 to 30 and contradicts the decision's own examples (60 to 30 sends 30, 144 to 30 sends 36). The tolerance belongs on the other side: `floor(r · 1.01 / L)`. The examples, and so the decision, are unchanged (rule 9 factual fix).

