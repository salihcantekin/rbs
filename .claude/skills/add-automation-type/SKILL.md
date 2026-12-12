---
name: add-automation-type
description: Add a trigger or condition type to RBS automation rules (rbs-automation registry, ADR-0200). Use for any new "when this happens" or "only while" a rule can use.
---

# Add an automation trigger or condition type

Reference: the `app-focus` trigger (`crates/rbs-automation/src/builtin/app_focus.rs`) and its running-apps list (commit `02e2d8e`, protocol 1.132). Spec: `docs/specs/automation.md`. Decision: ADR-0200 (decisions 4, 7, 8, 12), ADR-0162 (registries, rule 19).

A type is registered by id, declares its settings as an `rbs-params` document schema, and evaluates with no I/O. The Rule window draws its fields with the shared `SettingFieldView`; a new type needs no new UI code and no `match` on built-in types anywhere outside `builtin/`.

## Steps

1. **Spec first**: a row in the "Trigger types" or "Condition types" table of `automation.md`: id, settings with defaults and ranges, when it fires or holds. A type that needs a new input (a new OS watch, a new port) is a decision: ADR or an addition to ADR-0200 with an independent review (rule 11).
2. **Id**: a constant in `crates/rbs-automation/src/builtin/mod.rs`, `org.rbs.trigger.<name>` or `org.rbs.condition.<name>`. Ids never change once released.
3. **Type** (`crates/rbs-automation/src/builtin/<name>.rs`): a unit struct implementing `TriggerType` or `ConditionType`: `id`, an English `name`, `fields()` (a `const FIELDS: &[DocField]` with `.required()`, `.with_help(...)` under 90 characters and `.suggest(LIST)` when the window can offer values) and `compile(values)`, which returns `Err("<short English reason>")` for values the schema cannot judge.
4. **Compiled trigger or condition**: keep its own state (hold timers, last value) and declare `needs()`: only the inputs it reads (`events`, `levels`, `foreground`, `deadline`, `wall_time`). The engine feeds only what enabled rules need, so an unused type costs nothing (rule 10). Time comes from the `Moment` it is given, never from a clock it reads.
5. **Register** it in `builtin::register` (the fixed arrays and their length). A plugin later uses the same `add_trigger` / `add_condition`.
6. **Refs**: when a setting names a scene or source, return it from the compiled part's `refs()` so a rule with a missing one is listed as not runnable.
7. **New input** (only if needed): the port and its adapters first (`add-backend`; registered in `rbs-platform`), then the control thread feeds it from `crates/rbs-studio-host/src/studio_host/automation.rs` only while an enabled rule needs it, and logs through `Area::Automation` (rule 20).
8. **Suggest list** (optional): the list name answered in `Automation::field_options` (`automation.field_options`). A new list is read when asked, never cached or polled.
9. **Glossary and labels**: the type's English name and field labels follow `docs/ui/glossary.md`; add new terms there.

## Tests (only the ones you add or change)

- `crates/rbs-automation/tests/engine.rs`: fires (or holds) on the right input, not on others, hold and re-arm behaviour, refused values, with `Moment`s you build; no thread, no sleep, milliseconds.
- `crates/rbs-automation/tests/describe.rs`: `automation.types` lists it with its fields; `every_builtin_registers_with_a_valid_schema` (in `builtin/mod.rs`) still passes.
- `crates/rbs-studio-host/tests/studio/automation.rs`: a saved rule with the type runs through the control thread end to end (input in, action out), and the new input is not fed while no enabled rule needs it.
- Run `cargo test -p rbs-automation` and `cargo test -p rbs-studio-host --test studio automation` only.

A new OS input needs a device trial (`device-test`) and an idle-cost line in the spec's "Measured cost" table (Mac and Windows).

Then `finish-and-merge`.

Done when: the type is in `automation.types`, the Rule window shows its fields with no new UI code, the engine tests cover its firing and refusals, and the spec table row matches the code.
