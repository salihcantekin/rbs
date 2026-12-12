# ADR-0215: Message ids for text from the host

- Status: Accepted
- Date: 2026-12-04
- Deciders: Salih (owner)
- Builds on: ADR-0011 (English-only repository, user text through the i18n system), ADR-0022 decision 4 (`rbs-ui` is toolkit-neutral), ADR-0158 (diagnostics log), ADR-0159 (the studio host crate), ADR-0163 (one command path), ADR-0213 decision 9 (labels collected for a later catalogue)
- Supersedes in part (the translation format only, decision 8; each decision otherwise stays): ADR-0022 requirement 4 and re-evaluation trigger 4, where they name Project Fluent; ADR-0035 decision 5, "one Fluent message with selectors" (now three catalogue messages: `meter.level` with an `Int` in whole dBFS, `meter.silent` and `meter.clipped`); ADR-0050 decision 1, "title and tooltip (Fluent messages)" (now catalogue or `@tr` messages). Also edited by this change: UI principle U8 in `docs/ui/principles.md`, `ui-design-system.md` (requirement 4), `settings-search.md` (translated titles) and the `ui-review` skill item 8. `plugin-sdk.md` (status Draft, nothing shipped) keeps its i18n line until the plugin loader's own ADR decides how a plugin supplies its messages; this ADR does not cover plugins.

## Context

Text a user sees comes from two places. The `.slint` files write it with Slint's `@tr("...")` (2,175 uses, all in `crates/rbs-app/ui`), but no translation is set up today: no `.po` files, no Slint gettext or bundled-translation feature in any `Cargo.toml` or `build.rs`, so every string is shown in English. The studio host (`rbs-studio-host`) and the OBS importer (`rbs-import-obs`) build the rest as finished English sentences: 337 sentence-shaped literals in `rbs-studio-host/src` (code-health audit 2026-12-04; command in Consequences) and about 94 in `rbs-import-obs` (`ReportEntry { reason, hint }`, `report.rs`). They reach the window as:

- `Refusal::{NotFound, Invalid, Conflict, Failed}(String)` (`studio_host/refusal.rs`), sent to the window as `Update::Error(String)` or, for window actions that go through the control API (ADR-0163), as `Update::ApiAnswer { result: Err(ApiError) }`, where the window shows `ApiError::message` (for example `automation_rule.rs`, `guest_page.rs`);
- `RecordingUpdate::NotStarted(String)` and `failure`, the stream updates' failure text, the stream-key results (`Result<bool, String>`);
- the OBS import report, in the window and in the control API (`rbs-api` `types/obs_import.rs`, `reason` and `hint` strings);
- `SessionError`, `DataError` and `KeyStoreError` turned into text.

A finished sentence cannot be translated: "There is no scene 7." has the number inside it. It also keeps wording out of the UI layer's glossary checks (U13), and the Turkish UI (a next candidate) would touch every site again.

Constraints: the studio host must not depend on a UI toolkit (ADR-0159, `check-layers`); it may depend on `rbs-ui` (class `Ui`, which itself depends on no workspace crate), and `rbs-import-obs` (class `Import`) may too. `rbs-api` (class `Control`) may depend only on core and serde crates, so it cannot hold a `rbs-ui` type. The control API must keep a readable English `error.message`. No visible change is allowed in this work (rule 16). The diagnostics log stays English and never carries setting payloads or secrets (ADR-0158).

## Decision

1. **The host sends a message, not a sentence.** Every user-facing sentence that `rbs-studio-host` or `rbs-import-obs` produces is a `rbs_ui::text::Message`: a message id plus typed arguments. These carry a `Message` instead of a `String`: `Refusal`'s four variants, `Update::Error`, `RecordingUpdate::NotStarted` and `failure`, the stream updates' failure text, the stream-key results, `ReportEntry::reason` and `hint`, and the text made from `SessionError`, `DataError` and `KeyStoreError`. Neither crate builds a user-facing sentence with a string literal or `format!`. Text for the diagnostics log and `Debug` output is not user-facing and stays as it is.
2. **The catalogue lives in `rbs-ui`.** A module `rbs_ui::text` holds one table: for each message a stable id, its English template, and its arguments' names and kinds. A declarative macro generates a `MessageId` enum and one typed constructor per message (`Message::scene_not_found(id)`). `Message` is `Clone`, `Eq`, and serde serialisable and deserialisable as `{ "id": "...", "args": { ... } }`, with `serde` as `rbs-ui`'s only needed dependency (already present). The user-facing English of these crates exists only in this table.
3. **Errors of other crates map in the host.** A crate's typed error (`rbs_scene::SceneError`, the errors code-health C5 adds such as `rbs_automation::error`) keeps its English `Display` for logs and stays free of `rbs-ui`. The host maps it with a function (`fn message_of(e: &SceneError) -> Message`, as `support.rs` `edit_error` does today), not with a `From` impl. The table is the user text; a `Display` is log text and may differ. Today's tests that compare `Refusal::text()` with `SceneError::to_string()` become tests that every variant maps to a message.
4. **Ids are stable.** An id is lower case, dot-separated by area, with hyphens inside a part (`scene.not-found`). Rewording a template keeps the id; a message whose meaning changes gets a new id; an id is never reused. Ids always contain a dot, so they never equal a Slint component name.
5. **Arguments are typed.** An argument is one of: `Name` (text the user typed: a source, scene or file name; inserted as it is), `Count` (a whole number that picks the plural form; at most one per message), `Int` (any other whole number), `Number` (a decimal held as an integer and a count of decimals, so `Message` stays `Eq`; formatted by the locale), `Duration` (milliseconds), `Bytes`, `Shortcut` (a key chord, shown with the platform's key names), `Path`, `Detail` (text from the operating system or a library, such as an I/O error; inserted as it is), and `Message` (another message, rendered first). A new kind is a change to this ADR. Templates name their arguments (`"There is no scene {id}."`); a unit test checks that each template uses exactly the arguments its constructor declares. A template with a `Count` has a singular and a plural form. gettext has no select, so text that picks between cases (Fluent selectors) becomes separate ids, one per case. No argument may hold a secret (a stream key, a token, a password): no constructor takes one.
6. **The control API carries the id beside the English text.** A refused request keeps `error.message`, the English rendering, and adds an optional `error.data.text`: the message's serde form, values as JSON strings or numbers, a nested message as the same object. It is absent when an error has no message (errors made in `rbs-api` itself or in `rbs-app`), and it sits beside existing `error.data` members (`kind`, `reason`, ...), never replacing one; `text` becomes a reserved member name: `ApiError::with_data` drops a caller-supplied `text` as it drops `kind` today, with a test. The import report's entries add optional `reason_text` and `hint_text` beside `reason` and `hint`. Other result and event string fields (`failure`, `reason`) stay English in this ADR. The log never records `data.text` arguments. One protocol minor version, taken from the coordinator, with the spec and schema snapshot updated in the same step.
7. **Only the UI layer turns a message into words.** `rbs_ui::text::render(&Message, &Catalogue) -> String`. The window renders the messages it gets in updates, and for an `ApiError` it rebuilds the `Message` from `error.data.text` and renders it, falling back to `error.message` when the member is absent. The host renders only for `error.message` (`studio_host/failures.rs` `refused`) and `rbs-cli` renders the import report it prints (a new `rbs-cli` to `rbs-ui` edge, allowed for class App). `Catalogue::english()` is the only catalogue until the Turkish UI work adds one. The host never chooses a language.
8. **One translation format: gettext.** The catalogue exports gettext template entries (`msgctxt` = the id, `msgid` = the English template, `msgid_plural` for plurals), so one `.po` file per language can hold both what Slint's extractor collects from `@tr` (whose `msgctxt` is the component name) and the host messages. U8's "Project Fluent" becomes "gettext `.po` catalogues, through Slint `@tr` and `rbs_ui::text`". How the `.po` files are loaded at run time, by Slint and by `rbs_ui::text` from the same files, is decided by the Turkish UI work inside this format. ADR-0213 decision 9's labels use the same export. Accepted limit: languages that inflect an inserted name (Turkish suffixes by vowel harmony) are handled by phrasing the template around the name, not by the catalogue.
9. **A ratchet keeps new sentences out.** `cargo xtask check-text`, run by `verify --quick`, counts per file the string literals in `crates/rbs-studio-host/src` and `crates/rbs-import-obs/src` whose content, trimmed, starts with an upper-case letter, contains a space, and ends with `.`, `?` or `!` (a literal spanning lines counts once), outside `//` comments, doc comments, the arguments of log macros and `expect`, every `impl fmt::Display` body (log text, decision 3), `#[cfg(test)]` modules and `tests/`. Each count must equal `docs/quality/text-baseline.toml`; the file is never edited by hand, `check-text --lower` is the only way to lower it, and no exception mechanism exists. A fixture test covers each counted and excluded form. CLAUDE.md "The gate" and Commands, and the `finish-and-merge` skill, name the new check in the same step. `xtask` is owned by code-health C3 during that batch: the coordinator decides which package writes it, before step (c).
10. **The `.slint` text literals get `@tr`.** Every literal that `grep -rEn '\b(text|title|placeholder-text|tooltip|label|help|accessible-label|accessible-description)\s*:\s*"[^"]*[A-Za-z][^"]*"' crates/rbs-app/ui --include=*.slint | grep -v '@tr'` finds (48 lines on 2026-12-04) is wrapped in `@tr`, wording unchanged, except names, units and numbers that read the same in every language ("RBS", "LUFS", "1k"), which get a `// tr: none (why)` comment on the line. `check-ui` gets a sixth count, `.slint` text literals without `@tr` and without that marker, ratcheted like the other five; its baseline is set when step (f) lands (0 apart from marked lines) and may only fall. CLAUDE.md rule 18 and the `ui-review` skill name the sixth count in that step.
11. **Order, each step its own push, no visible change in any:** (a) `rbs_ui::text` with the macro, serde form, renderer, export and tests; (b) the carriers of decision 1 hold `Message`, with a temporary `Message::legacy(String)` for sites not yet converted; `error.data.text` and the import report's `*_text` members (decision 6, protocol bump); the window renders updates and rebuilds messages from API errors; (c) the ratchet of decision 9; (d) convert by area: scenes, items and sources; filters and attributes; outputs, recording, stream and replay; settings files and the session, data and key-store errors; OBS import in `rbs-import-obs`; the rest; (e) remove `Message::legacy`; (f) decision 10. Text built in `rbs-app`'s own Rust code is converted when that code is next touched, not in this ADR.

## Consequences

- A translator works from one `.po` file per language; adding Turkish needs no change in the host.
- Wording lives in one table a reviewer reads beside the glossary; a sentence written at many sites ("There is no source {id}.") becomes one entry.
- API clients (Stream Deck, MCP, scripts) can match on an id instead of English text.
- A new sentence needs a table entry; the ratchet keeps new literals out.
- Two run-time loaders (Slint and `rbs_ui::text`) must read the same `.po` files; that is open until the Turkish UI work.
- Inventory: `grep -rEn '"[A-Z][a-z]+ [^"]*[a-z][^"]*\."' crates/rbs-studio-host/src --include=*.rs | grep -v '///\|//!\|expect(\|debug!\|info!\|warn!\|error!\|trace!'` gave 337 lines on main `80ad5f8`, most in `sources.rs`, `items.rs`, `outputs.rs`, `scenes.rs` and `obs_import.rs`. The precise count is the one `check-text` sets as its first baseline.
- Specs: `control-api.md` "Errors" and the OBS import types; `studio-host.md` "Errors"; `docs/ui/principles.md` U8; the specs named in the header; updated in the step that changes them.
- Tests: template and argument check; render per argument kind and plural form; id uniqueness and form; serde round trip; window fallback to `error.message`; existing host tests that compare English keep passing because the English is unchanged.

## Alternatives considered

- **A Slint global with one `@tr` function per message.** One pipeline, but the English would be written twice (the host needs it for `error.message`), about 400 functions would compile into the UI crates, and the window needs a dispatch from id to function. Lost on duplicate text and build cost.
- **Project Fluent for host text, as U8 names.** A second format beside the gettext that `@tr` uses; translators would work in two tools. Lost on two formats.
- **The host translates, given the locale.** API clients would get the host's language, and the host would load catalogues. Lost on decision 7's layering.
- **Keep strings and look up the finished sentence.** Fails for every sentence with an argument, which is most of them.
- **Typed error enums only, rendered in the window.** Covers refusals but not reports and notices, and puts one `match` per error type into the window. The message table is that `match`, written once.

## Review

Independent review per ADR-0014.

Round 1. Reviewer: independent AI session (given the ADR, specs, principles and code only). Date: 2026-12-04. Verdict: changes requested. Concerns and how each was resolved:

1. Fluent is named in more contracts than U8 (ADR-0022, 0035, 0050, plugin SDK, three specs). Resolved: header lists each superseded part; plugins are left out explicitly (SDK is a draft).
2. The window gets most refusals as `ApiAnswer` with English `ApiError::message` (ADR-0163). Resolved: `Message` is serde; `error.data.text` moves to step (b); the window rebuilds the message (decision 7).
3. `From<…> for Message` in the host breaks the orphan rule, and `rbs-automation` may not depend on `rbs-ui`. Resolved: mapping functions in the host (decision 3).
4. The OBS import report is built in `rbs-import-obs` and crosses the API as strings. Resolved: the crate is in scope and in the ratchet; `reason_text` and `hint_text` in the API; other payload strings stay English, stated.
5. English in two places (`SceneError` `Display` and the table). Resolved: the table is user text, `Display` is log text; tests changed accordingly (decision 3).
6. Argument gaps (durations, sizes, chords, two counts, `Eq`, Turkish suffixes). Resolved: kinds added, one `Count`, `Number` as integer and scale, suffix limit accepted (decisions 5 and 8).
7. The ratchet was not checkable. Resolved: command, baseline file, `--lower`, exclusions, fixture test (decision 9).
8. Nothing is translated today; two loaders. Resolved: Context and decision 8 say so.
9. No command for the Slint count. Resolved: decision 10 gives it (48 lines).
10. `error.data.text` optionality, merging and logging. Resolved: decision 6.
11. `SessionError`, `DataError`, `KeyStoreError`. Resolved: decision 1 and step (d).
12. `rbs-cli` needs `rbs-ui`. Resolved: decision 7.

Round 2. Reviewer: the same independent AI session. Date: 2026-12-04. Verdict: changes requested (small). All round-1 resolutions checked against the tree. Concerns and how each was resolved:

1. ADR-0035's three meter cases cannot be one plural message. Resolved: header names three messages; decision 5 says a select becomes separate ids.
2. The ratchet would count log-only `Display` text. Resolved: `impl fmt::Display` bodies of error types excluded (decision 9).
3. The gate's docs did not name `check-text`. Resolved: decision 9 updates CLAUDE.md and `finish-and-merge`.
4. Nothing enforced the reserved `text` member. Resolved: `with_data` drops it, tested (decision 6).
5. The `// tr: none` marker had no check. Resolved: a sixth `check-ui` count (decision 10).

Round 3. Reviewer: the same independent AI session. Date: 2026-12-04. Verdict: approve. Two wording fixes made without a further round: decision 9 excludes every `impl fmt::Display` body (a text scan cannot tell error types apart); decision 10 names the docs for the sixth `check-ui` count and when its baseline is set.

Owner: Salih accepted the ADR on 2026-12-04 (project thread decision card).
