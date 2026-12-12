# Guest source

- Status: Accepted (2026-11-28) after three independent reviews (below) and the owner's approval. The port's receiving half, the adapter's receive changes and the worker logic are on the branch `claude/project-thread-hdoagp`, not yet on `main`: the adapter part touches a hot path and waits for the owner's sign-off with numbers (rule 12). The node, the studio wiring, the platform decoders' registration and the host side (protocol 1.117) are on that branch too (see Implementation status).
- Decisions: [ADR-0139](../adr/0139-remote-guests-rbs-to-rbs-over-webrtc.md) decisions 1, 2, 6, 11, 12 and 14 (phase 1c).
- Owner crates:
  - `rbs-peer` (port): the receiving half, `PeerReceiver`.
  - `rbs-sources` (`guest/`): the worker logic, which covers the rate limit, the time checks, the clock map, the jitter buffer and the gate.
  - `rbs-studio-host`: the guest pairing and the `guest.source.*` methods.
  - `rbs-peer-str0m` (adapter).
- Related specs:
  - [peer-port.md](peer-port.md): pairing and the media path.
  - [backend-ports.md](backend-ports.md): `VideoDecoder` and `AudioDecoder`.
  - [scene-sources.md](scene-sources.md) and [control-api.md](control-api.md).

## What it is

`org.rbs.source.guest` is a picture-and-sound source (ADR-0106). Its picture and sound come from another RBS's guest share, over one pairing. It is capture class (ADR-0107): it stays warm while placed and not deactivated, and its sound runs even while it is hidden. A hidden placement is not heard.

**Lifecycle (P13).**

| State | Holds |
| --- | --- |
| Installed | Nothing: no socket, thread, decoder or STUN query. |
| Standby | Unpaired. The source is in the collection but has no pairing: after a load, after undo of a removal, or after its pairing ended. It shows *Unavailable* ("Pair again") and draws nothing: when a pairing ends the host blanks the picture (`GuestControl::blank`, taken once by the node as `Due::Blank`), so the guest's last picture does not stay frozen (owner's test, 2026-11-28). No thread, socket, decoder or aligner. |
| Pairing | The answering session (a socket and its keep-alives), from `guest.source.add` or `guest.source.pair` until connected. No worker yet. |
| Active | Connected: the worker, a decoder while it is shown, the Opus decoder, the aligner. |

A pairing is never saved. Undo never brings back an old pairing, only a Standby source.

**Registration (rule 19).** The type is registered through the existing closed lists: a new variant `SourceClass::Guest`, which takes the capture activity traits (ADR-0107), and a new variant `Guest` added to `rbs_api::SourceKind`. (Fixed 2026-11-28 in the node's change: this line said `SourceClass::Capture`, whose variants carry a capture port `TargetKind`; a guest has no capture adapter. The behaviour is unchanged.) The type is installed only when the composition root registers a live video decoder and an Opus decoder (`SourceTypes::guest_decoding`); a build without them, such as Linux today, has no guest type. There is no new `match` on type ids in the engine or the host. Its source descriptor sets a new flag, `carries_peer_program`. The descriptor belongs to `scene-sources.md`, which gains the flag in the node's change. The share's return-feed check reads that flag instead of the type id (control-api.md 1.116, open point). Saved settings, as an `rbs-params` schema:

- `name`
- `jitter_ms`: 40 to 1000, a fixed target. Absent (the default since ADR-0243): the automatic target (decision 3, step 7). A reset of the options keeps it absent.
- `check_phrase`: default on
- `local_only`: default off

`scene-sources.md` gains the entry in the same change.

## The receiving half in the port

The guest source reaches the pairing only through the port, so a plugin adapter can serve it.

```rust
#[non_exhaustive] pub enum FrameTrack { Video, Audio }   // H.264 access unit (Annex B) | one Opus packet

#[non_exhaustive] pub struct ReceivedFrame {
    pub track: FrameTrack,
    pub data: Arc<[u8]>,
    pub rtp_time: u64,              // the track's clock, extended past wrap
    pub capture_nanos: Option<u64>, // the sender's master time (abs-capture-time)
    pub keyframe: bool,
    pub contiguous: bool,           // false after a loss
}
impl ReceivedFrame { pub fn new(track, data, rtp_time, capture_nanos, keyframe, contiguous) -> Self }

pub trait PeerReceiver: Send {
    fn poll(&mut self) -> Option<ReceivedFrame>; // never blocks
    fn request_keyframe(&self);                  // a PLI
    fn confirmed(&self) -> bool;                 // both gates open on this side
    fn ended(&self) -> bool;
    fn dropped(&self) -> Dropped;                // frames and bytes dropped before poll
}
#[non_exhaustive] pub struct Dropped { pub frames: u64, pub bytes: u64 }  // with new()

// On PeerSession, a provided method (additive, a minor change to the port):
fn take_receiver(&mut self) -> Option<Box<dyn PeerReceiver>> { None }
```

- **One receiver per session.** `take_receiver` gives `Some` once on an answering session of an adapter that receives. It gives `None` after that, always on an offering session, and always for an adapter with no receiving half (the default), which cannot serve a guest source. The host takes the receiver and hands it to the worker, so nothing downcasts on the receive path. A conformance case checks this.
- **Evolution.** Later `PeerReceiver` methods are provided methods, so adapters keep compiling.
- **No arrival time in the frame.** The worker stamps each frame's arrival with its own injected clock (`rbs_core` `Clock`, `TestClock` in tests) when it polls the frame.
  - The receive ring adds at most one worker wait to the stamp. The clock map's minimum filter absorbs that, as long as some frames each second are polled while the worker is idle.
  - The worker drains the receiver before each decode call and right after it, so a decode delays stamps by at most one decode time.
  - The P15 note measures the stamp error against the adapter's own arrival time. If it is too large, the port's frame gains an age.
- **The receiver never ends the pairing.** The worker sends a reason (`guest_limits`) to the host on the source's control handle. The host calls `PeerSession::close` and shows the reason in `guest.status`.
- **Depacketizing** (str0m's RTP reassembly and decryption) runs on the adapter's owner thread. The worker handles everything after it: every check of the bytes, the times and the parameter sets, and the decoders.
- **Adapter.** `rbs-peer-str0m`'s `GuestReceiver` implements the trait (`confirmed` is its link state `Live`).
  - Every frame the adapter drops before `poll` in its engine queue or its ring (not its gate, which drops frames before this side is confirmed) is counted with its bytes in `dropped`. The next frame *of the same track* is marked not contiguous, one gap flag per track, and a lost video frame asks for a keyframe.
  - The owner thread publishes the link state before it hands over a turn's frames, so the worker's gate does not drop the first confirmed frames.
  - These changes touch the adapter's hot-path file (`link.rs`, `media.rs`). They need the owner's sign-off with the node (P15).

## The worker

**When it runs.** Each Active guest source has one worker thread, `rbs-guest-<n>`. It starts when the session connects, never while the answer is pending, and it ends at disconnect, at the end of the pairing or at removal. When it ends, its decoders and its aligner are released.

**How it waits.** It waits until the next due release or decode deadline, or 10 ms, whichever comes first. A wake hook on the port, so a new frame wakes it at once, is a later, measured change.

**Each frame, in order:**

1. **Gate.** While `confirmed()` is false, every frame is dropped and counted. This is a second gate behind the adapter's. Until this side's user confirms the phrase (or turned the check off), the source shows *Not verified* and stays out of every mix and picture.
2. **Rate limit.** A token bucket allows 50 Mbit/s with a 2 s burst (12.5 MB). It counts the bytes of each frame, plus the bytes by which `dropped().bytes` grew since the last turn. That way a flood the adapter drops still reaches the limit. A frame over the bucket ends the pairing with `guest_limits`.
3. **Frame kinds.** Only `FrameTrack::Video` (H.264) and `FrameTrack::Audio` (Opus) are taken. Any other track a newer adapter adds is dropped and counted.
4. **Times.** Each track checks its frames against their RTP times (`guest/timing.rs`). The sender derives RTP time from the capture time, so the two must agree within 20 ms and move forward. A frame without a capture time gets one from its RTP time and the last good frame.
   - An outlier is dropped and counted. For video, it also counts as a loss (step 7, `JitterBuffer::mark_lost`).
   - 50 outliers in a row end the pairing with `guest_limits`.
   - **Arrival never makes an outlier.** A frame that arrives late (after a route change or a stall) or early (after a large drop in delay) still feeds the clock map, so the map can follow or resync. A late frame then meets the jitter buffer's late drop; an early one waits in the jitter buffer, whose bounds (2 s, 600 frames, 12.5 MB) limit what a flood of future-stamped frames can hold. Neither counts toward the 50-in-a-row rule.
5. **Parameter sets.** Every SPS and PPS of every access unit is parsed in safe Rust (`rbs_codec::h264`) before any decoder sees it. A refused set ends the pairing with `guest_limits`. The allowed list:
   - Constrained Baseline, Main or High;
   - level at most 5.2;
   - 4:2:0, 8 bit luma and chroma;
   - at most 3840×2160.

   The 60 fps limit is enforced on the measured rate of capture times: more than 132 video frames in any 2 s of sender time (66 a second, 10 % above the limit for timestamp jitter) is a refusal. The VUI frame rate may be missing, so it is not used.

   This needs, in `rbs_codec::h264` and `backend-ports.md`, in the node's change: chroma bit depth in `Sps`; a PPS check (at most 256 bytes, ids in range, a PPS that names a known SPS); and its fuzz target.

   A decoded picture whose size differs from the last valid SPS's cropped size is dropped and counted, and a keyframe is requested.
6. **Clock map** (`guest/clock_map.rs`). It maps the sender's capture time to this side's master clock, one map for picture and sound together. The map is `gap = offset + drift × (sender − at)`, refitted once per second of sender time:
   - **Drift** is a least-squares line through the per-second minimum gaps of the last 60 completed seconds of the current delay level. Minimums more than 10 ms above a first fit are left out. It is bounded to ±500 ppm. A median more than 5 ms from the map in use starts a new level (dated half the median's window back); the drift in use is kept until the new level has 10 seconds.
   - **Offset** is the median of the last 10 seconds' minimums, carried to now along the drift, so one far-off second does not move it.
   - **Slewing.** The map in use moves toward a new fit by at most 1 ms per second. A change above 50 ms is a resync: it is applied at once, counted and logged. So a route change does not jump the release times, and `InputAligner` keeps its own map.
   - **Fast downward jump** (ADR-0243 decision 4, guest only: `ClockMapConfig::GUEST`). When the last 3 per-second minimums are all more than 50 ms below the map in use, the map resyncs to their mean at once, forgets the older minimums and starts a new level, so the next median stays there (one resync, no jump back). Only downward: a gap shrinks only through the sender's clock or a shorter path, while a rising gap may be congestion. NDI keeps the median rule alone.
   - **One correction only.** The aligner sees frames already on the master clock at a steady rate, so it does not correct the drift a second time. Its drift steering only follows its own block cadence.
   - **Validity.** The map is valid after one whole second of sender time. Until then nothing is published.
   - **After a lasting route change**, the level rule keeps the step out of the drift fit. Without it, a 20 ms step tilts a 60 s least-squares line by about 500 ppm and the map by about 5 ms (measured in the test before the rule). With it, the map stays within 3 ms from the end of the slew on, and the drift is right again once the new level has 10 seconds. A test checks both.
   - The map follows offset plus the least network delay. The jitter target sits on top of that.
7. **Jitter buffer** (`guest/jitter.rs`, one per track). A frame waits until `mapped time + target` (the `jitter_ms` setting).
   - **Automatic target** (`guest/auto_target.rs`, ADR-0243 decision 3; when no `jitter_ms` is saved). Every frame's lateness past its mapped time, kept or dropped, is kept as the largest value per second for 10 s. The wanted target is that maximum plus 20 ms, within 60 to 400 ms; it starts at 150 ms. A frame later than the target raises it at once to the wanted value (sound gets one gap, the aligner restarts by its jump rule; video holds its picture longer). It falls at most 0.5 ms a second, and not in a second in which the clock map moved more than 0.5 ms (`ClockMap::last_step_ns`). For 3 s after a clock map resync no lateness is taken. Sound and picture share it, and a change applies to frames pushed from then on (`JitterBuffer::set_target`). Cost: about 6 ns a frame (bench `auto_target_observe_120s_30fps`, release, cloud: 21 µs per 3600 frames).
   - **Sound** leaves in capture order.
   - **Video** leaves in arrival order, which is decode order. A video frame whose capture time does not move forward is refused, since RBS sends no B-frames.
   - **Late frames.** A sound frame more than one target late is dropped. A video frame is dropped only when it is more than 1 s late (`VIDEO_LATE_LIMIT`) or out of order; a later one that comes in order is kept and leaves at once, since a dropped video frame freezes the picture until the next keyframe while a late one costs a short catch-up (owner's device test 2026-12-11: frames held behind a keyframe by the sender's pacer came 150 to 300 ms late and the picture froze).
   - **Video losses.** Any lost video frame makes the track drop frames until the next keyframe and request one, at most once per second. That covers a gap, a late frame, a frame dropped for room and an outlier, so the decoder never misses a reference.
   - **Bounds.** At most 2 s of sender time, 600 frames and 12.5 MB are held. Above that, the oldest frames are dropped (for video, up to the next keyframe held).
8. **Decode.** A video frame goes to the decoder at its release time minus a decode lead: 1.5 times the decode time of the last submit, or, when larger, the lead that late pictures showed is needed (a picture handed on after its stamp raises it to its lead plus its lateness plus 1 ms; each picture on time lowers it by 0.1 ms), at least 5 ms and at most the target and at most two frame intervals (from the capture times of the last two frames, 30 fps until known): the hand-off holds three waiting pictures, so a picture handed on earlier than that pushed the next due one out for room and the node found none due (owner's device test 2026-12-11: a slow first decode raised the lead to the 150 ms target and the Host view froze for 15 s, `not_taken=579`). A decoder that hands a picture out only with a later submit, or a late wake, is covered that way (2026-11-29: the Media Foundation decoder on Windows handed each picture about one frame late). The decoder is `VideoDecoder`, with the studio's adapter and native memory kinds (`DecodeOutput`).
   - **Stamps.** Each decoded picture is stamped with its mapped master time plus the target.
   - **Sound.** A sound frame goes to the Opus `AudioDecoder` at its release.
   - **Concealing.** A missing stretch of sound, measured in RTP time with each packet's length read from its TOC byte, is concealed in 120-sample multiples up to 100 ms. A longer stretch resets the decoder, inserts silence and restarts the aligner's map, and is counted.
9. **Hand-off.**
   - **Pictures.** Pictures go into a three-slot queue that the source's node reads on the render thread. `process` takes the newest picture whose stamp is due, as ADR-0139 says, under ADR-0109 decision 8's rules. A surface goes back to the decoder only after the GPU work that reads it has finished.
   - **Sound** goes through a sound ring to the source's sound node, paced by `InputAligner` at the mapped time.
     - The worker hands each packet on at its release, the master time of its first sample. The feed takes that stamp as it is (`BrowserSoundFeed::master_stamped`): no edge clock, which would clamp a packet to end by the time it is handed on and so play every packet one packet early (20 ms on average, up to 55 ms; owner's test 2026-11-28, fixed the same day).
     - The feed renders the due blocks once per worker turn, after the turn's sound, so at least every 10 ms (`MAX_WAIT`), whatever the packet size. A block is rendered 5 ms after its end (`SOUND_ARRIVAL`, room for the resampler's look-ahead and the stamp smoothing), which leaves 35 ms of the default 50 ms graph latency for the node to take it. Before 2026-11-28 the feed rendered only when a packet came and waited 20 ms more, so in some phases of the packet and block grids a late wake made the node pass a block: a click every few seconds (owner's test).
   - So picture and sound meet at the same master time within one audio block.
   - This hand-off is a hot path (`hot-paths.md`). It needs `hot-path-review`, measurements and the owner's sign-off before merge (P15). Those measurements include each decoder adapter's decode latency.

**Counters.** All drops and refusals are counted per cause. The counts are summarised once a minute in a log line, while any is non-zero. They are never logged per frame. While pictures flow, the line also gives the stages a picture waits in after its release, so a picture that is late against its sound shows where:

- `decoder_held_mean`: the mean number of packets the decoder had taken without a picture out, after each packet's drain (0 for a decoder that outputs each picture at once).
- `late_pictures`, `late_mean_ms`: pictures handed on after their stamp.
- `keyframe_asks`: keyframes this side asked the sender for (shown again, a lost frame, a new decoder); `not_taken`: pictures dropped from a full hand-off before the node took one. Pictures less `shown` less `not_taken` are those a newer due picture passed over in one tick (added 2026-12-11, to tell a slow start or a freeze after showing again from a sender that ignores the requests).
- On the sending side, `guest share output <n>: frames= dropped= packets= transport_drops= late_render_ticks= late_audio_ticks= keyframe_requests= keyframes_forwarded=` once a minute per running share (the last two: the guest's requests and those forwarded to the encoder, at most one a second; added 2026-12-11), and on the receiving side `guest sources live=<n>: late_render_ticks= late_audio_ticks=` once a minute while a guest source is live: Info lines in area `remote`, written on the control thread from counters the output and the workers already keep (`studio_host/guest_share_line.rs`, added 2026-12-11 to tell a stuttering guest picture from a render loop that falls behind).
- `early_pictures`, `early_max_ms`: pictures handed on more than 1 s before their stamp, and the largest such lead so far: the node waits that long before it shows them (added 2026-12-09, a Host view that stayed black for about 15 s).
- `shown`, `shown_age_mean_ms`: pictures the picture node took and how far, on average, the taking tick's time was past their stamp. The node adds this on its taken path only, two relaxed atomic adds (`hot-paths.md`).
- `sound_late_blocks`: sound blocks the sound node dropped as older than its block.

## Shown or not

The binder reports the shown set for `org.rbs.source.guest` too: every canvas's program, preview and bound hold scene. This is ADR-0139 decision 12, an extension of ADR-0107 decision 7. The host writes the set to the source's control handle.

- **Not shown.** Video frames are dropped before the decoder. The decoder is released after 2 s not shown. That hysteresis is added to `backend-ports.md` invariant 10, in the node's change.
- **Shown again.** A keyframe is requested and a new decoder is made. The node shows the last picture until the first new one.
- **Sound** always runs.

## Limits and the decode cap

- **Cap of 4.** At most 4 guests (pairings, [ADR-0208](../adr/0208-fixed-rules-for-guest-sessions.md) rule 7) pair or run at once; several guest sources of one pairing count once. Pairing and Active pairings count, Standby ones do not. The cap is checked when the answer code is made, so a paired guest is never refused later (`conflict`, `data.reason` `guest_cap`).
- **Decode cap.**
  - The ADR-0087 estimate counts actual decode sessions (shown guests), not guest sources.
  - When the estimate or the decoder's declared session capacity allows fewer decoders than the shown guests need, the guests a program or bound hold scene draws decode first, then in source id order. The rest show their last picture with reason `guest_decode_cap`.
  - The cap is evaluated again when the shown set changes and when an output starts or stops.
  - A guest keeps its decoder until a guest of higher rank needs it, so two equal guests never swap.

## Failure and end

- **Disconnected** (`guest_disconnected`, or `ended()`).
  - The source draws nothing from then on (the picture is blanked, not frozen), and its sound fades to silence over one audio block. A version 2 sharer that stops says goodbye on its check channel, so this happens at once rather than after the 30 s consent timeout.
  - It goes to Standby: the worker, the decoders and the aligner are released.
  - It stays *Unavailable* until it is paired again or removed.
- **Decoder fault.** It marks only this source *Unavailable* (P7, ADR-0055). The worker makes a new decoder under ADR-0024's restart back-off, and asks for a keyframe after each new one.
- **Remove.** Removing the source closes the pairing and ends the worker.

## Secrets

- **Codes.** While a pairing is live, the answer code, its ICE username fragment and its ICE password are registered with `rbs_crash::add_secret`, and removed when the pairing ends. The adapter does this, as for shares.
- **The `invite` parameter** of `guest.source.add` and `guest.source.pair`:
  - It is never kept in the undo history, the settings or a log line.
  - It never appears in the API's request log or in MCP transcripts that RBS writes. The method table marks the field secret, so the request log redacts it.
- **Labels and phrases** are not secrets, but they are never logged.

## Control API (the protocol minor after 1.116; the merger sets it)

- **`guest.source.add`** (`admin`, `edit`, network): `{invite, scene?, name?, check_phrase?, local_only?, jitter_ms?}` → `{source, item, answer_expires_at}`.
  - It checks the invite and the cap, makes the answer, and adds the source to `scene` (default: the current scene), all in one undo step.
  - A bad invite is `invalid_params` with the code reason ids of 1.116. The cap is `conflict` with `guest_cap`.
- **`guest.source.pair`** (`admin`, `edit`, network): `{source, invite}` → `{answer_expires_at}`. It pairs a Standby source again.
- **`guest.source.answer`** (`admin`, `read`): `{source}` → `{answer, expires_at}`. The answer is a secret: shown, copied, never logged.
- **`guest.source.confirm`** (`admin`, `live`): `{source}` → `{state}`.
- **`guest.status`** gains `sources: [{source, state, phrase?, reason?, expires_at?, width?, height?, decoding}]` Protocol 1.146 adds `path` (`direct` or `relayed`, once live) and `jitter_target_ms` (the target in use while the worker runs). Protocol 1.147 adds `picture` (what the guest said it sends, ADR-0244) and `receive_kbps` (the received rate while live).
  - `state` is one of `unpaired`, `gathering`, `waiting_for_guest`, `connecting`, `check_phrase`, `live`, `failed` or `closed`.
  - `guest.changed` carries both lists.
- **Removing** a guest source is `source.remove`, as for any source.
- **`guest.source.use`** (`admin`, `edit`, protocol 1.125): `{source, with}` → `{}`. An empty guest source (no pairing that runs: `unpaired`, `failed` or `closed`) hands every placement to another guest source and is deleted, in one undo step (`SceneCollection::place_instead`).
  - Each item keeps its place, boxes, crop, style, visibility, lock and group, under a new item id.
  - The empty source's filters, volume, scene levels and sends are dropped with it, not moved: `with` keeps its own.
  - `not_found` for a missing source; `invalid_params` when either is not a guest or both are the same; `conflict` with `guest_paired` while `source` has a pairing that has not ended.

## Logging

One `remote` line per state change, with the source id, the state and the reason id. Counters are summarised as above. A line never holds a code, a phrase, an address or a label.

## Tests

All tests use fakes of `PeerReceiver`, `VideoDecoder` and `AudioDecoder`, and the injected clock. No socket, no GPU.

- **Rate limit.** The burst passes, then 50 Mbit/s; a sustained rate above it is refused. `dropped().bytes` growth counts toward the limit.
- **Adapter.** A frame dropped by the engine queue or the ring is counted with its bytes, the next frame of the same track (not of the other) is not contiguous, and a lost video frame asks for a keyframe (`receive_queue.rs`, unit tests without str0m).
- **Times.**
  - A far-future, backward or unanchored capture time is an outlier, and a missing one is derived.
  - 50 outliers in a row refuse the peer.
  - More than 132 video frames in 2 s refuse it.
- **Parameter sets.** An SPS or PPS outside the allowed list is refused before the decoder. A size change without a new SPS drops the picture.
- **Clock map.**
  - Within 2.5 ms of offset plus the least delay after 10 s, under 40 ms of random jitter.
  - It follows a 200 ppm drift over one simulated hour within 1 ms, under 2 ms of jitter.
  - A 20 ms route change slews at 1 ms per second, the map stays within 3 ms from seconds 60 to 90 after it, and the map and drift are right again later. A 2 s step is one resync.
  - **Pipeline.** A 2 s route step, a 2 s stall and a drop in delay of more than 1 s, through the time checks, the map and the jitter buffer, do not end the pairing (with the worker).
  - One far-off second does not move it.
  - A guest map lands within 3 ms of a 200 ms downward jump within 4 s with one resync; the default map still needs at least 5 s; 4 s of 100 ms congestion does not fast-resync it, and two low seconds do not either. Bench `clock_map` (release, cloud): 92-104 µs per 3600 frames before and after, guest config within 1 %.
  - Nothing is published until it is valid.
- **Jitter buffer.**
  - Sound leaves in capture order at the target; video leaves in arrival order, and a backward video frame is refused.
  - Late frames are dropped.
  - Any video loss waits for a keyframe and asks for one at most once per second.
  - Time, frame count and bytes are bounded.
- **Sound.** Concealment stops at 100 ms on an `rtp_time` jump.
- **Sound path** (`guest/sound_path_tests.rs`). Received packets through the worker, the jitter buffer, a tone decoder, the feed and the sound node, read at the graph latency: no silent block, no click and no skipped block under up to 60 ms of network jitter, 300 ppm of sender drift and worker wakes up to 16 ms late; each sample is heard at its capture time mapped plus the target, within 2 samples.
- **Gate.** Nothing is published while `confirmed()` is false, even when the fake receiver hands frames over.
- **Worker wakes.** No worker runs while the answer is pending: a count of wakes on the injected clock is zero. The worker and decoder are released after a disconnect.
- **Shown or not.** A source that is not shown decodes nothing, and asks for a keyframe when shown again.
- **Decode cap.** It prefers sources a program draws, and does not swap equal guests.
- **Track kinds.** A frame of another track kind is dropped.
- **Fuzz.** The SPS and PPS parsers, and a worker turn fed random frames and times.
- **Two placements.** A picture-and-sound source in two boxes of the shown scene is one picture node drawn by both layers and one sound node mixed once (`rbs-scene` binder test); a second take of the hand-off in the same tick gets nothing and loses no picture (`handoff.rs`).
- **Use a connected guest.** Every placement moves in place, undo restores the empty source, and wrong sources change nothing (`rbs-scene` `tests/place_instead.rs`); the paired, same and non-guest refusals (`guest_source_host.rs`).
- **Port.** A conformance case (`rbs_peer::conformance::check_pairing`): `take_receiver` gives `None` on an offering session, and on an answering session at most once, confirmed after both sides confirm.

## Implementation status

2026-11-30, branch `claude/project-thread-spae5q` (ADR-0208 rule 3b and 3c):
- A guest source added by `guest.source.add`, empty or with an invite, starts **muted** (a live mute, not an undo step). The host unmutes it with `source.set_muted`.
- The Guests panel (`rbs.guests`, `rbs-app` `guests_panel.rs` for the model, `guest_page/panel.rs` for the window): listed only while the guest feature is on (ADR-0209), needs Studio mode (else a notice with Turn on Studio mode), polls `guest.status` and `scene.sources` every 2 s while open. Controls: Mute, Add to Preview (`canvas.set_preview`), Assign to a slot (`guest.source.use`, asks first when the slot is in the program scene), Pair again, Remove. No new protocol method. Level meters in rows are not built yet.

2026-11-28, branch only, not merged:
- This spec.
- The port's `PeerReceiver`, `ReceivedFrame` and `PeerSession::take_receiver`, and the str0m adapter's implementation.
- Pure, tested worker logic in `rbs-sources` `guest/`: `TokenBucket`, `TrackTiming`, `ClockMap` and `JitterBuffer`.

On main at fae975a (2026-11-28, after acceptance; hot path signed off by the owner):
- The parameter set checks (`h264::parse_pps`, the SPS chroma depth), the frame-rate limit, the worker turn and its thread, with fake receiver and decoders.
- The hand-off (`GuestPictures`, three slots plus return slots) and the two nodes; the sound node is the browser sound node under `org.rbs.source.guest.sound`.
- The type: its `SourceType` record (family `Guest` inside `rbs-sources`, ADR-0221), the settings schema (`guest/settings.rs`), `GuestDecoding`, `SourceInstance::Guest`. The picture node fills `CaptureNodeStats`, so the studio reads its picture size as a capture's.
- `rbs-record`: picture-and-sound adoption shared with the browser source, the control handles, and the shown set (`Level::Shown` and above).
- `rbs-platform`: Media Foundation H.264 (Windows), VideoToolbox (macOS) and Opus.
- `rbs-studio-host`: `GuestSources` (the pairing state machine) and `guest.source.*`, protocol 1.117 (`control-api.md`).
- Native decoder output: the picture node's `prepare` sets the decode output from its render device (`import_preferences`: the adapter LUID on Direct3D, D3D shared handles or IOSurfaces), so video decoder sessions opened after it hand out native pictures. A session opened before keeps system memory until it opens again.
- The decode cap's ranking and stability (`rbs-record` `studio/guest.rs`), with the decoder's declared `codec.sessions.max` as the capacity (probed once, when two guests are first shown), and reason `guest_decode_cap` on a live row. Neither platform decoder declares a session limit yet, so today every shown guest decodes.
- The counter line (`guest/count_line.rs`): once a minute, on the worker thread, an Info line in area `remote` with the minute's pictures, each non-zero drop cause, and the pictures handed on after their stamp (`late_pictures`, with `late_mean_ms`: the node shows them late while the sound is on time, so they measure a picture-side A/V offset, owner's test 2026-11-28), and the video frames that arrived after their release time (`video_late_arrivals`, with `video_late_arrival_mean_ms`: the map follows the least delay of both tracks, so video that travels more than the target longer than sound is late, and more than the target plus 1 s longer is dropped); no line in a minute without drops or late pictures. Each line ends with `target_ms` (the jitter target in use) and, when the automatic target rose that minute, `target_rises`. Info since 2026-11-28 (was Debug), so a device test shows it without a log setting.
- Fuzz targets (`crates/rbs-sources/fuzz`, outside the workspace, nightly `cargo fuzz`): `param_sets` (SPS, PPS, Opus TOC and `ParamSets` over any bytes) and `worker_turn` (a worker fed frames of any track, bytes and times, shown and hidden, with fake decoders). First run 2026-11-28, about 4 million inputs each with coverage, no failure. The pairing code parser is `crates/rbs-peer-str0m/fuzz`; RTP depacketizing is str0m's own.

Picture size (ADR-0205): a share can send up to 3840x2160 either way; the receiving side already takes that (`MAX_GUEST_SIZE`). The node warms its upload target at 1080p and makes another size once, on the first picture of that size. Decode cost is counted per session, not by size, in the ADR-0087 estimate (open below).

2026-12-08: the `carries_peer_program` flag is on `rbs_sources::SourceType` (true for the guest type only) and the share's return-feed check (`guest_host.rs` `draws_guest`) reads it instead of the type id.

Open: counting decode sessions in the ADR-0087 estimate (and re-evaluating the cap when an output starts or stops); the Settings > Guests "Add guest" UI (another thread; the Add source menu has no Guest entry, owner 2026-11-28).

## Review

First independent review, 2026-11-28, by an AI session given the draft, ADR-0139, the specs and the code. Verdict: changes requested. Changes made:

1. The receiver has `confirmed()`, so the worker's second gate is possible.
2. The worker reports `guest_limits` to the host, which closes the session.
3. The receiver is taken from the session (`take_receiver`), not from the factory.
4. The port types are `#[non_exhaustive]` and `ReceivedFrame` has a constructor.
5. Arrival is stamped with the worker's injected clock, not an `Instant`.
6. The clock map is one fit, with a median offset and slewing. Resyncs, the test bound and the relation to `InputAligner` are stated.
7. Untrusted times are checked against RTP time, outliers are counted and refused, missing times are derived, and the jitter buffer is bounded by frames and bytes.
8. Video keeps decode order, and any video drop waits for a keyframe.
9. Concealment is capped at 100 ms, and packet lengths are read from the TOC byte.
10. The parameter-set check names what `h264.rs` must add (chroma depth, PPS check). The 60 fps limit is measured from the capture rate.
11. The picture hand-off has a decode lead, stamped pictures and a three-slot queue, and the node picks the newest due picture.
12. The worker starts at connect and ends at disconnect, it waits until deadlines, and depacketizing is named as the adapter's.
13. Ring overflow counts toward the rate limit.
14. Standby is defined, `guest.source.pair` added, the cap's counting stated, and the states `unpaired` and `waiting_for_guest` added.
15. The secrets section is added.
16. Registration, the settings schema, the `scene-sources.md` follow-up and the `carries_peer_program` flag are added.
17. Decoder release hysteresis, decode-cap counting, re-evaluation and stability, ADR-0024 back-off and what is shown while waiting for a keyframe are stated.
18. The tests are extended.

Not part of this spec: the reviewer noted a garbled sentence in ADR-0139 decision 12. It is left for an in-place fix with a `## Review` note (rule 9).

Second independent review, 2026-11-28, given the revised draft and the branch's code. Verdict: changes requested, four blocking findings. Changes made:

- **B1.** The clock-map tests were wrong: 30 fps frames now start each second exactly, the far-off case makes a whole second late, and resync counts are exact.
- **B2.** Only capture times from the future are outliers. Late frames feed the map and meet the jitter buffer's late drop, so a route step or a stall cannot end the pairing. A pipeline test is listed.
- **B3.** `peer-port.md` now describes the receiver in the port. ADR-0139 decision 11 said network I/O and depacketizing run on the guest source's worker, while decision 2's threading puts both on the adapter's owner thread. This spec follows decision 2; the owner chose it, and decision 11 is fixed in place (2026-11-28).
- **B4.** The adapter counts every drop before `poll` with its bytes (`Dropped`), including the engine queue's, and marks the next frame not contiguous. The rate limit counts those bytes.
- **Non-blocking points.**
  - The fps limit has a 10 % margin over 2 s.
  - The drift bias after a route change is stated and tested.
  - `map` adds in integers.
  - The slew follows the seconds since the last refit.
  - The test names and cases are fixed.
  - The link state is published before frames are handed over.
  - Stamping is stated against decode.
  - The `MAX_FRAMES` comment and `mark_lost` are fixed.
  - The `take_receiver` conformance case is added.
  - Later receiver methods are provided methods.
  - `SourceKind::Guest` is named as a new variant, and the descriptor flag's spec is named.
- **Still open.**
  - `ReceivedFrame::new` keeps its positional fields until a plugin adapter needs a builder.

Third independent review, 2026-11-28. Verdict: changes requested; B1 and B3 resolved, B2 resolved for late frames. Changes made:

- **N2.** Gap flags are per track and apply to the next frame of the same track that leaves the queue (`receive_queue.rs`, unit-tested without str0m); an engine-queue video drop asks for a keyframe.
- **N1.** The rule that made frames from the future outliers is removed: arrival never makes an outlier, and early frames feed the map and wait in the bounded jitter buffer.
- **N3.** `peer-port.md` no longer says the guest source downcasts the handle. The open owner item names network I/O too.
- **N4.** The test now measured a 4.8 ms error while the drift fit carried a step. The level rule keeps the step out of the fit, and the test asserts the map stays within 3 ms over seconds 60 to 90 after the step.
- **N5.** `None` from `take_receiver` means the adapter has no receiving half.
- **N6.** The gate's drops are named as not part of `dropped`.

### Owner approval

Salih, 2026-11-28, in the project chat, on the morning list item "accept the guest source spec": "Onaylıyorum." ("I approve.") and, on the decision 11 question, "Adapter de kalsın." ("Let it stay in the adapter.")
