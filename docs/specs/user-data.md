# Spec: User data

- Status: Draft
- Owner crate(s): `rbs-user-data`; `rbs-scene` (`SceneCollection::from_parts`)
- Related ADRs: [0014](../adr/0014-review-policy.md), [0017](../adr/0017-flexible-panels-and-workspaces.md), [0021](../adr/0021-scene-collection-model.md), [0049](../adr/0049-main-window-areas-panel-states-and-sizes.md), [0051](../adr/0051-user-data-profiles-and-scene-collections.md)

## Purpose

What users make and keep (output profiles, scene collections, and later themes, presets and library assets) is stored as versioned TOML documents under the config directory, in libraries of named entries that can be created, renamed, duplicated, deleted, imported and exported. This spec defines the document envelope, the library rules, the directory layout, the output profile and the scene collection document.

## Scope

In scope: document versioning and safe writes; libraries; `current.toml`; output profiles as sections; the scene collection document format.

Out of scope, later changes: workspaces (ADR-0017 and ADR-0049, owned by `rbs-ui`, until a change of their own moves them onto a library); themes and the asset library (directories reserved); packs (`.rbspack`); the app's menus and settings windows ([UI design system spec](ui-design-system.md), Output profile and Scene collection menus); how the app's recording and stream sections look (they keep their own `format_version` and are documented with the app).

## Contract

### Layout (`UserData`)

`UserData::new(config)` with the config directory (`rbs_remote_settings::config_dir()`):

| Path | Contents |
| --- | --- |
| `profiles/<id>.toml` | Output profiles (`UserData::profiles()`) |
| `scenes/<id>.toml` | Scene collections (`UserData::scene_collections()`) |
| `current.toml` | `Current { profile, scene_collection }`: ids of the entries in use (`current()`, `set_current()`) |
| `themes/<id>.toml`, `appearance.toml` | User themes (`UserData::themes()`) and the appearance choice (`appearance()`, `set_appearance()`), [themes spec](themes.md), ADR-0057 |
| `shortcuts.toml` | The user's changes to the default shortcuts (`UserData::shortcuts()`, `set_shortcuts()`), [shortcuts spec](shortcuts.md), ADR-0060 |
| `app.toml` | The desktop app's own settings of this computer, read and written by `rbs-app` (`background::AppSettings`), not through `UserData`: `format_version = 1`, `on_close` (ADR-0056), `background_notice_shown`, `swap_after_transition` (ADR-0098; absent reads as false), `pause_release_s` (ADR-0108 decision 10: seconds a paused or cued media file keeps its decoder; absent reads as 30, clamped to 1-3600; no UI yet), `exclude_own_window` (absent reads as false; default off since 2026-12-03: owner decision, an excluded window cannot be captured by screenshots or AI tools), `warn_silent` (Record and Go live ask first while no microphone is heard, UI spec "Silent output warning"; absent reads as true), `show_problems` (the Program panel's problem strip, ADR-0237; absent reads as true), `automation` (Settings › Automation, owner 2026-12-17: automation rules are turned on; absent reads as false). An older build that saves the file drops keys it does not know. |
| `calibration.toml` | What *Test this computer* measured on this computer (ADR-0087 decision 4), read and written by `rbs-app` (`calibration_file`), not through `UserData`: `format = 1`, `kind = "calibration"`, `rbs_version`, `[[encoders]]` (each with `stopped_by`, control API 1.55; an entry without it reads by `partial`), `[[exports]]` (keyed by size class and `format`, with `gpu`, the GPU and OS key they hold for, control API 1.57; absent `format` reads as `nv12`), `[[folders]]` (format and merge rules in [output-estimate.md](output-estimate.md#calibrationtoml)). Written by a run of *Test this computer* (`calibration.run`). Never part of a profile or collection, never exported, imported or synced; recording folder paths stay in this file. |
| `loudness.toml` | The loudness meter's settings of this computer (ADR-0092 decisions 3, 5 and 7), read and written by `rbs-app` (`loudness_settings`), not through `UserData`: `format_version = 1`, `shown` (Show loudness, default off), `target` (LUFS, −40 to −5, default −14) and `true_peak_limit` (dBTP, −10 to 0, default −1). A missing file gives the defaults; an unreadable file or a newer format gives the defaults and a note; a value out of range gives the defaults with the saved `shown` and a note. The file is left until the user changes a setting; that save writes format 1, and a newer build's extra keys are dropped. `settings.get`/`settings.set` `loudness` and `loudness.set_enabled` read and write it (control API 1.59). Never part of a profile or collection. |
| `device-sends.toml` | The device sends of this computer (ADR-0246 decision 6), read at app start and written by `rbs-studio-host` (`device_send_settings`), not through `UserData`: `format_version = 1`, `[[send]]` each with `send` (1 or 2), `enabled` (default true), `device` (a playback endpoint id), `bus` (default `"main"`), `volume` (linear `0.0..=1.0`, default 1) and `mono` (default false). A missing file is no sends; a newer format, a value out of range or a number given twice loads as no sends, is logged and is not overwritten until the user changes a send |
| `guest-relay.toml` | The guest relay server of this computer (ADR-0243 decision 1), read and written by `rbs-studio-host` (`guest_relay`) for the window, not through `UserData`: `format_version = 1`, `url` (`turn:host[:port]`) and `user`. The password is never in it: it is kept in the OS credential store under the account `guest-relay`. Removed by **Remove relay**. Never exported, imported or synced. |
| `device-sync.toml` | The sync offset remembered per audio device of this computer (ADR-0126 decision 7), read at app start and written by `rbs-app` (`device_sync_file`), not through `UserData`: `format = 1`, `kind = "device-sync"`, `[[devices]]` each with `type`, `adapter` and `target` (separate strings; a device id may hold any character), `offset_ms`, `origin` (`measured` or `manual`), for a measured value `[devices.reference]` with `name` and, when the reference has one, its `key` (`type`, `adapter`, `target`), and `set_at` (seconds since the Unix epoch, UTC). At most 256 devices; the least recently set go first. Only `org.rbs.source.audio-input` and `org.rbs.source.audio-output` sources have entries. A committed sync offset change writes it (control API 1.66: `source.set_sync_offset`, `sync.forget_device`); a missing file is empty; an unreadable file or a newer format reads as empty with a note and is replaced on the next write. Never part of a profile or collection, never exported, imported or synced: device ids belong to this computer. |
| `imports/<collection id>.report.toml` | What an OBS import of that scene collection did not bring exactly (ADR-0131 decision 11), written by `rbs-app` (`obs_import`), not through `UserData`: `format = 1`, `kind = "obs-import-report"`, layout in [obs-import.md](obs-import.md#report). Removed when its collection is deleted. Never exported, imported or synced; holds no credential and no full path. |
| `text-timers.toml` | Countdown and stopwatch values of text sources (ADR-0129 decision 11), read at app start and written by `rbs-app` (`text_timers`), not through `UserData`: `format_version = 1`, `[[timers]]` each with `collection` (the scene collection's id), `source` (the source id), `kind` (`countdown` or `stopwatch`), `state` (`running` or `stopped`) and `value_ms` (time counted). At most 256 entries; a changed timer moves to the end and the oldest go first. Written on every `text.timer`, before a collection switch and at exit. On start (and after a collection switch) every timer of the collection in use loads stopped at its value, when its source is still a timer of that kind; a reset timer loses its entry, and entries of deleted sources stay until the cap pushes them out, so undoing a delete gets the value back. A missing file is empty; an unreadable file or another format reads as empty with a log line and is replaced on the next write. Never part of a profile or collection, never exported, imported or synced. |
| `automation/<collection id>.toml` | Automation rules of that scene collection (`UserData::automation()`, `set_automation()`, `delete_automation()`), "Automation rules" below, ADR-0200 |
| `workspaces/`, `library/` | Reserved (`WORKSPACES_DIR`, `LIBRARY_DIR`) |

Add-ons (ADR-0145) are not in this folder: they are machine data of this computer, kept under `%LOCALAPPDATA%\RBS\add-ons`, `~/Library/Application Support/RBS/add-ons` or `$XDG_DATA_HOME/rbs/add-ons` (default `~/.local/share/rbs/add-ons`), one directory per add-on id and version with the `.complete` marker written last ([add-ons spec](add-ons.md#storage)). They are never part of a profile or collection and never exported, imported or synced; removing the folder only makes the add-ons not installed.

Signed-in browser profiles (ADR-0132 decision 10) are machine data too: `browser-profiles/<profile_id>/` beside `add-ons` (the parent of that folder), one directory per browser source with `keep_signed_in`, created private to the user by the runner and kept across runs. They are never exported, imported or synced; a collection carries only the id. Forget sign-in deletes the source's directory once its page has let go; at app start the directories that no saved collection and no browser panel names are deleted, and the sweep is skipped when any collection or `browser-panels.toml` cannot be read (`rbs-app` `browser_profiles`, `user_session::kept_profile_ids`). Browser panels (ADR-0278) are machine data as well: `browser-panels.toml` in the config folder (format 1, at most 8 `[[panel]]` tables of `id`, `name`, `url`, `keep_signed_in`, `profile_id`; unknown keys are kept), never exported or synced.

Sample content (ADR-0227) is not in this folder either: the package's read-only `samples/` folder (next to the program, or `RBS.app/Contents/Resources/samples`; `RBS_SAMPLES_DIR` overrides it) holds `profiles/*.toml` and `scenes/*.toml` in the formats below. `rbs_app::samples` lists them and `ui.collection.add_samples` (and the first-run page's "Add sample scenes" switch) imports those whose names the libraries lack, with the library's import, so nothing is overwritten. The files are plain library documents with no machine data, written in the format this build saves (the `samples::format_policy` test fails when they are not). A sample is added only when no entry of that library has its name (ignoring case); the import's numbering is a guard against a race only. Media (ADR-0238): `samples/media/` holds files a sample collection plays (the Stinger animation `rbs-stinger.png`, made by `cargo xtask make-stinger`); a sample names one by the relative path `media/<file>` in a source's `path` setting, and adding it (on the writer thread) copies the file into `sample-media/` in this folder when nothing of that name is there (never overwriting) and adds the collection with its paths pointing there.

`current()` returns an unset selection and the reason when `current.toml` cannot be read; an id that names no entry is treated as unset by the caller.

### Documents (`document`)

A kind implements `Document`: `KIND`, `FORMAT` (the newest version this build reads, from 1), `from_body`, `to_body` and optionally `upgrade(from, body)` (one step, `from` to `from + 1`), each returning `BodyError` when it refuses. `write_format` is the version [`render`] writes for one value, at least 1 and at most `FORMAT` (the default is `FORMAT`). A scene collection writes 15 when no source records separately and 16 when one does, so a file that never uses the later key stays readable by the previous build. The file is a TOML table:

| Key | Meaning |
| --- | --- |
| `format` | Integer, at least 1 |
| `kind` | `Document::KIND` |
| `name` | Display name (library entries) |
| anything else | The body |

- `scan_format(text)`: the first top-level `format = <integer>` line, found without parsing (before any `[` line). `parse`, `peek` and `write` use it to recognise a newer file even when its syntax cannot be parsed.
- Files larger than `MAX_FILE` (16 MiB) are not read (`Invalid`). A file that large in the way of a `write` is not read whole: its first 4 KiB are scanned for a newer format, else it is moved aside.
- `peek` reads only the envelope (`Envelope { format, kind, name }`), parsing the lines before the first table when they hold all three, else the whole file; it checks kind and format but not the body.
- `parse` / `read`: a file without an integer `format` of at least 1 or without `kind` is `NoVersion`; another kind is `WrongKind`; a higher format is `Newer`; a lower one is upgraded step by step before `from_body`. `Read` reports the name, the format found and the document. Invalid TOML is `Syntax`; a body that does not fit is `Invalid` with the reason.
- `render` / `write`: writes `format = write_format`, `kind`, `name` if given, then the body; a body using a reserved key is `Invalid`. `write` refuses with `Newer` when the file on disk has a higher format (by `scan_format` or by parsing) and leaves it untouched; when it has a lower one, copies it atomically to `<file>.format<N>.bak` (`backup_path`) unless that exists; when it does not load as a document of this kind (envelope or body), moves it to `<file>.unreadable.bak` or `<file>.unreadable-N.bak` (`unreadable_path`); then writes. The ADR-0188 unsupported nested-scene case below is an exception: refuse without a backup, move or write. Rendering is deterministic, so unchanged documents give identical files, and a file that already holds exactly the rendered bytes is left untouched (not rewritten). `write_known` (and `Library::save_known`) is `write` for the one writer: it takes a `Written` record of the length and a 64-bit hash of what it last wrote to each file, and does not parse a file that still holds those bytes, since only a valid document of this build is rendered (audit F-09: an autosave of a 300-source collection, 77 KiB, drops from about 5.7 ms to 2.0 ms). A file changed since, by hand, by another program or by a plain `write`, is checked in full as above. The app's writer thread keeps one `Written` for collection and profile saves. A kind may set a lower limit (`Document::MAX_SIZE`, at most `MAX_FILE`; themes: 64 KiB), used for reading and writing it. A rendered document over its limit is refused (`Invalid`) before anything is written.
- `write_atomic`: creates the parent directory, writes a temporary file of its own (`<file>.<pid>-<n>.tmp`, created new), flushes it to disk, renames it over the file (on Windows retried up to ten times, 50 ms apart, while another program holds the file) and on Unix flushes the directory; on failure the temporary file is removed.

### Libraries (`library`)

`Library<T: Document>::new(dir)`; the directory is created by the first write.

- **Ids** (`EntryId`): the file name without `.toml`: lowercase ASCII letters, digits and `-`, 1 to 64 bytes, not starting or ending with `-`, not a Windows device name (`con`, `prn`, `aux`, `nul`, `com0`-`com9`, `lpt0`-`lpt9`). `EntryId::from_name` folds common accented Latin letters (`ç` to `c`, `ı` to `i`, ...), lowercases, turns every other run into one `-`, keeps at most 56 bytes and adds `-1` to a device name; `entry` if nothing is left. A new entry gets that id, or the id with `-2`, `-3`, ... when it was ever used: by a file in the library (readable or not) by a backup beside it (`<id>.toml.format1.bak`, `<id>.toml.unreadable.bak`), or by a file in `deleted/` (its stem). Ids never change and are never given to a second entry.
- **Names**: trimmed; 1 to `MAX_NAME` (64) characters; no control characters or text direction marks (U+200E, U+200F, U+202A-U+202E, U+2066-U+2069) (`BadName`); unique in the library, compared after lowercasing, without Unicode normalisation (`NameTaken`).
- `list()`: entries directly in the directory whose name is a valid id plus `.toml`, sorted by name ignoring case, from their envelopes (`peek`); files that cannot be read, including files of a newer format, and `.toml` files whose name is not an id are in `problems` with the reason, untouched, and their ids stay taken.
- `load(id)`, `find(name)`, `create(name, document) -> id`, `save(id, entry)` (existing entries only, `NotFound` otherwise; the name check runs only when the name changes; written under the `write` rules, so a newer entry or an ADR-0188 unsupported scene collection is refused and other broken entries are moved aside), `rename(id, name)` (id unchanged), `duplicate(id, name) -> id`. `Entry::new(name, document)`.
- `delete(id)`: moves the file to `deleted/<id>.toml` (or `<id>-N.toml` when taken) and returns the new path. Nothing is removed.
- `export_with(id, path, scrub)`: writes the entry, after `scrub` changed it (removing what belongs to this computer only), in the current format, to `path` under the `write` rules; a path inside the library directory is refused (`Invalid`). `export(id, path)` scrubs nothing.
- `import(path) -> (id, name)`: reads with upgrades; refuses newer formats and other kinds; names the entry after the file's `name`, else the file stem, else `Imported`, shortened to 64 characters; a clashing name becomes `Name 2`, `Name 3`, ..., shortened so it stays within 64 characters.
- `free_name(wanted) -> name` and `create_free(wanted, document) -> (id, name)`: the same naming rule for other importers (the OBS import, ADR-0131 decision 9).

### Writer lock

Every library write (`create`, `save`, `rename`, `duplicate`, `delete`, `import`) and `set_current` takes `&WriterLock` as proof. `UserData::try_lock() -> Result<Option<WriterLock>, DataError>` locks `user-data.lock` in the config directory (`Ok(None)` when another program holds it). Only the holder writes libraries and `current.toml`; a second app instance works read-only (on Windows and macOS a second launch for the same settings folder brings the running RBS forward instead, ADR-0181, so this is reached only on Linux and when an older build that takes no `instance.lock` is running); `rbs-cli` only reads. The holder sends every write through one writer thread, in order (ADR-0051 decision 8); the library itself does not order concurrent calls.

### Output profile (`OutputProfile`, `kind = "output-profile"`, format 1)

The body is a set of sections, each a TOML table; section names are lowercase ASCII letters, digits, `-`, `_` and `.`, and not `format`, `kind` or `name`. `get::<S>(section)` deserialises one (`Ok(None)` if absent, `Invalid` if it does not fit), `set(section, &value)` replaces one (must serialise to a table; refused with `Newer` when the section present has a higher integer `format_version`, `SECTION_VERSION`, than the new value), `remove(section)`. Unknown sections are kept on save. A section that does not load is left alone by the app until the user resets it. A profile never holds a secret.

### Scene format 31: group Scroll (ADR-0185)

**Implemented.** Independently reviewed 2026-11-25 (ADR-0185 decision 6);
loaded settings render through the compositor's group spans. A group in
`[[scenes.groups]]` may have `scrolls = [{ canvas, scroll }]`, with at most
one entry per canvas, sorted by canvas id on write. `canvas` is an existing
canvas id allowed by the scene's scope; `scroll` is the `layout.scroll` table
below without `on_return`. The settings have the same ranges and defaults as
item Scroll; an unknown key, duplicate or unknown canvas, scope violation,
non-finite or out-of-range value refuses the document. A missing `scrolls`
means no group Scroll on any canvas. A format 30 or older document containing
the field is refused. Write format 31 only while at least one group has a saved
Scroll; otherwise retain the existing lowest-format selection. An older reader
refuses format 31 without overwriting it. Runs, pause, live speed and cues are
never persisted. Removal and undo of a canvas, group or scene follow the
scene-model contract.

### Scene format 32: inactive scenes (ADR-0195)

An optional `active = false` on a `scenes` entry marks an inactive scene; the key
is never written for an active scene and an absent key means active. A document
writes format 32 only while at least one scene is inactive, so one that never uses
it stays readable by the previous build. A document older than 32 that carries the
key is refused. The panel filters (Show inactive scenes, source categories) are not
in the collection document: they are view state kept per collection (ADR-0195).

### Scene format 33: filter live values (ADR-0202)

An optional `live` table on a source's `filters` entry holds the values of the filter
type's live toggles (for example `live = { zoomed = true }` of Pointer zoom), beside
`settings` and winning over a key of the same name there. It is never written when
empty. A document writes format 33 only while at least one filter has a live value,
so one that never uses it stays readable by the previous build. A document older than
33 that carries the key is refused. The values are not undo steps (`filter.flip_live`,
control-api spec).

### Scene format 34: border gradient (ADR-0214)

A `border` table (of an item's `style` or of a per-canvas override) may carry
`color2` (a second sRGB colour) and `angle` (degrees, -360 to 360, 0 is top to
bottom): a linear gradient from `color` to `color2` across the item's box. `color2`
alone means angle 0; `angle` without `color2` is refused. A document writes format
34 only while at least one border has a gradient, so one with solid borders stays
readable by the previous build. A document older than 34 that carries either key is
refused.

### Scene format 35: moving border gradient (ADR-0214 phase 2)

A border with a gradient may also carry `anim` (`"slide"` or `"rotate"`) and
`anim_speed` (slide cycles per second, 0.05 to 4, default 0.25; rotate degrees per
second, 5 to 360, default 45). `anim_speed` without `anim`, `anim` without
`color2` and any other `anim` value are refused. A document writes format 35 only
while at least one gradient moves, so one without motion keeps format 34 or lower.
A document older than 35 that carries either key is refused.

### Scene format 36: sources left out of device sends (ADR-0246 decision 7)

A canvas may carry `left_out`, a list of `{source, sends}` (`sends`: the device send numbers, 1 or 2, the source is left out of). It sits beside the canvas's bus sends; an absent entry means the source is in every send, and deleting a source removes its entry. A document writes format 36 only while some source is left out, so one without keeps format 35 or lower; a document older than 36 that carries `left_out` is refused (an older build never overwrites such a file). Fixture `crates/rbs-user-data/tests/fixtures/documents/scene-collection/f36-show.toml`.

### Scene format 37: an item's show style (ADR-0252)

An item may carry `show_style = { enter = {...}, exit = {...} }`, how it appears and disappears for timed show and the eye. Each motion has `kind` (a type id: `cut`, `fade`, `slide` or `zoom`; another id is kept as written and drawn as a cut), `duration_ms` (0 to 5000, default 0), `easing` (`linear` or `ease-in-out`, default and omitted `ease-in-out`) and `direction` (`left`, `right`, `up` or `down`, default and omitted `left`; read only by `slide`). An unknown direction refuses the file. Absent means cut in and out. A document writes format 37 only while some item has a show style, so one without keeps format 36 or lower; a document older than 37 that carries `show_style` is refused (an older build never overwrites such a file). Fixture `crates/rbs-user-data/tests/fixtures/documents/scene-collection/f37-show.toml`.

### Scene format 38: the master chain (ADR-0092 decision 6a)

A canvas may carry `[[canvases.master_filters]]`, `main`'s audio filters, written exactly like a bus's `filters` (format 29) and run after the master volume and mute. A document writes format 38 only while some canvas has a master filter, so one without keeps format 37 or lower; a document older than 38 that carries `master_filters` is refused (an older build never overwrites such a file). Filter ids stay unique across sources, buses and master chains. Fixture `crates/rbs-user-data/tests/fixtures/documents/scene-collection/f38-show.toml`.

### Scene format 39: a group's opacity and Show and hide (ADR-0272)

A group in `[[scenes.groups]]` may carry `opacity` (0 to 1, default and omitted 1), multiplied with each member's own opacity when the scene is drawn, and `show_style`, an item `show_style` table (format 37) used by every member instead of its own while it is set. A value out of range, an invalid style, or a group with both a `show_style` and `scrolls` refuses the document. A document writes format 39 only while some group has an opacity below 1 or a `show_style`, so one without keeps format 38 or lower; a document older than 39 that carries either key is refused (an older build never overwrites such a file). Fixture `crates/rbs-user-data/tests/fixtures/documents/scene-collection/f39-show.toml`.

### Scene format 40: the item background (ADR-0274)

A layout's `style` (the item's own and each per-canvas override's) may carry a `background` table: `color` (`#rrggbb[aa]`), and for a gradient `color2`, `angle` (-360 to 360, default 0) and the border's motion keys `anim` (`slide` or `rotate`) and `anim_speed`; unknown keys, `angle` or `anim` without `color2`, and a speed out of range refuse the document. A document writes format 40 only while some item has a background, so one without keeps format 39 or lower; a document older than 40 that already carries a `background` table is refused. **Migration.** Reading a document older than 40 moves each text source's (`org.rbs.source.text`) `background` setting into a solid `background` table on the style of every layout and override of every item that shows the source, and removes the setting; padding stays a text setting. A source no item shows, or a value that is not a colour, keeps the key, which the text reader drops and reports (scene-sources/text.md). Saving such a document writes format 40. The migration runs on the last upgrade step only (from 39), and the refusal check runs on every step before it. Fixture `crates/rbs-user-data/tests/fixtures/documents/scene-collection/f40-show.toml`; tests `crates/rbs-user-data/tests/item_background.rs`.

### View state (`kind = "view-state"`, format 1, ADR-0195)

The Scenes and Sources list filters of one scene collection, in `view-state/<collection-id>.toml`, outside the collection so that sharing a collection never carries them. Keys: `show_inactive_scenes` (default true), `show_hidden_sources` (default true) and `hidden_source_categories` (category ids, lowercase `[a-z_]`, at most 32 bytes each and 64 entries). The file is at most 16 KiB. A missing or damaged file gives the defaults. Deleting the collection deletes it.

### Automation rules (`kind = "automation"`, format 1, ADR-0200 decision 10)

The automation rules of one scene collection, in `automation/<collection-id>.toml`, outside the collection so the scene format does not change and sharing a collection never carries them. Keys: `manual_hold_ms` (0 to 600 000, default 10 000), `paused` (default false: automation paused by `automation.pause`, kept across restarts) and `[[rule]]` tables in list order, at most 256, each with an integer `id` (0 to 2^32 - 1) unique in the file. The rest of a rule is read by `rbs-automation` ([automation spec](automation.md#rules)); this crate keeps each rule as a TOML table, so a rule this build cannot read is saved back unchanged. The file is at most 1 MiB. A missing file has no rules; a damaged file gives no rules and the reason, is left as it is, and is moved aside by the next write. Deleting the collection deletes it. Rules arriving by a future import arrive disabled.

### Scene collection document (`kind = "scene-collection"`, format 30)

The cumulative format selection below also chooses 31 when any group has saved
Scroll, as in the format section above.

`rbs_scene::SceneCollection` implements `Document`. Body:

| Key | Type | Notes |
| --- | --- | --- |
| `next` | table `canvas`, `source`, `scene`, `item`, `filter`, `group` (integers, default 0) | Next ids (`SceneCollection::id_counters`); `group` is format 30 |
| `canvases` | array of tables `id`, `name`, `width`, `height`, `frame_rate = [num, den]`, `program?`, `preview?`, `globals?`, `master?`, `layout_width?`, `layout_height?` | `program`, `preview` and `globals` (format 5, ADR-0065: the canvas's global scene) are scene ids; `master = { volume?, muted? }` (format 7, ADR-0081) is written only when it is not the default (`volume` 1, not muted); a `volume` out of `0..=1` refuses the document. `layout_width` and `layout_height` (format 15, ADR-0110) are the pixel space stored item boxes are in; both or neither; omitted when equal to `width` and `height`; absent means the canvas size |
| `glide` | table `duration_ms?` (400), `easing?` (`"ease-in-out"`) | Collection morph on a program-scene change (format 12, ADR-0100): `duration_ms` in `0..=5000`; `easing` is `"linear"` or `"ease-in-out"`; omitted keys take the defaults; written only when not the default |
| `transition` | table `kind?` (`"move"`), `direct?` (`"move"`), `fade?`, `swipe?`, `slide?`, `stinger?` | The collection transition (format 19, ADR-0128): `kind` (the kind in studio mode) is `"cut"`, `"fade"`, `"move"`, `"swipe"`, `"slide"` or `"stinger"` (format 21); `direct` (format 27, ADR-0153) is the kind outside studio mode, same values, written only when not Move; a format 26 or older document has none and switches with Move outside studio mode, one that has the key is refused, and a file is written as 27 only when `direct` is not Move; `stinger = { source?, cut_ms? }` (format 21, ADR-0140) names the media-file source and the user's cut point in ms, an unknown source refuses the document; `fade = { duration_ms, easing, via? }` with `via` a colour `"#rrggbb"` to fade through; `swipe` and `slide` are `{ duration_ms, easing, direction }` with `direction` `"left"`, `"right"`, `"up"` or `"down"`; durations in `0..=5000`, `easing` as for `glide`. Each part is written only when not its default, and the table only when something is (a kept missing kind counts as set). A `kind` or `direct` that names no built-in kind (a plugin's id, ADR-0221 decision 9) loads as Cut with the id kept in the collection's missing-transition table and one `warn!` line, and is written back unchanged; the Cut stand-in counts as Cut when the format version is picked; an empty value, a direction, a colour not of the form `#rrggbb` or a duration out of range refuses the document. Absent in format 19: Move; a format 18 or older document loads as Move, or Cut when its `glide.duration_ms` is 0, and one that has the key is refused |
| `sources` | array of tables `id`, `name`, `type`, `settings?`, `filters?`, `volume?` (1), `muted?` (false), `sync_offset_ms?` (0), `mixer_hidden?` (false), `monitor?` (`"off"`), `glide?`, `region?`, `chrome?`, `record_separately?`, `activity?` | `activity = { run?, on_return?, linger_s? }` (format 24, ADR-0152): `run` `"placed"`, `"shown"` or `"on_air"`, `on_return` `"continue"`, `"resume"` or `"restart"`, `linger_s` `0..=600`; each key absent is the type's default, and the table is written only when a key is set; an unknown spelling, an unknown key or a linger over 600 refuses the document, while a value the type does not allow loads (the binder reports `activity_unsupported` and uses the default); a format 23 or older file with `activity` is refused, and a file is written as 24 only when a source has one. Format 25 (ADR-0152 decision 10) moves a media source's `settings.restart_when_shown` into `activity.on_return` (true `"restart"`, false `"resume"`; a saved `on_return` wins) and drops the key when it reads a format 24 or older file; a value that is not a flag stays so the source reports it. A file is written as 25 only when a source has an `on_return`, because a format 24 build plays a film by the old key. Format 26 (ADR-0152 decision 10) moves a browser source's `settings.keep_running` into `activity.run` (true `"placed"`, false the type's default; a saved `run` wins) and drops the key when it reads a format 25 or older file; a value that is not a flag stays. A file is written as 26 only when a browser source has `run = "placed"`, because a format 25 build does not run a hidden page. `type` is the node type id; `volume` is a linear factor in `0..=1` (format 3, ADR-0059); `sync_offset_ms` an integer in `-200..=200` (format 4, ADR-0062); `mixer_hidden = true` keeps the source out of the Mixer, still heard (format 6, ADR-0080); `monitor` is `"only"` or `"also"` for a source heard on the monitor output (format 10, ADR-0097; other values refuse the document); `glide = { duration_ms, easing }` is an optional override of the collection glide for that source's slide (format 12, ADR-0100; same bounds and easing strings; written only when set); `region = [left, top, right, bottom]` is full-picture insets (format 14, ADR-0103; omitted when unset); `chrome = { top?, right?, bottom?, left?, fill? }` is display chrome (format 14, ADR-0104; `fill` is `"cover"` or `"fit"`, omitted when cover; only `org.rbs.source.display` may have it); `record_separately` is a table `video?`, `audio?`, `video_as?` (written as `[sources.record_separately]`) that marks that source for a file of its own (format 16, ADR-0086; either boolean, omitted when both are absent or false; an inline table loads too; a format older than 16 that contains the key is refused). `video_as` is `"image"` or `"video"`, the picture file's form (format 18, ADR-0117 decision 1); absent (or `"auto"`, which is never written) is automatic, it is written only with `video = true`, another value, or `"image"` or `"video"` without `video`, refuses the document, and a format older than 18 that contains it is refused; out of range refuses the document, as an out-of-range `volume` does |
| `sources.filters` | array of tables `id`, `type`, `enabled?` (default true), `settings?` | In order; built-in types keep numbers as floats and colours as `"#rrggbb"` / `"#rrggbbaa"` strings ([video-filters.md](video-filters.md)) |
| `scenes` | array of tables `id`, `name`, `canvas?`, `items?`, `audio?`, `transition_in?` | `canvas` = scope `Canvas(id)`; absent = `Shared`. `audio = { levels = [{ source, volume?, muted? }] }` is the scene's own levels (format 17, ADR-0091): absent is Shared levels, an empty table Own levels with no entries; a source listed twice, a source that does not exist or a volume outside `0..=1` refuses the document, and a format older than 17 that contains the key is refused. `transition_in = { kind?, duration_ms? }` (format 20, ADR-0135) is the transition into the scene: `kind` as for the collection `transition`, `duration_ms` in `0..=5000`; written only when one part is set, an empty table reads as absent; a kind no built-in has loads as Cut and keeps its id (`Scene::transition_in_missing`, written back unchanged, ADR-0221), an empty kind or a duration out of range refuses the document, and a format older than 20 that contains the key is refused |
| `scenes.items` | array of tables `id`, `source`, `visible?` (default true), `locked?` (default false, format 3), `show_for_ms?` (format 13, ADR-0105: `1..=600000`, omitted when unset), `layout`, `overrides?` | Bottom first. Legacy `scene` items are refused, not converted (ADR-0188). The timed-show cue itself is not in the file |
| `scenes.groups` | array of tables `id`, `name` | Format 30, creation order; format 31 adds optional per-canvas `scrolls` as specified above |
| `scenes.items.group` | integer or absent | Format 30 group id in the same scene; absent means ungrouped |
| `layout` | table `position = [x, y]`, `size = [w, h]`, `rotation?` (0), `crop? = [left, top, right, bottom]` (0s), `opacity?` (1), `style?`, `scroll?` | Pixels of the canvas layout space (ADR-0110); crop in source pixels. `scroll = { speed, direction?, gap?, repeat?, start?, fade?, ramp_ms? }` (format 23, ADR-0150): `speed` 1 to 4000 layout units per second (required), `direction` `"left"` (default), `"right"`, `"up"` or `"down"`, `gap` 0 to 16384 (0), `repeat` `"loop"` (default) or `"once"`, `start` `"inside"` (default) or `"outside"`, `fade` 0 to 2048 (0), `ramp_ms` 0 to 5000 (300), `on_return` `"restart"` (default) or `"continue"` (format 28, ADR-0152 decision 6); defaults are left out when written; a value out of range or an unknown name or key refuses the document |
| `layout.style` | table `shape?` (`"rectangle"` default, `"circle"`, `"ellipse"`, `"triangle"`, `"arrow"`), `radius?` (0; rectangles only), `border? = { width, color }`, `shadow? = { offset? = [x, y], blur?, color }` | Format 2 (ADR-0053). Box units; colours `"#rrggbb"` or `"#rrggbbaa"` (written as `#rrggbbaa`); a radius on another shape and colours in other forms are refused. `triangle` is an isosceles triangle with its tip on the top edge; `arrow` points at the right edge. An older build refuses a file that uses either |
| `overrides` | array of tables `canvas`, `layout` | At most one per canvas |
| `settings` | table of booleans, integers, floats and strings | Other TOML types are refused |

Format 1 to 11 documents without unsupported scene items load unchanged (format 2 only adds `style`, format 3 only adds `volume`, `muted` and `locked`, format 4 only adds `sync_offset_ms`, format 5 only adds `globals`, format 6 only adds `mixer_hidden`, format 7 only adds the canvas `master`, format 8 only adds the source `hints`: a table of strings, `target_app` and `target_title` for the app and title the source's target had, written only when not empty, other keys are kept as they are, ADR-0077, format 9 only adds the canvas `follow` and `fallback`: `follow` is a canvas id and `fallback` `{ scene = id }`, written only for a follower with a chosen scene, ADR-0093, format 10 only adds the source `monitor`, ADR-0097; an older document that has it is refused, format 11 only adds the canvas `order`: the scene ids in list order, written only when not empty, absent means id order, format 12 only adds the collection `glide` and optional per-source `glide`, ADR-0100; absent means 400 ms and ease-in-out, format 13 only adds the optional item `show_for_ms`, ADR-0105; an older document that has it is refused, format 14 adds the optional source `region` and `chrome`, ADR-0103 and ADR-0104, format 15 adds the optional canvas `layout_width` and `layout_height`, ADR-0110; absent means the canvas size, and an older document that has them is refused, format 16 adds the optional source `record_separately`, ADR-0086; absent means the source is only in the master recording, and an older document that has it is refused, format 17 adds the optional scene `audio`, ADR-0091; absent means Shared levels, and an older document that has it is refused, format 18 adds the optional `record_separately.video_as`, ADR-0117; absent means automatic, and an older document that has it is refused, format 19 adds the optional collection `transition`, ADR-0128; a format 18 or older document is a format 19 document whose transition is Move, or Cut when its glide is 0 ms, format 20 adds the optional scene `transition_in`, ADR-0135; an older document that has it is refused, format 21 adds the Stinger kind and the optional `transition.stinger`, ADR-0140; an older document that has `transition.stinger` is refused, format 22 adds the browser page settings of ADR-0132 and ADR-0149 to a browser source's `settings` (`css`, `reload_on_file_change`, `keep_signed_in`, `profile_id`, `reload_every_s`, `script`, `script_on_load`, `script_every_s`, `zoom_percent`, `keep_running`, `retry_on_error`); absent means their defaults, format 23 adds the optional layout `scroll`, ADR-0150; an older document with a `scroll` in an item layout or override is refused; formats 24 to 26 are under `sources` above; format 27 adds the optional `transition.direct`, ADR-0153; an older document that has it is refused; format 28 adds the optional scroll `on_return`, ADR-0152 decision 6, written only when `continue`, and a file is written as 28 only when a scroll continues; format 29 adds the optional canvas `buses` (`[[canvases.buses]]` with `id`, `name`, optional `master = { volume?, muted? }` and `filters` like a source's) and `sends` (`[[canvases.sends]]` with `source`, `bus` (0 is `main`) and `level`, only levels that differ from the default) and `next.bus`, ADR-0170; an older document that has any of them is refused, and a file is written as 29 only when a bus was ever added); the app writes format 15 unless a source records separately, then format 16, format 17 when a scene is in Own levels, format 18 when a source's picture form is not automatic, format 19 when the transition is not the default or the glide is 0 ms (so it is not read back as Cut), format 20 when a scene has a `transition_in`, format 21 when the collection or a scene uses Stinger or the stinger settings are not the default, format 22 when a browser source stores a page setting, and format 23 when a layout (default or per-canvas) scrolls. Format 30 adds groups (ADR-0182): the optional scene table `[[scenes.groups]]` (`id`, `name`), the optional item key `group` and `next.group`; a file is written as 30 only when a group exists or was ever made, so older builds still load other files, and they refuse a file with groups. A build that knows only an older format refuses a newer file without touching it (ADR-0053 decision 11, ADR-0059, ADR-0062, ADR-0065, ADR-0080, ADR-0081, ADR-0097, ADR-0100, ADR-0105, ADR-0110, ADR-0086). Defaults are left out when written. Floats are written as the shortest decimal that reads back as the same `f32` (`0.1`, not `0.10000000149011612`). Unknown keys are refused. Loading builds the model and calls `SceneCollection::from_parts(canvases, sources, scenes, counters)`, which:

- trims names like edits do;
- refuses two canvases, sources, scenes or items (across all scenes) with one id (`SceneError::DuplicateId`), and filter ids used twice (`DuplicateFilter`);
- refuses canvases larger than `MAX_CANVAS_SIDE` (16384) pixels on a side (`CanvasTooLarge`) or faster than `MAX_FRAME_RATE` (1000) frames per second (`FrameRateTooHigh`), like edits;
- raises each counter above the highest id in use (`IdsExhausted` if an id is `u32::MAX`), so a document with stale counters never makes the collection reuse an id it holds;
- checks every invariant of the [scene model spec](scene-model.md#invariants).

A document that fails any of these is `DataError::Invalid` with the reason.
Ordinarily a change that makes the loader refuse data an earlier build accepted
needs a new `format` with an `upgrade` step that repairs the data (ADR-0051
decision 6). ADR-0188 is an owner-approved exception: no format number or
repair is added solely for rejecting scene items.

**ADR-0188 document contract.** A nested-scene item in
any supported document format, including older formats, is refused as
`DataError::Invalid(BodyError::Scene(SceneError::NestingUnsupported))`, with
the reason "Scenes cannot be placed inside other scenes." Model loading checks
this before other model invariants. Documents without scene items continue to
load under the existing version and validation rules. The reader and upgrades
must not remove or flatten the items. No format number is added for this
change; conditional format selection, including 31 for group Scroll, remains
unchanged. Older readers can read supported files at formats they know; older
software can still create files that this version rejects.

`to_body` validates before producing a body and returns
`BodyError::Scene(SceneError::NestingUnsupported)` for an unsupported value.
On that failure `render`, `write`, and `write_known` do not back up, move,
replace or write any file. Likewise, a write encountering an existing document
with a nested-scene item refuses without moving, backing up or overwriting it.
Startup reports the error and leaves the file untouched. A collection switch
loads and validates the target before closing views or changing the running
studio or selected collection id; on failure the original selection, collection
and runtime remain, pending clears and the error line reports the refusal.

### Guest share STUN servers (ADR-0139 decision 7)

A guest share (`guest.share`) asks these public STUN servers for its public address unless it is local only: `stun.l.google.com:19302` and `stun.cloudflare.com:3478`. No STUN query happens before *Share*. The list is built in for now (`rbs-studio-host` `guest_share::DEFAULT_STUN_SERVERS`); the saved setting, with an empty list meaning local network only, comes with the guest settings UI.

## Errors and failure behaviour

`DataError` (non-exhaustive): `Io`, `Syntax`, `NoVersion`, `WrongKind { found, expected }`, `Newer { found, supported }`, `Invalid(BodyError)`, `BadName(reason)`, `NameTaken(name)`, `NotFound(id)`. Nothing panics.

`BodyError` (non-exhaustive) says why contents are not valid; its text is the reason shown to the user: `Shape(reason)` (a key unknown or missing, or a value of the wrong type: the TOML reader's reason), `Value(reason)` (a value breaks a rule of the kind, named in the reason), `Encode(reason)`, `NotATable`, `NameNotText`, `NoUpgrade(format)` (no step from that format), `LaterKey { found, keys, since }` (an older file uses keys only format `since` has; refused, not upgraded), `ReservedKey(key)`, `WriteFormat { format, newest }`, `TooLarge { size, max }` (reading), `WouldBeTooLarge { size, max }` (writing), `Scene(SceneError)` (the loader or serializer rejected a scene collection), `Theme(ThemeBodyError)` and `Shortcuts(ShortcutsDocError)` (the `rbs-ui` checks). No library function returns a `String` error (quality plan WP-10). A file that cannot be read is reported and left as it is; the caller decides what to use instead (the app: the defaults, with a note, and it does not overwrite the file).

## Performance requirements

User-paced; never on a hot path. The app saves collections on a writer thread (ADR-0051 decision 8). A collection save waits 1 s after the last change before it is written (`rbs-app` `user_session::COLLECTION_DELAY`), at most 5 s after the first change it holds (`COLLECTION_MAX_DELAY`), so a drag, a fader move or a run of nudges is one write with its fsyncs instead of one per step (perf audit G-03). It waits only while nothing is queued behind it: a switch, rename, delete, import, `current.toml` write, flush or close writes it first, in order. A crash can lose at most the changes of that window. A save that fails (a file another program holds longer than the rename retry, a full disk, a network folder that dropped) is kept and tried again on the writer thread, 2 s after it failed and twice as long after each failure in a row, up to 30 s (`RETRY_FIRST_WAIT`, `RETRY_MAX_WAIT`), so the newest state reaches the disk without a further edit; a newer save of the same entry replaces it, and a save whose entry no longer exists (deleted since) is dropped. This holds for collection, output profile and `current.toml` saves; tasks report their own errors. The failure is reported once for failures in a row with the same reason, not on every try. A flush or close (quit, switch) tries each kept save once more at once and returns when it fails again, so it takes no longer than writing each save once. A switch reads the profile or collection it uses on that thread too, behind every save asked for before, and the window awaits it (`user_session::load_profile_later`, `load_collection_later`; docs/architecture/threads.md); one switch reads at a time. Measured by `slow_save_cost_of_a_large_collection` (release): 2000 sources and items save in about 45 ms and load in about 25 ms; a library of 20 such collections lists in about 4 ms. Nothing runs while the user does nothing: no watching, no polling (P13).

## Conformance tests

`crates/rbs-user-data/tests`:

- `document.rs`: round trip with format, kind and name; step-by-step upgrades; newer formats, other kinds, missing or bad versions, invalid TOML and bodies refused; writes never replace a newer file (also one this build cannot parse) and back up an older one once; unreadable files moved aside, no temporary files left; the known writer parses only files it did not write and leaves an unchanged file in place; the format line scan; the size limit; reserved keys.
- `library.rs`: ids from names (accents, other scripts, length, device names) and id validation; ids never reused after delete; saves over newer and broken entries (also entries broken only in their body, whose backup keeps the id taken); documents too large to read back are never written; export scrub and no export into the library; newer sections not replaced; the writer lock; create, list, load, save, find; unique names ignoring case and name checks; rename keeps the id, duplicate gets a new one; delete moves to `deleted/` and keeps every copy; unreadable and newer files reported, kept and their ids taken; export and import, also into another user's data, numbered names on a clash (within 64 characters), other kinds refused, unnamed files named after the file; profile sections typed with unknown ones kept; `current.toml` round trip and unreadable selection.
- `scenes.rs`: a collection with two canvases, canvas-scoped scenes, filters, every setting type, overrides, crop, rotation, opacity, hidden items and studio mode round-trips exactly, with counters and stable text; the documented example loads; every scene model invariant is checked on load (including overrides for canvases that cannot show the scene, duplicate filters, canvas and frame rate bounds, exhausted ids); every state of a 200-step deterministic edit sequence round-trips with its counters; invalid documents (unknown keys, frame rate, empty canvas, items placing nothing, two things or a missing source, non-finite or out-of-range layouts and settings, non-plain settings, bad type ids, blank names, duplicate ids, two overrides for one canvas, scope violations) are refused with a reason; collections live in their own library and profiles are not imported as collections. ADR-0188 tests cover refusal of nested items in old and current formats, error precedence, serializer refusal before any write or backup, and startup and collection-switch preservation.

`crates/rbs-scene/tests/collection.rs`: `from_parts` rebuilds an equal collection with its counters, raises stale counters and trims names, and refuses duplicate ids and broken invariants.

The loader and writer refusal tests are in `tests/nesting_refusal.rs`.
Collection-switch and startup refusal also have focused app and studio-host
tests.
