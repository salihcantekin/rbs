# ADR-0241: Keep inlined Slint components small instead of splitting window crates further

- Status: Accepted
- Date: 2026-12-11
- Deciders: Salih (owner)
- Supersedes: [ADR-0138](0138-split-the-generated-ui-crate.md) decision 8 (the further split of a window group), and in [ADR-0240](0240-build-the-main-window-crate-after-the-settings-crate-on-linux.md) the parts that wait for that split: decision 1's "until ... split under ADR-0138 decision 8", and decision 3's first sentence (the split removes the edge) and its "the next fix is that split". ADR-0240's build-order edge and `xtask/src/build_order.rs` stay until a Slint upgrade makes a split possible (decision 5). The rest of both ADRs is unchanged.

## Context

ADR-0138 decision 8 says a window group is split further only when one crate compiles for over 150 s or peaks over 6 GB, and ADR-0240 decision 3 names that split as the lasting fix for cloud builds running out of memory. On 2026-12-11 the owner asked for that split of `rbs-app-ui-settings` and `rbs-app-ui-main`.

It does not work in Slint 1.18.1 (pinned, ADR-0022):

- A library build shares globals, structs and enums across crates, never components (`i-slint-compiler` `collect_globals::mark_library_globals`; ADR-0138 already said so in its alternatives). So a window is compiled in one crate together with every component it uses.
- Measured with the generated code of the main window crate: `MainWindow` alone generates 40.4 MB of Rust, `FloatWindow` alone 34 MB, both together 41.5 MB. The docked panels are in both, so one crate per window lowers no crate's memory. The settings group is one window.
- The only way to put part of one window into another crate is the experimental `ComponentContainer` with a `ComponentFactory`. Every embedded component then gets its own copy of every global (there is no way to share the library's `SharedGlobals`), so the settings search, the reveal scrolling, the tooltip layer and every studio global would need mirroring in Rust. The owner chose not to do that (thread decision, 2026-12-11).

What fills the generated code (settings crate, main 7109cb6): about 1000 repeater sub-components, one per `if` and `for`, at 25 to 35 KB of Rust each almost regardless of what they hold: 32 of the crate's 46 MB. Slint also inlines a component's whole body at every use (`i-slint-compiler` `passes/inlining.rs`):

- at a use that has children, sets `clip`, sets `padding`, `spacing` or `alignment` on a component whose root is a layout that does not set it itself, forwards slots, is a `PopupWindow`, or has an animation with no binding (`element_require_inlining`);
- always, when the component's root is a `Flickable`, or sets `opacity`, `visible`, a drop or inner shadow, `cache-rendering-hint` or a percent size, or animates a property that is not the component's own private or output property (`component_requires_inlining`).

Every `if` inside such a body is copied with it. `SettingRow` takes children and has about 190 uses; four of its five `if`s were copied into every use, and moving them out removed about 380 repeaters across the window crates. Compiler memory follows the amount of generated code.

## Decision

1. A window group is not split into more crates while Slint shares no components between library crates. ADR-0138 decision 8's threshold stays as the watch line, measured the same way, but what follows from crossing it is decision 2, not a split.
2. A component that Slint inlines at every use (the cases in the Context) keeps its body small:
   - Child-free parts that hold `if` blocks or much code (a row's name, summary and hint; a card's title; a scroll bar) are components of their own that it instantiates. Such a component is generated once per window crate.
   - An animated root property goes through a private property (`property <brush> shown-background: ...; animate shown-background {...}; background: root.shown-background;`), not `animate background` on the root.
   - These moves change no pixel and no behaviour: the extracted part keeps its place in the item tree and its geometry, and inside a layout a part is only extracted where the layout gives it no spacing when it is empty.
   - Such an extracted component is not used in a way that makes Slint inline it again (no `spacing`, `padding`, `alignment` or `clip` at its use site, no children).
3. Outside layouts, an `if` around a purely visual element (no input, focus, `init`, `changed`, animation or timer) may become a `visible:` binding when all of these hold:
   - The element sets `x` or `y`. A non-repeated child that sets neither feeds its size into its parent's implicit layout info, a repeated one does not (`passes/default_geometry.rs`, `gen_layout_info_prop`). Add `x: 0` only where 0 is already its position (an element that fills its parent); Text and Image are centred by default.
   - Its bindings are valid while it is hidden: it now always exists, so its properties are evaluated and can be read.
   - The generated code does not grow (an always-present element inside a component that is itself inlined many times can cost more than one shared `if`); the author checks with `slint-compiler -f rust` before and after.
   Inside a layout it stays an `if`: `visible: false` does not remove an element from a Slint layout.
4. Any change made for this is checked against the screenshot tests before and after: every rendered file must be byte-identical. The shots show only the states they render, so states that appear only on hover, drag or input are reviewed by hand against decisions 2 and 3.
5. ADR-0240's edge and its check stay: the main window crate still peaks above 6 GB. Its 7.2 GiB is accepted for now: its code is mostly the main window's own `if`s inside layouts, with no large inlined component left to slim. If ADR-0240 decision 3's limit is crossed, the next steps are more slimming of the main window group under decisions 2 and 3, then a Slint upgrade that shares components between libraries (with a split then, its own ADR), not a second edge and not a lower job count.

## Consequences

Measured on 2026-12-11 in the cloud container (4 cores, 15 GB, `CARGO_BUILD_JOBS=2`, `CARGO_INCREMENTAL=0`, cold `cargo build` of one crate after its dependencies), main 7109cb6 against this change. Peak memory is the `rustc` maximum resident set size from `getrusage` (what ADR-0138's `/usr/bin/time` reads; the container has no `/usr/bin/time`), in GiB. Generated code is the unformatted `slint-compiler -f rust` output of each window root.

| Crate | Peak memory before | after | Compile time before | after | Generated code before | after |
| --- | --- | --- | --- | --- | --- | --- |
| `rbs-app-ui-settings` | 8.6 GiB | 5.3 GiB | 141 s | 84 s | 32.9 MB, 771 repeaters | 22.3 MB, 326 |
| `rbs-app-ui-main` | 7.9 GiB | 7.2 GiB | 125 s | 122 s | 31.3 MB, 763 | 29.2 MB, 668 |
| `rbs-app-ui-dialogs` | 4.4 GiB | 3.4 GiB | | | 17.4 MB, 454 | 13.6 MB, 291 |
| `rbs-app-ui-probes` | 4.8 GiB | 4.4 GiB | | | 21.3 MB, 439 | 19.5 MB, 359 |

The dialogs and probes peaks come from a 1 s sampler during a shot-test build (it read about 0.25 GiB below `getrusage` on the other two crates).

- The settings crate is under ADR-0138's 6 GB and 150 s line; the main window crate is still over 6 GB. A one-line change to a settings page rebuilds the settings crate in about 84 s instead of 141 s (on Linux the main crate follows it, ADR-0240).
- A cold build of the shot tests (`cargo test --workspace --test shots ... --no-run`) peaked at 9.4 GB container memory used (11.4 GB before, both with the ADR-0240 edge). The settings crate and the probes crate meeting at their peaks, ADR-0240's remaining risk, now add up to under 10 GiB.
- The 276 files written by the screenshot tests (`crates/rbs-app/tests/shots`, `gate_bar_shots`, `problem_strip_shots`) are byte-identical before and after (rendered twice before the change to show they are deterministic). Three shot tests fail on main already (`destinations`, `interact`, `toast`) and fail the same way after. They are the ones that drive interaction, so the proof is weakest there; under CLAUDE.md rule 14 they need their own root-cause fix, reported to the coordinator, not part of this change.
- About 70 elements that were created on demand now always exist, hidden (dividers, placeholders, selection handles, meter segments). While hidden they hold no resources and are not drawn (P13), but each adds a few items per instance (a `ListRow` two, a Slint meter eight) and a Clip item that a repaint visits and skips: a small trade against lean run-time memory (rule 17) for a much lighter build. Hidden Text stays in the AccessKit tree marked hidden, which screen readers ignore; the test and MCP element search skips invisible items. `SettingRow`, `SettingsCard` and `ScrollArea` each gain small sub-component instances per use.
- Reviewers of UI changes check decisions 2 and 3. No automatic check yet; a follow-up can add a `check-ui` count of `if` blocks inside components that are inlined at every use, or a budget of repeaters per window crate.

## Alternatives considered

- **One crate per window, or per group of panels.** Measured above: the windows share almost all their code, so no crate gets smaller.
- **Settings pages or panels in other crates through `ComponentContainer`.** Experimental in Slint 1.18; each page gets its own globals, which breaks search, reveal scrolling and tooltips unless every global is mirrored in Rust. Large, risky and visible; the owner declined it.
- **Upgrade Slint first.** Not known that a later version shares components between libraries; an upgrade is its own change (ADR-0022 decision 5). Kept as decision 5's last step.
- **Turn every `if` into `visible:`.** Changes layouts (an invisible element keeps its place and spacing), can change focus and input, and inside components inlined many times it made the generated code bigger, not smaller.
- **Keep only the ADR-0240 edge.** Works today, but leaves the settings crate at 8.7 GB and every UI rebuild slow.

## Review

Round 1: independent AI session, 2026-12-11. Verdict: changes requested, nothing blocking. It traced every new `visible:` site (all outside layouts, each sets `x` or `y`, none takes input), and found `SettingRowInfo`/`SettingRowReset`, `SettingsCardTitle`, `ScrollAreaBar`/`ScrollAreaKeys` and the private-property animations equivalent.

1. Decision 3 left out the layout-info rule the code relies on (should fix). Resolved: decision 3 states it, and that hidden elements are evaluated.
2. The memory method differed from ADR-0138's (should fix). Resolved: re-measured with `getrusage`, the same counter as `/usr/bin/time`; the table says which numbers come from the sampler.
3. The list of inlining triggers was incomplete, and the output-property exemption missing (should fix). Resolved: Context lists them all; decision 2 forbids re-inlining extracted components.
4. Decisions 2 and 3 were not checkable, and the shots miss hover and drag states and the three failing tests (should fix). Resolved: decision 3 names the `slint-compiler` check, decision 4 names hand review of unrendered states, Consequences names the failing tests and rule 14, and a follow-up check.
5. The main crate stays over the watch line with no next step (should fix). Resolved: decision 5 accepts 7.2 GiB for now and names the steps.
6. ADR-0240's wording that waits for the split (should fix). Resolved: Supersedes line; the README rows are updated when the owner accepts.
7. "No per-frame work" and identical accessibility were too strong (nit). Resolved: Consequences.
8. Counts: five `if`s in `SettingRow`, about 190 uses (nit). Resolved.

### Owner approval

Salih accepted the ADR on 2026-12-11 (thread decision card).
