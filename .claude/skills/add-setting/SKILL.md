---
name: add-setting
description: Add a user setting to the RBS Settings window (a row on a Settings page, its stored value, settings.get/set and search). Use for any new option a user changes in Settings, not for source settings (those come from the source's rbs-params schema).
---

# Add a setting

Specs: `docs/specs/settings-search.md`, `docs/specs/ui-design-system.md` (SettingsCard, SettingRow, row anatomy), `docs/specs/user-data.md` (where it is stored), `docs/specs/control-api.md` (`settings.get` / `settings.set` / `settings.changed`). Decisions: ADR-0078 (foldable cards), ADR-0113 (experience levels), ADR-0163 and ADR-0164 (the window and the API change it the same way), ADR-0213 (option lists from one Rust source).

A source's settings are not this skill: they come from its `rbs-params` schema and the shared `SettingFieldView` (`add-source-type`).

## Before any code

1. **Proposal.** A new row is a visible change: propose the section, card, label, control and default to the owner first (rule 16). Prefer Settings over a toolbar button; use glossary terms (`docs/ui/glossary.md`).
2. **Where it is stored.** Decide once: an output profile section (`[section]` with `format_version`, travels with the profile), a scene collection field (scene format bump: `bump-format`), or a file of this computer owned by the window (`background`, `loudness.toml`, ...; listed in `user-data.md`). A secret (stream key) never goes in a profile or the API.
3. **Default.** Zero cost when off (rule 10): a feature behind the setting adds no thread, timer or per-frame check until it is on.

## Files, in order

1. **Stored value**: the struct field with `#[serde(default)]` so older files load, in the place chosen above; the spec table in `user-data.md` gains the key.
2. **Control API** (`crates/rbs-api/src/types/output_settings.rs` `Settings` and its patch type): the field in `settings.get`, `settings.set` and `settings.changed`, optional in the patch so an older client never resets it. This is a protocol change: follow `add-api-method` for the number, schema and spec section.
3. **Control thread** (`rbs-studio-host`): `settings.set` checks the value with the same rules as the window and publishes `settings.changed`. A setting the window saves in a file it owns is a `Mirror` row in `command_path.rs` (example: `crates/rbs-app/src/swap_setting.rs`: `set` sends the command, `changed` saves, shows and updates both windows).
4. **Window row** (`crates/rbs-app/ui/<page>.slint`): a `SettingRow` inside its `SettingsCard`, with `find: "<area>.<name>";`. The control column holds library components only: `Toggle` for on/off, `SettingValue` for a shown value, library drop-downs and fields; never a raw `Text`, `Rectangle` or `TouchArea` (the `row` and `touch` counts of `check-ui`). `help:` under 90 characters. Every size and colour from `Tokens.*` / `Theme.*` (rule 15); a missing token is added in the same change (`ui-review`, "Adding a token"). Draw the row at its ADR-0113 level.
5. **Option lists** come from Rust (`crates/rbs-app/src/option_lists.rs`), never written in `.slint`.
6. **Rust wiring** (`crates/rbs-app/src/`): the callback that sends the change through the control API (`Command::Api`) or the mirror path, and the property the page reads.
7. **Search index** (`crates/rbs-ui/src/settings_index.rs` `SETTINGS`): an entry with a stable key, the title as the page writes it, extra `words`, its places in section order and its level. Keys never change once released.
8. **Specs**: the row in `ui-design-system.md` (the page's section), the key in `settings-search.md` when it adds a rule, the API section in `control-api.md`.

## Tests (only the ones you add or change)

- `cargo nextest run --workspace -E 'package(rbs-app) & test(/^settings_index::/)'`: the page and the index agree (a fixed label without `find:` or `// find: none (<why>).` fails).
- `cargo test -p rbs-ui settings_index`: the key is found and placed.
- `rbs-api` JSON round trip of the new field and the schema snapshot (`add-api-method`).
- `rbs-studio-host` `tests/studio/`: `settings.set` accepts and refuses with the window's rules and publishes `settings.changed`.
- Loading a file without the field gives the default (the crate that stores it).
- `cargo xtask check-ui` (counts unchanged or lower; run `--lower` when it fell).
- Screenshot test for the owner in the dark theme only, ignored and run by hand with `RBS_SHOTS_DIR`.

Then `finish-and-merge`.

Done when: the row is found by search and by `ui.settings.open {setting}`, `settings.get` / `settings.set` carry it, an older file and an older client keep working, and the owner approved the dark screenshot.
