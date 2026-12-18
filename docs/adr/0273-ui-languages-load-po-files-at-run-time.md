# ADR-0273: UI languages load `.po` files at run time, with English built in and more from Add-ons

- Status: Accepted
- Date: 2026-12-18
- Deciders: Salih (owner)
- Builds on:
  - [ADR-0215](0215-message-ids-for-text-from-the-host.md) decision 8, which chose gettext `.po` and left "how the `.po` files are loaded at run time" to this work
  - [ADR-0227](0227-sample-scenes-and-profiles-in-the-package.md) decision 1, for where a shipped folder lives
  - [ADR-0213](0213-source-settings-schemas-and-one-source-for-option-lists.md) decision 9, labels collected for a catalogue
  - [ADR-0145](0145-add-ons-one-place-to-download-and-install.md), which gains a `language` kind and its first remote list (decision 10)

## Context

U8 asks that every user-facing string goes through gettext catalogues and that numbers follow the user's locale. Today only half of that exists (check of main `9d5ecf6`, 2026-12-18):

- **What exists:**
  - `.slint` files use `@tr` everywhere: about 2,540 uses and 2,000 distinct strings, and `check-ui` keeps the count of unmarked literals at 0.
  - Host text is in the `rbs_ui::text` catalogue: about 730 messages with typed arguments and plurals, `Catalogue::translated(forms, plural)` and `export_pot()`.
- **What is missing:**
  - No translation is ever loaded, and there is no language choice.
  - English is still built in Rust outside the catalogue in several places:
    - command titles and tooltips (`rbs-ui` `command`)
    - the settings index titles that search matches
    - key names (`shortcut`)
    - `rbs-params` labels and option lists
    - about 170 `format!` sentences in `rbs-app`
    - the macOS menu bar
  - Five `.slint` lines build a label from two `@tr` parts (`main_window.slint` transition labels).
  - Numbers always use a `.` decimal point.
  - Search folds case with `to_lowercase`, which is wrong for Turkish `I`/`ı` and `İ`/`i`.

Slint 1.18 offers two documented ways to translate `@tr`, and neither fits:

- **Bundled translations** compile every `.po` into each UI crate's code. A translation fix needs a new build, a file added later can never be used, and each of the six crates that run `slint-build` (ADR-0138, ADR-0241) would bundle them.
- **The `gettext` feature** loads `.mo` files through libintl, but only on Unix. On Windows it does nothing.

A third, internal path works on every platform. With `i-slint-core`'s `tr` feature, `SlintContext::set_external_translator` installs a Rust translator, and `slint::update_all_translations()` re-renders every `@tr` live. Context strings and plural counts reach the translator. A spike on Slint 1.18.1 rendered "Hello", "Open" and "3 items" as "Merhaba", "Aç" and "3 öğe", then went back to English when the translator was removed (`/mnt/project-files/ui-languages/` in the project, need check of 2026-12-18).

The owner wants:

- text read from files
- a live language switch if possible (a restart is acceptable)
- English shipped
- more languages downloadable from Add-ons, from a folder in the project's GitHub repository, so that a language added to the repository can be chosen without a new release

The independent need check (rule 21) found the need real. It recommended shipping translations with the program and adding downloads later, because a user who does not read English must see their language on the first run, and offline machines must work. The owner chose both at once (2026-12-18): Turkish ships with the program, and languages can also be downloaded from Add-ons.

The Add-ons spec today has one kind (`runtime`), a catalog compiled into the app, and no remote catalog.

## Decision

1. **One file per language.** `<tag>.po` (BCP 47 language tag, for example `tr`) holds every translated string for that language:
   - Slint `@tr` entries (`msgctxt` = the component name or the explicit context, as `slint-tr-extractor` writes them)
   - `rbs_ui::text` messages (`msgctxt` = the message id)
   - the labels of decision 7, with dotted contexts: `command.<command id>`, `setting.<index key>`, `key.<key name>`, `param.<type id>.<key>` and `option.<list id>.<value>`. A dotted context never equals a Slint component name. Labels a plugin declares stay untranslated under this ADR.
   
   An entry is matched by context and English `msgid` (and `msgid_plural`). When the English text changes, the old translation stops matching and English shows. A pack therefore never needs a version number to stay correct, only to stay complete.
2. **English is compiled in and is never a file.** No translation installed means English: no file is read and no translator is installed (P13). Slint's `tr` feature still makes each `@tr` binding register one dependency and check for a translator when it is evaluated. That cost is small and happens at binding evaluation, not per frame. Step (a) records idle memory and CPU before and after. A missing, empty or `fuzzy` entry shows English for that entry alone. So does an entry whose placeholders differ from the English ones, or whose plural form count differs from the language's rule.
3. **One parser, two consumers.**
   - `rbs-ui` gets a toolkit-neutral `.po` reader. It turns a file into a `Translation`: entries by context and `msgid`, the language's plural rule, and its decimal separator.
   - `rbs_ui::text` renders from it. `Catalogue::translated` changes to keep an entry only when its `msgid` (and `msgid_plural`) equals the entry's English template. Today it matches by id alone, so a reworded template would keep a stale translation. A test rewords a template and expects English.
   - `rbs-app` installs it into Slint through `set_external_translator` and calls `update_all_translations()`.
   
   Plural rules and decimal separators come from a table in `rbs-ui` keyed by language tag. The file's `Plural-Forms` header must agree with that table, or the file is refused. No C expression is evaluated. A file is read once, when the language is chosen, never per frame or per string draw.
4. **The internal Slint call is guarded.**
   - `set_external_translator` and `SlintContext::set_locale` (decision 8) are not part of `slint`'s public API. They are used only in one `rbs-app` module, on the UI thread, because Slint's global context is thread-local. Slint documents `set_locale` as "testing only", which is a further reason for the upgrade check below.
   - `rbs-app` enables `features = ["tr"]` on its existing direct `i-slint-core` dependency. It adds the `tr` crate, whose `Translator` trait the call takes, and `sys-locale` (decision 6), already in the lock file through Slint. Both are small, pure Rust, and live only in the composition root, never in a core or port crate.
   - A test translates a tiny component through it.
   - `i-slint-core` stays pinned with `slint` (`=1.18.1` today).
   - A Slint upgrade re-checks the call. If a later Slint makes it public, that public form replaces it. If Slint removes it, the fallback is bundled translations with a restart (Alternatives), and downloaded languages (decision 10) stop working until a replacement exists.
5. **Shipped languages live in a `translations` folder next to the program,** in the same places as `samples` (ADR-0227 decision 1):
   - Windows and Linux zips: next to the executable.
   - macOS: `RBS.app/Contents/Resources/translations`.
   - Dev builds: copied by `tools/dev/build.sh` and `build.ps1`.
   
   Turkish is the first language. A language is offered only when its file is there and covers every entry that `translations/required.toml` lists: the Slint components and message id prefixes of the first-run page and the main window menus. A test of the shipped files reads that list and checks the coverage.
6. **The language choice belongs to the window, not the host.**
   - Settings › General gets a Language row: "Use the system language", then English, then each shipped language by its own name.
   - The choice is stored per computer with the window's other preferences. It is not a control API setting, because the host never chooses a language (ADR-0215 decision 7).
   - "System" takes the OS locale (`sys-locale`) and matches the full tag first, then the language alone, else English.
   - Changing it switches live: the translator is replaced, `@tr` re-renders, and the shell rebuilds every Rust-built string it has pushed (menus, the command list, the settings index, open messages). A test switches English → Turkish → English and compares the pushed strings.
   - The row is a change to an existing card, so it follows rule 16: proposal, dark screenshots, owner approval.
7. **Rust-built English moves into the catalogue before Turkish ships:**
   - command titles and tooltips
   - settings index titles
   - key names
   - `rbs-params` labels and option lists (ADR-0213 decision 9)
   - `rbs-app` sentences
   - the macOS menu bar
   
   Each becomes a catalogue message or a labelled entry exported to the same `.pot`. `check-text` (ADR-0215 decision 9) extends its scan to `rbs-app/src` and the `rbs-ui` command and settings index modules, with a baseline that may only fall. The five `@tr(..) + @tr(..)` lines become one `@tr` each.
8. **Locale details follow the chosen language.**
   - Decimal numbers, sizes and durations rendered by `rbs_ui::text` and by `rbs-app` use the language's decimal separator.
   - Slint formats numbers and parses `to-float` with its own context separator, which stays `.` without the gettext feature. On each switch, `rbs-app` calls `SlintContext::set_locale(tag)` (decision 4) so `.slint` text agrees with Rust text.
   - A test sets `SlintContext::set_locale(tag)` for every tag in the `rbs-ui` table and checks that Slint's `locale_decimal_separator()` equals the table's separator. Both calls are under decision 4's guard, so no further dependency is added.
   - A test parses a numeric input in English and in Turkish. In Turkish, `1,5` is accepted. `1.5` is refused like any other invalid number: the field keeps its value and shows its normal invalid state.
   - File names (recordings, screenshots, replays) keep their fixed date format.
   - Settings and command search fold case by the language's rule (Turkish `I`→`ı`, `İ`→`i`). They match both the translated and the English title (settings-search spec).
9. **One export command.** `cargo xtask i18n-export` writes `translations/rbs.pot` from `slint-tr-extractor` over `crates/rbs-app/ui`, `rbs_ui::text::export_pot()` and the labels of decision 7. A test fails when the committed `.pot` is stale. A test of every committed `translations/<tag>/<version>.po` checks:
   - that it parses
   - that its placeholders match the English ones
   - that its plural forms are right
   - that it has no entry for an id that no longer exists (reported, not failed)
10. **More languages download from Add-ons.**
    - **A new add-on kind `language`.** It is added to the add-ons spec's closed `Kind` set. It is a data kind: one text file, no code, no unpack.
    - **This ADR is the remote-catalog ADR the add-ons spec asks for, for this kind only.** The spec gains:
      - an artifact with no platform
      - a single-file install with no unpack and no `required` list
      - a marker holding version, SHA-256 and file name
      - the built-in `hosts = ["raw.githubusercontent.com"]`, with redirects followed only within it, as today
      
      Runtimes and plugins keep the compiled-in catalog.
    - **The list lives in the repository.** `translations/index.toml` on `main` starts with `format = 1` and lists every language, shipped or not:
      - `tag` and `name` (the language's own name)
      - `version` (a whole number raised on each change to that file)
      - `shipped` (true when the package carries it)
      - `path`, `size` and `sha256`. Each version has its own path, which is never rewritten (`translations/tr/7.po`). `raw.githubusercontent.com` caches each URL separately, so a rewritten file could disagree with a fresh list and fail with `hash_mismatch`. Only these versioned files are committed. The package build copies the newest version of each `shipped` language into the package's `translations` folder as `<tag>.po` (decision 5), with its version in a `X-RBS-Pack-Version` header. A fix to a shipped language is a new version, which installed copies see as an Update, so it reaches users without a release.
      
      Unknown fields are ignored, and an entry that does not parse is skipped and logged, as catalog entries are today. A breaking change to the format moves to a new path (`translations/v2/index.toml`), so installed releases keep reading the old one.
      
      The list and the file are read over HTTPS from `raw.githubusercontent.com` at `main`, through the existing `Fetch` (`rbs-add-ons-sys`). A language merged into the repository is therefore offered to every installed RBS without a release.
    - **A newer file also works with an older app.** Entries match by context and English text (decision 1), so they need no app version. Strings the file does not have, or whose English changed, show in English. Settings › Add-ons shows each language's coverage of this RBS version, computed after the download.
    - **Integrity and limits:**
      - The file must match the list's `size` and `sha256` (`hash_mismatch`, `too_large`).
      - It must parse, and decision 2's checks apply per entry.
      - A file over 4 MB is refused.
      - A translation longer than four times its English text, or longer than 32 characters when that is more, falls back to English. Lengths are counted in characters. The floor lets short labels such as "Go" become "Yayına başla".
      - So does one with control characters, bidi override characters, or line breaks the English does not have.
      
      The list and the file come from the same origin, so the hash catches a broken or cut transfer, not a hostile repository. Repository review is the trust boundary.
      - `translations/` has a CODEOWNERS line for the owner.
      - CLAUDE.md ("The gate") says a change under `translations/` merges only with the owner's own approval on its pull request.
      - The owner chose GitHub enforcement as well (2026-12-18). It cannot be used as it stands:
        - Agents open pull requests under the owner's own account, and GitHub never lets an author approve their own pull request.
        - "Require review from Code Owners" applies to every CODEOWNERS path, so it would block every ADR, spec and hot-path pull request.
        - A per-path required reviewer in a ruleset needs a team, and a personal repository has none.
        
        Until RBS has an organization or a bot account, the CLAUDE.md rule is what binds. The CODEOWNERS line still requests the owner's review automatically.
    - **A language needs no catalog entry once installed.** The `language` kind gets its own rules in the add-ons spec:
      - Resolve takes the highest version whose `.complete` marker matches, found by listing `org.rbs.language.*` on disk.
      - `addon.list` lists languages after the catalog's entries, sorted by id, so catalog entries keep their places and their `addon.changed` state keys. `StateKey.object` is a `u32`, so each language gets a number after the catalog's places when it first appears in this run, and that number is never reused in the run.
      - Each language entry's fields: `kind` `language`, `name` its own name, `summary` empty, `unpacked_size` equal to `size`, `available` true.
      - A shipped language counts as installed at its file's `X-RBS-Pack-Version`, for its status and for `addon.update`. A higher listed version shows `update_available`, and `addon.update` installs it as a pack. Only packs can be removed: `addon.remove` and `clean` never touch the shipped file. With no pack, `remove` is `invalid_params` with `data.reason` `shipped`.
      - A language that is installed but not in a list fetched in this run has `size` and `unpacked_size` `null` and status `installed`. It never shows `update_available`.
      - `remove` and `clean` work without a list. `clean` keeps the highest version and the one before it. The start-up `.clean-pending` check also covers the installed `org.rbs.language.*` ids, so an update cleanup interrupted by a quit finishes.
      - `install` and `addon.update` (the Update action) need the list fetched in this run. Without it they answer `invalid_params` with `data.reason` `list_not_fetched`.
    - **Storage and lifecycle.** A pack installs like any add-on under the id `org.rbs.language.<tag in lower case>` (a valid `AddOnId`; `pt-BR` becomes `org.rbs.language.pt-br`), at `<add-ons root>/<id>/<version>/<tag>.po`. The whole-number `version` parses as an add-ons `Version`. The pack keeps the `.complete` marker, lock, clean and remove of the add-ons spec. An installed pack wins over a shipped file of the same language when its version is higher. Otherwise the shipped file is used, and the older pack is offered for removal. Removing it goes back to the shipped file, or to English.
    - **When the list is fetched.** Only on a user action: a "Check for languages" action in Settings › Add-ons, which "More languages..." also runs. Opening the page contacts nothing. Never at start, on a timer, or in the background (P13).
      - The new control API method `addon.check` (`plugins` scope, effect `read`) fetches the list. Like `addon.install`, it needs the network permission (ADR-0052).
      - `addon.list` never fetches. It returns installed languages plus the last list fetched in this run.
      - A newer `version` shows an Update action. Nothing updates by itself.
    - **The Language row (decision 6)** lists shipped and installed languages, plus a "More languages..." entry that opens Settings › Add-ons. Installing a pack switches to it live when the user picks it.
    - **Control API.** `addon.check` is added, and `addon.list` gains entries of kind `language` (one protocol minor bump: ask for the number when built). `addon.install`, `addon.update`, `remove` and `clean` work on them under the rules above.
    - **The add-ons Settings page change follows rule 16:** proposal, dark screenshots, owner approval.
11. **Order, each its own pull request:**
    - (a) the `.po` reader, `Translation`, plural and separator table, and the guarded Slint translator, with tests, but no language offered
    - (b) the moves of decision 7, area by area
    - (c) decisions 8 and 9
    - (d) the Language row and live switch (rule 16 approval)
    - (e) `translations/tr/1.po` with its `index.toml` entry (`shipped = true`) and a Turkish glossary beside `docs/ui/glossary.md`, reviewed by the owner
    - (f) decision 10: the `language` kind and the add-ons spec changes, `translations/index.toml`, `addon.check`, the Add-ons rows and the protocol bump

## Consequences

- **Easier:**
  - A language is one text file. A translator works from `rbs.pot` in any gettext tool.
  - A wording fix in a translation needs no code change.
  - The same reader serves shipped and downloaded files.
  - A language merged into the repository reaches installed copies without a release.
- **Zero cost when unused:** English installs no translator and reads no file.
- **Harder:**
  - Every new English string leaves Turkish incomplete until it is translated. The coverage test reports it, and English shows meanwhile.
  - Layouts must hold Turkish text, which is often longer. U8 already asks for 40 % room; step (d) screenshots check the main window and Settings in Turkish.
- **Risks:**
  - The internal Slint calls (decision 4). They are contained to one module and one test, and there is a documented fallback. That fallback would lose downloaded languages.
  - Translations served from `main` change what users see without a release, so a bad merge into `translations/` reaches users at once. Review by the owner (CODEOWNERS) and the per-entry checks of decision 2 limit this.
- **Accepted limit (ADR-0215 decision 8):** Turkish suffixes after an inserted name are handled by phrasing the template, not by the catalogue.
- **Follow-ups:**
  - U8's "how loaded" sentence
  - `settings-search.md` (case folding by language)
  - `ui-design-system.md` (Language row)
  - the `ui-review` skill (check new text in Turkish too)
  - `tools/package` and `bundle.sh` (the `translations` folder)
  - `docs/platform-parity.md` (same on all platforms)
  - the add-ons spec (`language` kind, remote list, storage name)
  - the control API `sources.md` (`addon.list` kinds, order, fields and state keys, and the status of shipped languages; `addon.check`; `remove` of a shipped language)
  - the control API `items.md` (`addon.update` installs the listed version for a language, shipped or not)
  - `.github/CODEOWNERS` (`translations/`)

## Alternatives considered

- **Slint bundled translations.** This is the documented path with a live switch. But every `.po` is compiled into each of the six crates that run `slint-build`, a fix needs a release, and a file added later can never be used. It stays the fallback if the internal call disappears.
- **Slint `gettext` feature.** It does nothing on Windows in Slint 1.18, and it needs libintl and `.mo` files.
- **Downloaded packs only, with English alone in the program.** A user who does not read English would have to find Settings › Add-ons in English before seeing their language, and an offline machine would never get one. Shipped files cover both cases, and downloads add the rest (decision 10).
- **Downloads in a later ADR (the need check's advice).** The owner chose to decide them now, so this ADR states them. The cost is one small data kind on the existing add-on path.
- **The list pinned to the app's release tag.** Every file would always match its app, but a language added after a release could never reach that release. The owner asked for exactly that, and matching by English text (decision 1) makes version pinning unnecessary.
- **Project Fluent.** Rejected by ADR-0215 (two formats).
- **Restart to switch language.** Not needed, because the translator switch is live. It remains acceptable if a Rust-built string turns out not to refresh, but then the choice must say so.

## Review

Independent review per ADR-0014.

Round 1. Reviewer: independent AI session (fresh, given the ADR, specs, principles and code). Date: 2026-12-18. Verdict: changes requested. Concerns, and how each was resolved:

1. The `tr` dependency and feature were not named, nor the thread. Resolved in decision 4: feature, `tr`, `sys-locale`, UI thread only.
2. `Catalogue::translated` matches by id, so stale translations would survive. Resolved in decision 3: match the English template, with a test.
3. Slint's own decimal separator stays `.`. Resolved in decisions 8 and 4: `set_locale(tag)` under the same guard, with a test.
4. Rust labels had no `msgctxt` scheme. Resolved in decision 1: dotted prefixes, plugin labels out of scope.
5. The add-on id was invalid. Resolved in decision 10: `org.rbs.language.<lower-case tag>`, version as `Version`.
6. The add-ons spec assumes per-platform archives and defers a remote catalog. Resolved in decision 10: spec changes named, and this ADR is the remote-catalog ADR for this kind.
7. `addon.list` and fetching were ambiguous. Resolved in decision 10: `addon.check` on a user action only, and `addon.list` never fetches.
8. `index.toml` had no format version. Resolved in decision 10: `format = 1`, skip unknown, `v2/` path for a break.
9. Content trust. Resolved in decision 10: control, bidi and line-break checks. CODEOWNERS is not enforced by the ruleset, so this is stated, and the owner decides.
10. The fallback loses downloads. Resolved in decision 4 and Consequences.
11. The P13 claim was overstated. Resolved in decision 2: reworded, with idle measurement in step (a).
12. Coverage was not mechanical. Resolved in decision 5: `translations/required.toml`.
13. Wrong crate count. Resolved in Context: six crates run `slint-build`.

Round 2. Reviewer: independent AI session. Date: 2026-12-18. Verdict: changes requested. Resolutions 1, 2, 4, 7, 8, 10, 11 and 12 confirmed. New concerns:

1. An installed pack had no catalog entry after a restart. Resolved in decision 10: `language` kind rules (resolve from disk, list from disk, remove and clean without a list, install and update need the list).
2. Redirects are followed within `hosts`, not refused. Fixed.
3. Two sources for the decimal separator, and `set_locale` is "testing only". Resolved: a table-equals-Slint test, the risk noted in decision 4, and the `1.5` case defined in decision 8.
4. The trust boundary cited a merge rule that is not in CLAUDE.md. Resolved: the owner chose both measures (2026-12-18). This change adds the CLAUDE.md rule and the CODEOWNERS line. GitHub enforcement is not possible while pull requests are opened under the owner's account (decision 10).
5. "Five UI crates" was left in Alternatives. Fixed.

Round 3. Reviewer: independent AI session. Date: 2026-12-18. Verdict: changes requested. Round-2 resolutions confirmed (kind rules against `store.rs`, id and version parsing, redirects within `hosts`, the CLAUDE.md and CODEOWNERS lines, the Slint calls). New concerns:

1. The separator test named a function in `i-slint-common`, which is not a dependency. Resolved: the test uses `set_locale` and `locale_decimal_separator()`, both under the guard.
2. `index.toml` and a rewritten `.po` file can be cached apart after a merge. Resolved: each version has its own path that is never rewritten.
3. `addon.list` order, fields and state keys were undefined for languages. Resolved in decision 10.
4. `items.md` was missing from the follow-ups. Added.

Round 4. Reviewer: independent AI session. Date: 2026-12-18. Verdict: changes requested. Round-3 resolutions confirmed (separator test, immutable paths, `items.md`). New concerns:

1. A string id cannot be a state key (`StateKey.object` is `u32`). Resolved: a `u32` per language per run, after the catalog's places, never reused.
2. Shipped languages and the list contradicted each other. Resolved: every language has versioned files and an index entry with `shipped`, and the package copies the newest shipped version. Fixes to shipped languages reach users as Updates, and the tests cover the versioned files.
3. (Not blocking) The `.clean-pending` start check is per catalog entry. Resolved: it also covers installed language ids.

Round 5. Reviewer: independent AI session. Date: 2026-12-18. Verdict: changes requested. Round-4 resolutions confirmed, and no other self-contradiction found. Concern:

1. A shipped language had no defined status. Resolved as the reviewer proposed: the shipped file's version counts as installed for status and Update, only packs can be removed, and the `sources.md` and `items.md` follow-ups name it.

Round 6. Reviewer: independent AI session. Date: 2026-12-18. Verdict: approve. The round-5 resolution is consistent with decisions 2, 3, 5, 9 and 10, the add-ons spec, `sources.md` and `items.md`. Two points are left for the spec follow-ups:
- `addon.list` reports the higher of the pack's and the shipped file's versions.
- Reading the shipped file's header for `addon.list` is a cold-path read outside decision 3's "read once".

Owner: Salih accepted the ADR on 2026-12-18 (project thread decision card).

Amendment, 2026-12-18, before merge. Building step (a) showed that the four-times length cap rejects natural translations of short labels ("Go" → "Yayına başla"). The owner chose a 32-character floor on his decision card. The cap is now the larger of four times the English length and 32 characters (decision 10). An independent AI session checked the change and approved it (round 7 below).

Need check (rule 21): independent AI session, 2026-12-18. Verdict: build smaller, ship translations with the program, downloads later (`/mnt/project-files/ui-languages/need-check.md` in the project).

Owner (Salih), 2026-12-18, in the project thread:
- He chose to ship Turkish with the program and to offer downloads from Add-ons now ("evet bu indirmeyi de ekle bu adr'a").
- This is a scope decision. It does not accept the ADR, which stays Proposed until the independent review.

Round 7 (the amendment). Reviewer: independent AI session. Date: 2026-12-18. Verdict: approve. The floor only matters for short strings, so it keeps the cap's purpose. The control, bidi and line-break checks, the 4 MB limit, the hash and repository review all still apply. Layout is covered by U8 and the step (d) screenshots. Decision 10 is the only length cap, and its unit is now explicit.
