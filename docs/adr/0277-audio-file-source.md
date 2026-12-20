# ADR-0277: Audio file source, a sound-only sibling of the media file source

- Status: Accepted
- Date: 2026-12-20
- Deciders: Salih (owner)
- Builds on: ADR-0108 (media file source), ADR-0106 (picture and sound on one source), ADR-0107 and ADR-0152 (source activity), ADR-0213 (source schemas), ADR-0218 (probe decoder reuse), ADR-0221 (source type registry), ADR-0162 (extension-ready registries), ADR-0013 (zero cost when unused)
- Amends: ADR-0108 decision 9 only for the new type (a media file with no picture stays `InvalidSetting`); the [media decode port](../specs/media-decode-port.md) gains a `sound_only` open option (additive, `DecodeTarget` is `#[non_exhaustive]`)

## Context

[Issue #119](https://github.com/salihcantekin/rbs/issues/119): a user picked an mp3 in Add source › Media file and got a failed source. ADR-0108 decision 9 makes a file with no picture stream `InvalidSetting`, and both platform adapters (`rbs-media-avf`, `rbs-media-mf`) open the picture stream first and refuse a file without one. The file picker still offered mp3, wav, flac and aac (removed in PR #124).

Playing a music file is a daily need: OBS's Media Source plays sound-only files (FFmpeg), and background music under "Starting soon" or "Be right back" is its most common use; ADR-0091 and ADR-0095 already speak of "the music source". The owner decided on 2026-12-20 that this needs no separate need check (rule 21) and that the media part is split in two: one source type for video and animated pictures, one for sound, sharing most of the machinery.

## Decision

1. **A new source type `org.rbs.source.audio-file`, "Audio file".** It registers a `SourceType` record in `rbs_sources::SourceTypeRegistry` (ADR-0221) after Application audio: Sources filter category `audio`, and in Add source the Audio group (owner, 2026-12-20: "ses altına alalım", given in the Add source regrouping thread; the menu group follows the filter category), port `None`, tracks `SOUND`, stillness `Never`, its own live-key list `loop`, `start_ms`, `end_ms` (no `restart_when_shown`: the return edge comes from the activity policy, ADR-0152), `MEDIA_ACTIVITY`, `plays_to_end`, and a new record field `media_player: bool` (true for Media file and Audio file only; not Slideshow, whose `plays_to_end` is also true). The control API addresses it by type id (`source.add` with `type_id`), as the SRT source (ADR-0275); no `rbs_api::SourceKind` variant and no protocol bump. Inside the host it follows ADR-0275 decision 4: a `SourceClass` value matched only where the built-in runs, a window-side `studio_host::SourceKind::AudioFile` entry, and a descriptor arm that uses the media sound descriptor (never the `_ =>` audio-input fallback). The checks that today compare against `MEDIA_SOURCE` go through the record instead: `media.*` commands and the hold of a file added while running ask `media_player` (the slide show branch of the `media.*` gate stays first); the playback card's picture rows ask `tracks.picture`. The stinger stays Media file only. Expected ratchet rises: `source-class-arms` and `source-kind-arms` in `docs/quality/ratchet-baseline.toml`, by the arms this adds; the owner's written approval is asked with this ADR.
2. **Settings are an `rbs-params` schema** (ADR-0213): `path` (required; the same `accept_local_media_path` check), `loop` (default on), `start_ms` and `end_ms` (the media file's range rule), `adapter` (optional). `path` identifies the source, as for Media file.
3. **Media decode port.**
   - `DecodeTarget` gains `sound_only: bool` (default false) and a builder. Under it an adapter must not open, demux or decode a picture stream; `next_picture` returns `Ok(None)`; it negotiates its sound output at open, so a missing codec is refused at open and not mid-play; and it fails the open with the new `DecodeError::NoSound` when the file has no sound stream. A file with both streams opens and only its sound is read.
   - An adapter that declares `media.decode.sound_only` (below), the scripted test adapter included, must override `open_for` to meet these duties. The port's default `open_for` is only a guard for adapters that do not: under `sound_only` it calls `open` and returns `NoSound` when `!has_audio`; the host never offers such an adapter to an audio file.
   - New capability flag `media.decode.sound_only` (P3). Only adapters that declare it are candidates of an audio file, in registration order (the pixel rank does not apply). `rbs-media-avf` and `rbs-media-mf` and the scripted test adapter declare it; `rbs-media-anim` does not.
   - New `DecodeError::NoPicture`: an adapter that finds no picture stream in a normal open returns it (today both say `Unsupported("the file has no picture stream")`). The host ranks `NoSound` and `NoPicture` 0 (a refused setting, `InvalidSetting` on `path`) in the inline probe and the worker's `open_first`, and a Media file refused with `NoPicture` tells the user to add the file as Audio file. The spec line that already calls a missing picture `InvalidSetting` is made true by this.
   - The probe (inline `probe_media` and the worker's `open_first`) opens under `sound_only` with `open_for` and the source's target and succeeds on the first sound sample (no picture is read and `refuse_picture` does not apply); `NoSound` and `NoPicture` map to `MediaNodeError::Invalid`, so `Player::settle` does not retry the file on the ADR-0024 back-off. The probe and the first run use the same target, so the ADR-0218 decoder kept after a probe is reused under `sound_only` too (`reusable_after_probe` compares against the source's target, not `DecodeTarget::none()`).
   - Adapters: `rbs-media-mf` creates no video source reader under `sound_only` and reads `has_audio` and the duration from the sound reader; `rbs-media-avf` makes its video track and video reader optional and opens only the audio reader.
4. **One worker, no picture node.** The instance is a new `SourceInstance::AudioFile` holding a `MediaSoundNode`, the existing `MediaControl` and the stats, built by a new `rbs_nodes::media_sound_only(...)` that shares the media worker. In sound-only mode:
   - the run allocates no picture rings and its ready hand-off carries none, so the pause release runs (`MediaControl::service` no longer waits on a picture node to take rings);
   - the open primes the first sound chunk instead of reading a first picture, and the anchor is set from it; a run that starts paused queues nothing;
   - the worker writes the cursor as `media_at(now)` on each wake and once when it stops, not from the sound it cuts (which runs up to `LEAD` ahead), on the worker thread (`MediaSoundNode::fill` is unchanged), so the scrubber, `media.state`, Resume and the `continue` return read a current position;
   - the loop and range rules use the sound pass (a pass with no picture loops instead of holding);
   - `MediaControl::service` sets the end hold when the worker has ended and the sound ring is drained, so Ended, `media.state` "ended" and the media-ended automation fire.
   The reconcile step adopts the sound node as the item's entry node in the audio partition (not `adopt_audio`, which expects an input endpoint), registers the control in `media_controls`, and gives it the on-air state, `on_return`, the end hold, the pause release, a watch and a meter. No render-partition node, texture or picture ring exists (P13).
5. **Activity and zero cost.** The item has no picture, so the item's visibility in a shown scene decides when it runs (`MEDIA_ACTIVITY`). A source only in the studio-mode preview is cued and silent at its range start, and starts on the take (ADR-0108 decision 10). An installed or Standby audio file holds no worker, decoder or file handle (ADR-0013); `pause_release_s` applies.
6. **Window** (changes to existing UI: proposal, dark screenshots and the owner's approval before merge, rule 16). Add source lists "Audio file" in its Audio group, after Application audio (until the regrouped menu lands, as the last audio entry). Its file dialog offers, per platform, only the extensions whose conformance fixture passes there (planned: `mp3`, `wav`, `m4a`, `aac`, `flac` on both, `aif`/`aiff` on macOS), and "All files". The Source tab shows the media playback card (transport, scrubber, play range, Loop) without the picture rows. Its Sources row and Add source entry use a new `music` icon in the design-system icon set. The Mixer shows it like any sound source. It has no sync offset (only device inputs have one), so the Sync offset group is hidden for it. Every new text goes through the translation catalogue with Turkish (rule 22).
7. **OBS import:** an OBS `ffmpeg_source` whose local file has an extension of decision 6's list maps to Audio file; other files stay Media file.
8. **Not in this decision:** playlists (OBS's VLC source) and crossfades, a later decision if users ask. Stream URLs stay refused (ADR-0108 decision 9).

## Consequences

- Users can play music and jingles, and the sound of a video file without decoding its picture, with the media file's controls, range, loop and activity rules.
- The media worker and control gain a sound-only mode. Tests with the scripted adapter and `TestClock`: in `rbs-nodes`, a sound-only run advances the cursor at the heard position (Resume after a pause continues without a skip), reaches Ended without a picture node, loops with no gap, stops at the range end, releases its decoder after `pause_release_s` while paused, and skips a stale generation; in `rbs-media-decode`, the default `open_for` returns `NoSound`; in `rbs-sources`, the capability filter of candidates, the inline probe accepting a sound-only file, the `NoSound` refusal, `NoPicture` ranked as a refused setting and the record's fields; in `rbs-studio-host`, `source.types` lists the type with its schema, `source.add` by `type_id`, `media.play`/`media.seek` accepted for it, the stinger refusing it, a preview-only audio file cued and silent. Adapter conformance on macOS and Windows gains sound-only fixtures for each offered extension, run on those machines; `platform-parity.md` records the result.
- The worker changes run on the media worker thread and the control path; `MediaSoundNode::fill` and the picture node are unchanged, so no hot path is edited and no P15 numbers are owed. A media file with a picture behaves as before.
- Specs: `media-decode-port.md` (option, capability, errors, adapter duties), `scene-sources/media.md` (the sibling type and the sound-only worker), `scene-sources.md`, `docs/status.md`, `platform-parity.md`, `implementation.toml`, glossary ("Audio file"), `ui-design-system.md` (the `music` icon).

## Alternatives considered

- **Let Media file accept sound-only files.** One type, no new entry; but a placed item with no picture confuses the canvas (an invisible box to move), the Source tab would show picture rows that do nothing, and the owner chose two types.
- **Open the full decoder and ignore pictures.** No port change, but a video file would still decode its pictures (CPU/GPU cost, P13) and both adapters would still refuse sound-only files.
- **A new audio decode port.** Cleaner separation, but it duplicates the media decoders, path checks, probe and worker for no user benefit.

## Review

Reviewer: independent AI session
Date: 2026-12-20
Verdict: changes requested
Concerns:
1. **The worker and player still need a picture node to end, loop and track position.** Three parts of the media machinery only work when a picture node exists:
   - The loop rule holds instead of looping when a pass had no picture. `loop_until_done` sets `held = true` when `pictures.count == 0` (`worker.rs`, about line 678), so a sound-only pass would hold rather than "loop without a gap".
   - The end hold comes from `MediaPictureNode::service`, which calls `player.hold` (`picture.rs` 312-332). Without it, `PlayState::Ended`, `media.state` "ended" and the media-ended automation never fire.
   - The cursor is written only by the picture node's dequeue (`picture.rs` 357 and 504). So the scrubber, the `media.state` position, Resume after Standby and the `continue` return (`return_edge.rs` 94) would all read a stale cursor.

   -> In decision 4, name a new owner for each:
   - The worker writes the cursor from the sound it cuts, on the worker thread. `MediaSoundNode::fill` stays unchanged, so the hot path is untouched.
   - `MediaControl::service` (or the sound-only control) does the end hold once the worker ended and the sound ring is drained.
   - In sound-only mode, the loop and range rules use the sound pass.

   Add a test for each of these.
2. **P13 gap: the pause release would never run.** `Ready` always carries picture rings, and `Player::opened` offers them. `MediaControl::service` returns early while `handoff_ready` is set (`control.rs` 608). With no picture node to take the rings, the flag stays set, the pause release never runs, and the decoder and file stay open. In the same way, `open_one` reads a first picture (`pictures.first`), and a run that starts paused queues one (`run.paused && run.next_picture()`). -> In decision 4, specify:
   - a sound-only run allocates no picture rings and offers `None`;
   - the open primes the first sound chunk instead of a picture;
   - a paused run queues nothing.

   Add a test that a paused audio file releases its decoder after `pause_release_s`.
3. **Hidden closed lists and type-id checks are not named.** "No new closed list" is true, but the type does not work until these places change:
   - **Gates on `types::MEDIA_SOURCE`:**
     - `source_settings.rs` 522: `media.*` commands are refused for any other type;
     - `rows.rs` 224 `MediaSettings::of`: the playback card;
     - `held_media.rs` 17: a file added while running waits until Play;
     - `scenes.rs` 250: the stinger.
   - **Matches on the window's `studio_host::SourceKind`**, where a type with no entry is treated as a picture:
     - `attributes.rs` `kinds`;
     - `activity_choice.rs` runs and returns;
     - `picks_path` and Add source in `rbs-app` `main.rs` 1278;
     - `list_source_targets`;
     - `network.rs` 33, the non-local path check;
     - `source_look.rs`, the icon.
   - **The descriptor table:** its `_ => rbs_audio::input_descriptor()` (`registry.rs` 1063) would silently give the type an audio *input* descriptor.
   - **`SourceInstance` and the reconcile step:** `SourceInstance` has no variant for a lone media sound node. `reconcile.rs` `adopt_audio` expects an `AudioSource`, with an input node, an offset and an endpoint. So "bound like an audio input's node" does not describe the work.

   -> Follow the ADR-0275 decision 4 precedent:
   - Route the `MEDIA_SOURCE` gates through the record: `plays_to_end` for `media.*` and held media, and `tracks` for the picture rows.
   - Say explicitly that the stinger stays Media file only.
   - Add a `studio_host::SourceKind` entry for the type, and a descriptor arm using `media_sound_descriptor`.
   - Name the new instance variant, and its reconcile arm: the sound node at the entry node in the audio partition, the control in `media_controls`, the on-air state, `on_return`, the hold, the pause release, a `Watch` and a meter.
   - State the expected rises of `source-class-arms` and `source-kind-arms` (`ratchet-baseline.toml`). They need the owner's written approval before the build.
4. **The port contract has gaps.**
   - (a) The default `open_for` under `sound_only` should mirror `keep_alpha`: open, then return `NoSound` when `!has_audio`.
   - (b) "`rbs-media-anim` refuses with `Unsupported`" is per-adapter knowledge, and `Unsupported` ranks as a missing codec (rank 1), so the user would see the wrong message. Declare a capability instead, for example `media.decode.sound_only` (P3). `media_candidates` then offers only adapters that declare it, so an adapter that ignores the option is never chosen, and the pixel rank no longer decides the order for this type.
   - (c) Rank `NoSound` 0 (a refused setting) in both `probe_media` and `open_one`.
   - (d) Probe decoder reuse breaks under `sound_only`. `probe_media` calls `factory.open` (`registry.rs` 1801), and the worker reuses the kept decoder only when `*target == DecodeTarget::none()` (`worker.rs`, about line 346). Both must use the sound-only target, and the `reusable_after_probe` contract must say so.
   - (e) Media Foundation negotiates the audio output type lazily, on the first `next_sound` (`win.rs` `open_sound`). Require an adapter under `sound_only` to negotiate the sound output at open, so a missing codec is refused by the probe rather than mid-play.
   - (f) Decision 6's hint ("use Audio file") has no typed signal to fire on. AVF (`mac.rs` 454) and MF (`win.rs` 316) report a missing picture as `Unsupported("the file has no picture stream")`, while the spec (line 79) says `InvalidSetting`. Add a `DecodeError::NoPicture`, or define the host check, and fix the spec line.
5. **Facts.**
   - `rbs-media-mf` does not "select the first audio stream of its source reader". It uses one `IMFSourceReader` per stream (spec line 99; `win.rs` `reader(path, VIDEO, ...)` and a lazy sound reader). Under `sound_only` it creates no video reader and reads `has_audio` and the duration from the audio reader.
   - `AvfDecoder.video_track` and `video` are not optional, and `seek` restarts the video reader. Say that they become optional.
   - The type needs its own live-key list: `MEDIA_LIVE_KEYS` includes `restart_when_shown`, which this type does not have.
6. **Platform parity.** Decision 6 offers `aif`, `aiff` and `flac` on both platforms. Whether Media Foundation opens AIFF has not been checked. -> Either give each offered extension a conformance fixture on each platform, or offer per platform only the extensions that pass, and record the result in `platform-parity.md`.
7. **Activity for an item without a picture.** `MEDIA_ACTIVITY` defaults to `run = shown` ("a shown scene draws it"). Say that for this type the item's visibility decides. Say that a source shown only in preview is cued and silent at its range start. Add a binder or host test for that case.
8. **UI (rule 16) and the attribute groups.**
   - Two items change existing UI and need the proposal and dark screenshots before merge: the Source tab's playback card, which hides rows by type, and the new icon in the library icon set. The ADR mentions only the icon.
   - `is_audio` kinds show `AttributeGroup::SyncOffset`, which only audio inputs honour (`audio_offsets` → `input_params`). State whether an audio file gets a sync offset. If not, hide that group for it.
9. **Testability.** Add the tests these concerns need to Consequences, all with the scripted adapter and `TestClock`:
   - in `rbs-nodes`, a sound-only run that:
     - advances the cursor;
     - reaches Ended without a picture node;
     - loops when the run had no picture;
     - releases on pause;
   - the default `open_for` returning `NoSound` (`rbs-media-decode`);
   - the candidate filter by capability (`rbs-sources`);
   - `media.play` accepted for the new type, and the stinger refused (`rbs-studio-host`).

Author's response (2026-12-20): every concern taken. 1, 2 -> decision 4 (worker writes the cursor, sound-pass loop, end hold in `MediaControl::service`, no picture rings, sound-primed open, paused run queues nothing). 3 -> decision 1 (record fields instead of `MEDIA_SOURCE` gates, window `SourceKind` entry, descriptor arm, ratchet rises named) and decision 4 (`SourceInstance::AudioFile` and its reconcile arm). 4 -> decision 3 (default `open_for`, `media.decode.sound_only` capability, `NoSound`/`NoPicture` ranked 0, probe reuse, sound negotiated at open). 5 -> decision 3 adapter facts, decision 1 live keys. 6 -> decision 6 per-platform extensions with fixtures. 7 -> decision 5. 8 -> decision 6 (playback card and icon under rule 16, no sync offset). 9 -> Consequences.

Round 2 — reviewer: independent AI session, date 2026-12-20, verdict: changes requested

First-round concerns 1, 2 and 5 to 9 are resolved by the rewritten decisions 1 to 6 and Consequences. Concerns 3 and 4 are resolved except for the gaps below, found against the code.

Concerns:
1. **The inline probe still requires a picture.** `probe_media` (`rbs-sources` `registry.rs`) calls `factory.open`, reads `next_picture`, and returns `InvalidSetting` "a file with a picture stream" at rank 0 when there is none. It then runs `refuse_picture`. Under `sound_only`, `next_picture` returns `Ok(None)`, so every audio file would be refused. The scripted adapter declares `media.open.instant`, so every `rbs-sources` and `rbs-studio-host` test takes this path. Decision 3 only says that the probe uses the same target, and decision 4 changes only the worker's open. -> In decision 3, say that under `sound_only`:
   - `probe_media` calls `open_for` with the source's target;
   - it reads the first `next_sound` instead of a picture, and skips `refuse_picture`;
   - the worker's probe uses the same success rule ("the first candidate that yields sound wins").

   Also say that the worker maps `NoSound` and `NoPicture` to `MediaNodeError::Invalid`, not `Failed`. Then `Player::settle` treats the file as refused and does not retry it on the ADR-0024 back-off. Add an `rbs-sources` test: an audio file opens through the instant probe.
2. **`plays_to_end` does not identify a media player.** It is also true for Slideshow (`type_registry.rs`, `SourceClass::Slideshow => (..., true)`). This causes three problems:
   - If `MediaSettings::of` (`rows.rs`) is gated on it, slide shows get a media playback card.
   - If `note_added_media` (`held_media.rs`) is gated on it, slide shows are added to `held_media`, and no arm ever takes them out.
   - The `media.*` gate in `source_settings.rs` works only while the `slideshow_command` branch stays ahead of it.

   -> Give the record a narrower answer for these three gates: a field such as `media_player: bool`, true for Media file and Audio file only. Say that the slideshow branch stays first.
3. **The cursor would run ahead of what is heard.** The worker cuts sound up to `LEAD` (150 ms) ahead of master time (`horizon = now + LEAD`). A cursor taken from "the sound it cuts" would make the scrubber run ahead. Resume after a hide, and `continue`, would also skip up to about 150 ms on every return. -> In decision 4:
   - the worker writes `media_at(now)`, the mapping the pause path already uses, on each wake and once when it stops;
   - add a test that a hide and show with Resume starts within one block of the heard position.
4. **The default `open_for` cannot meet the `sound_only` duties.** It calls `open`, which opens the picture stream, refuses a file without a picture, and returns a decoder whose `next_picture` yields pictures. -> Say that an adapter declaring `media.decode.sound_only`, the scripted adapter included, must override `open_for`. The default `NoSound` check is then only a guard. Say this in the spec.

Author's response to round 2 (2026-12-20): all four taken. 1 -> decision 3 (probe under `sound_only` reads the first sound; `NoSound`/`NoPicture` are `MediaNodeError::Invalid`). 2 -> decision 1 (`media_player` record field; slide show branch first). 3 -> decision 4 (cursor `media_at(now)`, Resume test). 4 -> decision 3 (declaring adapters override `open_for`; default is a guard).

Owner approval: Salih accepted ADR-0277 and its window plan on 2026-12-20 (decision card), including the `source-class-arms` and `source-kind-arms` ratchet rises by the arms this type adds.
