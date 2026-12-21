# ADR-0275: SRT input source, received in-process through a network ingest port

- Status: Accepted
- Date: 2026-12-20
- Deciders: Salih (owner)
- Builds on:
  - Plugins and lifecycle: ADR-0006 and ADR-0162 (plugin tiers, registries), ADR-0013 (zero cost when unused), ADR-0024 (back-off)
  - Ports: ADR-0019 (encode, mux and transport ports)
  - Sources: ADR-0106 (picture and sound on one source), ADR-0107 and ADR-0152 (source activity), ADR-0139 and the [guest source](../specs/guest-source.md) (live decoders, picture hand-off), ADR-0213 (source schemas), ADR-0221 (source type registry), ADR-0223 (picture rests), ADR-0229 (shared network timeline, `SourcePort::Network`)
  - Secrets: ADR-0235 (credential store)
- Amends, in [backend-ports.md](../specs/backend-ports.md):
  - the live video decoder contract (invariants 4 and 5: output order; decision 7);
  - the live audio decoder contract (the output format and `max_frames` for AAC; decision 7).

  ADR-0139 decision 9 (the guest sends no B-frames) is unchanged.

## Context

The owner asked (2026-12-19) whether the media source can play a stream from a URL, SRT or RIST. An independent need check (CLAUDE.md rule 21) judged the parts, and the owner chose to go ahead with SRT input.

Verdicts and the evidence behind them:

- **SRT input: build smaller.**
  - **Who sends SRT:** phone apps (Larix, Moblin), IRL kits through a relay (Belabox), hardware encoders, and other studios (OBS, vMix).
  - **Competitors:**
    - vMix has had SRT input and output in every edition since version 23 ([vMix blog](https://blog.vmix.com/using-srt-in-live-streaming-and-live-video-production/2/)).
    - OBS receives SRT only through FFmpeg in its media source, and its forum carries reconnect and crash reports ([1](https://obsproject.com/forum/threads/receive-srt-stream-within-obs.129698/), [2](https://obsproject.com/forum/threads/srt-listener-source.127148/)).
  - **What RBS has today:** the only ways to bring in a remote live picture are the guest source (RBS to RBS) and NDI (local network only, ADR-0229).
  - **Where RBS can do better:** a source that reconnects reliably (rule 17).
- **SRT output passphrase: build smaller.** It is a separate, short ADR later (decision 1).
- **URL and HLS playback: park.** The Browser source covers watching a link.
- **RIST input and output: drop for now.** Few users ask for it. The OBS wiki lists only the librist demo tools, and RIST in vMix could not be confirmed.

What RBS has (main 5f5e9f5):

- **SRT sender.** `rbs-transport-srt` is a pure-Rust SRT sender: caller mode, live mode, handshake v5 with a stream id (kept as the transport's secret), ACK and ACKACK, loss reports, retransmission and keep-alive. It has no encryption, no listener and no receiving side. Its I/O loop and protocol state are mixed: `io.rs` reads the clock in about 15 places. Only `packet.rs` is pure.
- **MPEG-TS.** `rbs-mux-mpegts` writes MPEG-TS. Nothing reads it.
- **Live video decoders.** The decoder port (`rbs-codec` `video_decoder`) has VideoToolbox and Media Foundation adapters that output native textures. Both decode without picture reordering (the Media Foundation adapter rewrites the SPS), and their stamp bookkeeping assumes that output order equals submission order. The SPS allow list refuses High 10, 4:2:2 and level 5.2 or higher, and both adapters refuse interlaced video. The port caps native surfaces at 8 per session, and the host counts decode sessions against a cap (reason `guest_decode_cap`).
- **Audio decoders.** The audio decoder port has one adapter, Opus.
- **Shared building blocks.**
  - `timeline/` holds `ClockMap` (fitted on the per-second minimum of arrival minus sender stamp), `HoldQueue` (for independent frames, ordered by capture time), the token bucket and the count line.
  - The guest's picture node imports native IOSurface and D3D pictures from `GuestPictures`.
  - The browser sound node plays stamped sound.
- **Media decode port.** It opens only local files. Its invariant 1 refuses URLs, and its seek-and-length model does not fit a live stream.

SRT facts (Haivision's protocol draft, libsrt documentation):

- **TSBPD.** The receiver releases each packet at its sender timestamp plus the agreed latency (default 120 ms), with drift tracking. Packet timestamps are 32-bit microseconds and wrap every 71.6 minutes.
- **Feedback.** The receiver sends ACKs every 10 ms and NAKs for gaps.
- **Encryption.** It is AES-CTR with 128, 192 or 256-bit keys. The key is derived from the passphrase (10 to 79 characters) with PBKDF2-HMAC-SHA1 and wrapped with AES key wrap (RFC 3394). The caller's handshake carries the key material, and the sender refreshes keys (even and odd) with KMREQ.
- **Listener.** It answers the induction phase with a cookie and keeps no state for a caller before the conclusion phase.
- **Senders.** Many send H.264 with B-frames (OBS x264 and NVENC defaults) and AAC in ADTS. MPEG-TS gives each access unit a PTS and a DTS, and the stream carries a PCR.

## Decision

1. **Scope of phase 1.**
   - **Network:** SRT input in caller and listener modes, live mode, optional stream id, optional passphrase (AES-CTR, all key sizes, key refresh).
   - **Content:** the first program of an MPEG-TS stream with H.264 (progressive, 8-bit 4:2:0, profiles and levels as the SPS allow list, B-frames up to a reorder depth of 3) and AAC (LC and HE-AAC in ADTS, mono or stereo).
   - **Out of scope, each a later decision:**
     - Content: HEVC, interlaced video, High 10, 4:2:2, other audio codecs (Opus in TS, MP2, AC-3), more than 2 audio channels, more than one program, captions, KLV and SCTE-35.
     - Network: rendezvous mode, SRTLA bonding, FEC filters, AES-GCM.
     - Output: SRT output encryption and listener mode. The output passphrase needs a second secret on the transport port (`TransportConfig` has one, used by the stream id), profile storage and key generation, so it gets its own short ADR.
     - Other protocols: RIST, HTTP and HLS.

     Content that is refused is named in its reason (decision 9).
2. **Pure Rust, in the studio process.**
   - **Why in-process.** SRT is an open protocol with no vendor runtime, so no helper process is needed (unlike ADR-0229). The guest already parses untrusted network media in-process with the same decoders.
   - **Safe code.** All parsing of network input is safe Rust (`forbid(unsafe_code)` in every new or changed crate).
   - **Crypto.** It uses the RustCrypto crates `aes`, `ctr`, `pbkdf2`, `hmac`, `sha1` and `aes-kw` (MIT or Apache-2.0). They sit inside the adapter, as `rbs-peer-str0m` carries its own crypto. The PR that adds them carries the justification CLAUDE.md asks for a new dependency.
   - **Not used:** libsrt, FFmpeg or an async runtime.
3. **Crates and layering (rule 3; `check-layers` must pass with no new exception).**
   - **`rbs-ingest` (new, class Core, port).** A network stream receive port.
     - `IngestFactory` has capabilities `ingest.schemes` (a Set: `srt`) and `ingest.container` (a Set: `container.mpegts`). It opens an `IngestSession` from an `IngestConfig`: mode, host, port, latency, and the stream id and passphrase as secret values that are never in `Debug`.
     - The session runs its own I/O thread and wakes the worker through a doorbell. Without blocking, the worker takes:
       - container chunks, each with its TSBPD release time on the master clock;
       - state changes: `Listening`, `Connecting`, `Connected`, `Lost`, `Refused(reason)`;
       - cold-thread stats: RTT, lost, retransmitted, dropped and bitrate.
     - **The worker's wake-ups.** The I/O thread releases chunks in batches of a few milliseconds, not one doorbell per packet. The worker parks with a timed wait, waking on the doorbell or at its next due release.
     - **Where the port's types come from.** `rbs-ingest` may use only Core crates and `bytes`. The doorbell type and the master `Clock` come from `rbs-core`, and the secret type is `rbs_transport::Secret`, a Core-to-Core edge.
     - **Stopping.** Caller-mode name resolution never blocks stopping a source. A resolve still running is left to finish, as the output's detach rule does.
     - **Spec.** The contract and conformance suite go in a new spec, `docs/specs/ingest-port.md`. A later protocol is a new adapter of this port, not a new source type.
   - **`rbs-srt` (renamed from `rbs-transport-srt`, class Adapter).**
     - **Both ports.** One adapter crate implements both `TransportFactory` (the existing sender) and `IngestFactory` (the new receiver), so the protocol code is shared with no adapter-to-adapter edge.
     - **The sender is left alone.** Its I/O loop is not rewritten. It only takes the new `packet.rs` and handshake encode and decode functions where they are already shared. Any later sans-IO refactor of the sender is its own change with its own hot-path review.
     - **The receiver is new.** It is a sans-IO state machine driven by `(now, datagram)` calls with an injected clock, run by a thin I/O thread.
     - **Registration.** The adapter is registered in `rbs-platform` under both ports.
   - **`rbs-mpegts` (new, class Helper, zero dependencies).**
     - **What it parses.** A demuxer for PAT, PMT, PES, PCR, continuity counters and ADTS framing.
     - **What it yields.** Plain integers and slices: PID, stream type, PTS and DTS in 90 kHz ticks (unwrapped at 2^33), PCR in 27 MHz ticks, and access unit bytes. The worker turns these into `EncodedPacket` and `Timestamp`.
     - **Who may use it.** Engine code may depend on it, as it depends on `rbs-media-format`.
   - **Engine side.** `rbs-sources/src/srt/` holds the worker, the settings and the registry record. It sees only the `rbs-ingest` and `rbs-codec` ports and `rbs-mpegts`. The composition roots inject the adapters, as for the guest's decoders.
   - **Nodes.**
     - **Picture node.** The SRT source has its own picture node, `SrtSourceNode`, as NDI has its own. It reads `GuestPictures` and imports native pictures as the guest node does. The guest node cannot be reused: its only constructor builds the guest's `GuestControl` around a `PeerReceiver`, and its type id is fixed, so reuse would reach another feature's internals (ADR-0162 decision 8). The new node is code on the render path, with its own hot-path row and numbers (decision 12).
     - **Sound node.** Sound uses the browser sound node unchanged: `BrowserSoundNode::with_type("org.rbs.source.srt.sound")` fed through `BrowserSoundFeed::master_stamped`, as the guest does.
   - **`xtask` and docs.** The class table and its tests change in the same change as each crate. The crate rename also changes:
     - the layer table in `docs/architecture/overview.md`;
     - `rbs-platform/src/lib.rs` and `rbs-platform/src/tests.rs`;
     - the `send` bench's run line;
     - `output-ports/mux-and-transport-adapters.md`.

     Accepted ADRs keep the old name as history (rule 9).
4. **Registration (rule 19, ADR-0221).**
   - **Type id.** The type is `org.rbs.source.srt`, addressed by its `type_id` (protocol 1.137).
   - **No `SourceKind` variant.** There is no `rbs_api::SourceKind::Srt` and no wire name, because no older client needs a short name (ADR-0221 decision 7). So the control API needs no protocol bump for the type itself.
   - **Closed lists.**
     - `SourceClass::Srt` is added only to run the type, and arms are routed through the record's fields wherever a field answers.
     - A small rise of `source-class-arms` in `ratchet-baseline.toml` is approved by the owner (2026-12-20). The build records it with `--except` and states the exact count in its PR.
     - The window's `studio_host::SourceKind` (ADR-0221 decision 12) gains its entry in the same change.
   - **Port.** `SourcePort::Network`. Its doc line is widened to "uses the network; on macOS, local addresses need the Local Network permission". `NSLocalNetworkUsageDescription`, written for NDI, is widened in the same change through ADR-0215. An SRT source lists no targets.
   - **macOS Local Network permission, decided per source.** Today the permission is decided per type: `PermissionKind::of_type` in `permissions.rs`, `prompt_first` in `studio_host/pickers.rs`, and the "needs permission" rows in `studio_host/rows.rs` and `rbs-app` `studio_ui/helpers.rs`. For SRT it is decided per source:
     - it is needed by a listener, and by a caller whose resolved address is loopback, link-local or private;
     - RBS asks only then, and a caller to a public relay never prompts and never shows as blocked.

     The type record gains a per-source permission question that these places ask instead of the type.
   - **Category.** A new category `network` (ADR-0195's list, owner 2026-12-20). The NDI source moves into it too.
   - **Tracks and activity.** Picture and sound, never still, capture activity traits.
   - **Settings, an `rbs-params` schema (ADR-0213):**

     | Key | Values |
     | --- | --- |
     | `mode` | `caller` or `listener`, default `listener` (owner 2026-12-20) |
     | `address` | caller: host or IP; listener: local bind address, default all interfaces |
     | `port` | 1 to 65535, default 9000 |
     | `stream_id` | secret, at most 512 bytes, optional |
     | `passphrase` | secret, 10 to 79 characters, optional |
     | `key_length` | 128, 192 or 256, default 128; used only in caller mode, since a listener takes the caller's length |
     | `latency` | 20 to 8000 ms, default 200 |
     | `sound` | on or off |

     - **Identity:** `mode`, `address` and `port`.
     - **Pasting a URL.** A pasted `srt://host:port?mode=...&latency=...&streamid=...&passphrase=...` fills the fields; the URL is never stored.
     - **Live keys.** `sound` applies in place; every other key restarts the session.
   - **Listener ports and binding.** Two listener sources in a collection whose bind addresses overlap on one port are refused when the second is saved, naming the first (`0.0.0.0:9000` overlaps `127.0.0.1:9000`). A port held by another app or collection gives `srt_port_in_use` when the source starts.
     - **Default bind.** IPv6 and IPv4 together (dual-stack) where the OS allows it.
     - **Stream id on a listener.** A stream id set on a listener must match the caller's exactly. An empty one accepts any caller.
5. **Secrets (stream id and passphrase).**
   - **`rbs-params` side.** Source schemas use `rbs_params::doc`, so a secret is a new text hint, `TextHint::Secret`. `TextHint` is `#[non_exhaustive]`, so this is an additive, minor change. The value is write-only.
     - **Where unknown hints fall back.** `rbs-automation` `describe.rs` `hint_name` maps an unknown hint to `single_line`, so it gains a `secret` arm.
     - **Length limits.** The passphrase's 10 to 79 characters and the stream id's 512 bytes cannot be stated in `DocKind::Text`. The host checks them when a value is set, with a test.
   - **The window.** It shows a password box with a "saved" state and a reveal action that reads the store only when pressed.
   - **The "saved" state.** It comes from plain markers in the settings (`has_passphrase`, `has_stream_id`), never from a store read. `source.get_settings` and every API answer show only these markers.
   - **Where secrets live.** Only the studio host touches the credential store (`KeyStore`, `rbs-studio-host`, ADR-0235).
     - **Service name.** Secrets live under the running copy's own service name (ADR-0230 `for_copy`), as ADR-0235's entries do, with the account prefix `srt-source/`. So two installed copies never touch each other's entries. The store comes from `rbs-app` (`system_for`), injected into the host as the stream key's store is.
     - **Handle.** The source's settings store a random 128-bit `secret_ref`, a handle that is not secret.
     - **Entries.** The accounts are `srt-source/<secret_ref>/passphrase` and `srt-source/<secret_ref>/stream-id`.
   - **How the worker gets them.** The host reads the values when the source becomes Active, on a background thread (a read may show an OS prompt). It passes them by value in `IngestConfig` and registers them with `rbs_crash::add_secret` while the source runs. Engine start never waits for the store. Until the read returns, the source shows *Connecting*. A refused or empty read gives `srt_passphrase_needed`.
   - **Life cycle.**
     - **Re-keying.** Duplicating or pasting a source, and duplicating or importing a collection (`ui.collection.duplicate`, import), copy the entries under a new `secret_ref`. If the read is refused, the copy gets no secrets and shows `srt_passphrase_needed`.
     - **Removing entries.** An entry is removed only when a removed source's collection is saved without it, and only after a cold-thread scan finds no other collection file in the user's collections folder that still names its `secret_ref`. Deleting a collection removes the entries no other collection file names.
     - **Known leak.** A collection file copied by hand outside that folder, or a crash before the save, can leave an entry behind, because `KeyStore` cannot list entries. The leak is accepted and stated.
     - **Undo.** Secret edits are not undoable. Undo restores the markers and settings, never an old value, and the window says so.
     - **Another computer.** A collection moved to another computer has no entries, and its sources show `srt_passphrase_needed`.
   - **Plugin readiness.** The same `secret` kind and a host secrets service are what a plugin source would be given (rule 19). The plugin-side service is listed as a follow-up.
   - **Logging.** No address, port, stream id or passphrase is ever logged (rule 20). Lines carry a source id and a reason.
6. **Untrusted input: protocol, container and codec checks.** The sender, and for a listener anyone who reaches the port, is an untrusted network peer.
   - **SRT protocol layer (`rbs-srt` receiver):**
     1. The receive buffer is bounded by the negotiated flow window. A data packet whose sequence number lies beyond it is dropped, never allocated for.
     2. Loss lists and ACK ranges are bounded. An ACK of sequences never received is ignored.
     3. Handshake extensions and key material messages are length-checked. A failed key-wrap integrity check is a rejection, never a panic.
     4. The listener uses the induction cookie and keeps no per-caller state before the conclusion phase. It limits handshakes to 10 per second per address and 50 per second in total.
     5. Once connected, it ignores datagrams from any other address and port, and packets with another socket id.
     6. A conclusion is checked for "busy" (a caller already connected) and against the rate limits before the PBKDF2 key derivation runs. A second caller is rejected with SRT's conflict code (1407).
     7. The receive buffer is sized from latency times a maximum bitrate (40 Mbit/s), pre-allocated, and capped at 16 MiB. The flow-window default (25,600 packets, about 37 MB) is not used.
     8. The effective latency is the larger of the two peers' values, and the status line shows it.
   - **Container (`rbs-mpegts`):**
     - PES and section lengths are checked against packet bounds.
     - An access unit is at most 8 MiB.
     - Continuity errors are counted, and a video gap is a loss.
   - **Codec:**
     - Every SPS is validated with `rbs_codec::h264` and the allow list before a decoder sees it, at most 3840×2160. The decoder's `max_size` is a second check, as for the guest.
     - ADTS headers are validated.
   - **Fuzzing.** Fuzz targets and property tests cover the SRT packet and handshake parser, the demuxer and the SPS gate.
7. **Decode and reorder in the worker.**
   - **Decoders stay as they are.** The live decoders keep decoding without reordering and output in submission (decode) order, as today. The port's invariant text changes from "presentation order" to "decode order, which is presentation order for a stream without reordering", plus the reorder note. The guest is unaffected, and its suite proves that depth 0 behaves as today.
   - **The worker sorts.** It reorders decoded pictures by PTS in a small queue.
   - **Depth.** The depth is the most decoded pictures that ever wait at once for their turn to be shown.
     - **Source of the number.** It is read from the SPS (`max_num_reorder_frames` in the VUI; the `rbs_codec::h264` parser gains that field). When the VUI omits it, the depth is measured over the first GOP as the largest overlap of the pictures' (DTS, PTS) intervals. Measured that way, a muxer's constant DTS shift does not count.
     - **No DTS.** When DTS is absent from a PES, DTS equals PTS.
     - **Fixtures.** Test fixtures cover x264's defaults (`bframes=3`) with and without b-pyramid, and both fit under the cap.
   - **Surfaces.** A native picture holds a surface from decode until the importer's GPU work ends. The guest already uses the port's whole 8-surface cap with no reordering (`DECODER_SURFACES = 8` in `guest/worker.rs`). The budget is therefore a sum checked against 8:

     | Holder | Surfaces |
     | --- | --- |
     | decoder output | 1 |
     | pictures held for reordering | depth |
     | picture waiting in `GuestPictures` | 1 |
     | picture shown | 1 |
     | GPU work in flight | 2 |

     - **What keeps it small.** The worker publishes a picture only when it is due, so at most one waits (decision 8 holds encoded data, not pictures).
     - **Depth cap.** The depth is capped at 3, which makes the sum exactly 8. A deeper stream gives `srt_unsupported_content`.
     - **Test.** A worker test with lease-holding fake decoders shows `dropped_no_surface == 0` at depth 3.
   - **Exact stamp lookup.** The Media Foundation adapter's `take_pending` changes from "pop every entry below the output index" to an exact lookup of the output's submission index (carried in the sample time), keeping earlier entries up to the existing bound. That is correct whatever order the MFT outputs in, and costs nothing. VideoToolbox decodes synchronously without temporal processing (`vt.rs`), so its output is in decode order and its bookkeeping stays.
   - **Conformance.** A conformance clip with B-frames is added to the decoder suite (case `decode-order-stamps`), run through `device-check` on macOS and Windows. If an adapter is found to drop pictures with B-frames, the source refuses B-frame streams on that platform with `srt_unsupported_content` until the adapter is fixed.
   - **Keyframes and loss.** The decoders start only at an IDR (invariant 3), and SRT cannot ask the sender for one.
     - **Waiting.** The status line shows *Waiting for a keyframe* until one arrives.
     - **Intra refresh.** A stream with intra refresh and no IDR is refused with a named reason.
     - **Damaged access units.** An access unit damaged by a dropped packet is still fed to the decoder and counted, as OBS and vMix do. The adapters gate again only after a platform decode error, as today.
   - **Decode sessions.** An SRT source counts toward the decode-session cap, whose arbiter (`rbs-record/src/studio/guest.rs`) is generalised through a registry field (no `match` on types). The ranking is: on air first, then shown guests and shown SRT sources, then hidden SRT sources.
     - A capped hidden SRT source closes its decoder and waits for a keyframe when shown.
     - The wire reason id `guest_decode_cap` stays as it is.
   - **Audio.** AAC goes through new audio decoder adapters of the existing port, the platform decoders:
     - Media Foundation's AAC decoder, in `rbs-codec-mf`;
     - AudioConverter, in `rbs-codec-audiotoolbox`.

     **Framing.** Frames arrive in ADTS, often several per PES. Each frame's stamp advances by 1024 samples at the coded rate.

     **Format.** Implicit SBR can double the rate. The audio decoder port fixes the format at `create` today, so the port is amended: `AudioDecoder::format()` is final only after the first successful `decode`, and `max_frames()` covers SBR's 2048 frames per packet. A sample-rate or channel change mid-stream recreates the decoder.

     **Channels.** More than 2 channels is refused (decision 1).

     **`conceal`.** It is a fade to silence over the lost frames, in multiples of 1024 samples at the coded rate.

     **Tests.** Each adapter gets conformance tests with small fixtures (LC, HE-AAC, a lost frame).
8. **Timing.**
   - **Network buffer.** TSBPD in the receiver is the network buffer, with the user's `latency`. It also does SRT's drift tracking, as libsrt does. It unwraps the 32-bit timestamp and releases each chunk at its release time.
   - **Clock map, fitted on PCR.** One `ClockMap` per source is fitted on pairs (PCR, TSBPD release time). PCR is the stream's own arrival reference. After TSBPD it carries no network jitter, so the map sees a stable relation, and its slew only takes up what is left.
   - **One drift corrector.** TSBPD corrects for the network and the map for what remains. A one-hour 200 ppm simulation (as ADR-0139 decision 16) shows they do not fight. PTS and DTS are never used as the fit input, because CBR buffering makes their arrival vary by up to the sender's whole buffer.
   - **Playing out on measured slack.** Mapping DTS through the PCR map alone would add the sender's mux delay to every frame. That is DTS minus PCR, 0.7 s in RBS's own muxer (`MUX_DELAY_90K`) and in FFmpeg's default. So the schedule is pulled earlier by measured slack:
     - **Slack.** For each access unit, its slack is its mapped DTS minus the release time of its last chunk. A windowed minimum of the slack is kept, as `ClockMap` keeps its minimum gap.
     - **Schedule.** Each access unit is decoded at its mapped DTS minus (minimum slack minus a margin H), and shown at its mapped PTS minus the same amount, plus the decode time.
     - **Bounds.** The pull is never below the margin. It slews as the map does and resets on a discontinuity.
     - **The margin H.** It covers only the residual jitter of the map, 20 ms by default. The reorder and demux delays are already inside PTS minus DTS and DTS minus PCR, so they are not counted again.
   - **Queues.** Encoded video is held before decoding, in DTS order, in a new queue in `srt/`; it is cheap CPU memory. Decoded pictures wait at most PTS minus DTS, the reorder depth. Sound is held in PTS order. `HoldQueue` is not used for encoded video.
   - **Latency budget.** Stated for the access unit with the least slack, a picture is shown no later than H + decode time + its own PTS minus DTS after the last byte of its access unit is released by TSBPD. Glass-to-glass latency is therefore about the sender's encode time, plus the SRT latency, plus H, decode and the reorder wait. That is about 150 to 200 ms over the SRT latency for x264 defaults at 30 fps, and less without B-frames. It is measured in decision 12.
   - **Resets.**
     - A PTS or PCR discontinuity (a jump over 1 s, or the discontinuity flag) resets only the clock map, the slack and the queues.
     - A reconnect, a new sender, a new handshake or a format change also resets the demuxer and both decoders.

     Every reset is counted.
   - **Sync offset.** A per-source sync offset (±200 ms, ADR-0126) corrects senders whose tracks disagree.
   - **Tests.** Deterministic tests on `TestClock`:
     - a CBR fixture shaped by the sender's buffer (large IDR frames) has no late frames;
     - a fixture with a 0.7 s mux delay plays out within the margin plus decode time of complete arrival;
     - B-frames come out in display order;
     - audio and video stay within one audio block of each other;
     - the 32-bit SRT timestamp is crossed once.
9. **Connection life.**
   - **Caller.** It connects when the source becomes Active. After a loss it reconnects with ADR-0024's back-off (0.5 s doubling to 30 s, forgiven after 10 s connected) for as long as the source stays Active.
   - **Listener.** It binds when Active and serves one caller at a time; a second caller is rejected with code 1407 (conflict). After a loss it goes back to listening.
   - **Listener without a passphrase.** Its status line always says that anyone who can reach this port can send a picture.
   - **Which rejections are retried.**
     - **Authentication rejections stop reconnecting** until a setting changes: `REJ_BADSECRET`, `REJ_UNSECURE`, 1401 and 1403, and a refused stream id.
     - **Transient rejections follow the back-off:** backlog, overloaded (1402) and conflict (1407).
   - **What the user sees.** A lost connection keeps the last picture for 1 s, then shows *Waiting for the sender* with a blank picture and silent sound. It never fails the scene, the recording or the stream.
   - **Status line.** It shows the state, RTT, loss and bitrate.
   - **Reasons:**

     | Reason | Meaning |
     | --- | --- |
     | `srt_waiting` | listening, no caller yet |
     | `srt_unreachable` | caller cannot reach the address |
     | `srt_rejected_passphrase` | wrong or missing passphrase |
     | `srt_rejected_stream_id` | stream id refused |
     | `srt_busy` | the listener already has a caller (1407) |
     | `srt_port_in_use` | the listener's port is taken |
     | `srt_passphrase_needed` | no saved secret on this computer |
     | `srt_waiting_keyframe` | connected, waiting for the first IDR |
     | `srt_unsupported_content` | names the codec, profile, interlacing, chroma, level, reorder depth or missing IDR |

10. **Control API.** The scope belongs to the method, not the source type: `source.add` and `source.set_settings` are `control` methods. Both are already gated by the token's `network` permission ("Allow actions that cannot be undone"):
    - **`source.add`.** Adding a source by `type_id` alone counts as reaching the network (`Command::reaches_network` in `rbs-api`).
    - **`source.set_settings`.** The host's `check_network` (`rbs-studio-host/src/studio_host/network.rs`) checks it, but through a `match` on the window's source kind in which every known capture kind passes (`Some(_) => false`).

    An SRT entry in that list would pass unchecked, so the check is extended through the type record instead of a new arm:
    - the record gains a "network keys" list, for SRT `mode`, `address`, `port` and the secrets;
    - `check_network` refuses a patch that touches a listed key, for a caller without the permission, with `not_permitted` and reason `network`.

    A `control` token without that permission can therefore neither open a listening port nor point RBS at another host.
    - **Write-only secrets.** Secrets are write-only over the API.
    - **Audit.** The audit event's `detail` never carries the address or a secret.
    - **Tests.** Each path has a test.
11. **Shown or not, and zero cost (P13, ADR-0223).**
    - **No keyframe request.** SRT cannot ask the sender for a keyframe. Closing the decoder while the source is hidden would show a stale picture for up to one GOP (2 to 10 s) at the moment of a cut. So the video decoder keeps running while the source is Active. When the source is not shown for 2 s (`PICTURE_REST_AFTER`), the worker releases decoded pictures at once instead of handing them to the node, so nothing is uploaded or composited. The cost is about 1 ms of hardware decode per 1080p frame (backend-ports VideoToolbox figures), measured in decision 12.
    - **Installed:** nothing.
    - **Standby (deactivated source):** no socket, thread, decoder or credential read.
    - **Active:**
      - one I/O thread with one UDP socket;
      - one worker thread, parked until the I/O thread rings its doorbell;
      - the decoders.

      A listener with no caller blocks in `recv` with a 1 s timeout. While connected, the I/O thread wakes for the 10 ms ACK timer.
    - **Render and audio threads.** Nothing there tests whether the source exists, and an inactive source is not in the scheduled graph.
12. **Hot paths (P15).**
    - **New rows** in `hot-paths.md` and CODEOWNERS:
      - the SRT receive loop and decrypt (`rbs-srt` receiver and its I/O thread);
      - the TS demux (`rbs-mpegts`);
      - the SRT worker's drain, reorder and release;
      - `SrtSourceNode::process`.

      The browser sound node row already covers the sound hand-off, since that node is reused unchanged. The Media Foundation stamp lookup (decision 7) is on the decoder's submit and drain path and goes into the same review.
    - **Numbers the owner signs off before merge:**
      - the `send` bench of the sender before and after it takes the shared code;
      - receive and decrypt cost per packet;
      - demux cost per MiB;
      - the CPU of one 1080p60 8 Mbit/s source, shown and not shown, on the Mac and SC-PC;
      - the node's cost per frame, against the guest node's;
      - glass-to-glass latency over the local network at the default setting.
13. **Platforms.** macOS on Apple silicon and Windows x64, where the decoders exist. No Linux (owner rule). On Windows the first listener start shows the firewall prompt for RBS itself, and the help text names it. `platform-parity.md` gets the row.
14. **Plugin seam (ADR-0162).**
    - The type is a registry record with an `rbs-params` schema.
    - The network side is an adapter of a port (`rbs-ingest`), chosen by URL scheme.
    - Decoders come from the codec registries.
    - Secrets go through a host service.

    A later process-tier plugin can add a scheme (RIST, a bonding protocol) as an `rbs-ingest` adapter without touching the source type.

## Consequences

- **What RBS gains.** It can take a live picture from any SRT sender (phone apps, hardware encoders, other studios, relays) over the internet, encrypted and reconnecting. It ships nothing proprietary, and a user who never adds the source pays nothing.
- **What the user must set up.** Listener mode over the internet needs a router port forward; caller mode to a relay does not. The help text says so.
- **Shared code that changes.**
  - The live decoder port's text (decode order) and a new conformance case.
  - The Media Foundation adapter's exact stamp lookup.
  - The SPS parser's reorder field.
  - A `TextHint::Secret` in `rbs-params`.
  - The audio decoder port's format rule.
  - A per-source permission question on the type record.
  - The decode-cap arbiter, generalised through a registry field.
  - `SourceClass`, the window's source list, and a new picture node.
  - The `rbs-transport-srt` crate rename.
- **Risks.**
  - **Interop with libsrt peers.** Known-answer fixtures captured once from libsrt run in the normal suite with no network: PBKDF2 to the key-encrypting key, the RFC 3394 wrap of a known key, the CTR IV for a sequence number, and full encrypted caller and listener handshakes as bytes. Live interop with `ffmpeg` and `srt-live-transmit` stays in ignored tests, run by hand, as `ffmpeg_interop.rs` is today. A device trial covers Larix on a phone and OBS as the sender.
  - **Saved caller addresses.** A loaded scene connects out to its saved caller address, as a saved browser page loads its URL. Scene files carry no provenance. The checks of decision 6 bound what a hostile peer can reach.
- **Follow-up work, in this order:**
  1. **Specs, before code (rule 2):**
     - `docs/specs/srt-source.md`, in the NDI spec's shape;
     - `docs/specs/ingest-port.md`;
     - `backend-ports.md`: decode order, the B-frame case, the exact stamp lookup, the AAC decoders and audio format, and the decode-cap ranking;
     - `params.md`: `TextHint::Secret`;
     - `scene-sources.md`;
     - `output-ports/mux-and-transport-adapters.md`: the crate rename;
     - `control-api`: the `set_settings` network check.
  2. **The crate rename** and the shared packet and handshake code, with the bench.
  3. **The receiver**, crypto, protocol checks, fuzz targets and known-answer tests.
  4. **`rbs-mpegts`.**
  5. **AAC adapters** and the decoder conformance case.
  6. **The worker:** reorder, timing, the source type, secrets in the host, and the window entry.
  7. **Rows** in `platform-parity.md`, `status.md`, `hot-paths.md`, `implementation.toml` and the glossary ("SRT stream"), plus a CHANGELOG line.

  Visible UI (the Add source entry, the schema settings with the password boxes, the status line) is checked by the owner on a device build before merge (rule 16, owner 2026-12-17). Tests run in seconds with an injected clock and no real network timing (rule 14), each where its layer allows:
  - **SRT loopback pairs** with scripted loss, and the crypto known-answer tests, in `rbs-srt`;
  - **worker tests** in `rbs-sources` on a new `rbs-ingest-test` fake ingest that feeds scripted chunks with release times, with lease-holding fake video and audio decoders, as `guest/worker_tests.rs` does;
  - **mux-to-demux round trips** in `rbs-mux-mpegts`'s tests, and checked-in TS fixtures for `rbs-mpegts`.

## Alternatives considered

- **libsrt through FFI.** It is the reference and the most compatible implementation. But it is C++ with a CMake build and an OpenSSL or mbedTLS dependency to bundle, it adds `unsafe` FFI on untrusted input, and RBS already has a working pure-Rust sender. It stays the fallback if interop shows a gap the pure-Rust receiver cannot close; it could replace the adapter behind the same port.
- **srt-tokio (Apache-2.0).** It brings an async runtime into a codebase with none, its maintenance is unclear, and it would be a second packet codec beside our sender.
- **FFmpeg (libavformat with libsrt).** FFmpeg is runtime-loaded on Linux only. Windows and macOS do not ship it (ADR-0007, ADR-0108).
- **A helper process, as for NDI.** There is no vendor runtime to isolate. It would add copies and a supervisor.
- **A shared protocol crate used by two adapters.** It needs a Support crate with a new layering exception for the crypto crates. One adapter implementing both ports needs none.
- **Reordering inside the decoder adapters.** Both adapters' stamp bookkeeping would have to be rewritten. VideoToolbox's output order with temporal processing is not documented. A depth taken from the level could exceed the surface cap. Sorting in the worker keeps the adapters and the guest as they are.
- **Fitting the clock map on PTS.** CBR buffering makes PTS arrival vary by up to a second, so frames would be late after every large frame.
- **Closing the decoder when hidden, as the guest does.** SRT has no keyframe request, so cuts would show stale pictures.
- **Extending the media decode port with URLs.** Its contract is local files with seek and length.
- **Secrets in the scene file.** This is simpler, and it is what OBS's media source URL does. But collections are copied and shared, and stream ids and passphrases are credentials, like the stream key.
- **RIST, HTTP and HLS in the same ADR.** The need check parked or dropped them, and the ingest port leaves room for them.

## Record

- 2026-12-20: [ADR-0276](0276-live-decode-keeps-going-after-a-decode-error.md) supersedes decision 7, "Damaged access units", in part: the SRT source's decoder keeps decoding after a platform decode error instead of gating until the next IDR.

## Owner decisions (2026-12-20)

1. **Secrets.** The stream id and passphrase are kept like the stream key, in the credential store (decision 5).
2. **Category.** A new `network` category is added, and NDI and SRT both go there (decision 4).
3. **Default mode.** `listener`, with the open-port warning of decision 9.
4. **Ratchet.** A small rise of `source-class-arms` for `SourceClass::Srt` is allowed.

## Review

First independent review (independent AI session, 2026-12-20, `/mnt/project-files/srt-input/adr-0275-review.md`): **changes requested**, with 3 blockers, 9 major and 9 minor findings. Resolutions follow. Entries 1, 5 and 11 were later changed by the second round: the depth is capped at 3, the API uses `control` scope plus the `network` permission, and the SRT source has its own picture node.

1. **Reorder.** Reordering moved to the worker, and the adapters keep decode order. The depth is measured from PTS minus DTS and capped at 4. Surfaces are counted, and a B-frame conformance case added (decision 7).
2. **Timing.** The clock map is fitted on PCR against the TSBPD release time. Encoded video is held in DTS order in a new queue, the hold target is derived, and deterministic timing tests are listed (decision 8).
3. **Layers.** One adapter crate, `rbs-srt`, implements both ports, with crypto inside the adapter. `rbs-mpegts` has no dependencies (decision 3).
4. **Sender.** It is not rewritten; only shared code is used, with the bench (decision 3, decision 12).
5. **Security.** SRT protocol checks, cookie, rate limits, peer pinning and fuzz targets added (decision 6). The listener warns when open, the API is `admin` with the network permission (decision 10), and secrets are registered with `rbs_crash` (decision 5).
6. **Stream id.** It is a secret (decision 5).
7. **Secrets.** The host owns the store, the worker gets values by value, the read happens off engine start, and the life cycle and a random `secret_ref` are specified (decision 5).
8. **Output passphrase.** Split out to its own later ADR (decision 1).
9. **Hidden source.** The decoder runs while the source is Active and pictures are released when not shown, because SRT has no keyframe request (decision 11).
10. **Closed lists.** No `SourceKind` variant; the ratchet is asked of the owner; the window list is named (decision 4).
11. **Nodes.** The guest picture node and browser sound node are reused unchanged (decisions 3 and 12).
12. **Interop.** Crypto and handshake known-answer fixtures are in the normal suite (Consequences).

Minor findings (13 to 21) applied:

- the "Amends" line for the port text;
- the ADR-0024 numbers;
- the 32-bit wrap, resets and one drift corrector;
- the AAC details;
- `key_length`, passphrase length, key refresh and port checks;
- out-of-scope content named in reasons;
- decode-session cap and the parked worker;
- the macOS permission rule;
- the need-check evidence in Context.

Second independent review (independent AI session, 2026-12-20, `/mnt/project-files/srt-input/adr-0275-review-2.md`): **changes requested**, with 1 blocker, 5 major and 9 minor findings. Resolutions:

1. **Surface budget.** Encoded data is held before decoding, and pictures are published only when due. The budget is written as a sum against 8, the depth is capped at 3, and a lease test is added (decisions 7 and 8).
2. **Mux delay.** Play-out on measured slack removes the sender's mux delay, a latency budget is set, the double count is removed, and a 0.7 s fixture test is added (decision 8).
3. **Picture node.** The SRT source has its own picture node over `GuestPictures`, with a hot-path row and numbers. The sound node is reused with its own type id (decisions 3 and 12).
4. **Media Foundation stamps.** The exact stamp lookup is decided now. If a platform drops pictures with B-frames, such streams are refused there (decision 7).
5. **Control API.** `control` scope plus the `network` permission, and a host-side check for `set_settings` through a record field (decision 10).
6. **Secrets.** Re-keying on collection duplicate and import, removal only after a scan of collection files, the leak stated, plain markers for the saved state, secret edits not undoable, and the service name (decision 5).
7. **AAC format.** The audio decoder port is amended (header, decision 7).
8. **Tests.** An `rbs-ingest-test` fake, fake decoders, and tests placed where layers allow (Consequences).
9. **Decode cap.** The arbiter is generalised, the ranking stated, and the wire reason id kept (decision 7).
10. **Keyframes and loss.** The IDR requirement, *Waiting for a keyframe*, damaged units fed and counted, and decoders reset only on a new connection or format (decisions 7 and 8).
11. **macOS permission.** It is decided per source, and the code that changes is named (decision 4).
12. **SRT details.** Rejection codes and retry rules, effective latency, listener stream id, the check before PBKDF2, receive buffer size, dual-stack binding and overlapping ports, optional DTS, and interlacing on both adapters (decisions 4, 6, 7 and 9).
13. **Ingest port.** Batched releases, a timed park, where its types come from, and DNS that never blocks stopping (decision 3).
14. **`TextHint::Secret`** instead of a new field kind (decision 5).
15. **Crate rename.** The full list of what it touches, and accepted ADRs keep the old name (decision 3).

Third independent review (independent AI session, 2026-12-20, `/mnt/project-files/srt-input/adr-0275-review-3.md`), narrow, checking the round-2 resolutions: **changes requested**, with 1 blocker, 1 major and 5 minor findings. The other round-2 resolutions held against the code. Resolutions:

1. **Reorder depth.** It is the most decoded pictures that wait at once, from the SPS or the interval overlap, not PTS minus DTS. x264 default fixtures are added (decision 7).
2. **`set_settings`.** It is already gated by `check_network`. That check is extended through the record's network keys, not a new arm (decision 10).
3. **Latency budget.** Stated per access unit, including the reorder wait (decision 8).
4. **Leftover wording.** The Consequences now list the Media Foundation change.
5. **Store service.** Each running copy's own service with an `srt-source/` prefix, injected from `rbs-app` (decision 5).
6. **`TextHint::Secret`.** The `describe.rs` arm and host-side length checks (decision 5).
7. **Round-1 entries.** Marked as changed by round 2.

Accepted 2026-12-20 by the owner, who answered the four open questions as recorded above.
