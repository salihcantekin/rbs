# Scene sources: Text

Part of the [Scene sources spec](../scene-sources.md): the text source, its live kinds and its worker.

## Text (`org.rbs.source.text`, ADR-0129)

Implementation status: phases (a) to (f). The type, its settings, the node, the text worker, the binder's in-place updates and the host wiring exist, the control API adds and edits text sources (control-api.md, "Protocol 1.75") and runs timers (control-api.md, "Protocol 1.84"), and live kinds are drawn ("Live kinds" below). The desktop app registers `rbs-text-parley` on the system's fonts, so the type is installed; Add source lists Text, a text row uses the `text` icon, and Properties edits it on its Text tab (ui-design-system.md, "Text tab"; host commands `AddText`, `SetSourceSettings`, `FitTextBox`, `ListTextFonts`, `TextTimer`; rbs-app `studio_ui::text_props`). Crisp resizing is in (phase (e), "Crisp resizing" below). Hold start and take start do not wait for entering texts; a program switch does.

```rust
// rbs_sources::types
pub const TEXT_SOURCE: &str = "org.rbs.source.text";   // in ALL (11 types)
// SourceType record (ADR-0221): tracks PICTURE, still BySettings, live_settings true; family `Text` inside rbs-sources
// rbs_sources
pub fn is_still(type_id: &NodeTypeId, settings: &Settings) -> bool; // class, except text: its settings
impl SourceTypes {
    pub fn register_text(&mut self, renderer: Arc<dyn TextRenderer>); // installs the type
    pub fn text_renderer(&self, block: &TextBlock) -> Option<Arc<dyn TextRenderer>>; // colour glyphs first when the text has emoji
}
pub enum SourceInstance { ..., Text(Box<TextSource { node: TextSourceNode, frames: ParamSender<Option<TextFrame>>, stats, settings: TextSettings }>) }
// rbs_sources::text
pub const DEFAULT_BOX: [u32; 2] = [640, 160];
pub const TEXT_SCHEMA: &[DocField];          // every key, as an rbs-params document schema (ADR-0213)
pub const KINDS: &[(&str, &str)];            // also ALIGNS, VALIGNS, OVERFLOWS: stored name, label; the window's lists
pub enum TextKind { Text, Clock, Countdown, Stopwatch, RecordingTime, StreamTime } // as_str, parse
pub struct TextSettings { kind, block: TextBlock, file, file_lines, fields, format, target, duration_ms, end_text, single_line } // is_still()
pub fn text_is_still(settings: &Settings) -> bool;
pub fn validate_text(settings: &Settings) -> Result<TextSettings, SourceError>;      // edits: strict
pub fn read_text_lenient(settings: &Settings) -> (TextSettings, Vec<&'static str>); // documents: clamp, report keys
pub fn has_color_glyphs(text: &str) -> bool;
```

Settings (keys in `types::keys`; ranges are the `rbs_text` constants):

| Key | Kind | Default | Range or values |
| --- | --- | --- | --- |
| `kind` | Text | `text` | `text`, `clock`, `countdown`, `stopwatch`, `recording_time`, `stream_time`, `keys` |
| `text` | Text | empty | at most 10 000 characters; `\n` breaks a line |
| `file`, `file_lines` | Text, Int | none, 0 | a local file; 0 = whole file, N = last N lines |
| `font` | Text | system UI font | a family name |
| `size` | Float | 72 | 1 to 1024 px |
| `weight` | Int | 400 | 100 to 900 |
| `italic`, `wrap` | Bool | false, true | |
| `single_line` | Bool | false | one line as wide as the text ("One line" below); `wrap` and `width` are not used while it is on |
| `color`, `color2`, `angle` | Text, Text, Int | `#ffffff`, none, 0 | `#rrggbb[aa]`; `color2` makes a gradient; -360 to 360 degrees |
| `width`, `height` | Int | 640 x 160 (documents only) | 1 to 4096 each, at most 8 388 608 pixels; required for an edit |
| `align`, `valign`, `overflow` | Text | `center`, `middle`, `fit` | `left`/`center`/`right`, `top`/`middle`/`bottom`, `fit`/`clip`/`ellipsis` |
| `line_spacing`, `letter_spacing` | Float | 1, 0 | 0.5 to 3, -50 to 200 px |
| `outline_width`, `outline_color` | Float, Text | 0 (none), `#000000` | 0 to 64 px |
| `shadow_color`, `shadow_x`, `shadow_y`, `shadow_blur` | Text, Float | none (no shadow), 0 | ±256 px, 0 to 64 px |
| `padding` | Float | 0 | 0 to 1024 px: space between the box edge and the text |
| `fields` | Bool | false | `{...}` fields in `text` ("Live kinds") |
| `format` | Text | per kind | a clock or timer pattern ("Live kinds") |
| `target` | Text | none | a countdown's time of day, `HH:mm` or `HH:mm:ss` |
| `duration_ms` | Int | none (0) | a countdown's length, 0 or more |
| `end_text` | Text | `00:00` for a countdown, else empty | shown when a countdown reaches zero and while a recording or stream is stopped |
| `keys_hold_ms` | Int | 1500 | 300 to 10 000 ms: how long a `keys` text keeps a shortcut after its key is released (ADR-0266 decision 2) |

The keys, kinds, ranges and defaults are `TEXT_SCHEMA` (ADR-0213 step d); the window's Kind and Alignment lists come from `KINDS` and `ALIGNS`. The text-like keys have a length: `file` 4096, `font` and `format` 256, `target` 8 characters; `duration_ms` is at most a year. What the schema cannot say (the box area, the `target` form) is `text_rules`, checked on an edit only when it touches `width`, `height` or `target`. Option keys (ADR-0133; owner, 2026-12-03): the look, `font` to `padding` and the box (`width`, `height`), so Reset source and Paste attributes change how a text looks and never what it shows (`kind`, `text`, `file`, `file_lines`, `fields`, `format`, `target`, `duration_ms`, `end_text`, `keys_hold_ms`). A number key accepts an integer. `validate_text` refuses any other key, a value of the wrong kind or out of range (`InvalidSetting` naming the key), an unknown `kind` and a missing box. `read_text_lenient` never fails: it gives a wrong kind its default, clamps a value out of range (a box over the pixel cap keeps its width and is shortened; a text too long is cut to its first characters), reads an unknown `kind` as `text`, and returns every key it changed for `SourceSettingsAdjusted`. Tabular figures are on for every live kind and for `fields`.

**No `background` key (ADR-0274).** A text's fill behind the letters is the item's Background in its style (scene model `ItemStyle::background`), drawn by the compositor in the item's box, so it follows the shape, takes a gradient and motion, and does not scroll with a scrolling text. The old `background` setting is moved there when a scene file older than format 40 is read (user-data spec, "Scene format 40"); a key still present afterwards (a source no item shows, or a value that is not a colour) is dropped by `read_text_lenient` and reported in `SourceSettingsAdjusted`, and `validate_text` refuses it like any unknown key.

**Still or not.** `is_still` answers from the class for every type except text; a text source is still only when `kind` is `text` (or absent) and `fields` is off. `rbs-record`'s picture form (`video_as: auto` writes images only for a still source; `image` on a text that is not still is `ImageOnMovingSource`) and the host's `set_record_separately` `video_as` check ask `is_still`. Recording sound separately is refused for a text source like any picture-only source (`AudioOnPictureOnly`), whatever its settings. Tests: `rbs-sources` `text::tests`, `rbs-record` `iso::tests::a_text_source_is_still_only_as_plain_text`.

**Instantiate.** With no renderer registered the type is not installed and `instantiate` is `NoAdapter`. Otherwise it reads the settings leniently and returns `Text` with a node that shows nothing until the worker sends a picture through `frames`.

### Live kinds (ADR-0129 decision 11)

`rbs_sources::text_live` holds the pure parts; the worker calls them on the control thread with its injected clocks.

```rust
pub struct LocalTime { year, month, day, hour, minute, second, weekday /* 0 = Monday */, nanos } // LocalTime::utc(SystemTime)
pub enum Language { English, Turkish }                   // weekday names; the app's UI language
pub fn parse_target(&str) -> Option<u32>;                // HH:mm[:ss] -> seconds into the day
pub fn format_clock(&LocalTime, pattern, Language) -> String;
pub fn format_elapsed(seconds: u64, pattern) -> String;
pub fn default_timer_pattern(seconds) -> &'static str;   // mm:ss, H:mm:ss from one hour
pub struct RunTime { value: Duration, since: Option<Timestamp> } // at(now), paused(now); master clock
pub struct LiveInputs { timers: BTreeMap<SourceId, RunTime>, recording, stream: Option<RunTime>, scene: String, language }
pub fn shown(source, &TextSettings, &LiveInputs, &LiveClocks) -> Option<Shown { text, next: Option<Duration> }>;
pub fn expand_fields(text, &LiveInputs, &LiveClocks) -> Shown;
// rbs_sources::text_worker
pub trait TextClock { fn now(&self) -> SystemTime; fn local(&self) -> LocalTime /* UTC */; fn until_local(&self, seconds: u32) -> Duration /* UTC */; }
// rbs_sources::SourceTypes
pub fn set_text_clock(&mut self, Arc<dyn TextClock>); pub fn text_clock(&self) -> Option<Arc<dyn TextClock>>;
// The process's input monitor (ADR-0165), set by the composition root; lent to pointer filters.
pub fn set_input(&mut self, rbs_input::InputMonitor); pub fn input(&self) -> Option<&InputMonitor>;
pub fn serves(&self) -> rbs_filters::Needs;   // POINTER when the monitor has input.pointer and input.buttons
pub fn publishes_mapping(&self, type_id: &NodeTypeId) -> bool;   // a capture type with an adapter declaring capture.mapping for its kind
```

- **Patterns.** `HH` (two-digit hour), `H`, `mm`, `ss`, `dd`, `MM`, `yyyy`, `ddd` (weekday name) and text in single or double quotes (an unclosed quote runs to the end); any other character is itself. A clock uses `HH:mm:ss` without `format`. A timer uses `mm:ss`, with `H:` from one hour. In a timer pattern the largest unit present takes the whole (`mm:ss` shows 75:00 for 75 minutes), `dd` is days, and `MM`, `yyyy` and `ddd` show nothing. A countdown rounds up, so it shows `00:01` until it reaches zero; elapsed times round down.
- **Kinds.** `clock` shows `TextClock::local`. `countdown` with a valid `target` counts to its next occurrence (`TextClock::until_local`, zero at that second, tomorrow's once passed); otherwise it counts down `duration_ms` (0 when absent) with its timer. At zero it shows `end_text` (`00:00` by default). `stopwatch` counts its timer up. `recording_time` and `stream_time` show the main canvas's main recording and stream (`end_text`, default empty, while stopped). A live kind ignores `file`; `fields` applies to `text` only, so a file source shows its file as it is.
- **Keys (ADR-0266).** `keys` shows the last shortcut pressed (`LiveInputs::keys`, a `PressedShortcut { text, down_at, released_at }` whose `Debug` hides the text) until `keys_hold_ms` after its key-up, or `KEYS_STUCK_AFTER` (10 s) after its key-down when no key-up came; then nothing. `format_shortcut(style, key, mods, base)` writes it in one line: `ShortcutStyle::Words` (default, Windows) `Ctrl+Alt+Shift+Win+K`, `ShortcutStyle::Symbols` (macOS) `⌃⌥⇧⌘K`; the key is `base` upper-cased when the layout gives a printable one, else its name (`F5`, `Esc`, `Up`, `Num 1`, `Key 64`). The composition root picks the style (`SourceTypes::set_shortcut_style`; `rbs-platform` sets `Symbols` on macOS); engine code does not branch on the OS. Only the desktop app makes a `keys` text: the control API refuses `kind: keys` (protocol 1.167, ADR-0266 decision 6) and there is no Add source entry; the Kind list of the Text tab has "Keys pressed".
- **Fields.** With `fields` on, `{time}` (`HH:mm:ss`), `{date}` (`yyyy-MM-dd`), `{time:PATTERN}`, `{scene}`, `{recording_time}` and `{stream_time}` (empty while stopped) are replaced; any other brace text stays as it is.
- **Weekdays.** English and Turkish tables in `Language`; the app gives `Language::English` until the UI has languages.
- **Updates.** The worker keeps each live source's last text and when it can change next: the next whole second of the wall clock for a wall value, of the value itself for a running timer or elapsed time. `tick` draws an on-air live source when its time has come and its text changed; a value that stands still (a paused or unstarted timer) is not drawn again. `attach` and `set_settings` carry the text in the same command, so a new live source is drawn once, never empty; `refresh` draws it up front with what it shows now. `next_due` tells the host when to service again; `Studio::service` lowers its `wait` to it. Inputs come through `set_live(&LiveInputs)` (or `set_timer`, `set_elapsed`, `set_scene`, `set_language`); a change marks the affected sources for the next tick.
- **Clocks.** The composition root sets the local clock (`rbs-app` `text_clock::LocalTextClock`, `chrono::Local`). A local time in a DST gap resolves to the first valid minute after it; one that occurs twice resolves to the first. Without a clock set, `TextClock` reads UTC.

Studio (`rbs-record`):

```rust
pub enum TimerAction { Start, Pause, Reset }   // Start on a finished countdown starts it over
pub enum TimerRefused { NotFound, NotATimer }  // a timer is a countdown without a target, or a stopwatch
pub struct TextTimer { source, kind: TextKind, running: bool, value: Duration } // value: time counted
impl Studio {
    pub fn text_timer(&mut self, source, action: TimerAction) -> Result<TextTimer, TimerRefused>;
    pub fn text_timer_kind(&self, source) -> Option<TextKind>;
    pub fn text_timers(&self) -> Vec<TextTimer>;            // timers that are not zero and stopped
    pub fn set_text_timers(&mut self, timers: &[TextTimer]); // a running one runs on from now
    pub fn set_text_outputs(&mut self, scene: &str, recording: Option<RunTime>, stream: Option<RunTime>);
    pub fn set_text_language(&mut self, language: Language);
}
```

**Keys feed (ADR-0266 decisions 4 and 5).** `Studio::set_keys_input(&SourceTypes)` (on every reconcile) takes the shortcut style and the input monitor. `sync_keys` (at the start of every `sync_text`) opens one `subscribe_waking(KEYS, ControlWake)` subscription while a visible item of a `keys` text is on air (`text::keys_on_air` over the program and preview scenes, the global items and a held switch's scenes) and drops it when none is, so the keyboard is registered with the OS only then; a refused subscription (no `input.keys`, Input Monitoring missing) is logged once at Info without key contents and retried on the next change. `service_keys` (at the start of every `service_text`) drains the reader: a `KeyDown` becomes the shown `PressedShortcut`, the `KeyUp` of the shown key sets its release time, and the shortcut is dropped once the longest hold has passed. The waker unparks the control loop, so a shortcut reaches the worker with no output running. `keys_listening()` and `keys_refused()` tell the window; the Text tab says why a `keys` text shows nothing (`permission_text::keys_note`: no keys on this system, Input Monitoring with Allow or Fix permission). Tests: `rbs-record` `tests/all/keys_source.rs` (a visible keys text listens and a shortcut wakes the idle loop and shows, hidden or another kind closes the subscription; without keys nothing listens), `rbs-sources` `text::tests::keys_kind_and_its_hold`, `text_live::tests` (the hold, both styles, `Debug` hides the text), `rbs-app` `text_props::tests::a_keys_text_shows_its_hold_and_why_it_shows_nothing`, `permission_text::tests::a_keys_text_says_why_it_cannot_see_keys`, `rbs-studio-host` `tests/studio/api.rs` (the API refuses `kind: keys`).

The host (`rbs-app`) calls `set_text_outputs` before each service: the program scene's name (the scene a held switch is going to), and how long the main canvas's main recording (not while ending; paused time left out) and stream have run, on the studio's master clock. A studio restart hands the timers and elapsed times to the new studio with the running part folded in, so they run on; a collection switch saves the old collection's timers and restores the new one's. Timers are saved in `text-timers.toml` (user-data spec, "Text timers") on every `text.timer` and at exit.

Tests: `text_live::tests` (UTC dates and weekdays, every pattern token and quoted text, timer units, targets, a clock, both countdowns, stopwatch and elapsed times, fields), `tests/text_worker.rs` (a clock on air is drawn each second and not off air; a stopwatch follows its run state and draws only on a change, once at attach; fields show the scene and the recording time), `rbs-record` `tests/text_source.rs` `timers_start_pause_reset_and_carry_across_a_restart`, `rbs-app` `text_timers::tests`, `studio_host::text_live::tests`, `text_clock::tests` and `tests/studio/api.rs` `a_control_api_client_adds_and_edits_a_text_source` (`text.timer`).

### One line (ADR-0150 decision 10)

```rust
// rbs_sources::text
pub fn single_line_block(block: TextBlock) -> TextBlock;   // breaks to spaces, wrap off
pub fn single_line_width(natural_width: u32, height: u32) -> u32;
// rbs_sources::text_worker
pub enum TextProblem { ..., CutToFit }                       // a note
```

- **Rule.** With `single_line` on, the worker turns every line break (`\r\n`, `\n`, `\r`) into one space, turns wrapping off, measures the text without a width (`TextRenderer::measure`) and draws it into a box that wide and `height` high. The width is at least 1 and at most 4096 and `MAX_PIXELS / height`, so `reserve` and the box-sized textures of ADR-0129 decision 5 are unchanged; a new width is the existing one-allocation-per-size-change path. `overflow`, `align` and `valign` apply inside that box as usual (a taller text with `fit` shrinks).
- **Cut.** A text wider than the widest box keeps that box and is cut there; the renderer reports `RenderNotes::cut_to_fit` and the worker posts the note `TextProblem::CutToFit` ("The line is too long and its end is cut") in the drawing slot, after `FontMissing`. A cut that `overflow` asked for on a text without `single_line` is not a note.
- **The item.** The picture is as wide as the text, not as the item's box. A scrolling item (`Layout::scroll`, "Scrolling layers") moves it through the box at the box's height, which is what `single_line` is for; an item without a scroll stretches it into the box. Crisp resizing does not apply to a `single_line` text (`text_resize::resized` returns `None`, so it stretches), and Fit box to text still sets `width` and `height`, of which only `height` is used.
- **Tests.** `rbs-sources` `text::tests::a_single_line_has_no_breaks_and_its_width_stays_within_the_caps`, `text_resize::tests::a_single_line_stretches`, `tests/text_worker.rs` (`a_single_line_is_as_wide_as_its_text_and_a_too_long_one_is_cut`), and the port conformance suite (`cut_to_fit`).

### Crisp resizing (ADR-0129 decision 12)

```rust
// rbs_sources::text_resize
pub struct Resized { settings: Settings, crop: Crop, size: [f32; 2] }
pub fn resized(settings: &Settings, crop: Crop, size: [f32; 2]) -> Option<Resized>;
// rbs_scene
impl SceneCollection { pub fn resize_text(&mut self, item, settings, layout) -> Result<Undo, SceneError>; } // Op::Batch [ReplaceSource, ReplaceItem]
```

- **Rule.** The item shows `crop` of the box at `size` canvas pixels; the factors are `size / (box - crop)` per axis. The new box is the old box times each factor, rounded to whole pixels; the crop scales per axis. `size`, `outline_width`, `shadow_x`, `shadow_y`, `shadow_blur`, `padding` and `letter_spacing` scale by the vertical factor, or by the smaller factor when the two are within 1 % (aspect kept); keys that are absent stay absent (`size` is always written), values are clamped to their ranges and kept to two decimals. The item's new size is the new box less the new crop, so it draws one picture pixel per canvas pixel; its sign (a flip), position and rotation stay.
- **Caps.** A side of 4096, 8 388 608 pixels and `size` 1024: the factors are lowered together until all hold, the box stops there and the item keeps the size asked for, so the rest is stretched. `None` (stretch only) when the box would not change, the picture shows nothing, or a crop would cover the new box.
- **Host** (`rbs-app` `studio_host/text_resize.rs`). A box edit on the main canvas (`item.set_box`, the preview, Transform's size) of a text item is crisp when the source is placed once in the whole collection, the item has no layout of its own on any canvas, and no running take writes its separate picture track. A single edit (`gesture` 0) changes the box in the same undo step at once. A drag (a `gesture`) is stretched while it moves; once it rests for `CRISP_SETTLE` (250 ms, master clock) the box changes, recorded under the drag's gesture so drag and box undo as one step. Anything else stretches as before. The vertical canvas and Transform's Fit and Reset stretch for now.

Tests: `rbs-sources` `text_resize::tests` (doubling, wider and taller boxes, crop per axis and rounding, caps, nothing to change), `rbs-scene` `tests/collection.rs` `a_text_resize_changes_settings_and_layout_as_one_undo_step`, `rbs-studio-host` `tests/studio/api.rs` `a_control_api_client_adds_and_edits_a_text_source` (a single box edit and a rested drag, each undone in one step).

### Text worker (ADR-0129 decisions 6 and 7)

`rbs_sources::text_worker::TextWorker` draws every text source on one render thread and reads files on one probe thread. Control thread only; no call blocks it.

```rust
impl TextWorker {
    pub fn new(renderers: Vec<Arc<dyn TextRenderer>>, files: Arc<dyn FileProbe>,
        clock: Arc<dyn Clock>, wall: Arc<dyn TextClock>) -> Self;   // starts no thread
    pub fn attach(&mut self, source, frames: ParamSender<Option<TextFrame>>, settings: TextSettings) -> u64;
    pub fn set_settings(&mut self, source, settings: TextSettings) -> Option<u64>; // None: unchanged
    pub fn refresh(&mut self, source) -> Option<u64>;   // entering the on-air set: front of the queue, file read now
    pub fn detach(&mut self, source);                   // the node was retired; its last picture stays cached
    pub fn set_on_air(&mut self, sources: BTreeSet<SourceId>);
    pub fn families(&mut self) -> Families;             // Ready(cache) or NotReady; refreshed at most once a minute
    pub fn take_problems(&mut self) -> Vec<(SourceId, ProblemSlot, Option<TextProblem>)>;
    pub fn tick(&mut self);                             // control tick: polls, hang checks, idle stop
    pub fn stop(&mut self);                             // never waits on a hung call
    pub fn is_running(&self) -> bool;
    pub fn detached_probes(&self) -> usize;
}
pub trait TextClock: Send + Sync { fn now(&self) -> SystemTime; }   // SystemTextClock
// rbs_sources::text_file
pub trait FileProbe: Send + Sync { canonicalize, metadata -> Option<FileMeta> (None: not a regular file), read(path, head, tail) }
pub struct RealFileProbe;
pub fn decode(head, tail, whole) -> Result<String, FileTextError>;  // UTF-8 with or without BOM, UTF-16 LE/BE with BOM
pub fn last_lines(text, n) -> String;
```

- **Threads.** None until the first `attach` or `families`. Both stop on `tick` when no source is attached and nothing was asked for `IDLE_STOP_AFTER` (30 s, master clock); the renderers are trimmed when the render thread was joined. `tick` while stopped does nothing.
- **Order and numbers.** Each `attach`, `set_settings`, `refresh` and accepted file change carries a request number (one counter); the node stores the one it uploaded (`TextNodeStats::uploaded_request`). Settings get a new generation only when they differ from the last sent ones, so a preview equal to the later commit draws once. A file result for an older generation is dropped. Commands that arrive together are coalesced to the newest request per source, `refresh`es first.
- **Cache.** The render thread keeps each source's last `TextFrame`; an `attach` whose settings match the cached generation sends it at once without drawing (a re-created node, undo of a delete).
- **Files.** Only attached sources in the on-air set are polled, every `POLL_INTERVAL` (500 ms, master clock), and at once on `attach`, a `file` or `file_lines` change and `refresh`. The probe canonicalises the path before every read and refuses anything but a regular file. It reads at most `MAX_FILE_BYTES` (1 MiB) from the end plus the first bytes for the byte order mark. A file whose size and modification time are unchanged and older than `RECENT_WINDOW` (2 s, `TextClock`) is not read. Otherwise the content hash decides: a new hash is accepted when the next poll agrees, except the first content of a file older than the window, which is accepted at once; an empty file always needs the agreeing poll. A missing file shows an empty picture with `FileNotFound` and is watched until it appears; bytes that are not text keep the last picture with `NotText`.
- **Hangs.** A probe call longer than `HANG_AFTER` (5 s) gives its source `FileNotAnswering`; the path is not polled until the call returns (then the problem clears), and while fewer than `MAX_DETACHED_PROBES` (2) are left behind, the probe is detached and a new one serves the others. At the cap no thread is made. `stop` detaches a busy probe under the cap and keeps it for the next start at the cap. A render longer than 5 s gives `CouldNotDraw`; `stop` does not join a busy render thread.
- **Problems.** `ProblemSlot::File` and `ProblemSlot::Render` are set and cleared separately. Renderer errors and panics (caught; the renderers are trimmed before the next draw) are `RenderFailed` with the renderer's message; `font_missing` is the note `FontMissing`. `TextProblem::message` never contains a path or file content; `fault()` maps `FileNotFound` to `TargetGone`, notes to none, the rest to `Other`.

Tests: `crates/rbs-sources/tests/text_worker.rs` (nothing runs before an attach; edits redraw, equal settings do not; a re-created node gets the cached picture without a render; last N lines of a file; a change needs two agreeing polls; an unchanged old file is not read again; off-air files are not polled; a missing file shows nothing until it appears; bytes that are not text keep the last picture; a hung call stops only its own source and clears when it returns; stuck probes never pass the cap and `stop` does not block; idle stop trims; a renderer panic is a problem and the next draw works; the font list is cached), `text_file::tests` (encodings, tails, lines, the real probe).

## Implementation status

What is built, as the status page summarised it on 2026-12-04.

- **Text source** (from the status page, 2026-12-04): ADR-0129 Accepted 2026-11-16 (seven review rounds recorded, owner approved). The port `rbs-text` (spec `text-port.md`), the fake `rbs-text-test` and the parley adapter `rbs-text-parley` with their conformance tests are in the tree (phase a). The source type, node, binder in-place edits, worker with file follow and studio wiring are in (phase b, #436, measured on Mac, SC-PC and llvmpipe). The control API adds and edits text sources (phase c, protocol 1.75) and the desktop app registers the parley renderer. Live kinds are in (phase d, protocol 1.84: clocks, countdowns, stopwatches, recording and stream time, fields, `text.timer`, `text-timers.toml`); hold start and take start do not wait for entering texts. Crisp resizing is in (phase e: a box edit of a text placed once becomes a box change, one undo step). The desktop UI is in (phase f: Add source › Text and the Text tab in Properties, ui-design-system.md "Text tab")
