# Spec: Settings schema (`rbs-params`)

- Status: Draft
- Owner crate(s): `rbs-params`
- Related ADRs: [0082](../adr/0082-audio-filter-chains-on-sources.md), [0162](../adr/0162-extension-ready-registries-and-plugin-order.md), [0200](../adr/0200-automation-rules-and-scene-switcher.md)
- Related specs: [audio-filters.md](audio-filters.md), [video-filters.md](video-filters.md), [automation.md](automation.md)

## Purpose

One schema for every kind of setting (rule 19). `Field` and `Values` are the real-time layer, used by audio and video filters (`Values` is fixed size, `Copy`, no allocation; contract in [audio-filters.md](audio-filters.md)). Document fields, below, describe settings kept in files or control API calls. The crate has no dependencies (P1).

## Schema text (ADR-0162 step 1)

A schema may be compiled in or read at run time (a plugin's manifest, ADR-0162 step 3), so its text is `rbs_params::Text = Cow<'static, str>`: borrowed for a compiled-in schema, owned for one read at run time, never leaked.

- `Field::{key, label, help}`, `FieldKind::Number::unit`, `FieldKind::Choice::default` and the key of `Field::shown_when` are `Text`. `FieldKind::Choice::options` is `Options`: `Static(&'static [(&str, &str)])` or `Owned(Vec<(String, String)>)`, read with `len`, `get`, `key`, `position` and `iter`. `Field` and `FieldKind` are `Clone`, not `Copy`; the `const` constructors and builders are unchanged, so a compiled-in schema is still a `static` or `const` list.
- `Schema::fields(&self) -> &[Field]` borrows from the schema; `[Field]`, `&[Field]` and `Vec<Field>` are schemas. `Values::to_pairs` returns keys borrowed from the schema. `ParamError::{WrongKind, OutOfRange, UnknownChoice}` carry the key as `Text`.
- `Values` and `Value` hold no text and stay fixed size and `Copy`, so the parameter channel (ADR-0023) and the real-time path do not change.
- `DocField::from_static(&Field)` makes a document field from a compiled-in field in a `const` item (the run-time fields of a source type's document schema); a field that owns its text fails the build there.
- The `const` builders `with_help` and `shown_when` are for compiled-in fields (they cannot free the value they replace); a schema read at run time sets those fields directly.

## Document fields (`rbs_params::doc`)

Owner, 2026-12-03: every source's settings will move to `rbs-params`; automation trigger and condition types are the first users (ADR-0200 decision 12, [automation.md](automation.md)). Nothing here changes the real-time layer.

`Field` and `Values` stay the real-time layer (`Values` fixed size and `Copy`). Settings that live in a file or a control API call use document fields instead, in the same crate (owner, 2026-12-03: every source's settings will move to `rbs-params`; automation trigger and condition types are the first users, `automation.md`).

- `DocField { key, label, kind, help, optional, required, shown_when, shown_also, pair, option, suggest }`; at most 48 per schema (the text source stores 33 keys, ADR-0213). `optional`: may be left out, absent means Automatic. `required`: must be given, no default is taken. Not both. `shown_when: (choice key, option key)`, by key so reordering options changes nothing; `shown_also` lists further option keys of that choice that also show the field (builder `shown_when_any`, protocol 1.173). `check_doc_fields` checks keys, ranges, defaults (a text default against its hint), limits and that `shown_when` names an earlier plain choice and option keys of it (also every `shown_also` key).
- `DocKind`: `plain` (a real-time kind: number stored as a float, colour as `#rrggbb[aa]`, toggle, fixed choice stored by key, source id), `int` (whole number stored as an integer), `text` (max length up to 65 536 characters and a hint: single line, multi line, path, URL, secret; single-line kinds, secret included, refuse control characters), `host_choice` (options the host supplies at run time from a named list, stored by key of at most 256 characters; the schema checks only that a key is given), `scene`, `scenes` / `sources` (ids without repeats, up to 256), `time_of_day` (`"HH:MM"` or `"HH:MM:SS"`) and `weekdays` (a list of `mon` ... `sun`, at least one, no repeats).
- **`TextHint::Secret`** (ADR-0275 decision 5; additive, `TextHint` is `#[non_exhaustive]`). A single-line text whose value is a credential (an SRT stream id or passphrase). It is **write-only**: a host never stores the value in the document and never shows it in an answer, a log or an undo record; it keeps the value in its credential store and writes plain markers beside it (`has_passphrase`, `has_stream_id`), which are what the window and the control API read. The window shows a password box with a *Saved* state and a reveal action that reads the store only when pressed. A secret field has no default other than `""`. Limits the text kind cannot say (the passphrase's 10 to 79 bytes, the stream id's 512 bytes) are checked by the host when a value is set, with a test. Callers that name hints map it: `rbs-automation` `describe.rs` `hint_name` gains a `secret` arm (an unknown hint still falls back to `single_line`). A plugin source gets the same kind and a host secrets service (rule 19). Built 2026-12-20 (`rbs-params`, the `rbs-automation` arm; `check_doc_fields` refuses a secret with a default).
- `Raw` (bool, integer, float, text, list; `#[non_exhaustive]`, so a later map form is not a break) is what a document or call holds; callers map JSON or TOML onto it, so the crate keeps no dependencies. There is no null: a left-out key is absent.
- `parse(fields, raw) -> DocValues`: an unknown key, a wrong kind or a value out of range is a `DocError { key, reason }`. A left-out field takes its default, a left-out required field is refused (`must be given`); an `optional` field, or a kind without a default (host choice, scene, source), stays absent, which means Automatic. A float with no fraction is accepted for an `int`. `DocValue::to_raw` writes a value back in the form it was read (a number as its shortest text). A key given twice: the first value counts.
- Source settings (ADR-0213 decision 3):
  - `pair` (`paired_with(key)`): two optional `int` fields that name each other are set together or not at all (a width with its height). `parse` refuses half a pair; `check_doc_fields` refuses a pair that is not two optional whole-number fields naming each other.
  - `option` (`option()`): an option key of ADR-0133 (Reset source and Paste attributes may change it); a field without it is an identity key.
  - `suggest` (`suggest(list)`, ADR-0213 decision 8): the name of a list of values a running host can suggest for the field (`camera_modes`, `camera_rates`, `fonts`), which `source.field_options` gives. Unlike `host_choice` it does not bind: the field keeps its own kind and range and any valid value is accepted.
  - `parse_lenient(fields, raw) -> (DocValues, adjusted keys)`: for reading a saved document to run it; never refuses. Unknown keys are ignored, out-of-range numbers clamped, a text too long cut to its first `max_len` characters (if what is left is valid; ADR-0213 step d), a value of the wrong kind falls back as if left out (the default, or absent), a missing required field stays absent, and a pair with one half missing or unusable drops both halves (judged after each value is checked). The adjusted keys are returned once each, for one log line. The document is not changed by it.
  - `check_patch(fields, set, removed, merged) -> DocValues`: for an edit; a key both set and removed is refused, and a key set twice counts once (the first); checks only the keys the edit sets or removes (set keys must be fields with valid values, a removed key must not be required, a pair the edit touches must be whole in `merged`, the settings after the edit) and returns the set keys only, with no defaults. Keys the edit leaves alone, unknown or out of range, never block it.
  - `rbs_params::parse_color` is the one colour parser for filters and sources: spaces around it are ignored, leading `#` characters are dropped (none, one, or more as old source documents may hold), then 6 or 8 hex digits, each checked (no sign). `rbs_api::types::parse_color` stays separate and strict (`#` required): the control API's item style format is a published contract, and `rbs-api` does not depend on `rbs-params`.

## Number limits in the UI

Every number a user types has one declared range, shared by the model, the control API,
file load and the field that shows it:

- Source and filter settings: the `min`/`max` of the `rbs-params` schema field
  (`rbs_sources::schema::field_range` reads it for a UI field).
- Scene style and layout (border, corner radius, scroll, glide and transition durations,
  sync offset, box, crop, countdown minutes): `rbs_scene::limits`, which uses the
  constants of `rbs_scene::model`.
- Automation rule numbers: constants in `rbs_automation::rule` (`MAX_COOLDOWN_MS`,
  `MAX_DELAY_MS`, `MIN_PRIORITY`, `MAX_PRIORITY`).
- Settings pages: the range their host module declares (`loudness_settings`, marker lead).

A `.slint` field never writes a range as a literal. It sets `NumberField.minimum` and
`maximum` from `Sources.limit-min("<key>")` and `limit-max` (`Rule.limit-min` in the rule
dialog); the key is `<area>.<field>` for a source schema, rule or settings number
(`text.size`, `rule.cooldown_s`) or a name in `rbs_scene::limits::KEYS`. The field holds a
typed, stepped or dragged value to the range before it reports it. A Rust handler that
receives the value clamps it again. The test `slint_limit_keys_are_declared`
(`rbs-app`, `source_list_calls.rs`) fails when a `.slint` file asks for a key nothing
declares or a declared key no field uses. A field that refuses a value with a sentence
(output sizes) is the other style and keeps its note.

## Review


Independent AI review, 2026-12-03 (rule 11): changes requested; resolved in the same change: required fields (`required`), `Raw` and `DocError` non-exhaustive, `shown_when` by option key, weekday repeats refused, host-choice key length capped, text defaults checked against the hint, numbers written as their shortest text, this spec moved out of `audio-filters.md`.

ADR-0213 additions (pair, option, `parse_lenient`, `check_patch`, 48 fields, one colour parser), independent AI review, 2026-12-03: changes requested; resolved in the same change: a pair with one unusable half now drops both halves (pairs judged after checking), `##rrggbb` keeps loading as before (no narrowing beyond the `+` sign), `check_patch` refuses a key both set and removed and takes the first of a repeated key, adjusted keys are listed once, the API's strict parser is named as separate, and tests cover a bad pair half, colours in the lenient and strict reads, and removing one half of a pair.

