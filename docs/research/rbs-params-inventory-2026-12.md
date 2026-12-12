# Settings and lists outside `rbs-params` (inventory, 2026-12-03)

Goal (owner, 2026-12-03): every source's settings go through one `rbs-params` schema, and the option lists the UI and the system show come from one place (a schema or a registry), not from lists written into `.slint` files or repeated in several crates. This file lists what does not do that yet, as of `main` at `d292bab`. Line numbers are from that commit.

Legend: **schema** = settings described by `rbs_params::Field`s; **keys** = plain keys checked by hand; **inline list** = an option list written in a `.slint` file; **Rust list** = a `const` list or an enum `ALL` in Rust (one place, but not a schema).

## 1. Source types (14 built-in, `crates/rbs-sources/src/types.rs:40`)

| Type | Today | Where the keys, checks and lists are | UI |
| --- | --- | --- | --- |
| `display`, `window` | keys | `types.rs` `keys` (`cursor`, `width`, `height`, `fps`); checks in `registry.rs:583` `validate_settings`; option keys `registry.rs:547` | Source settings window: `settings_choices.rs:9` `STANDARD_RATES` (Rust list), mode and rate lists built in `settings_choices.rs` |
| `application` | keys | as above plus `menu_bar`, `window_shadows` (spec says "plain keys until the type has an `rbs-params` schema") | same window, switches |
| `camera` | keys | `width`, `height`, `fps`, `color_matrix`, `color_range`; colour values checked in `registry.rs:670` `camera_color` | `source_settings.slint:556` and `:570` inline lists (Automatic, Rec. 709, Rec. 601 / Automatic, Limited, Full) repeat the values of `camera_color`; modes come from the device (runtime list) |
| `audio-input`, `application-audio` | keys | `adapter`, `target` only | target picker |
| `audio-output` | keys | `exclude_own_process` (`types.rs` keys) | Capture audio too companion |
| `image` | keys | `path`, `sample`, `box_width`, `box_height`; samples `still.rs:185` `SAMPLES` (Rust list) | Library: `studio.slint:5722` inline list (Background, Frame) |
| `color` | keys | `color`, `color2`, `angle`, `width`, `height`, `box_*`, `filled`; colours parsed by `still.rs:20` `parse_color`, which accepts more forms (no `#`, spaces) than `rbs_params::parse_color` | shape list `studio.slint:2680` inline (Rectangle ... Arrow) is an item attribute (`rbs_scene::model::Shape`, `model.rs:1247`) |
| `media` | keys | `media_settings.rs:12` `validate_media` (`path`, `loop`, `restart_when_shown`, `start_ms`, `end_ms`) | `studio.slint:4064`-`4065` inline activity lists (While shown / Only on air; Start over / Resume / Continue) |
| `browser` | keys | `browser.rs:186` `BROWSER_KEYS` (16 keys), `:208` live keys, `:235` network keys, `:394` `validate_browser` (ranges written in code: fps 1-60, reload 0 or 10-86400 s, zoom 25-500 %, CSS 64 KiB, script 32 KiB) | `browser_fields.slint:150` inline reload list (Off, 5 s ... 5 min), `:216` (Web address / Local file), `:439`-`440` inline activity lists; `browser_props.rs` |
| `text` | keys | `text.rs:20` `TEXT_KEYS` (33 keys; `target` is the countdown's time of day, not a picker target), `:225` `validate_text`, `:244` `read_text_lenient`; kinds `text.rs` `TextKind` | `studio.slint:4347` inline kind list (repeats `TextKind`), `:4416` countdown mode, `:4524` alignment; `text_props.rs:16` `KINDS`, `:26`-`:33` defaults for outline, shadow, background, countdown |
| `slideshow` | **schema** (8 fields) + keys | `slideshow.rs:47` `FIELDS`; `folder`, `width`, `height` outside the schema (no text or integer field kind) | generic schema form (`slides.rs`) |
| `guest` | **schema** (3 fields) + keys | `guest/settings.rs:17` `FIELDS`; `name` outside (no text kind) | generic schema form |

Per-type behaviour is chosen by `match class_of(type_id)` in `registry.rs` (`:352` live settings, `:359` live keys, `:380` activity, `:475` known keys, `:547` option keys, `:583` validation, and five more at `:1076`-`:1261`). ADR-0162 step 2 replaces these with a source type registry; it is not started.

The control API has `filter.types` (fields of each filter type, `rbs-api/src/types.rs:298` `FilterField`) but nothing like it for sources: `source.set_settings` takes free keys, so an AI client or Stream Deck cannot learn a source's settings, ranges or options.

The OBS importer writes source keys by hand (`rbs-import-obs/src/mappers/sources.rs:164`-`:600`, `slideshow.rs:171`).

## 2. What `rbs-params` lacks for sources

`FieldKind` has Number (stored as Float), Color, Toggle, Choice (fixed `&'static` options) and Source. Sources also need:

- **Numbers that keep their stored type.** `filter_settings` writes every Number as `Float` and every field, defaults included; source settings are sparse, and the API patch (`rbs-studio-host/src/studio_host/source_settings.rs:289`) and the text panel (`text_props.rs:146`) store whole numbers as `Int`, even in keys that hold fractions (`letter_spacing`).
- **Text** (URL, CSS, script, text content, font family, file and folder paths, a guest's name, a countdown's time of day), with a length limit and a hint (single line, multi line, path, URL).
- **Choices whose options are known only at run time** (camera modes, frame rates of a mode, fonts, targets, kept browser profiles).
- **Two keys set together** (`width` and `height`) and **optional values** (absent = Automatic for a camera's colour, absent = the canvas size).

The automation thread (ADR-0200 phase 1) is adding a "document values" layer to `rbs-params` (text, scene and source lists, time, weekdays) without changing `Values`. Sources should build on it, not add a second one.

## 3. Item attributes with inline lists (not source settings)

Scroll direction, repeat, fade side, return (`studio.slint:3026`, `:3082`, `:3092`, `:3107`, and again `:5013`, `:5066`, `:5076`), glide easing (`source_options.slint:246`, `main_window.slint:791`, `:815`, `:839`, `studio_settings.slint:1445`: the same Linear / Ease in-out list five times), canvas choice (`studio.slint:4974`, `:5166`), record separately forms (`source_options.slint:167`, `:176`), scope (`source_settings.slint:651`). These map to enums in `rbs-scene` (`Shape`, `ScrollDirection`, ...), so each list exists twice: once in Rust, once in `.slint`.

## 4. Application settings lists

Already in Rust, one place each (fine as a source, but not a schema): `canvas_profile.rs:18` sizes, `:51` rates; `record_profile.rs:23` audio kbps, `:26` video kbps, `:75` keyframes, `:89` output long sides, `:360` / `:366` PCM and FLAC labels; `encoder_form.rs:167` presets (enum `ALL`); `vcam_settings.rs:18` sizes, `:20` rates; `replay_page.rs:19` memory steps; `guest_settings.rs:14` lifetimes; `guest_page/returns.rs:19` delays.

Inline in `.slint`: transitions `main_window.slint:468` and `:1055` (repeats `TransitionKind`, `rbs-scene/src/model.rs:653`), log levels `studio_settings.slint:2306` and `:2354` (repeats the log level enum), edit-marker formats `:490`, last-frame / silence choices `:1068`, `:1096`, close behaviour `:1339`, experience level `:1466`, API scopes `:1674`, vertical sizes `components.slint:5308` (`1080x1920`, `720x1280` written in UI), vertical layout `:5371`, theme `:5151`, effects `appearance.slint:367`, density `:664`, guest network / speakers / return (`guests.slint:163`, `:183`, `:285`), guest canvas (`guest.slint:465`), paste mode (`attributes.slint:86`). `overlay_probe.slint` is a test probe and stays as it is.

## 5. Translation

Labels written in `.slint` are wrapped in `@tr`, so a later Turkish UI can translate them. Labels that come from Rust (filter fields today, and every list moved by this work) have no translation step yet. Moving a list out of `.slint` must keep its labels translatable later: the schema labels are English text that a future catalogue can key on.
