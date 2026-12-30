# Spec: SRT source

- Status: Draft, 2026-12-20. Written before code (rule 2); the ADR it follows is Accepted.
- Owner crate(s):
  - `rbs-ingest` (port) and `rbs-srt` (adapter, both ports): the network side, [ingest-port.md](ingest-port.md).
  - `rbs-mpegts` (Helper): the demuxer, [mpegts-demux.md](mpegts-demux.md).
  - `rbs-sources` (`srt/`): the worker, settings, registry record and `SrtSourceNode`.
  - `rbs-codec` and its adapters: the live video and audio decoders, [backend-ports.md](backend-ports.md).
  - `rbs-studio-host`: secrets in the credential store, the network check, the per-source permission question. `rbs-record`: the decode-session arbiter.
- Related ADRs: [0275](../adr/0275-srt-input-source.md) (decisions are numbered as there), [0013](../adr/0013-zero-cost-when-unused.md), [0024](../adr/0024-node-restart-with-back-off.md), [0106](../adr/0106-picture-and-sound-on-one-source.md), [0139](../adr/0139-remote-guests-rbs-to-rbs-over-webrtc.md), [0162](../adr/0162-extension-ready-registries-and-plugin-order.md), [0195](../adr/0195-inactive-scenes-and-list-filters.md), [0213](../adr/0213-source-settings-schemas-and-one-source-for-option-lists.md), [0221](../adr/0221-source-type-registry-and-type-ids-in-the-control-api.md), [0223](../adr/0223-the-picture-rests-while-no-window-shows-it.md), [0229](../adr/0229-ndi-source-through-a-runtime-loaded-helper-process.md), [0235](../adr/0235-copy-access-tokens-from-the-credential-store.md)
- Related specs: [guest-source.md](guest-source.md) (picture hand-off, sound feed, decode cap), [ndi-source.md](ndi-source.md), [scene-sources.md](scene-sources.md), [params.md](params.md), [control-api/clients.md](control-api/clients.md) (the network check)

## Purpose

Receive a live picture and sound from any SRT sender (phone apps, hardware encoders, other studios, relays) as one source, `org.rbs.source.srt`, in the studio process, in pure safe Rust, encrypted when a passphrase is set, and reconnecting by itself. Phase 1 content is the first program of an MPEG-TS stream with H.264 and AAC (decision 1).

## Scope

In scope: the type and its record, settings and secrets, the worker pipeline (ingest, demux, decode, reorder, play-out), timing, connection life, reasons, the network check, shown and hidden, zero cost, hot paths and tests.

Out of scope (decision 1, each a later decision): HEVC, interlaced video, High 10, 4:2:2, other audio codecs, more than 2 audio channels, more than one program, captions, KLV, SCTE-35, rendezvous mode, SRTLA, FEC, AES-GCM, SRT output encryption and listener, RIST, HTTP and HLS. Out-of-scope content is refused with a reason that names it.

## Type and record (decision 4)

- **Type id** `org.rbs.source.srt` (`rbs_sources::types::SRT_SOURCE`), addressed by `type_id` (protocol 1.137). No `rbs_api::SourceKind` variant and no wire short name; no protocol bump for the type itself.
- **Record.** `SourceClass::Srt` (crate-private, only to run the type; arms routed through record fields wherever a field answers; the `source-class-arms` rise approved by the owner on 2026-12-20 is recorded with `check-code --except` and its exact count is stated in the PR). The window's `studio_host::SourceKind` gains its entry in the same change.
  - `port: SourcePort::Network` (doc line: "uses the network; on macOS, local addresses need the Local Network permission"); no targets.
  - `category: "network"`, a new category id in `SOURCE_CATEGORIES` (before `other`); NDI moves there too (owner, 2026-12-20).
  - Every Add source menu (the + popup, the Sources and preview right-click menus, the menu bar and the RBS menu) shows the `network` kinds, NDI and SRT, in one "Network" submenu with the globe icon, from `CommandState::choice_group` (owner, 2026-12-20; `ui-design-system/commands-and-menus.md`). SRT has no kind code, so the source row's `srt` flag gives it the Source tab that holds its card; the tab's own status line and Refresh list give way to the card's.
  - `tracks: Tracks::BOTH`, `still: Stillness::Never`, `activity: CAPTURE_ACTIVITY`.
  - `live_keys`: `sound` only. Every other key restarts the session.
  - **Network keys** (new record field, decision 10): `mode`, `address`, `port`, `stream_id`, `passphrase` (and their markers). The host's `check_network` reads this list.
  - **Per-source permission question** (new record field, decision 4): replaces `PermissionKind::of_type` for this type. Local Network is needed by a listener, and by a caller whose resolved address is loopback, link-local or private; a caller to a public address never prompts and never shows as blocked. `PermissionKind::of_type`, `prompt_first` (`studio_host/pickers.rs`) and the "needs permission" rows (`studio_host/rows.rs`, `rbs-app` `studio_ui/helpers.rs`) ask the record's question with the source's settings instead of the type.
  - **Decode sessions** (new record field, decision 7): the type counts toward the decode-session cap.
- **Nodes.** Picture: `SrtSourceNode` (render partition, one video pin, its own type id), reading `GuestPictures` and importing native pictures as the guest node does; the guest node cannot be reused (its constructor builds `GuestControl` around a `PeerReceiver`, ADR-0162 decision 8). Sound: `BrowserSoundNode::with_type("org.rbs.source.srt.sound")` fed through `BrowserSoundFeed::master_stamped`, unchanged.
- **Identity keys:** `mode`, `address`, `port`. **Option keys** (ADR-0133): `latency`, `key_length`, `sound`. Secrets and their markers are never pasted or reset by Paste attributes or Reset source; Duplicate re-keys them (below).

## Settings (`rbs-params` document schema, ADR-0213)

| Key | Kind | Range and default | Notes |
| --- | --- | --- | --- |
| `mode` | choice | `caller` \| `listener`, default `listener` | owner 2026-12-20 |
| `address` | text, single line, at most 253 | caller: host name or IP, required; listener: local IP to bind, empty (default) binds every interface, IPv6 and IPv4 together where the OS allows | a listener refuses a host name (`invalid_params`) |
| `port` | int | 1 to 65535, default 9000 | |
| `stream_id` | text, `TextHint::Secret`, at most 512 | optional, write-only | host checks at most 512 bytes |
| `passphrase` | text, `TextHint::Secret`, at most 79 | optional, write-only | host checks 10 to 79 bytes (the port counts bytes as libsrt does; equal to characters for ASCII) |
| `key_length` | choice | `128` \| `192` \| `256`, default `128` | shown only when `mode` is `caller` (`shown_when`); a listener takes the caller's length |
| `latency` | int, ms | 20 to 8000, default 200 | |
| `sound` | toggle | default on | live |
| `has_stream_id`, `has_passphrase` | toggle markers | written by the host only | the "saved" state; a client cannot set them |
| `secret_ref` | text, 32 hex digits | written by the host only | a random 128-bit handle, not secret |

- **Secret values are never stored in the settings.** `source.set_settings` with `stream_id` or `passphrase` hands the value to the host, which writes it to the credential store and stores only the marker; `null` or `""` removes the entry and clears the marker. `source.get_settings`, `source.list` and every other answer show only the markers (decision 5).
- **Pasting a URL.** A pasted `srt://host:port?mode=caller|listener&latency=<ms>&streamid=<id>&passphrase=<p>&pbkeylen=<16|24|32>` fills the fields (the window's Paste action and `source.add`'s settings both accept it as `url`, which is parsed and dropped); the URL is never stored. Unknown query keys are ignored; an invalid value is refused as for the field.
- **Listener ports.** Saving a second listener in a collection whose bind address overlaps an existing listener's on the same port is refused, naming the first source (`0.0.0.0:9000` overlaps `127.0.0.1:9000`, `""` overlaps every address). A port held by another app or collection gives `srt_port_in_use` at start.
- **Stream id on a listener** must match the caller's exactly; none accepts any caller.

## Secrets (decision 5)

- **Store.** Only the studio host touches the credential store (`KeyStore`, `rbs-studio-host`, ADR-0235), under the running copy's own service name (ADR-0230 `for_copy`), injected from `rbs-app` (`system_for`) as the stream key's store is. Accounts: `srt-source/<secret_ref>/passphrase` and `srt-source/<secret_ref>/stream-id`.
- **The worker's copy.** When the source becomes Active the host reads both values on a background thread (a read may show an OS prompt), registers them with `rbs_crash::add_secret`, and passes them by value in `IngestConfig`. Engine start never waits for the store; until the read returns the source shows *Connecting*. A marker set but a refused or empty read gives `srt_passphrase_needed`.
- **Life cycle.** Duplicating or pasting a source, and duplicating or importing a collection, copy the entries under a new `secret_ref` (a refused read gives a copy without secrets and `srt_passphrase_needed`). An entry is removed only when a removed source's collection is saved without it and a cold-thread scan of the user's collections folder finds no other collection file naming its `secret_ref`; deleting a collection removes the entries no other file names. Known leak, accepted: a collection file copied by hand outside that folder, or a crash before the save, can leave an entry behind (`KeyStore` cannot list). Secret edits are not undoable: undo restores markers and settings, never an old value, and the window says so. Accepted for the same reason: deleting a source, letting the collection autosave, then undoing the delete brings the source back with its markers but without its entries (the scan after the save removed them), so it shows `srt_passphrase_needed` until the secrets are entered again. Known limit: Duplicate and Paste read and write the store on the control thread (one read and one write per saved secret; on macOS a read can show the keychain prompt while the window waits); a background copy would race the copy's own start, which reads the new entries. A collection moved to another computer has no entries: `srt_passphrase_needed`.
- **Window.** A password box with a *Saved* state from the marker and a reveal action that reads the store only when pressed.

## Worker pipeline (decisions 3, 7, 8)

One worker thread per Active source (`rbs-sources/src/srt/worker.rs`), parked on its doorbell (`Wake` of the ingest session) until its next due time, and with no timer at all while nothing is due (an idle listener, a caller between the session's state changes); a connected worker reads the port's counters about once a second for the status line. It sees only the `rbs-ingest` and `rbs-codec` ports and `rbs-mpegts`; the composition roots inject the adapters.

1. **Take** every published `IngestItem` (`take` into one reused `Vec`). A `State` updates the status; `Connected` resets the demuxer, both decoders, the clock map, the slack and every queue. A `Chunk` goes to the demuxer with its `release` time; `after_gap` marks the access unit in progress as damaged.
2. **Demux** (`rbs-mpegts`): the first program's first H.264 and first AAC (ADTS) elementary streams; PTS and DTS in 90 kHz (unwrapped at 2^33 by the demuxer; no DTS means DTS = PTS), PCR in 27 MHz, access units at most 8 MiB, continuity errors counted (a video gap is a loss). Any other stream type of the program is ignored and counted once; a first program with no H.264 video, or video of another codec, is `srt_unsupported_content` naming it.
3. **Validate.** Every SPS through `rbs_codec::h264` and the allow list before a decoder sees it: progressive, 8-bit 4:2:0, profiles and levels as the allow list (High 10, 4:2:2 and level 5.2 or higher refused), at most 3840×2160 (the decoder's `max_size` is the second check). ADTS headers validated: AAC LC or HE-AAC, 1 or 2 channels. A refused stream is `srt_unsupported_content` naming the codec, profile, interlacing, chroma, level, reorder depth or channel count.
4. **Clock map** (one `ClockMap` per source, `timeline/`): fitted on pairs (PCR, release time of the chunk that carried it). PTS and DTS are never fit inputs. Map times: `mapped(t) = map(t)` from 90 kHz stream time to the master clock.
5. **Slack and pull.** For each access unit, `slack = mapped(DTS) - release of its last chunk`; a windowed minimum `S` is kept (as `ClockMap` keeps its minimum gap). The pull is `max(S - H, 0)`: each access unit is decoded at `mapped(DTS) - pull` and shown at `mapped(PTS) - pull + decode time`. So the access unit with the least slack is still decoded `H` after its last chunk is released (the margin is never pulled away), and the sender's mux delay (DTS - PCR, 0.7 s in RBS's own muxer and FFmpeg's default) is not added to every frame. The pull slews as the map slews and resets on a discontinuity. `H` = 20 ms: the residual jitter of the map only (reorder and demux delays are already inside PTS - DTS and DTS - PCR, so they are not counted again).
6. **Encoded video queue** (new, in `srt/`, DTS order, CPU memory): access units wait here until their decode time. `HoldQueue` is not used for encoded video. Bounded by the latency plus 2 s of stream time and 64 MiB; overflow drops to the next IDR and counts.
7. **Decode** at the decode time: `VideoDecoder::submit` then `drain`. Decoders start only at an IDR (backend-ports invariant 3); until the first IDR the status is *Waiting for a keyframe* (`srt_waiting_keyframe`). A damaged access unit is still submitted and counted (as OBS and vMix). The decoder is created with `AfterDecodeError::KeepDecoding` (ADR-0276): a platform decode error on a packet is counted in `decode_errors` and the next packets are decoded with the references the platform still holds, so the picture smears until the next IDR instead of freezing. An error on an IDR, or 30 in a row, still gates. Known limit, accepted (owner, 2026-12-21): macOS VideoToolbox does not conceal; it refuses every frame that refers to a damaged one until the next IDR, so a lossy stream on a Mac drops to a few pictures a second between IDRs instead of smearing (measured on an M4 Pro: one damaged unit a second with a 250-frame GOP gave 120-150 of 1800 pictures a minute; a clean stream 1800 with no error). The picture never freezes and recovers at each IDR. Senders should use a keyframe interval of 1-2 s, and an SRT latency high enough for retransmission, so that loss is repaired before the decoder sees it. A stream with intra refresh and no IDR within 10 s of connecting is refused (`srt_unsupported_content`, "no keyframe"). An IDR that arrives counts even when nothing decodes it (the decode cap closed the decoder, or a decoder session failed to open), so such a source is never refused for want of a keyframe.
8. **Reorder.** Decoded pictures come out in decode order (backend-ports, live video decode invariant 4); the worker sorts them by PTS in a queue of at most `depth` pictures and releases a picture when it is the lowest PTS and `depth` later pictures have been decoded, or when its show time is due. **Depth** is the most decoded pictures that ever wait at once: from the SPS VUI `max_num_reorder_frames` when present (the `rbs_codec::h264` parser gains that field), otherwise measured over the first GOP as the largest overlap of the pictures' (DTS, PTS) intervals (a muxer's constant DTS shift does not count). Depth above 3 is `srt_unsupported_content` ("reorder depth"). While `depth + 1` decoded pictures wait, the next access unit stays in the encoded queue until the lowest is shown: a sender whose DTS runs further ahead of PTS than its depth needs (a larger muxer shift) then holds CPU bytes, not decoder surfaces. That is never late: a picture stamped before the lowest would follow `depth + 1` pictures in decode order and precede them in presentation order, which a stream of this depth never has.
9. **Publish** each picture to `GuestPictures` only when its show time is due, so at most one waits. **Surface budget** against the port's cap of 8 (`DECODER_SURFACES`): decoder output 1 + reorder `depth` (≤ 3) + waiting in `GuestPictures` 1 + shown 1 + GPU work in flight 2 = 8 at depth 3. The worker holds at most `depth + 1` decoded pictures (the decoder output and the reorder depth) because it does not decode past that (step 8).
10. **Sound.** ADTS frames (often several per PES) each stamped `PTS + n × 1024` samples at the coded rate, decoded by the AAC adapter (`format()` final only after the first successful decode; implicit SBR may double the rate; a rate or channel change mid-stream recreates the decoder), held in PTS order and fed to the sound node through `BrowserSoundFeed::master_stamped` at `mapped(PTS) - pull + decode time + sync offset`: the show time of a picture of the same stream time (step 5), so picture and sound leave together. A lost frame is concealed (fade to silence, multiples of 1024 samples). The per-source sync offset is ±200 ms (ADR-0126).

**Latency budget** (decision 8): for the access unit with the least slack, a picture is shown no later than `H + decode time + its own PTS - DTS` after the last byte of its access unit is released by TSBPD. Glass to glass: the sender's encode time + SRT latency + H + decode + reorder wait, about 150 to 200 ms over the SRT latency for x264 defaults at 30 fps, less without B-frames; measured before merge.

## Resets (decision 8)

| Event | Resets | Counted as |
| --- | --- | --- |
| PTS or PCR jump over 1 s, or the TS discontinuity flag | clock map, slack, queues | `discontinuities` |
| `Connected` (reconnect, new sender, new handshake) | demuxer, both decoders, clock map, slack, queues | `connections` |
| PMT change, SPS change the decoder cannot follow (`FormatChanged`), AAC rate or channel change | the affected decoder (and demuxer for a PMT change), clock map, slack, queues | `format_changes` |

## Connection life (decision 9)

- **Caller** connects when the source becomes Active and reconnects after a loss or a transient refusal with ADR-0024's back-off (the port's `Backoff`) while it stays Active. A host name with several addresses is resolved for every attempt, and an attempt calls the first address that has not failed since they last all did; the address of a connection that was lost is called again first. Final refusals (`srt_rejected_passphrase`, `srt_rejected_stream_id`) stop reconnecting until a setting changes.
- **Listener** binds when Active, serves one caller at a time, rejects a second with 1407, and goes back to listening after a loss. Without a passphrase its status line always says that anyone who can reach this port can send a picture. On Windows the first listener start shows the firewall prompt for RBS; the help text names it.
- **What the user sees.** A lost connection keeps the last picture for 1 s, then shows *Waiting for the sender* with a blank picture and silent sound. It never fails the scene, a recording or a stream.
- **Status line:** state, RTT, loss, bit rate, effective latency (from `IngestStats`, read about once a second).

**Reasons** (stable wire ids, carried in `srt.reason` on `source.list` rows from protocol 1.172, see [control-api/sources.md](control-api/sources.md#protocol-1172-srt-status-on-source-rows-adr-0275-decisions-9-and-10); the port's reasons map as in [ingest-port.md](ingest-port.md#errors-and-refusal-reasons)):

| Reason | Meaning |
| --- | --- |
| `srt_waiting` | listening, no caller yet (or the caller left) |
| `srt_unreachable` | a caller cannot reach the address, or the peer rejected it for another protocol reason |
| `srt_rejected_passphrase` | wrong or missing passphrase |
| `srt_rejected_stream_id` | stream id refused |
| `srt_busy` | the listener already has a caller (1407), or the peer is overloaded |
| `srt_port_in_use` | the listener's port is taken |
| `srt_passphrase_needed` | a secret is marked saved but there is none on this computer |
| `srt_waiting_keyframe` | connected, waiting for the first IDR |
| `srt_unsupported_content` | names the codec, profile, interlacing, chroma, level, reorder depth, channel count or missing IDR |

The decode-session cap keeps the guest's wire reason `guest_decode_cap` (below).

## Decode sessions (decision 7)

An SRT source counts toward the decode-session cap. The arbiter (`rbs-record/src/studio/guest.rs`) is generalised through the record's decode-sessions field (no `match` on types). Ranking: on air first; then shown guests and shown SRT sources (source id order, a holder keeps its decoder until a higher rank needs it); then hidden SRT sources. A capped hidden SRT source closes its decoder and waits for a keyframe when shown; a capped shown one shows its last picture with `guest_decode_cap`.

## Control API (decision 10)

- `source.add` by `type_id` `org.rbs.source.srt` counts as reaching the network (`Command::reaches_network`).
- `source.set_settings` of a key in the record's network keys, for a caller without the `network` permission, is refused by `check_network` (`rbs-studio-host/src/studio_host/network.rs`) with `not_permitted` and reason `network`, through the record field (no new arm in the `match` on the window's source kind). See [control-api/clients.md](control-api/clients.md).
- Secrets are write-only over the API. The audit event's `detail` never carries the address or a secret. Each path has a test.
- **Status** (protocol 1.172): `source.list` rows of an Active SRT source carry `srt {state, reason?, detail?, rtt_ms?, loss_permille?, bit_rate?, latency_ms?, open_listener?}`, the status line's values and the reasons above (and `guest_decode_cap`). The row's `status` stays `running`. Like NDI's `ndi`, `source.changed` rows do not carry it (the counters change every second). Never an address, port, stream id or secret.

## Shown or not, and zero cost (decision 11, P13)

- **Installed:** nothing (a registry record and a schema).
- **Standby** (deactivated source): no socket, thread, decoder or credential read.
- **Active:** one ingest I/O thread with one UDP socket, one worker thread parked until rung, the decoders. An idle listener's I/O thread blocks in `recv` with a 1 s timeout; a connected one wakes for the 10 ms ACK timer.
- **Not shown.** The video decoder keeps running while the source is Active, because SRT cannot ask for a keyframe and closing it would show a stale picture for up to a GOP at a cut. After 2 s not shown (`PICTURE_REST_AFTER`, ADR-0223) the worker releases decoded pictures at once instead of publishing them, so nothing is uploaded or composited. Sound keeps running (capture activity). Cost: about 1 ms of hardware decode per 1080p frame, measured before merge.
- Nothing on the render or audio thread tests whether the source exists; an inactive source is not in the scheduled graph.

## Logging (rule 20)

Source id and reason only, at the levels the diagnostics log spec gives for `Area::Source`; counts (loss, drops, damaged units, resets) summarised once a minute on a cold thread. Never an address, port, stream id or passphrase; never a log call on the worker's drain, reorder or release path.

## Hot paths (decision 12)

New rows in `hot-paths.md` and CODEOWNERS: the SRT receive loop and decrypt (`rbs-srt` receiver and its I/O thread), the TS demux (`rbs-mpegts`), the worker's drain, reorder and release (`rbs-sources/src/srt/`), and `SrtSourceNode::process`. The browser sound node row covers the sound hand-off. The Media Foundation exact stamp lookup is in the same review. Numbers the owner signs off before merge: the sender's `send` bench before and after it takes the shared code; receive and decrypt cost per packet; demux cost per MiB; CPU of one 1080p60 8 Mbit/s source shown and not shown on the Mac and SC-PC; the node's cost per frame against the guest node's; glass-to-glass latency on the local network at the default setting.

## Platforms (decision 13)

macOS on Apple silicon and Windows x64, where the decoders exist; no Linux. `platform-parity.md` gets the row.

## Tests

Deterministic, on `TestClock`, no real network timing (ADR-0032):

- **Worker** (`rbs-sources/src/srt/worker_tests.rs`), on `rbs-ingest-test`'s `FakeIngest` with scripted chunks and release times, and lease-holding fake video and audio decoders (as `guest/worker_tests.rs`):
  - a CBR fixture shaped by the sender's buffer (large IDR frames) has no late frames;
  - a fixture with a 0.7 s mux delay plays out within `H` plus decode time of complete arrival;
  - B-frames come out in display order (x264 defaults, `bframes=3`, with and without b-pyramid, depth measured and from the VUI);
  - `dropped_no_surface == 0` at depth 3 with decoders holding leases as the studio does; depth 4 is refused;
  - audio and video stay within one audio block of each other;
  - the 32-bit SRT timestamp is crossed once (in `rbs-srt`) and the 2^33 PTS wrap once (in `rbs-mpegts`);
  - a one-hour 200 ppm drift simulation: TSBPD and the clock map do not fight;
  - resets: discontinuity, reconnect, format change, each counted;
  - states and reasons: every row of the reasons table from scripted states; *Waiting for the sender* after 1 s of loss;
  - not shown for 2 s releases pictures without publishing; the decoder keeps running; sound continues.
  - every decoder the worker makes is created with `AfterDecodeError::KeepDecoding` (ADR-0276; checked in the harness's decoder factory).
- **Settings and host:** schema ranges; URL paste fills fields and is not stored; overlapping listener ports refused; secrets go to the store and only markers to settings and answers; re-keying on duplicate, paste and collection import; removal after the scan; `srt_passphrase_needed` with an empty store; secret edits not in undo.
- **Control API:** `source.add` by type id and `set_settings` of each network key refused without the permission; secrets write-only; audit detail without address or secret.
- **Record:** the category, the per-source permission question (listener, private caller, public caller), the decode-cap ranking with SRT sources.

## Implementation status

The port (`rbs-ingest`) and its fake (`rbs-ingest-test`) exist; see [ingest-port.md](ingest-port.md).

`rbs-sources` (2026-12-20, ADR-0275 package B1):

- **Record and settings.** `SRT_SOURCE`, `SourceClass::Srt`, category `network` (NDI moved there), the record fields `network_keys`, `secret_keys` and `decode_sessions`, `SourceType::permission_for`, `secret_marker`, the schema (`srt/settings.rs`; `has_stream_id`, `has_passphrase` and `secret_ref` are stored outside the schema and checked by its rules), `parse_srt_url`, `listeners_overlap` and `listen_endpoint`.
- **Permission question, as built.** A listener asks; a caller asks when its address is an IP literal that is loopback, link-local, private, shared (100.64/10) or unspecified. A host name is not resolved on the control thread: `localhost`, a `.local` name or a single label (a LAN name) asks, every other name is taken as public (a public name resolving to a private address is rare; macOS then asks at the first connection).
- **Worker** (`srt/worker.rs`, `timing.rs`, `reorder.rs`): as the pipeline above. Before the clock map has its first fit (a whole second of PCRs) the smallest `release - PCR` gap seen so far maps stream time, so the first picture does not wait a second. The pull grows by at most 5 ms per second and shrinks at once. The decode time allowed between decode and show is 10 ms. The reorder depth, when measured, is the most pictures that precede one in decode order and follow it in presentation order over the first GOP (or 128 units), which a constant DTS shift does not change; until it is known the worker uses 3. The worker does not decode while `depth + 1` pictures wait (step 8); a picture handed on early (into `GuestPictures`, still shown at its stamp) when more than `depth + 1` wait is a safety net only. Pictures and sound use the same show time, `mapped(PTS) - pull + decode time`. The thread has no timer while nothing is due. Converting a pooled access unit `Vec` to the `Bytes` an `EncodedPacket` holds allocates `bytes`' small shared header once per access unit (the payload is not copied; it goes back to the demuxer's pool after decoding); avoiding it would take a copy of every access unit. Sound is decoded and handed to the feed 30 ms before its time; a gap of up to 4 AAC frames is concealed. Sound that is not AAC LC or has more than 2 channels is refused by name while the picture plays on. Back-off (the port's `Backoff`) retries a failed session start; reconnecting is the session's own (ingest-port invariant 6). Counts are written once a minute under `Area::Capture` (the diagnostics log has no `Source` area).
- **Nodes and control.** `SrtSourceNode`, `SRT_SOUND_NODE_TYPE`, `SrtControl` (`start(SrtSecrets)`, `passphrase_needed`, `stop`, `set_shown`, `set_capped`, `apply_live`, `status`), `SourceInstance::Srt`, `SourceTypes::srt_decoding` (ingest adapters and the AAC decoder; the live video decoders and thread policy are the guest's).
- **Not built here:** secrets in the credential store, `check_network`, the decode-cap arbiter, the window (other packages); the per-source sync offset (applied where the guest's is). The drift simulation runs two minutes at +200 and -200 ppm in the unit suite and one hour as the ignored `slow_an_hour_of_200_ppm_drift_keeps_pictures_on_time`; the surface count is checked in the display-order test (at most the depth plus two surfaces held) and through the real `GuestPictures` with a 60 Hz render tick holding the shown picture and two GPU leases, at depth 3 with the muxer's DTS lag equal to the depth and twice it: at most 8 surfaces, no picture dropped unshown (`depth_three_stays_within_the_decoder_surfaces_through_the_studio_hand_off`).

`rbs-studio-host`, `rbs-record`, `rbs-platform` (2026-12-20, ADR-0275 package B2a):

- **Secrets.** `studio_host/srt_secrets.rs` and `srt_host.rs`: the stream key's `KeyStore` (no new injection), accounts `srt-source/<secret_ref>/passphrase|stream-id`. `source.set_settings` takes `stream_id`, `passphrase` and `url` out of the patch (the type's rules check the lengths first), writes the store and keeps only the markers; markers and `secret_ref` a client sends are ignored, not refused, so a client can send back what `source.get_settings` gave. A refused store write refuses the edit (`failed`). A secret edit whose markers do not change still restarts the running worker with the new value. `source.add` takes `type_id: "org.rbs.source.srt"` with an optional `url` (parsed and dropped) or nothing (the defaults). Duplicate source and Duplicate scene with new sources re-key; a copied, imported or sample collection re-keys on the writer thread (the host hands its collection saver the store, `CollectionSaver::set_srt_key_store`). After a save, the handles that left the collection are removed on the writer thread when no saved collection file names them (nothing is removed while any file cannot be read). Deleting a collection removes the entries of its handles that no other saved collection names. The window's reveal reads the store through `srt_secrets::reveal` on its own thread.
- **Start.** After each apply the host starts every new SRT instance (or one whose secrets changed) on a thread of its own that reads the marked secrets, registers them with `rbs_crash::add_secret` and calls `SrtControl::start_with`; a marked secret the store lacks or refuses calls `passphrase_needed_with`. A source that left meanwhile starts nothing. The host draws a `StartTicket` (`SrtControl::start_ticket`) on the control thread before the read; a start or `passphrase_needed_with` whose ticket is older than the newest drawn (or than a `stop`) does nothing, so a slower read of older secrets that finishes last never wins. Stopping the old worker, making the session and storing the new worker happen under one lock, so two starts never leave two workers or two sessions on one port. A value saved through `source.set_settings` or shown by the reveal action is registered with `rbs_crash::add_secret` too; a replaced or removed value is not unregistered (that would take a store read on the control thread), and the redaction list drops its oldest entries by itself.
- **Listener ports.** An overlap is refused with `conflict` when a listener's mode, address or port changes, and at `source.add`. The text does not name the first source yet (it needs a new catalogue sentence in `rbs-ui`).
- **Network check and permission.** `check_network` reads `network_keys` from the record (and counts a pasted `url` of such a type); `prompt_first`, the permission-answered reopen and the needs-permission rows ask `SourceType::permission_for` (with the source's settings; a new source's empty settings for `prompt_first`).
- **Decode sessions.** `rbs-record` `studio/guest.rs`: one arbiter over every instance whose record has `decode_sessions` (a `DecodeSession` trait implemented by the guest and SRT controls, no type match); ranks on air, shown, then hidden sources that decode while hidden (SRT); a holder keeps its decoder. A shown capped SRT source's health reason is `guest_decode_cap`; otherwise the worker's reason. The live `sound` key applies in place.
- **Adapters.** `rbs-platform` registers `rbs_srt::SrtIngestFactory` through `SrtDecoding::add_ingest` (its probe opens nothing) and the AAC decoder on macOS (AudioToolbox) and Windows (Media Foundation); none on Linux, so the type is not installed there.
- **Control API status** (protocol 1.172, after the Mac device test found only `running` on the rows of a waiting listener and a refused passphrase): `rbs_record::Studio::srt_status` (the worker's status, with `guest_decode_cap` while shown and capped; the health reason reads it too) and `api_convert::api_srt` fill `SourceInfo::srt` in `source.list` answers. A stopped worker keeps its last status, so a source that went to Standby with a reason still shows it until its next start.
- **Window.** `studio_host::SourceKind::Srt` (not in `ALL`; listed after Text when installed), `SourceRow::srt` (settings with markers and the running control for the status line).
