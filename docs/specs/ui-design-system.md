# Spec: UI design system

- Status: Draft
- Owner crate(s): `rbs-ui` (toolkit-neutral model: panels, layout, workspaces, layout undo, tokens, live indicator), `rbs-app` (Slint desktop shell; `tokens.slint` is generated from the token file at build time (`rbs_ui::tokens_slint`, written by `rbs-app-ui-base`, ADR-0138) and its values are set at run time; the `rbs-app-ui*` crates compile `rbs-app/ui` into Rust once per build, `ui/components.slint` is the component library)
- Related ADRs: [0094](../adr/0094-ui-interaction-patterns-and-tabler-icon-set.md), [0008](../adr/0008-ui-as-api-client.md), [0013](../adr/0013-zero-cost-when-unused.md), [0015](../adr/0015-ui-design-rules.md), [0016](../adr/0016-native-desktop-ui.md), [0017](../adr/0017-flexible-panels-and-workspaces.md), [0022](../adr/0022-native-ui-toolkit.md), [0049](../adr/0049-main-window-areas-panel-states-and-sizes.md), [0050](../adr/0050-command-registry-menus-and-toolbar.md)
- Rules: [UI principles](../ui/principles.md)

## Purpose

The single source of visual and interaction decisions for every RBS interface.

Binding now (once ADR-0015 is accepted): token names, the component list and contracts, the main window structure, the core flow interaction limits, and the list of non-undoable actions. Tunable: token values, which are initial and will be adjusted in Phase 2 usability testing.

## Tokens

Tokens are defined once in a data file ([`crates/rbs-ui/tokens.toml`](../../crates/rbs-ui/tokens.toml)) and generated into the native toolkit's format (ADR-0016), and exported as CSS variables only for remote clients outside the desktop app. UI code references tokens by name only (rule U6); a value no token covers gets a new token here and in the token file in the same change, never a literal in UI code (steps in the `ui-review` skill).

In the desktop shell every token is a run-time value: the build generates the `Theme` and `Tokens` globals with the built-in values as defaults (so the `.slint` files compile and preview on their own) and a function that copies a parsed token file into them (`rbs-app` `look`). Each window gets the token file in use when it opens, so a theme changes without a new build and costs nothing per frame (bindings read the globals; nothing polls). `Theme` holds one colour set per theme in `THEMES` order and `Theme.active` picks one: the OS scheme, or `Theme.choice`. The file in use is the built-in one; `RBS_TOKENS=<file>` names another complete token file as a development aid (a file that fails the checks below is not used, the built-in one is, and the error bar says why). Users pick, make and share themes as overrides of a built-in theme in Settings › Appearance ([themes spec](themes.md), [ADR-0057](../adr/0057-user-themes-and-appearance-settings.md)).

File layout (format 2; format 1 is format 2 without `[font]` and is still read, with the OS UI font): `[fixed]` holds the colours no theme may change (`color.state.live`, `color.text.on-live`, the Windows close button's `color.caption.close-hover`, `color.caption.close-text`, ADR-0071, and `color.projector.backdrop`, ADR-0125); `[themes.dark]` and `[themes.light]` each define exactly the theme colour names below, as opaque `#rrggbb`; `[length]` (logical pixels: the spacing, size, radius, line, menu, window and keyboard step tokens below), `[duration]` (milliseconds: `motion.fast`, `motion.normal`) `[type]` (`{ size, line, weight }` for the five text styles) and `[font]` (`font.family`, a list of family names, empty for the OS UI font) hold the rest. Every theme in the file also passes the theme rules of the [themes spec](themes.md#theme-rules) (bounds, rules across tokens, distance from the live colour). Token names are lowercase words joined by `.` or `-`. A custom theme is a complete token file; its `[fixed]` values must equal the built-in ones (`#c4262e`, `#ffffff`, `#c42b1c`, `#ffffff`, `#000000`), otherwise it is refused. Elevation and easing tokens are added to the file together with the components that use them. `rbs_ui::tokens` parses the file and fails on a missing, unknown or invalid token, a changed fixed colour, and any failed contrast rule:

- text: `color.text.primary` and `.secondary` on every surface, `color.text.inverse` on `color.accent`, and `color.text.primary` on `color.accent.subtle`: at least 4.5:1; `color.text.on-live` on `color.state.live` and `color.caption.close-text` on `color.caption.close-hover`: at least 4.5:1 in every theme, because all four are fixed;
- non-text: `color.border.focus` on `surface.base` and `.raised`, `color.border.strong`, `color.state.*` and `color.action.destructive` on `surface.raised`, `color.meter.*` on `surface.sunken`, and `color.state.live` on `surface.base`: at least 3:1;
- the theme rules of the [themes spec](themes.md#theme-rules) add the pairs the UI draws besides (error text at 4.5:1, among others); a test reads the `.slint` files and fails on a drawn pair no rule covers;
- `color.state.error` and `color.action.destructive` differ in hue from `color.state.live` by at least 45 degrees (rule U12).  `color.meter.clip` is red on purpose (owner, 2026-12-05) and keeps only the ΔE2000 distance.

### Colour (semantic names, per theme)

| Token | Use |
| --- | --- |
| `color.surface.base` / `.raised` / `.overlay` / `.sunken` | Window background, panels, popovers and the plate under the pointer, wells. `overlay` must differ from `raised`, so a row under the pointer is visible on every theme |
| `color.scrollbar.thumb` / `.thumb-hot` | A `ScrollArea` thumb idle, and under the pointer or dragged. `thumb` at least 3:1 on `surface.raised` and `.base`, `thumb-hot` at least 3:1 on its `surface.overlay` track, in every theme (it shows where the user is in a list). Themeable |
| `color.surface.checker` | The darker squares of the pattern behind a picture's transparent parts, on `surface.sunken` (a `ListRow` picture with `picture-checker`). Decorative: it carries no information |
| `color.text.primary` / `.secondary` / `.disabled` / `.inverse` | Text |
| `color.border.subtle` / `.strong` / `.focus` | Dividers, inputs, focus ring |
| `color.accent` / `.accent.hover` / `.accent.subtle` | Primary actions, selection |
| `color.accent.pressed` / `.accent.subtle.hover` | A primary button while pressed; a checked button under the pointer |
| `color.button.fill` / `.button.hover` / `.button.pressed` | Secondary button at rest, under the pointer and pressed; ghost under the pointer and pressed (Tint look) |
| `color.button.chip` | The small chip behind the lead icon of an unfilled button with text |
| `color.action.destructive.subtle` / `.action.destructive.subtle.hover` | Danger button fill, at rest and under the pointer |
| `color.brand` | The RBS mark (a 6-blade hexagonal aperture), drawn on `color.surface.raised` and `.overlay` |
| `color.state.live` / `color.text.on-live` | Live and recording only (rule U12), and the text on it; fixed, themes cannot change them |
| `color.caption.close-hover` / `color.caption.close-text` | The Close window button under the pointer, as Windows draws it (ADR-0071; the same on macOS, ADR-0180); fixed |
| `color.projector.backdrop` | Around the picture in a projector window (ADR-0125): black in every theme, because a video call shares it; fixed |
| `color.state.warning` / `.healthy` | Status |
| `color.state.error` / `color.action.destructive` | Errors and destructive actions; hue clearly distinct from `color.state.live`, always with icon or text |
| `color.toast.surface` / `color.toast.edge` | Notice card (toast and error bar): a quiet fill, and the thin outline that sets the card off from the window and the panels |
| `color.ground.tint-a` / `.tint-b` | The tinted look (owner 2026-12-05): two soft corner tints of the window ground (`GroundTint`), top left and bottom right, fading into `surface.base`; never behind text alone |
| `color.panel.rim` / `color.panel.lift` | A docked panel's and a Settings card's one-pixel rim and the colour of the soft shadow it floats on (`PanelCard`, `SurfaceCard`) |
| `color.preview.ground` / `color.preview.frame` | The picture panel's ground around the canvas (lighter than the black canvas, so a black full-screen source still shows where the canvas ends) and the one-pixel line drawn just outside the canvas; the line is a decorative boundary (exempt from the drawn-pair test) and never the accent of a source's selection |
| `color.guide.align` | The one-pixel line the preview draws while a source is dragged and shares an edge, centre or size with another source or the canvas (ADR-0232); drawn by the native layer, so no Slint contrast pair; a hue apart from the accent and the live red |
| `color.button.top` / `.bottom` / `.rim` / `.lift` / `.ring` | Rim-light buttons without theme effects: the face's top and bottom stops round `button.fill`, its rim, its lift shadow, and the neutral ring outside a hovered button (3:1 on `surface.raised`, `.base`, `.overlay`, `.sunken`, `accent.subtle`, `toast.surface` and both ground tints; never blue, so it does not read as the focus ring) |
| `color.accent.top` / `.bottom` / `.rim` | The same for a primary button round `accent`; `text.inverse` keeps 4.5:1 on both stops |
| `color.meter.low` / `.mid` / `.high` / `.clip` | Audio meters (paired with markers, never colour alone) |
| `color.loudness.fill` / `.target` | The master's loudness bar and its target mark (ADR-0092); the value is also a number, never colour alone |

Themes: `dark` (default when the OS is dark) and `light` (a high-contrast theme was removed in [ADR-0123](../adr/0123-remove-the-high-contrast-theme.md)). Every pair of text and surface tokens must pass the U7 contrast check; CI verifies it from the token file.

### Typography

One family: the OS UI font (owner decision 2026-11-16; the built-in token file's `font.family` is empty, and a later setting will let the user choose a family). Numbers in meters and stats use its tabular figures.

| Token | Size / line height (px at 100 %) | Weight |
| --- | --- | --- |
| `type.caption` | 12 / 16 | 400 |
| `type.body` | 13 / 20 | 400 |
| `type.label` | 13 / 20 | 500 |
| `type.title` | 15 / 22 | 600 |
| `type.heading` | 20 / 28 | 600 |
| `type.display` | 40 / 48 | 600 (a number read from across the room: the Voice check countdown, ADR-0236) |

### Space, size, shape, motion

| Group | Tokens |
| --- | --- |
| Spacing (4 px grid) | `space.1`=4, `space.2`=8, `space.3`=12, `space.4`=16, `space.6`=24, `space.8`=32 |
| Panel spacing (floors, ADR-0076) | `size.panel.pad`=12 (floor 8), `size.section.gap`=16 (floor 12), `size.field.gap`=8 (floor 6), `size.field.compact`=96 (preferred width of a short NumberField: insets, bar thickness; not themeable), `size.field.drag-step`=4 (pointer travel per step when a NumberField is dragged; not themeable) |
| Control height | `size.control.sm`=24 (dense Advanced/Expert views only), `.md`=28 (default), `.lg`=32, `size.color.code`=128 (width of a colour code field, enough for `#rrggbbaa` and its copy button; not themeable) |
| Radius | `radius.sm`=4, `radius.md`=6, `radius.lg`=12 (docked panels and Settings cards, ADR-0112), `radius.button`=8 (a button with text; a button with only an icon is round) |
| Button chip | `size.button.chip`=20 (the lead icon's chip, `radius.md`) |
| Tinted look | `size.ground.tint`=1100 (the corner tints' diameter), `size.panel.lift`=4 / `size.panel.lift-y`=1 (5 px, inside the 6 px gap between panels) (a panel's shadow blur and drop), `size.button.lift`=2 / `size.button.lift-y`=0 (a button's and a switch knob's; 2 px, the compact extent), `size.ring.gap`=1 (between a hovered button and its `size.border` wide `HoverRing`; 2 px reach; a clipping box with buttons at its edge is a `RingClip`, which clips that reach outside its own edges, so the ring is never cut), `size.row.mark`=3 / `size.row.mark-h`=16 (the accent mark of a chosen list row); not themeable (ADR-0225) |
| Switch | `size.toggle.mark`=8 (the state mark in the track: the bar's length and the ring's diameter), `size.toggle.stretch`=4 (how much the knob grows while pressed); not themeable |
| Lines | `size.border`=1, `size.focus-ring`=2 |
| Icons | `size.icon.box`=16 (icon box), `size.icon.stroke`=1.5 (line width) |
| Menus | `size.menu.sm`=220, `size.menu.md`=300 (menu widths), `size.toolbar.workspace-max`=120 (the widest the toolbar's workspace name gets before it is cut short; not themeable), `size.select.list-h`=320 (a drop-down list's height before it scrolls, about ten options), `size.picker.w`=420, `size.picker.list-h`=372, `size.picker.badge`=20 (the searchable picker's width, its list's height before it scrolls, and a row badge's height; not themeable), `size.app-menu.w`=600, `size.app-menu.categories`=165, `size.app-menu.list-h`=450 (RBS menu width, category column width, item list height before it scrolls) |
| Scrolling and lists | `size.scrollbar.thumb`=4 and `size.scrollbar.thumb-hot`=8 (a `ScrollArea` thumb idle and under the pointer), `size.scrollbar.hit`=12 (the room always kept for the bar, and its track), `size.scrollbar.thumb-min`=24 (shortest thumb), `size.list.cell-min-w`=120 (narrowest cell of a `ListBox` in automatic columns), `size.list.indent`=24 (a row nested under another, ADR-0173; not themeable). Themeable; the bounds 2–6, 6–10 and 10–16 keep `thumb` ≤ `thumb-hot` ≤ `hit`, `thumb-min` 16–48, `cell-min-w` 80–240 |
| Rows | `size.row.picture.sm`=24, `size.row.picture.md`=36, `size.row.picture.lg`=54 (height of a `ListRow` picture in a 16:9 well), `size.row.picture.check`=6 (square of the pattern behind transparent parts), `size.row.stack-below`=280 (a `SettingRow` narrower than this, or whose control needs more than half its width, puts the control under the name; ADR-0114), `size.props.column-min`=240 and `size.props.column-max`=440 (Properties: two columns of sections from twice the narrowest plus a gap, one column never wider than the widest) |
| Transition rail | `size.transition.between`=156 (column between the pictures), `size.transition.below`=44 (row below them), `size.transition.min-picture`=160 and `size.transition.min-h`=240 (below them when narrower or shorter), `size.transition.type`=112, `size.transition.type-min`=72, `size.transition.duration`=88 (field widths below the pictures), `size.transition.tbar`=240 (the narrowest T-bar below the pictures, ADR-0135), `size.transition.compact`=840 (narrower: duration and caption hidden, the T-bar shares the rest of the row), `size.transition.narrow`=40 (narrower: the Transition panel shows only its button), `size.transition.short`=120 (narrower: the button says "Go" and the studio mode hint is hidden) |
| Source tab list | `size.target.thumb-w`=96 and `size.target.thumb-h`=54 (the picture in front of a display's or window's name, 16:9; not themeable), `size.target.preview-h`=280 and `size.target.preview-min-h`=160 (the capture region preview in Source settings: its height at the fitted window size, and the least it shrinks to; not themeable) |
| Toast | `size.toast.border`=1 (outline; themeable, floor 1, up to 4, so a theme cannot drop it), `size.toast.rail`=2 (the time-left ring's stroke; not themeable, floor 2), `size.toast.edge`=4 (the coloured edge for the kind of notice; not themeable), `size.toast.max`=480 (widest the card may be; a longer message elides; not themeable, so a theme cannot grow it to the window), `size.toast.wide`=720 (widest the error bar may be, its message wrapping to two lines first; not themeable) |
| Status bar | `size.status.note-max`=200 (the widest the saved-file note may be, about 30 characters of caption text; a longer file name elides; not themeable, owner 2026-12-17) |
| First run | `size.first-run.w`=480 (the first-run card, ADR-0113; not themeable) |
| Guest window | `size.guest.w`=480 (the Share and Add guest window, ADR-0139 phase 1d), `size.guest.code-h`=56 (a code box, two lines of text), `size.guest.word-h`=44 (one word of the check phrase), `size.guest.step-dot`=18 (a step's number circle), `size.guest.number`=40 (the share number and the check number as big digits) and `size.guest.number-h`=84 (their box), `size.guest.entry-h`=96 (where a code or number is typed or pasted, `CodeField`), `size.guest.header-tile`=40 and `size.guest.header-icon`=22 (the header picture), `size.guest.status-dot`=8 (the dot of a status badge); not themeable |
| Call window | `size.call.strip-h`=56 (the control strip under the host's picture in the guest's Host view, ADR-0233 decision 2), `size.call.self-view-w`=200 (the self-view tile's width, 16:9, in the picture's lower-right corner); not themeable |
| Windows | `size.window.w`=1440, `size.window.h`=900 (first-start main window), `size.window.min-w`=1280, `size.window.min-h`=720 (U11 minimum of the main window), `size.floating.w`=640, `size.floating.h`=420 (first size of a floating window), `size.floating.min-h`=240 and `size.floating.max-h`=760 (the least and the most a window sized to its content opens at; beyond the most it scrolls), `size.settings.w`=920, `size.settings.h`=680 (first size of the Settings window), `size.rule.w`=640 and `size.rule.min-w`=360 (first and least width of the Rule window, ADR-0200), `size.voice-check.w`=600 and `size.voice-check.h`=640 (first size of the Voice check window, ADR-0236), `size.caption.w`=46 (a window button, ADR-0071, ADR-0180), `size.projector.resize-edge`=8 (how near the edge of a frameless projector a press resizes it on Windows, ADR-0125; not themeable) |
| Keyboard steps | `step.nudge`=8, `step.nudge-large`=128 (splitter move per arrow key, with Shift) |
| Text | `size.tracking.caps`=0.5 (letter spacing of uppercase section titles) |
| Meters | `size.meter.peak`=2 (width of the peak hold marker in a level bar), `size.meter.bar`=12 (thickness of the level bar, its short side, so the low, mid and high zones read as bands), `size.meter.scale`=9 and `size.meter.scale-line`=12 (font size and row height of the dB scale under the Mixer faders; smaller than `type.caption`, and not a text style because those cannot go below 11), `size.meter.readout`=56 (fixed width of a level readout beside a fader, enough for "−60.0 dB" / "Silent"), `size.meter.loudness`=6 (thickness of the master's loudness bar, ADR-0092), `size.meter.target`=2 (thickness of the target mark across it), `size.meter.clip`=3 (thickness of the clip strip at the end of a level bar), `size.slider.track`=4 (thickness of a Slider's and a VSlider's track, the same in both orientations), `size.eq.curve-h`=72 and `size.eq.curve-line`=1.5 (height and line width of the equaliser's response curve, ADR-0130 decision 10), `size.mixer.strip`=104 (width of one Mixer column strip: meter, fixed-width VSlider and control column; the name elides; the VSlider must not grow horizontally), `size.mixer.controls`=48 (columns control column: compact level text above the icon buttons), `size.mixer.min-h`=172 (minimum columns-strip height: name row plus the five control slots; a shorter Mixer scrolls), `size.mixer.splitter`=6 (reserved). Scenes grid (ADR-0251): `size.scene-tile.min`=112, `size.scene-tile.max`=400 and `size.scene-tile.default`=168 (the tile size slider's range and default, logical px; equal to `rbs_ui::workspace::SCENE_TILE_*`), `size.scene-tile.mark`=2 (border of the shown or preview tile), `size.scene-tile.sketch-line`=1 (outline of a layout sketch's boxes). Not themeable |
| Elevation | `elevation.0` (flat), `elevation.1` (popovers), `elevation.2` (dialogs); subtle, no heavy shadows |
| Motion | `motion.fast`=120 ms, `motion.normal`=180 ms, `motion.easing.standard`; all motion disabled under "reduce motion" |
| Delays | `motion.hover-open`=400 ms (hover time before an auto-hide edge tab slides its panel out; not motion, so it stays under "reduce motion", where the panel appears without sliding) |
| Repeat | `delay.repeat-start`=400 ms, `delay.repeat`=80 ms (a held stepper button waits, then steps at this interval; not motion, so not off under "reduce motion") |
| Live edit | `delay.live-edit`=16 ms (a `NumberField` being dragged sends a new value at most once per interval, about one frame; not motion) |
| Drag settle | `delay.drag-settle`=1000 ms (a Properties slider that was let go, Angle and Crop › Zoom, keeps showing the dragged value until the studio shows it, at most this long; one step of its drag is with the studio at a time; not motion; not themeable) |
| Tooltip | `delay.tooltip`=500 ms (the pointer rests on a control before its `Tooltip` shows; keyboard focus shows it at once; not motion) |
| Submenu | `delay.submenu`=120 ms (the pointer rests on a menu row with a submenu before the submenu opens; a click opens it at once; not motion, ADR-0137) |
| Toast | `delay.toast`=8000 ms (how long a toast or the error bar stays before it closes), `delay.toast-tick`=1000 ms (how often the seconds left step), `delay.toast-undo`=3000 ms (the undo toast after deleting or removing a source, owner 2026-11-22), `delay.status-item`=10000 ms (how long a transient status bar note stays once fully visible while the bar is crowded, ADR-0254), `delay.copied`=1500 ms (how long a `CopyText` reads "Copied to the clipboard."). Not motion, so both stay under reduce motion. Not themeable |
| Projector | `delay.projector-cursor`=2000 ms (the pointer hides after resting this long over a projector, so a shared picture shows no pointer; not motion; not themeable) |
| Settings search | `delay.find-fallback`=120 ms (how long the Settings window waits for a setting's row to answer before it shows the card instead), `delay.find-mark`=2000 ms (how long the row or card found stays marked). Not motion. Not themeable ([settings-search.md](settings-search.md)) |

A token file cannot set `size.focus-ring` below 2 or `size.icon.box` / `size.icon.stroke` below 12 / 1 (U7) or `size.window.min-w` / `.min-h` below 1280 / 720 (U11) or `size.toast.border` / `size.toast.rail` below 1 / 2 (the notice and its time stay visible); the loader rejects such a file.

## Components

The library is the only way to build UI (rule U6). Each component has: states (default, hover, pressed, focused, disabled, error), keyboard behaviour, accessible name and role, light and dark screenshots, and usage notes.

Initial set: Button (primary, secondary, ghost, danger, live: only to stop a live or recording output, in the fixed live colour, link: the one action of a notice card, its word in `accent` and `accent.hover` while hovered or pressed, no fill), IconButton, SplitButton, Toggle, Checkbox, Radio, Select, Combobox, Slider and VSlider (the same control drawn upright with 1 at the top: value, keys, scroll wheel, double-click reset and accessibility as Slider; with numeric entry), NumberField (drag to change), TextField (editable, disabled, read-only for text the user copies, such as a token shown once: `copy-all()` puts its text on the clipboard; `end-inset` shortens the text so a control can sit inside the trailing end, or password for a secret: what is typed is never shown and leaving the field does not confirm it; `placeholder` is shown in `text.secondary` while it is empty, saying what an empty value means, never its name), CountdownClose (a notice's Dismiss with the time left as a ring around it), CopyText (words copied with one click, Return or Space: the whole text goes on the clipboard, also what an elided line hides, and the words read "Copied to the clipboard." for `delay.copied`; wraps to at most `lines` lines, then elides; role button named after the text, tooltip "Click to copy the whole message."; first use: the error bar), TextArea (several lines: Return starts a new line, leaving the field confirms it as one change; at least `lines` control heights high and growing with its text; rest `border.subtle`, focused `border.focus`, disabled `text.disabled`; first use: a text source's text, ADR-0129), CodeField (where a pairing code or number is typed or pasted, `size.guest.entry-h` high: up to `short-max` characters, and while empty, it shows the big digits of the number box, centred, the caret too; the placeholder hides while it has focus; a longer code wraps over several lines in the caption size; Return confirms and never starts a line, leaving the field confirms nothing; a Paste button replaces the text with the clipboard; empty shows `placeholder`, focused `border.focus`, disabled `text.disabled`; first use: the guest window, ADR-0203), ColorPicker, Tabs, SegmentedControl, List and TreeList (drag reorder, inline rename), ContextMenu, Popover, Dialog, Toast, Tooltip, PropertyGrid (generated from a settings schema), EmptyState, StatusBadge (live, recording, warning), AudioMeter, AudioStrip (meter, fader, mute, monitor, filters), PreviewCanvas (handles, snapping, guides), SceneCard (thumbnail, name, live badge), TransitionPicker (preview thumbnail), CommandPalette, KeyboardShortcutHint (a chord as a key chip with an optional tag such as "Global"; implemented), SizeNest (fixed picture sizes nested in one frame: 720p inside 1080p inside 1440p inside 4K).

The library is described in two parts:

- [Icons](ui-design-system/icons.md): the icon set: what each icon means, its name in `rbs_ui::icon::ICONS` and where it is used.
- [Library components](ui-design-system/components.md): the shared components after the icon set: toasts, rows, pickers, scroll areas, dialog buttons, setting rows and meters.

## Component standards

Every panel and window is built from these components with these shapes ([ADR-0076](../adr/0076-component-standards-and-panel-spacing.md)); a panel does not draw its own titles, tabs or action buttons. The owner's goal: a user can read a window and see its categories at once.

| Job | Component | Fixed shape |
| --- | --- | --- |
| Switch between views of one thing (Transform, Filters, Audio) | `Tabs` | One sunken pill filling the row (`color.surface.sunken`, `border.subtle`, `radius.md`, `size.control.md` high), inset in the panel. Each title shares the track; a tab's room is its title plus `space.2` on each side, and a narrow panel takes it down to `space.1` on each side before the row grows wider than the panel, so titles stay whole. Chosen tab: a raised plate (`color.surface.overlay`, `radius.sm`), `text.primary`, `type.label` bold. Others: `text.secondary`, a `surface.raised` plate under the pointer. No underline. Text only (an icon only with a title). The row is one focus stop (Tab enters and leaves it); Left, Right, Home and End choose a tab and the focus ring follows it. Tabs are role tab in a tab list, the chosen one reported as checked. Arrow keys are fixed Left and Right (no right-to-left handling yet) and a tab cannot be disabled yet. |
| Pick one value of a few (Shape) | `SegmentedControl` | Sunken track; never used to switch views. |
| Pick a fixed picture size | `SizeNest` | One 16:9 well. 4K, 1440p, 1080p and 720p share its top-left corner at their pixel ratio. The line under the well names the hovered or chosen size. Anything else is a dense button. |
| Start a group of fields | `SectionHeader` | Title in sentence case, `type.label`, `text.primary` (ADR-0112 decision 5). No rule after the title. `size.section.gap` above (none for the first), `size.field.gap` below. Optional `chevron-down` (open) / `chevron-right` (closed): the whole row is a button with its expanded state and a `surface.overlay` plate under the pointer; a closed section draws nothing and takes no room. |
| A label with a field | Field / `NumberField` / `Toggle` rows | `size.field.gap` between rows and between the two columns of a grid; the label in `text.secondary` inside or above the field. |
| An explanation | Hint text | `type.caption`, `text.secondary`, word-wrapped, `size.field.gap` above, never touching the next section's header. |
| An action | `Button` | Tint look (ADR-0118): soft corners (`radius.button`), and a button with only an icon is round (its box square). `primary` (filled `accent`, `accent.hover` under the pointer, `accent.pressed` while pressed, a hairline of `accent.hover` along the top while it rests, one per window or section), `secondary` (a quiet `button.fill`; `button.hover` and `button.pressed`; a `border.subtle` outline only while `Theme.button-outline` is on, that is while this fill or the danger fill is closer than 1.15:1 to a surface; a checked one uses `accent.subtle`, `accent.subtle.hover` under the pointer and while pressed, with an `accent` outline), `ghost` (no fill until the pointer brings `button.hover`, unless `framed`, which keeps `button.fill` at rest — the mixer mute), `danger` (`action.destructive.subtle` fill, `.subtle.hover` under the pointer and while pressed, the outline rule of secondary; icon-only, it rests bare and takes the fill only under the pointer; ink and the `trash` icon in `color.state.error`), `live` (only to stop a live or recording output, filled with the fixed live colour; no hairline, owner 2026-11-14). With text, the lead icon of an unfilled kind sits on a `button.chip` chip (`size.button.chip`, `radius.md`) in `accent` (danger: `state.error` on `surface.raised`), so a row of commands scans by icon. A signal icon (`lead-signal` with `lead-ink`: Record's live dot, a running output's stop square) sits in a `surface.sunken` well instead, with or without text, so `state.live` keeps its 3:1 rule. Colours are the button's; a caller never sets one. **Icons** (owner decision 2026-11-14): a button that runs a command shows its icon before the text (`lead`), so the user learns one way to find actions: Add `plus`, Remove and Delete always `trash`, Reset `reset`, Copy `copy`, Choose a file `folder`, Start and Stop an output `camera`/`bolt`/`dot` and `stop`, Settings `gear` or `sliders`. A button that answers a question (Save, Cancel, Keep, Discard, OK, Apply, Done, and the "Yes, …" and "Keep streaming" answers of a confirmation, `DialogActions`) stays text only, except that a destructive answer still shows `trash`. A command whose icon is missing gets one added to the set; it is never left without one. |

**Interaction patterns** ([ADR-0094](../adr/0094-ui-interaction-patterns-and-tabler-icon-set.md), components added by the migration steps listed there; until a component exists the rule applies to new and edited UI by the nearest existing component):

- `InfoHint`: an `info` icon button after a label (hit target at least 24 px); press opens an in-window overlay (not a `PopupWindow`) with the explanation and "Default ... · range ..."; Escape or an outside click closes it and focus returns to the button.
- `Tooltip`: one host per window, shown on hover after `delay.tooltip` and at once on keyboard focus, kept while the pointer is over its control or over it, dismissed by Escape; it is the name of an icon-only control and the reason a disabled control is disabled. Drawn on `surface.overlay` with a `border.subtle` hairline. Only the active window shows one. It closes when its window loses the activation (another window opens or takes the focus), on a press or a scroll anywhere in the window, when the pointer leaves the window, and when the pointer moves off its control and the tooltip, also when the control went away under the pointer or the move is onto a control without a tooltip (`rbs-app` `window_events`). Focus left by a click does not keep it, and focus that comes back with its window does not show it.
- `StatusLine`: icon, one line and an optional action; info, success, warning or error; space reserved or overlaid while live, never moving controls.
- `ProblemStrip` (ADR-0237): one control high over a picture panel while a recording or stream has a problem: outline and warning icon in `state.warning` or `state.error` (never the live red), one elided sentence, "N more", one link button. The native picture moves below it, as below the audio-only strip; the two stack. The owner chose that this strip moves the picture while a problem lasts (2026-12-11), an exception to `StatusLine`'s rule for this strip only. It stays at least 10 s.
- `FeatureSection`: feature name flush left, then `InfoHint`, fold chevron and `Toggle` on the right; on expands the parameters (flush left, same edge as the name) and shows the chevron, off collapses them and hides the chevron; parameters are kept while off.
- Controls by option count, one menu system (`CommandMenu`), icons instead of buttons for universal actions, and the Tabler icon set: see the ADR, rules A to F.

Spacing: a panel's content has `size.panel.pad` on every side. Panels use `size.panel.pad`, `size.section.gap` and `size.field.gap`, not `space.*`, because these have floors (8, 12 and 6 px) no theme can go below; `space.*` stays for small parts inside a component. Section order in a panel puts the most used section first, and the destructive one (Delete source) last in its own section ("Remove"), so it is never beside a common action. A static title with no collapse (the Filters tab's) is the private `SectionTitle` in `studio.slint`, the same look as plain text for screen readers, until the library has a plain header. Slint has no heading role; headers are not exposed as headings yet. A `danger` Button always shows the `trash` icon and a caller cannot turn it off; its ink uses `color.state.error`, which has the contrast rules for error text on every surface (the same colour as `color.action.destructive`). The icon is the cue besides the colour.

**Filling a row.** A scrolling panel (`ScrollArea`, whose inner flickable is `size.scrollbar.hit` narrower than the area) gives its list that width only when the list does not set `width` and the flickable does not set `content-width`. Properties is the pattern. `width: 100%` on that list is the preferred width of the contents: a short control stays short, and a long label looks full. A control that fills the row sets `horizontal-stretch: 1` and does not set `width` (a width binding turns stretch off). `Tabs` and `SegmentedControl` do this. The track's own layout then sets `width: parent.width`, because a layout inside a rectangle stays as wide as its labels until it is given the track. Do not set a field's `preferred-width` or `min-width` to `0px` to make it grow: with no extra space the field disappears. Give the row the panel width first, then `horizontal-stretch: 1` on the field.

Collapsible sections: a section's open or closed state is kept by section id while the app runs, shared by every window that shows the panel (saving it in the workspace file comes later); sections start open, and a panel may start a rarely used section closed when its spec says so.

**Window size and the screen** (owner 2026-12-11, `rbs-app` `window_fit`). Every window fits on its screen, with every card and section open. A window opens at the size it asks for, grown to what its layout needs (a window whose content says how tall it wants to be, such as the Settings section list, opens that tall) and shrunk to the area windows may use on the display (without the menu bar, Dock or taskbar, and less the title bar); it opens centred on the main window and is then moved onto that area. The main window and floating panel windows are shrunk and moved the same way when they first show, once the system has created their OS window (the main window is shown before the event loop runs, so a fit on the loop's first turn would find no screen yet), and Source settings never grows past that area while it follows its content. What does not fit scrolls inside the window (`ScrollArea`), so nothing is cut off below the screen's edge. No window's layout may need more than 1280 x 640 points (`SMALLEST_WORK_AREA`: a 1920 x 1080 laptop at 150 %, less the taskbar and a title bar) in any section or option level; above that the system keeps the window larger than the screen. `tests/all/window_fit.rs` holds every window in `ui/` to it and fails when a new window is not listed.

## Main window structure

The main window is a frame around a centre and three areas ([ADR-0049](../adr/0049-main-window-areas-panel-states-and-sizes.md)). The picture shows the built-in Edit workspace.

```
+--------------------------------------------------------------------------------+
| Menu bar: File Edit View Scene Source Output Tools Window Help                 | (macOS: system menu bar)
+--------------------------------------------------------------------------------+
| Toolbar (per workspace, customisable): mode | + Scene
|   Transition | screenshot marker replay ~ search [L][B][R] [live indicator] Go live Record |
+--+------------+--------------------------------------------+---------------+--+
|e | Left area  |  Centre                                    | Right area    |e |
|d | Scenes     |  Preview (studio mode: Preview | Transition | Inspector     |d |
|g |------------|  rail | Program)                           |---------------|g |
|e | Sources    |                                            | Filters (coll.)|e |
|  |            |                                            |               |  |
|t +------------+--------------------------------------------+---------------+t |
|a | Bottom area: Mixer (collapsed: one-line meter strip)                    |a |
|bs|                                                                         |bs|
+--+-------------------------------------------------------------------------+--+
| Status bar: live/rec state + time, bitrate, dropped frames, CPU, GPU           |
+--------------------------------------------------------------------------------+
```

- **Frame.** Toolbar row, content, status bar. The menu bar exists only on macOS, in the system menu bar; Windows and Linux use the RBS menu (ADR-0069). On Windows and macOS the toolbar row is also the title bar (ADR-0071, ADR-0180): the OS title bar is taken away (on macOS it becomes transparent and hidden, with its buttons hidden) and the row ends with the same window buttons; Linux keeps the OS title bar for now. On macOS the row is at least as tall as the system's title bar (`Shell.caption-min-height`, measured, not a token). The live indicator (U4, U21) is in the toolbar row's end group on every platform, just before Go live and Record (owner, 2026-12-17); the Settings button (while shown, owner 2026-12-16) and the window buttons follow them. Go live and Record each keep one width in every state, the width of their widest form (the resting title, or the short End or Stop with its Hold or Pause half and the vertical ▾), and the button fills it; the search pill takes its room as if the indicator showed at least "LIVE · REC". So starting, pausing or stopping an output moves no button and no pill: the indicator comes and goes in the free space on the buttons' left (a viewer's report, 2026-12-17). The toolbar can be hidden (View › Toolbar): its items go and its row stays as a slim strip that holds the live indicator, so the indicator never moves and never shares a row with the menu bar (a native Windows menu bar and Slint's drawn Linux menu bar cannot hold other elements). The menu bar cannot be hidden. The live indicator is compact: idle it is not shown at all (the status bar says "Not live · not recording", or "Not recording" while no canvas streams, ADR-0148 decision 8, so the state is still in words, U4), and the toolbar's last item sits at the row's right end. While live or recording it is a small chip in `state.live` (`radius.sm`, `type.caption` in the label weight, `text.on.live`) with a `dot` and "REC", "LIVE" or "LIVE · REC". While RBS sends to the virtual camera (ADR-0066 decision 12; an app may be showing it to other people) the chip shows too, with "CAM" ("CAM" alone, or "LIVE · CAM", "REC · CAM", "LIVE · REC · CAM"); the camera has no duration, so it needs no tick. The duration and the outputs are in the status bar: a `dot` in `state.live`, then "Recording 0:00:07 · <file>", "Live 0:12:30 · not recording · <host>" or "Live and recording 0:12:30 · <host> · <file>", followed by " · virtual camera on" while it sends ("Virtual camera on · not live · not recording" when nothing else runs). The indicator's accessible name holds the whole text ("Live status: Recording 0:00:07 · <file>"). While the status bar cannot be hidden, the frame does not repeat the duration and outputs; a hidden status bar (U21) will need the indicator to show them again. Screenshots: `docs/ui/screenshots/live-indicator-{dark,light}.png` (not live, recording, live and recording; toolbar row and status bar).
- **Areas.** `left`, `right` and `bottom` hold panels around the `centre`. Each has a size in logical pixels (width, or height for `bottom`) and can be hidden and shown with its toolbar toggle or the View menu (no shortcut is bound by default, U21); hiding keeps its panels and size. Hide side panels (`ui.area.hide_all`) hides all three and Show side panels (`ui.area.show_all`) shows them again. An area that is visible but empty takes no space. The bottom area spans the full width under the other three, unless the left or right area is set to run the full window height (ADR-0197: drop a panel near that side edge beside the bottom area, or panel menu › Full window height, `ui.panel.full_height`; the flag is saved in the workspace file as `full_height` on that area and is cleared when the area empties); then the bottom area spans only the width beside it. While a panel is dragged (ADR-0197) its tab stays as an empty slot, every stack that takes it is outlined in `accent`, a card with its icon and title follows the pointer, the stack the drop would fill is shaded, and Escape cancels without moving it. The centre always exists and takes the remaining space; with every area hidden and an empty centre it shows an empty state with Show areas and Reset layout (U10).
- **Edge tabs.** Auto-hidden panels show as tabs on the left, right or bottom window edge (outside the areas, inside the frame); there are no top edge tabs, so nothing sits between the toolbar and the content. An edge with no auto-hidden panel takes no space. Edge tabs stay visible when their area is hidden. Floating windows have no areas: their stacks can collapse but not auto-hide.
- **Look** (implemented, matching the owner's chosen mockup E): the content sits on `surface.base`. Each tab stack is a card: `surface.raised`, `radius.lg`, with a `border.subtle` line only while `Theme.panel-outline` is on (ADR-0112 decision 3: the panel colour is closer than 1.15:1 to the window ground), with gaps of the layout's divider thickness (6 px) between cards and around them; a divider is invisible until hovered, dragged or keyboard-focused, then drawn in `accent`; releasing the pointer leaves it unfocused. A card's header is `size.control.lg` high and the same surface as the card, with no rule under the row. A collapsed stack draws only that title row, and an area whose stacks are all collapsed is only as tall or wide as those rows; it keeps its saved size for when a stack expands. One panel shows its name as plain text, with no underline. Two or more panels in the stack are tabs: text, the shown one underlined in `accent` for the width of its title (`size.tab.indicator`, no tab background), and on the right Auto-hide (`pin`), Collapse or Expand (`chevron-down` / `chevron-right`, reporting expanded or collapsed) and the panel menu (`more`, opening under the button); a right click on a tab opens that menu too, under the tab row's start. The centre's last expanded stack shows no Collapse and a centre of one stack no Auto-hide. Edge tabs are cards `size.control.md` wide with the panel's icon and its title turned along the edge; clicking one (or Enter or Space) slides its panel out over the dock area along that edge, `size` wide, as a card with Pin and Hide; Escape, Hide, the tab again, or a click on the dock outside the slid-out panel slides it back, and so does another command (a toolbar button, a menu item). Pinning, closing or adding an auto-hidden panel slides it back too. Opening a panel (`ui.panel.open`, including Properties from a source's menu) shows it: a hidden area is shown, a collapsed stack expands, and an auto-hidden panel slides out over the dock. The slid-out panel is reported to the preview layer like a toast (ADR-0054). Not yet: hover to open with its delay and grace period, and sliding animation. **Dragging a tab** (ADR-0049 decision 5, inside one window, not while the layout is locked) moves its panel: over a stack, its title row or middle drops the panel in as a tab, and the outer 30 % on each side puts it in a new stack on that side, sharing the stack's place half and half (one layout undo step); within 16 px of the dock area's edge it goes to that edge of the window (in the main window, that area's outer side). `rbs-ui` (`frame::drop_target`) decides the target; the shell shades the part the drop would fill in `accent.subtle` with an `accent` border, reported to the preview layer like a toast. Dropping a panel where nothing would change shows no guide. Tearing off to a new window and dropping into another window stay with the panel menu's Float and Dock for now. The toolbar row is `size.control.md` plus `space.1` above and below on `surface.base`: the Workspace picker as a secondary `Button` in its menu form reading "Workspace <name>" with `chevron-down`, commands as ghost buttons with their icon before the title, area toggles after the Workspace picker as their icon alone on a dense square button (tinted `accent.subtle` while on, the title as accessible name), Go live as the one primary button and Record as a secondary button with a `dot` in the live colour. The status bar is `size.control.sm` plus two borders high on `surface.sunken`; every control in it is a status chip (a dense ghost button at caption size, `StatusChip`), and the chips that fold under "+N" sit in a `RingClip`, so a hovered chip keeps its whole hover ring inside the bar (owner 2026-12-17). After a recording the note names the file by its name alone ("Saved <file name>", at most `size.status.note-max` wide), as a chip with the `folder` icon whose tooltip is the whole path and whose click shows the file in the file manager; an error note stays red text (owner 2026-12-17) with a small Dismiss (`close`) button after it. Every item after the live state comes from one registry (ADR-0254, `rbs_ui::status_bar`, `rbs-app` `status_bar_view`): errors, then warnings, then information, then controls, each class in the order its items first appeared; the items that fit show and the rest fold under a "+N" chip whose popover lists them by name and words, a chevron (`chevron-right`) at the end of each row that does something. The first item always shows, cut short when nothing else fits. A transient item (a saved note, a stream that ended) leaves `delay.status-item` after it was first seen while something is under "+N", never while the pointer is over the bar, a chip has the keyboard focus or the popover is open: live and recording state with duration in words, the stream's connection text, then on the right Output profile and Scene collection (each opens its menu, with New, Duplicate, Rename, Delete, Import and Export) and the canvas size and frame rate. It shows values the app already has and polls nothing (P13); bitrate, dropped frames, CPU and GPU come when a cheap source for them exists. Properties groups its fields under section captions (`type.caption`, uppercase, `text.secondary`): a header row with the source's icon, name and type, then Position and size, Crop and Shape and border; the number fields carry their label inside on the left in `text.secondary` (X, Y, W, H, Left, Right, Top, Bottom) with the value right-aligned. A Mixer row in the rows arrangement is two lines: the kind's icon, the name, the level, the clip box and the icon buttons on the first, then the meter and the fader across the row. A column puts the name on top, the meter and fader in the leftover height, and the readout with the icon buttons under the fader, leaving out any control it does not show. Text fields draw the caret 2 px wide in the selection colour (`accent`, selected text in `text.inverse`) so it shows on `surface.sunken` in every theme.- **Commands.** Every command is in the menu bar; the toolbar only holds a chosen subset (see Commands, menus and the toolbar).

### Planned independent source-placement selection (ADR-0189)

**Not implemented; ADR-0189 is Proposed.** The owner approved independently
selecting and highlighting placements and decided on 2026-11-25 that changing
a shared capture region re-aspects only the selected placement while source
pixels and region remain shared. The control/API contract remains unapproved.
The Sources panel row and a preview hit carry the selected `ItemId`, not only
its `SourceId`; repeated placements of the same source can be selected and
highlighted independently. Properties, context menus, drag/resize, keyboard
actions and attribute dialogs retain that item id for placement-scoped
operations. The selection mark uses the existing selected row and preview
treatments; no new token, component or visual exception is proposed.

Properties keeps shared-source and placement state distinct. Source settings,
filters, audio and playback controls still edit the shared source and affect
every placement. Layout, crop, style, item attribute groups and item order
affect the selected placement only, except for existing source-wide operations:
`item.fit_text_box` still fits every placement of the source, and
`item.set_filled` still changes shared fill with its border effect on the
selected item. Changing the shared capture region re-aspects only the selected
placement; `source.reset` of the `region` group follows the same rule. A Look
changes the selected item's style and the shared source filters.

The UI queries `api.describe` before sending a placement selector. If the
server does not support it, the placement-specific action is disabled or
refused with a plain-language reason and a fixing action; it is never retried
as a source-only request. A request without `item` retains the older
source-addressed behavior. A selected item in the global section is addressed
by its item id without treating the hidden global scene as a showable scene.
Properties opened from a placement must retain that item context. Where the
legacy source-addressed lookup uses `Host::item_of`, it prefers the edited
scene's first matching item and uses the global-scene item only as a fallback.

The existing Paste attributes dialog targets its explicit item list. Pasting
the shared `region` group changes the source region without re-aspecting item
boxes, preserving existing client behavior. Requests without a new opt-in must
retain this behavior. Owner input is needed on whether to keep all paste
requests unchanged, add an opt-in to re-aspect every listed placement of each
affected source, or add an opt-in naming one item from the list per affected
source and re-aspect only that item. The opt-in request shape is unresolved.

### Group Properties (ADR-0184, ADR-0185)

**Implemented; independently reviewed 2026-11-25** (ADR-0185 decision 6). Built in `rbs-app` (`studio_ui/properties_target.rs`,
`GroupProperties` in `studio.slint`) on `group.get` and `group.apply`, without a
tab control (the group has one view). The owner approved the proposal and waived
screenshots on 2026-11-25 (existing components only). Group Scroll is saved and
its live actions act on the running group (`GroupScrollFields`); a live action
without a run is refused with `conflict`, shown in the error bar. Selecting a
group row, or a press on a member's picture, targets the group in Properties:
the header shows its group name, not the topmost member's name. A plain click,
Return or Space on a member row in the Sources list selects that member alone
and shows its individual Properties (ADR-0194); its edits do not batch to the
group. Ctrl/Cmd+click and Shift+click on member rows add or remove them like
any row; a selection that is exactly one group's members targets the group, and
any other multi-selection does not acquire a group target. The target uses scene and group ids and the complete current
member item ids, not a source id standing in for the group.
Members are source placements; nested-scene placements are not supported
(ADR-0188). Group requires at least two selected placements and is refused
with an ungroup-first reason if any explicit or automatically included member
is already grouped (ADR-0186).

The group view offers the covering box's Position and size, Timed show duration
and Show, and the group's own Scroll settings and live controls. Its canvas
selector follows the existing Properties canvas selector. A duration is shown
as mixed when members differ, including a mixture of set and unset; choosing a
value sets every member. A control that cannot act on every member is disabled
with a plain-language reason, including a locked member for move or resize, a
member without a picture for Scroll, or a hidden member without a duration for
Show. Show on an entirely visible group does nothing.
An edit refused after selection refreshes the group state and says why; it is
never retried as separate member edits. A group Scroll moves the group's
composed picture, not the members' individual Scroll runs. It is saved per
canvas; live speed, pause, resume and restart are not undoable. Crop, shape,
border, opacity, rotation, source settings and source filters are not offered
as group controls. Selecting an individual member keeps those individual
controls, with the selected item id preserved for individual placement actions
(ADR-0189). Group changes and unavailable states use the existing library
components, tokens, localisation and accessibility rules; no new visual
exception is implied.

Position and size show the existing unrotated group-transform box; resize
maps that box. The Scroll window instead uses the rotated direct-picture union
defined in the compositor spec, so it can differ from the displayed box.

## Studio panels (first version, ADR-0041)

The app runs the studio in its own process on a control thread (`rbs_app::studio_host`, ADR-0041 decision 7). The UI sends commands and receives updates; it never calls the studio. The studio runs one canvas from the scene collection; the Sources panel shows the scene being edited: the program scene, or the preview scene in studio mode (ADR-0061), while the Mixer always plays the program scene's sources.

The panels are described in three parts:

- [Studio panels](ui-design-system/studio-panels.md): the first version of the studio panels (ADR-0041): Program and Preview, Sources, Properties, Scenes, the Mixer and the source windows.
- [Outputs and live controls](ui-design-system/outputs-and-live-controls.md): Record and Go live, the live controls, pause and hold, the vertical outputs and the outputs list.
- [Settings window](ui-design-system/settings-window.md): the Settings window: its layout and each section.

## Panels and workspaces (contract for U21)

Workspaces are client-side UI state. The desktop UI crate owns the panel model and the workspace format; the engine and `rbs-core` know nothing about them (P1).

The panel model and the commands are described in two parts:

- [Panel model and workspaces](ui-design-system/panel-model.md): the panel model, the workspace file, projector and interact windows (contract for U21).
- [Commands, menus and the toolbar](ui-design-system/commands-and-menus.md): the command registry, the menus and the toolbar.

### Where a feature's settings live

The inspector pattern (as in Figma, Blender, DaVinci Resolve and Visual Studio), so Properties stays short as features grow (owner question, 2026-11-06):

- **Properties is a compact inspector** of the selected item: the settings changed often, per item, at a glance (box, crop, shape and border). It is grouped in sections that collapse and remember their state; a search field comes once it has more than a handful of sections.
- **A feature that grows gets its own panel** (a dockable panel with an id, U21): the mixer, transitions, effects, a theme editor. Properties then shows only a one-line summary of it for the selected item and an Open button that shows that panel with the item selected; editing never happens in two places.
- **Exception: filter chains** (owner's design, mockup E; ADR-0062). They are edited only in the Filters tab of Properties, which stays short because one tab shows at a time; they move to an `rbs.filters` panel only if the tab needs more than one screen. **Mirrored live controls** (volume and mute) show the same single value in the Mixer row and the Audio tab, as on a hardware desk; that is not editing in two places.
- **Rare, complex or one-time work goes to a dialog or a Settings page** (U17): output, encoder and stream settings, import and export, first-time setup.
- Rule of thumb: touched often while live goes in a panel; touched rarely goes in a dialog or Settings. A Properties section that needs more than one screen at the default window size, or needs a large working area (a curve editor, a preview of its own), moves to its own panel.
- New features (crop, filters, themes and later ones) state in their spec where their settings live by these rules.

### Built-in workspaces

| Name | Main window (areas and centre) | Toolbar |
| --- | --- | --- |
| Edit | Left Scenes over Sources; centre the Pictures leaf (`between`: Preview; Program and the Transition rail in studio mode); right Properties; bottom Mixer; edge tabs Library (left, when it exists), Stats and Outputs (right) | Default (as in the example) |
| Live | Left: Scenes. Centre: the Pictures leaf (`between`: Preview; Program and the Transition rail in studio mode). Right hidden. Bottom: Mixer, collapsed to its compact view. Edge tabs (right): Properties and Sources; Stats and Outputs | Mode, Studio mode, Transition, Marker, Save replay, area toggles |
| Minimal | Centre: Program. Left and right hidden | Mode |
| Audio | Centre: Program. Bottom: Mixer, 430 px high (clamped to the bottom area's maximum) | Mode, Mute all |

### Switching

- Client-scoped control API commands `ui.workspace.list` and `ui.workspace.switch(name)` ([control API](control-api/clients.md#client-scoped-ui-commands)), available in the command palette and the workspace menu. Shortcuts are user-assigned; none is bound by default (U21).
- Optional `on_go_live` and `on_stream_end` workspace settings, stored in the UI settings, not in the scene collection or output profile.
- Switching only changes UI state; it never reconfigures sources or outputs.
- Layout changes and switches go into the UI's own layout undo history, not the engine command log. A history step is a whole-workspace snapshot; the moves of one splitter drag form one step; changes that leave the layout as it was record nothing; at least 100 steps are kept.
- Every layout change is a command (open, close, show tab, move to stack, move to edge, float, dock, close window, resize, lock, switch; and with ADR-0049: show or hide an area, collapse or expand a stack, auto-hide or pin a panel, maximize or restore, reset sizes, edit the toolbar, build the studio split). Pointer and keyboard both issue these commands. When `locked` is set, close, move to stack, move to edge, float, dock, close window, resize, auto-hide, pin, toolbar edits and building the studio split are refused if they come from the pointer (collapse, expand, area toggles, maximize and opening an auto-hidden panel stay allowed: they hide or show, they do not rearrange); open, show tab, lock or unlock and switch are always allowed, and every command from the palette, a shortcut or the control API applies.
- The result of every command is validated against the rules above; a command whose result would break one (for example splits nested deeper than 16 levels) is refused, so a workspace can always be saved and loaded again.
- A switch that leaves a guarded panel closed while live shows the same undo toast as closing it. An automatic switch (on go live or stream end) shows one toast naming the previous workspace with a one-click way back; that toast replaces the undo toast for any guarded panel the switch closed, because going back reopens it.
- Deleting a workspace asks for confirmation; deleting a built-in workspace is not possible, only restoring its default.

## Core flows (contract for U1)

Interactions are counted as defined in the UI principles. "Max" is the limit for the whole flow with default choices. The table also holds two U21 flows (switch workspace, hide a panel), marked as such, held to the same counting.

| Flow | Steps | Max |
| --- | --- | --- |
| Add source | "+" on the Sources panel (or drop a file or window onto the preview: 1 drag, done) -> pick a type from large icons with search, recent first -> confirm in the picker, which shows a live preview -> the source is selected on the preview with handles | 3 |
| Add and adjust a filter | Select the source on the preview or list -> "+" in the Filters section of Properties -> pick from a searchable list with previews -> adjust in place; before/after toggle | 3 + adjustments |
| Choose a transition | The Transition rail (studio mode, ADR-0064) shows the current one -> pick another (duration inline) | 2 |
| Create a scene | "+" on Scenes -> type a name (optional template) and confirm | 3 |
| Switch workspace (U21) | Workspace selector in the toolbar (or View › Workspace), or a user-assigned shortcut | 2 (1 with a shortcut) |
| Hide a panel and get it back (U21) | Pin icon (or an area toggle) -> edge tab (or the same toggle) | 1 each way |
| Go live | Go live button. First time only: Settings › Stream, Add destination (pick service, sign in or paste key, automatic checks for bandwidth and encoder); Go live shows in the main window once a destination is on ([ADR-0148](../adr/0148-streaming-follows-its-destinations.md) decision 9, owner approval 2026-11-18) | 1 after setup |

## Actions that cannot be undone

End stream, stop recording, delete a scene collection, delete a recording file, sign out of a service. "Remove from scene" (undoable) and "Delete source" (removes it from every scene; undoable) are distinct commands. Volume, mute and sync offset are live controls, not undo steps (ADR-0059, ADR-0062; no confirmation). Everything else that edits scenes, sources, filters, transitions, audio or settings is undoable.

## Keyboard

Docking by keyboard (U21): Tab moves focus through the frame (menu bar where drawn in the window, toolbar), then each tab stack's tabs and their buttons, then the edge tabs, then the splitters. F10 focuses the menu bar on Windows; on Linux, where Slint's drawn menu bar has no keyboard support yet, F10 opens the same menus as a popup (ADR-0049, decision 8). On a focused tab the panel menu also offers collapse or expand, auto-hide or pin, and maximize or restore; Shift+Esc maximizes or restores the focused panel. Showing or hiding areas has no default shortcut (U21: Ctrl+Alt combinations clash with AltGr); users can assign one. An auto-hidden panel that slides out takes focus and gives it back when it closes. On a focused tab, Enter or Space shows it, the Menu key or Shift+F10 opens its panel menu (move to an edge, move to the next tab stack, float or dock back, close), and Delete closes it. A focused splitter moves by `step.nudge` per arrow key, `step.nudge-large` with Shift. A pointer drag does not focus a splitter. Menus open with the first item focused; Tab and Shift+Tab move between items, Enter or Space chooses one and closes the menu, Escape closes it. Delete or Backspace on a focused tab closes it.

Every menu command is found by the RBS menu's search field (Ctrl/Cmd+K, ADR-0069) with its shortcut; `NOT_IN_MENU` commands are reached by their shortcuts. Defaults include: switch to scene 1-9 (Ctrl/Cmd+1..9), transition preview to program (Ctrl/Cmd+Enter; Space also works while the preview or program has focus), undo/redo, nudge source (arrows, Shift for 10 px), duplicate, delete, toggle studio mode. All shortcuts are rebindable; global hotkeys are opt-in, except the scene position defaults Ctrl/Cmd+1..9, which are global by default on macOS and Windows (ADR-0060 review 2026-11-23). Shortcuts are decided in [ADR-0060](../adr/0060-shortcuts-in-app-and-global.md) and specified in the [shortcuts spec](shortcuts.md): any command registry id (picker choices included) can be bound to a chord in app scope or globally (macOS and Windows), the user's changes are kept in `shortcuts.toml`, conflicts and unsafe chords are refused before they take effect, and Settings › Shortcuts (after Appearance) views, records, removes and resets them. Implemented today: Undo (Ctrl/Cmd+Z), Redo (Ctrl/Cmd+Shift+Z and Ctrl/Cmd+Y) and the scene position defaults once scene commands exist.

Focus and the pointer: one click always reaches the control under the pointer, whichever panel had the focus. A focus scope (`FocusScope`, `RingFocus`) with no child elements that is declared after another element sets `focus-on-click: false`, because Slint's focus-on-click accepts the first press while the scope has no focus and the control under it would need a second click; the control's own click handler takes the focus (`focus-pointer()`). `tests/ui_patterns.rs` checks every `.slint` file.

## Requirements on the UI toolkit

The native toolkit chosen under ADR-0016 (Slint, iced or Qt through `cxx-qt`; ADR-0022 proposes Slint) must satisfy:

1. Renders the engine's shared GPU surface for preview and program without CPU copies.
2. Supports the tokens and components above, including custom drawing for meters and the preview canvas at display refresh rate.
3. Accessibility APIs on Windows, macOS and Linux (screen readers, keyboard focus).
4. gettext `.po` i18n (ADR-0215) and right-to-left layout.
5. Idle CPU near zero when nothing changes on screen.
6. A docking system with tabs, splits and floating windows across monitors (U21), or the ability to build one.
7. A licence compatible with ADR-0010.
8. Rich visualisations (meters, equalizer curves, spectrum, histogram, scopes): light graphics with the toolkit's vector primitives; dense or per-pixel graphics drawn on the GPU and shown as textures. Graphics that move at the meter rate or faster are native compositor layers where the platform has a layer backend (ADR-0034 for the preview, ADR-0035 for meters), because the toolkit redraws the whole window for any change.

The comparison prototype and its measurements are in [`prototypes/ui-toolkit`](../../prototypes/ui-toolkit/README.md); the choice is recorded in [ADR-0022](../adr/0022-native-ui-toolkit.md).

## Implementation status

What is built, as the status page summarised it on 2026-12-04.

- **Meters on the native layer (ADR-0035)** (from the status page, 2026-12-04): The Mixer's level bars and the master's loudness bar on macOS (Core Animation) and Windows (DirectComposition), in the main window. The noise gate bar in Properties is a second bridge over the Properties body (2026-12-04, code-health K3; spec `audio-filters.md`). The floating Mixer, Linux and Remote Desktop sessions draw the meters in Slint. Plan row S11 in `docs/perf/plan-2026-11.md`

## Open questions

- Final font choice and licence.
- JSON Schema for the workspace file (promised by ADR-0017): not delivered yet; the Rust parser in `rbs-ui` is the reference until it is. It is written together with format 2.
- Tear-off across windows relies on pointer events outside the window while the button is held (ADR-0049, decision 5); confirmed on X11 and macOS, to be confirmed on Windows.
- Expressiveness of the declarative plugin panel format (forms, lists, charts, live previews).
