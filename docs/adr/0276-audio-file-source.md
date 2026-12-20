# ADR-0276: Audio file source, a sound-only sibling of the media file source

- Status: Proposed
- Date: 2026-12-20
- Deciders: Salih (owner)
- Builds on: ADR-0108 (media file source), ADR-0106 (picture and sound on one source), ADR-0107 and ADR-0152 (source activity), ADR-0213 (source schemas), ADR-0218 (probe decoder reuse), ADR-0221 (source type registry), ADR-0162 (extension-ready registries), ADR-0013 (zero cost when unused)
- Amends: ADR-0108 decision 9 only for the new type (a media file with no picture stays `InvalidSetting`); the [media decode port](../specs/media-decode-port.md) gains a `sound_only` open option (additive, `DecodeTarget` is `#[non_exhaustive]`)

## Context

[Issue #119](https://github.com/salihcantekin/rbs/issues/119): a user picked an mp3 in Add source › Media file and got a failed source. ADR-0108 decision 9 makes a file with no picture stream `InvalidSetting`, and both platform adapters (`rbs-media-avf`, `rbs-media-mf`) open the picture stream first and refuse a file without one. The file picker still offered mp3, wav, flac and aac (removed in PR #124).

Playing a music file is a daily need: OBS's Media Source plays sound-only files (FFmpeg), and background music under "Starting soon" or "Be right back" is its most common use; ADR-0091 and ADR-0095 already speak of "the music source". The owner decided on 2026-12-20 that this needs no separate need check (rule 21) and that the media part is split in two: one source type for video and animated pictures, one for sound, sharing most of the machinery.

## Decision

1. **A new source type `org.rbs.source.audio-file`, "Audio file".** It registers a `SourceType` record in `rbs_sources::SourceTypeRegistry` (ADR-0221) directly after Media file, category `media` (the owner's "Media split in two"), port `None`, tracks `SOUND`, stillness `Never`, the media file's live keys (`loop`, `start_ms`, `end_ms`) and `MEDIA_ACTIVITY` (plays when shown, the same on-air, cued and return rules as ADR-0108 decision 10 and ADR-0152). It is addressed by its type id in the control API (`source.add` with `type_id`, as the SRT source, ADR-0275); no `rbs_api::SourceKind` variant and no new closed list is added (rule 19). Its private family in `rbs-sources` is a new `SourceClass` value matched only where the built-in runs.
2. **Settings are an `rbs-params` schema** (ADR-0213): `path` (required, local file, the same `accept_local_media_path` check), `loop` (default on), `start_ms` and `end_ms` (play range, the media file's rule: an end at or before the start plays the whole file), `adapter` (optional, as for Media file). No picture keys. The same identity rules as Media file (`path` identifies the file).
3. **Media decode port: `DecodeTarget::sound_only()`.** A new field `sound_only: bool` (default false) with a builder. Under `sound_only` an adapter must not open, demux or decode a picture stream; `next_picture` returns `Ok(None)`; `has_audio` must be true, or the open fails with `DecodeError::NoSound` (new `#[non_exhaustive]` variant) which the host reports as `InvalidSetting` on `path` ("a file with a sound stream"). A file with both streams opens and only its sound is read, so the sound of a video file can be used. The port's default `open_for` with `sound_only` calls `open` and drops nothing: an adapter that has not learned the option keeps its old behaviour, and the host never asks it for pictures. `rbs-media-avf` creates no video `AVAssetReader`; `rbs-media-mf` selects only the first audio stream of its source reader; `rbs-media-anim` refuses with `Unsupported` (a GIF has no sound); the scripted test adapter honours it.
4. **One worker, no picture node.** The instance is a sound node and the existing `MediaControl` (play, pause, seek, restart, range, loop, pause release), built by a new `rbs_nodes::media_sound_only(...)` that shares the media worker. The worker in sound-only mode anchors on its first sound chunk instead of its first picture, ends a pass at the end of the sound, and loops without a gap as it does today (ADR-0108 decision 5). The sound node is the item's only node and is bound like an audio input's node; no render-partition node, texture or picture ring exists (P13). The probe (inline only for `media.open.instant` adapters, otherwise on the worker, ADR-0108 decisions 3 and 7) opens with `sound_only` and checks `has_audio` instead of reading a picture.
5. **Zero cost when unused** (ADR-0013): an installed or Standby audio file holds no worker, decoder or file handle, as a media file in Standby; the pause release (`pause_release_s`) applies unchanged.
6. **Window.** Add source lists "Audio file" after "Media file"; its file dialog offers `mp3`, `wav`, `flac`, `aac`, `m4a`, `aif`, `aiff` and "All files". The Source tab shows the same playback card as a media file (transport, scrubber, play range, Loop), without the picture rows. The Sources row uses a new `music` icon (design system icon set, owner approval with the screenshots, rule 16). The Mixer shows it like any sound source. When a Media file refuses a file because it has no picture, its error says to use Audio file. Every new text goes through the translation catalogue with Turkish (rule 22).
7. **OBS import:** an OBS `ffmpeg_source` whose local file has a sound-only extension (the list of decision 6) maps to Audio file; other files stay Media file.
8. **Not in this decision:** playlists (several files one after another, OBS's VLC source) and crossfades; a later decision if users ask. Stream URLs stay refused (ADR-0108 decision 9).

## Consequences

- Users can play music and jingles, and the sound of a video file without its picture, with the media file's controls, range, loop and activity rules.
- The worker gains a second mode; its tests must cover the sound-only anchor, loop seam, pause, seek, range end, pause release and a stale generation with the scripted adapter (`rbs-nodes`), the probe refusal of a silent file (`rbs-sources`), and `source.types`/`source.add` of the new type (`rbs-studio-host`). Adapter conformance on Mac and Windows gains a sound-only mp3 and wav fixture, run on those machines.
- The worker change runs on the media worker thread, not on a hot path; the sound node is unchanged. The ADR-0108 hot-path review stays valid; no new P15 numbers.
- Specs: `media-decode-port.md` (option, error, adapter duties), `scene-sources/media.md` (the sibling type), `scene-sources.md` (type list), `docs/status.md`, `platform-parity.md`, `implementation.toml`, glossary ("Audio file").

## Alternatives considered

- **Let Media file accept sound-only files.** One type, no new entry; but a placed item with no picture confuses the canvas (an invisible box to move), the Source tab would show picture rows that do nothing, and the owner chose two types.
- **Open the full decoder and ignore pictures.** No port change, but a video file would still decode its pictures (CPU/GPU cost, P13) and both adapters would still refuse sound-only files.
- **A new audio decode port.** Cleaner separation, but it duplicates the media decoders, path checks, probe and worker for no user benefit.

## Review

Independent review per ADR-0014: pending.
