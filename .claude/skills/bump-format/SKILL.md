---
name: bump-format
description: Raise the format version of an RBS user-data document (scene collection, output profile section, theme, automation rules, view state, other .toml files) when a change adds or changes a stored key. Use before writing any new key into a saved file.
---

# Bump a document format

Reference changes: scene format 34 (border `color2`/`angle`, commit `b045a8b`) and 35 (border motion, commit `b4e5021`), both ADR-0214. Spec: `docs/specs/user-data.md` ("Documents", and one `### Scene format N` section per version). Code: `crates/rbs-user-data/src/document.rs` (the `Document` trait, `parse`, `write`, backups), `scenes.rs` (`SceneCollection`).

The scene format is a contract (rule 11): a new meaning of a stored key needs an ADR; a new optional key for an accepted feature does not.

## Rules the format keeps

- **Lowest format that holds the content.** `write_format` returns the new number only while the document uses the new key; otherwise it keeps the previous choice, so a file that never uses the feature stays readable by the previous build.
- **Older reader.** A build that does not know the key refuses the newer file and never overwrites it (`write` refuses `Newer`).
- **Newer reader.** An older file loads: the new key is `#[serde(default, skip_serializing_if = ...)]`, or `upgrade(from, body)` turns version `from` into `from + 1`, one step at a time. A key used in a file whose format is below the version that introduced it is refused (`later(found, "<keys>", since)`).
- **Backup.** `write` copies a lower-format file to `<file>.format<N>.bak` before the first write in the new format (`backup_path`); a file that does not load goes to `<file>.unreadable.bak`. Never write around this.

## Steps

1. **Number.** Ask the coordinator for the next free format number of that document kind (shared counter). A section of an output profile has its own `format_version` (`SECTION_VERSION`).
2. **Spec first** (`user-data.md`): a `### <Kind> format N: <what> (ADR-NNNN)` section saying the key, its default, when format N is written, and what an older reader does. Update `scene-model.md` when the model changed.
3. **Model** (for a scene: `crates/rbs-scene/src/model.rs`): the field and its type with its own checks.
4. **Document form** (`crates/rbs-user-data/src/scenes.rs` or the kind's file): the `*Doc` struct field, `to_body` and `from_body`, a refusal for impossible combinations (`border angle needs color2`).
5. **Version**: `const FORMAT: u32 = N;`, the `write_format` branch that returns `N` only when the key is used (check items and their per-canvas overrides), and the `later(...)` check for an older `found` in `from_body`/`upgrade`.
6. **Control API** when the value is shown there: `add-api-method` (the protocol number is a separate counter).

## Tests (only the ones you add or change)

In `crates/rbs-user-data/tests/<feature>.rs` (pattern: `border_gradient.rs`, `filter_live.rs`), with fixtures written inline as TOML text:

- round trip: a document using the key writes format N and reads back equal;
- lowest format: the same document without the key still writes the previous number;
- older file: a fixture at N-1 loads with the default, and writing it leaves `<file>.format<N-1>.bak`;
- refusal: a file at N-1 that uses the key is refused with `LaterKey`; a file at N+1 is `Newer` and is not overwritten;
- every older fixture of that kind still loads: keep one file of the new format in `crates/rbs-user-data/tests/fixtures/documents/<kind>/` (`UPDATE_FIXTURES=1 cargo test -p rbs-user-data --test durability_documents regenerate_fixtures -- --ignored` writes a missing one, extend its `show()` so the new key is used; review the file). Never edit or delete a kept fixture: each is a file a user may still have. `durability_documents` fails while the newest format has no fixture.

A model test in `crates/rbs-scene/tests/<feature>.rs` when the model checks values. Run `cargo test -p rbs-user-data --test <feature>` and `cargo test -p rbs-scene --test <feature>` only.

Then `finish-and-merge`; the commit title names the format: `feat(scene): <what>, format N (ADR-NNNN)`.

Done when: format N is written only while needed, older files load and are backed up before their first rewrite, older builds refuse instead of losing data, and the spec section exists with the same number.
