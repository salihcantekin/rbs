# ADR-0205: A guest share follows its canvas, up to 4K

- Status: Accepted
- Date: 2026-11-28
- Deciders: Salih (owner)
- Supersedes: [ADR-0139](0139-remote-guests-rbs-to-rbs-over-webrtc.md) decision 9's picture default and limits ("default 1280×720 at 30 fps and 2.5 Mbit/s, at most 1920×1080 at 60 fps and 8 Mbit/s") and the main-canvas-only share of `guest.share`. Everything else in decision 9 stays: H.264 and Opus, an own encoder chain, low-latency tuning, no B-frames, CBR, the congestion limiter's floor and step rules, and the slot bookkeeping from *Share*. ADR-0203 is unchanged.

## Context

The owner's two-machine test (2026-11-28) showed a 1080p scene arriving as 1280×720. The window sends no picture size, so every share uses decision 9's default, whatever the canvas is. The owner asked (2026-11-28): "canvas'ı kullanalım ve max limitimiz 4K olsun. Ayrıca burada dikey canvas'lar için de sorun yaşamadığımızdan emin olalım".

Facts in the code today:

- `ShareVideo::problem` refuses a width over 1920 and a height over 1080. A portrait picture such as 1080×1920 is refused, so a share could never carry a vertical canvas at its own shape.
- `guest.share` always shares the main canvas (`Slots.canvas`).
- The receiving side already takes up to 3840×2160 in either orientation (`rbs-sources` `guest::checks::MAX_GUEST_SIZE`) and H.264 levels up to 5.2. Its jitter buffer holds at most 12.5 MB, which is 4 s at 25 Mbit/s.
- Recording already encodes canvases up to 4K on the platform encoders, so the encoders pick a fitting H.264 level from the size.

Forces:

- **Bandwidth.** 4K at 30 fps needs about 15 to 25 Mbit/s to look better than 1080p. Many uplinks have less, and the congestion limiter then lowers the bitrate, not the size.
- **Cost on the receiving side.** A 4K picture is four times the decode work of 1080p (ADR-0087's estimate counts it).
- **Same rule in the API and the window.** If only the window picked the size, a control API client would still get 720p.

## Decision

1. **The picture follows the shared canvas.** Without `video`, a share's picture is the size of the canvas it shares, scaled down with its aspect kept until its long side is at most 3840 and its short side at most 2160 (so landscape, portrait and square canvases all fit), then rounded down to even numbers. The rounding may change the aspect by up to one pixel; the scaled download letterboxes that, which is accepted. A canvas below 320×180 is sent at its own size. Never larger than the canvas.
2. **Frame rate: the canvas's, at most 60 fps.** A canvas above 60 fps is shared at the largest whole divisor of its rate that is at most 60 (120 → 60, 144 → 48, 100 → 50). The receiver's rate limit (132 frames in 2 s) and H.264 level 5.2 hold. This keeps decision 9's 60 fps cap, which the old text carried.
3. **Explicit `video`, either orientation.** An explicit `video` is even, its long side is 320 to 3840 and its short side 180 to 2160, and it is not larger than the canvas in either side (`invalid_params`). Another aspect than the canvas's is letterboxed. The bitrate is 300 kbit/s to 25 Mbit/s.
4. **Default bitrate by pixel count at 30 fps.** Up to 921,600 px (1280×720) 2.5 Mbit/s, up to 2,073,600 px (1920×1080) 5 Mbit/s, up to 3,686,400 px (2560×1440) 9 Mbit/s, above that 16 Mbit/s. Above 30 fps (29.97 counts as 30) times 1.5, so the default tops out at 24 Mbit/s; the 25 Mbit/s cap applies to an explicit `video`. The receiver's 50 Mbit/s bucket and 12.5 MB jitter bound (4 s at 25 Mbit/s) hold.
5. **The encoder's size is checked at *Share*.** At *Share* the host asks the candidate H.264 encoders of the share's chain for their declared largest picture (the same capability `select::video_encoder` reads at start). A default size is fitted inside it with the aspect kept; an explicit size above it is refused with `invalid_params` (`data.reason` `guest_size_unsupported`) before any code is made, as decision 9 asks for all refusals.
6. **Congestion control is switched on (prerequisite).** Today the adapter calls str0m's `enable_bwe(None)`, which turns its bandwidth estimate and pacer off, so decision 9's limiter never moves. The sending side enables it with the share's start bitrate as the initial estimate (str0m's pacer starts from that). This fixes ADR-0139 decision 9's limiter and is needed before a default above 2.5 Mbit/s. It changes the share send loop, a hot path (P15): before/after numbers on 1080p30 and 4K30 and the owner's sign-off come first. From the 300 kbit/s floor back to 16 Mbit/s takes about 21 s at 10 % per 500 ms; that is accepted for now.
7. **A share of the vertical canvas.** `guest.share` takes `canvas`: `main` (default) or `vertical`; `all` is `invalid_params`; `vertical` without a vertical canvas is `not_found`. Each share stores its canvas, and its reservation, its planned output in the ADR-0087 estimate, its start and its return-feed check use that canvas. The return-feed check reads the scene the canvas shows: for a following vertical canvas that is its leader's program (and that canvas's bound hold scene), not the canvas's own stored `program`.
8. **The canvas waits for its shares, from *Share* on.** A main canvas change (`settings.set` `canvas`) is refused with `conflict` while a share or a guest pairing has not ended (done 2026-11-28, before this ADR). `canvas.set_vertical_size` and `canvas.remove_vertical` are refused with `conflict` while a share of the vertical canvas has not ended, reserved or live ("Stop sharing the vertical canvas first."). A collection or profile switch still ends every share, as before.
9. **No size step-down yet.** A weak network lowers the bitrate only. A smaller picture mid-share needs an encoder size change on every platform encoder and is left to a later ADR.
10. **Receiving side.** No receiving code changes for the size: it already takes 3840×2160 either way. The guest node warms its upload target at 1080p and makes another size once when it first arrives; that one-time creation is documented in `guest-source.md` and measured at 4K (P15 numbers with decision 6's). Decode cost is not yet counted by size in the ADR-0087 estimate (`guest-source.md` open point); weighting it by pixels is a follow-up.
11. **Control API 1.121.** `guest.share` gains `canvas`; the `video` limits are decision 3's; the default picture is decision 1's, decision 2's rate and decision 4's bitrate. A share row gains `canvas` and reports the size, rate and bitrate being sent. The default change is a change of meaning, so it is listed as an owner-accepted exception in the versioning paragraph: no build with guest sharing has been released, as for 1.119's `mode`.
12. **Specs.** control-api.md (the 1.116 bounds, `canvas`, the share row, the new conflicts, the exception), guest-source.md (decision 10), recording.md (a share's chain on the vertical canvas) and the `ShareVideo` docs change in the implementation.

## Consequences

- A 1080p or 4K scene arrives at its own size, and a vertical canvas can be shared at its own shape.
- A 4K share costs the sender a 4K encode (counted in the ADR-0087 estimate through the output size) and the receiver a 4K decode (not yet counted by size, decision 10).
- With decision 6 a weak uplink lowers the bitrate instead of stalling; a 4K share on a slow uplink may still look worse than 1080p (decision 9).
- Window work, through the UI thread with a proposal and screenshots (rule 16): a canvas choice on Share when a vertical canvas exists, and the size and bitrate being sent. Until it lands, the window shares the main canvas at its default.

## Alternatives considered

- **Only the window sends the canvas size.** Control API clients would still get 720p, and the 1080 limit would still refuse portrait pictures.
- **A fixed size setting (720p / 1080p / 4K).** The owner chose the canvas size (2026-11-28).
- **Step the size down on a weak network now.** Needs an encoder size change mid-stream on every platform encoder (decision 9).
- **Keep 720p for clients announcing 1.120 or older.** No released client exists, so the exception is simpler.

## Review

- 2026-11-28, independent AI session (report `/mnt/project-files/webrtc-guest/adr-0205-review.md`): changes requested. Concerns and how this version answers them:
  1. No fps cap after superseding decision 9's 60 fps: decision 2.
  2. Encoder size checked only at start: decision 5.
  3. Return-feed check on a following vertical canvas: decision 7.
  4. Reservations not seen by remove or resize: decision 8 (from *Share* on).
  5. Per-canvas estimate and slots of reserved shares: decision 7.
  6. Decode cost not in the estimate: decision 10 and Consequences reworded.
  7. str0m BWE disabled: decision 6 (verified: `engine.rs` calls `enable_bwe(None)`; str0m 0.26 `config.rs` sets `bwe_config = None`).
  8. Hot-path and receiver cost: decisions 6 and 10.
  9. Default change for older clients: decision 11 (exception).
  10. Specs not listed: decision 12.
  11 to 13. Nits: decisions 1, 3, 4, 7, 8 and Consequences.
- 2026-11-28, Salih (owner) on a card: a canvas above 60 fps is sent at a divisor of its rate (decision 2 as written), not refused.
- 2026-11-28, measurements (cloud, 4 vCPU, release; P15). Send path `cargo bench -p rbs-peer-str0m --bench send` (criterion, loopback pairing), estimate off then on: H.264 1200 B 121 ns [115, 127] then 132 ns [121, 144]; Opus 120 B 79 ns [74, 84] then 105 ns [98, 112]. `WebRtcTransport::send` is unchanged (a ring push); the difference is the owner thread sharing the cores. Process CPU of a real-time share over loopback, both sides in one process, 8 s, three and two runs: 5 Mbit/s 3.5 % off, 2.9 to 3.5 % on; 16 Mbit/s 4.4 to 4.6 % off, 3.1 to 3.7 % on (the pacer sends in fewer bursts). The export's step: the master path's tuple gains one `false`; a stepped export skips conversion and readback on the other ticks. No GPU here, so the export bench did not run.
- 2026-11-28, Salih (owner): accepted on a card ("Kabul, uygulamaya başla").
