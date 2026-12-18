# Spec: Input port

- Status: Draft
- Owner crate(s): `rbs-input` (port: mouse monitor and foreground watch); adapters `rbs-input-mac` (macOS), `rbs-input-win` (Windows)
- Related ADRs: [0200](../adr/0200-automation-rules-and-scene-switcher.md) (foreground watch), [0003](../adr/0003-ports-and-adapters.md), [0004](../adr/0004-single-master-clock.md), [0013](../adr/0013-zero-cost-when-unused.md), [0162](../adr/0162-extension-ready-registries-and-plugin-order.md), [0165](../adr/0165-show-mouse-and-keyboard-input.md)
- Related specs: [capture-port.md](capture-port.md), [video-filters.md](video-filters.md), [plugin-sdk.md](plugin-sdk.md)

## Purpose

The port through which RBS learns what the user does with the mouse (and, from ADR-0165 phase 2, the keyboard) anywhere on the desktop, so that video filters can draw click rings and a pointer halo on a captured display or window. Every OS input API is an adapter behind this one contract. The port owns the shared monitor: one OS listener per process, however many consumers subscribe, started by the first subscriber and stopped by the last (ADR-0165 decisions 1 and 2).

## Scope

In scope:

- Event types: pointer position, button down and up, wheel; keys are named in the types and refused until phase 2.
- `InputBackend`, the adapter trait, and `InputMonitor`, the shared, reference-counted monitor over one backend.
- Lock-free delivery: one event ring per subscription and one pointer history per monitor.
- Errors and capability keys.

Out of scope:

- Mapping desktop points to captured pictures: the capture port (ADR-0165 decision 5).
- Drawing: the pointer filters (ADR-0165 decision 3).
- Keys and secure input: phase 2. Input Monitoring, which macOS 26 requires even for mouse events ("macOS adapter"), is read and asked through the port (`permission`, `request_permission`) and shown by the host as a fifth permission kind (ADR-0141, ADR-0165 decision 7, moved into phase 1 by the owner on 2026-11-22).
- Linux adapters: a later phase (ADR-0165 decision 0).

## Contract

The Rust types in `rbs_input` are the source of truth; the signatures below are kept in sync with them. `Timestamp` and `CapabilitySet` come from `rbs_core`; `EdgeClock` (OS time to master time for instants) is `rbs_core::timing::EdgeClock`.

### Events

```rust
/// A point in the OS desktop space: Windows physical pixels of the virtual screen
/// (per-monitor DPI aware v2; negative left of or above the primary monitor),
/// macOS points in the global display space (origin top-left of the main display).
pub struct DesktopPoint { pub x: f64, pub y: f64 }   // DesktopPoint::new(x, y)

#[non_exhaustive] pub enum Button { Left, Right, Middle, Back, Forward }

#[non_exhaustive] pub enum InputEvent {
    ButtonDown { button: Button, at: DesktopPoint },
    ButtonUp { button: Button, at: DesktopPoint },
    Wheel { at: DesktopPoint, dx: f32, dy: f32 },   // notches; positive dy away from the user
    /// A shortcut went down (ADR-0266): only what the adapter's shortcut rule lets
    /// out, never plain typing. `base`: the character the current layout gives the key
    /// without modifiers, for showing.
    KeyDown { key: KeyCode, mods: Modifiers, base: Option<char> },
    /// The key of a pushed KeyDown went up. Never sent for a key whose down was not pushed.
    KeyUp { key: KeyCode },
}

pub struct TimedEvent { pub time: Timestamp, pub event: InputEvent }   // master time
pub struct PointerSample { pub time: Timestamp, pub at: DesktopPoint }

/// Which event classes a subscription wants. KEYS: shortcut keys (ADR-0266).
pub struct EventMask(u8);   // NONE, POINTER, BUTTONS, WHEEL, KEYS, MOUSE (the three mouse classes);
                            // union (also `|`), without, contains, intersects, is_empty
// Button::ALL lists the buttons in a fixed order; InputEvent::class gives an event's class.
```

#### Keys (ADR-0266)

```rust
/// A key by its position: the USB HID usage (page 7), whatever the layout prints on it.
pub struct KeyCode(pub u8);   // A..Z, DIGIT_1..DIGIT_0, ENTER, ESCAPE, F1.., arrows, keypad,
                              // LEFT_CTRL..RIGHT_META (0xE0..0xE7); is_modifier, modifier,
                              // is_function, is_navigation, is_keypad
/// Held modifiers, the HID modifier byte: LEFT_CTRL 1, LEFT_SHIFT 2, LEFT_ALT 4,
/// LEFT_META 8, the right ones shifted by 4; CTRL, SHIFT, ALT, META = both sides.
/// Meta is Win on Windows and Command on macOS; macOS Control is Ctrl, Option is Alt.
pub struct Modifiers(pub u8);   // union (also `|`), without, any, is_empty

pub struct ShortcutPolicy { pub ctrl_never_types: bool, pub left_alt_alone: bool }
// CONTROL_KEYS (Windows: Ctrl counts unless the layout types a character with it,
// left Alt alone counts), COMMAND_KEYS (macOS: Control and Command never type,
// Option never counts alone).
pub struct KeyPress { pub key: KeyCode, pub mods: Modifiers, pub types_char: bool,
    pub numpad_position: bool, pub base: Option<char> }
pub const fn is_shortcut(policy: ShortcutPolicy, press: &KeyPress) -> bool;
pub const fn is_printable(ch: char) -> bool;   // not C0, C1 or DEL

/// The adapters' shared filter: a fixed key-down bitset (repeats dropped, a key-up only
/// for a pushed down) and the Alt-numpad latch. No allocation.
pub struct ShortcutFilter;   // new, clear, holds_shortcut,
                             // key_down(policy, &press) -> KeyVerdict, key_up(key, mods) -> KeyVerdict
pub enum KeyVerdict { Down, Up, Drop }
```

The rule (`is_shortcut`, ADR-0266 decision 3): a modifier key alone never; any Meta always; Ctrl when the policy says Ctrl never types or the held Ctrl, Alt and Shift state types no printable character or dead key on the layout; left Alt without right Alt and without Ctrl under `CONTROL_KEYS`; otherwise F1 to F24 and the navigation keys (Escape, Insert, Home, End, Page Up and Down, the arrows, Print Screen). Shift alone, plain typing, Enter, Tab, Backspace, Delete and Space alone never count. The filter also drops, while either Alt is held, every key in a numpad position, and once one is dropped nothing more until Alt is up (Alt codes, hex Alt codes included).

### Adapter trait

```rust
pub trait InputBackend: Send + Sync + 'static {
    fn name(&self) -> &'static str;
    fn capabilities(&self) -> CapabilitySet;
    /// Starts the OS listener for `mask` (never empty, never containing a class the
    /// capabilities lack). Called on the control thread; may start a thread and wait
    /// for it to be ready, at most 500 ms. Events go to `sink` from the adapter's thread.
    fn start(&self, mask: EventMask, sink: InputSink) -> Result<Box<dyn RunningInput>, InputError>;
    /// Whether the OS lets this process read input. Fast, never prompts, any thread.
    /// Default `Granted` (no OS permission).
    fn permission(&self) -> Permission { Permission::Granted }
    /// Shows the OS prompt when the user was not asked yet; returns the answer known
    /// after it. Blocks while the prompt shows (a worker thread, never the UI or a
    /// real-time thread). Default: `permission()`.
    fn request_permission(&self) -> Permission { self.permission() }
    /// The system cursor's image (ADR-0247 decision 7), for adapters that declare
    /// `input.cursor_shape`. Cold path: the cursor track's writer thread only, at most
    /// 30 times a second, never a real-time thread. Default `None`.
    fn current_cursor(&self) -> Option<CursorShape> { None }
    /// The current shape's key without its image. Default: `current_cursor()`'s key.
    fn current_cursor_key(&self) -> Option<u64> { self.current_cursor().map(|s| s.key) }
    /// Whether the OS hides the cursor now, for adapters that declare
    /// `input.cursor_hidden`. Same thread rules. Default `None`.
    fn cursor_hidden(&self) -> Option<bool> { None }
}

/// Sizes and hot spot in points; `width` x `height` pixels of straight-alpha sRGB
/// RGBA, `scale` pixels per point. `key`: the cursor handle on Windows, a hash of the
/// drawn image on macOS. `invert`: the OS cursor inverts pixels under it in places,
/// shown black with a white outline. `name`: a standard cursor's name when the OS tells it.
pub struct CursorShape { key: u64, size_pt: [f32; 2], hot_pt: [f32; 2], scale: f32,
    width: u32, height: u32, rgba: Vec<u8>, name: Option<&'static str>, invert: bool }

#[non_exhaustive] pub enum Permission { Granted, Denied, NotDetermined, Restricted, Unknown }
// The same meanings as the capture port's `Permission` (ADR-0141).

pub trait RunningInput: Send {
    /// The union of the subscribers' masks changed (control thread). The adapter
    /// stops asking the OS for classes no longer wanted.
    fn set_mask(&mut self, mask: EventMask);
    /// Removes the OS listener and joins the adapter's thread (control thread). Called
    /// while the monitor's lock is held: neither `stop` nor the listener thread may call
    /// back into the InputMonitor (deadlock).
    fn stop(self: Box<Self>);
}
```

`InputSink` is not `Clone`: the adapter uses it from its one listener thread (the event rings are single-producer):

- `pointer(sample)` writes the pointer history. Called at most once per OS pointer message; never blocks or allocates.
- `event(timed)` pushes to every subscription whose mask contains the event's class. Never blocks or allocates.

Adapters stamp events with master time through their own `EdgeClock` over the OS event clock (QPC on Windows, mach time on macOS), read when the event arrives (ADR-0165, "Time").

### Monitor and subscriptions

```rust
pub struct InputMonitor;   // InputMonitor::new(Box<dyn InputBackend>)
impl InputMonitor {   // Clone: clones share the listener
    pub fn capabilities(&self) -> CapabilitySet;
    pub fn backend_name(&self) -> &'static str;
    pub fn permission(&self) -> Permission;          // the backend's, never takes the lock
    pub fn request_permission(&self) -> Permission;  // blocks while a prompt shows
    pub fn is_running(&self) -> bool;
    /// Control thread. The first subscription starts the backend; later ones only widen
    /// its mask. Fails with Unsupported for a class the backend lacks (KEYS without
    /// `input.keys`), Busy when MAX_SUBSCRIPTIONS are open, or the backend's start error.
    pub fn subscribe(&self, mask: EventMask) -> Result<(Subscription, InputReader), InputError>;
    /// The same, and `waker` is told on the listener thread after each event pushed for
    /// this subscription (ADR-0266 decision 5), for a consumer that parks with no
    /// timeout. A backend run keeps at most MAX_WAKERS (8) distinct wakers until it
    /// stops (Busy beyond).
    pub fn subscribe_waking(&self, mask: EventMask, waker: Arc<dyn InputWake>)
        -> Result<(Subscription, InputReader), InputError>;
}

/// Wait-free: no allocation, lock, wait or log (it runs on the listener thread).
pub trait InputWake: Send + Sync + 'static { fn wake(&self); }

/// Control-side handle. Dropping it ends the subscription; the last one stops the backend
/// (joins its thread), so it is dropped on the control thread, never on a real-time thread.
pub struct Subscription;   // mask()

/// Reader-side handle, Send, for the thread that consumes events (the render thread).
pub struct InputReader;
impl InputReader {
    pub fn mask(&self) -> EventMask;
    /// Next event in arrival order, if any. Wait-free, no allocation.
    pub fn next_event(&mut self) -> Option<TimedEvent>;
    /// Newest pointer sample at or before `time`; None when the history has none
    /// (empty, or every kept sample is newer). Wait-free, no allocation, bounded retries.
    pub fn pointer_at(&self, time: Timestamp) -> Option<PointerSample>;
    pub fn latest_pointer(&self) -> Option<PointerSample>;
    /// Events dropped for this subscription because its ring was full.
    pub fn dropped(&self) -> u64;
}
```

Constants: `MAX_SUBSCRIPTIONS` = 8, `EVENT_RING` = 256 events per subscription, `POINTER_HISTORY` = 64 samples (about 64 ms at 1000 Hz, more than capture latency).

### Invariants

1. **Zero cost when unused (P13).** A monitor with no subscription has no thread, no OS listener and no ring memory. Ring and history memory is allocated by the first `subscribe` and freed when the backend stops.
2. **One listener.** At most one running backend per monitor; its mask is the union of the open subscriptions' masks, updated with `set_mask` on every subscribe and drop.
3. **Mask enforcement.** A reader never receives an event of a class its subscription did not ask for, nor an event pushed for an earlier subscription on the same channel: each subscription has a generation, the producer reads mask and generation as one value and stamps each event with it, and the reader skips any other generation or class. The host decides which masks a consumer may ask for (plugin permissions, ADR-0165 decision 3).
4. **Ring full.** A full event ring drops the newest event and counts it in `dropped`; the producer never waits.
5. **Pointer history.** The newest `POINTER_HISTORY` samples, overwritten in place. Each slot carries a sequence number written before and after the sample; a reader that sees them differ (or odd) reads the slot again, at most a few times, and otherwise skips it, so it never uses a torn sample and never spins without bound. Pointer moves never go into the event ring. While no subscription asks for the pointer the backend writes no samples, so the history may hold old ones when the pointer class comes back; consumers check `time`.
6. **Times.** Event and sample times are master time and do not decrease within one backend run.
7. **Threads.** `subscribe` and `Subscription` drop run on the control thread. `InputReader` methods run on any one thread at a time and are real-time safe (no allocation, lock or wait). `InputSink` is `Send` but not `Sync` and its methods run on the adapter's one listener thread; they are real-time safe.
8. **No input leaves the engine.** The port never logs event contents (only counts and faults, ADR-0158) and offers no way to read input outside a subscription.
9. **Wakers (ADR-0266 decision 5).** A waker lives in a per-run table of `MAX_WAKERS` slots, each set once and released only when the backend stops. A channel's waker index is written with its generation before the channel's state store, so the producer, after a successful push, reads it without a lock and calls the waker only when the generation matches the subscription it pushed for. Without a waker nothing changes.
10. **Keys stay shortcuts.** An adapter pushes `KeyDown` only for what `ShortcutFilter` lets out and `KeyUp` only for those keys; typed text never enters a ring. The listener asks the OS for keys only while some subscription wants `KEYS`.

### Errors

```rust
#[non_exhaustive] pub enum InputError {
    Unsupported(&'static str),   // a class or call this backend does not offer
    PermissionDenied,            // the OS refuses (phase 2: Input Monitoring)
    Busy,                        // MAX_SUBSCRIPTIONS open
    Backend { code: i64 },       // OS error code, adapter-documented
}
```

No variant carries heap data.

### Capability keys

| Key | Type | Meaning |
| --- | --- | --- |
| `input.pointer` | Flag | Pointer position in desktop space |
| `input.buttons` | Flag | Button down and up |
| `input.wheel` | Flag | Wheel |
| `input.keys` | Flag | Shortcut keys (ADR-0266; Windows and macOS) |
| `input.permission` | Flag | The OS has a user permission for input (macOS Input Monitoring) |
| `input.permission.prompt` | Flag | `request_permission` can show the OS prompt in this process |
| `input.permission.restart` | Flag | A grant takes effect only after the app restarts |
| `input.cursor_shape` | Flag | `current_cursor` returns the system cursor's image (ADR-0247) |
| `input.cursor_hidden` | Flag | `cursor_hidden` tells whether the OS hides the cursor (ADR-0247; Windows) |

The keys are the constants `rbs_input::caps::{POINTER, BUTTONS, WHEEL, KEYS, PERMISSION, PERMISSION_PROMPT, PERMISSION_RESTART, CURSOR_SHAPE, CURSOR_HIDDEN}`. The permission keys mirror the capture port's `capture.permission.<kind>` keys, so `rbs_sources::permissions` folds the monitor's answer like any adapter's.

### Foreground watch

A second, separate trait for which application is in the foreground, used by `app-focus` automation rules (ADR-0200 decision 7). It needs no Input Monitoring and shares nothing with the mouse monitor.

```rust
/// The program file name on Windows (`game.exe`), the bundle id on macOS; `None` when
/// the OS does not say. RBS itself is never reported. Called on the adapter's delivery
/// thread; returns quickly, never blocks.
pub type ForegroundSink = Box<dyn Fn(Option<&str>) + Send + Sync + 'static>;

pub trait ForegroundWatch: Send + Sync + Debug + 'static {
    fn name(&self) -> &'static str;
    /// Control thread; may start a thread and wait at most 500 ms. Reports changes
    /// only: the app in the foreground at start is not reported. No polling.
    fn start(&self, sink: ForegroundSink) -> Result<Watch, InputError>;
    /// The apps that could come to the front now, RBS left out. Control thread, on
    /// request only: a snapshot, no watch needed, nothing kept. Default: none.
    fn running_apps(&self) -> Result<Vec<RunningApp>, InputError> { Ok(Vec::new()) }
}

/// `id`: what the sink reports for it; `name`: its name for people.
pub struct RunningApp { pub id: String, pub name: String }

/// Dropping it stops the reports: when `drop` returns no new sink call starts and the
/// sink is dropped (the host's automation thread ends only once its senders are gone).
pub struct Watch;   // Watch::new(stop)
```

Switching to RBS reports nothing (ADR-0200 decision 4, RBS ignored): for an `app-focus` rule the app before RBS stays the foreground app, so going from a game to RBS and back fires neither `loses` nor a second `gains`.

`rbs_platform::foreground_watch()` gives the platform's adapter; `rbs-app` sets it as the studio host's `HostConfig::foreground`. The host starts it only while the automation thread runs an enabled `app-focus` rule and drops it with the last such rule (ADR-0013). `rbs-cli` does not take it: on macOS it has no main run loop.

- **Windows** (`rbs_input_win::WinForeground`, name `win-event-hook`). `start` spawns `rbs-foreground-win`, which makes its message queue (`PeekMessageW`), installs `SetWinEventHook(EVENT_SYSTEM_FOREGROUND, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS)` (so RBS's own windows are never reported), reports ready and blocks in `GetMessageW` with no timeout. The hook procedure reads the window's process id, opens it with `PROCESS_QUERY_LIMITED_INFORMATION`, reads `QueryFullProcessImageNameW` and reports its file name; a process it cannot open (an elevated one, from RBS not elevated) is `None`. Drop posts `WM_QUIT` to the thread and joins it, which unhooks. `running_apps` is one `EnumWindows` pass on the calling thread: each visible top-level window that has no owner, is not a tool window, is not cloaked (`DWMWA_CLOAKED`: another virtual desktop, a suspended Store app) and is not the desktop (`GetShellWindow`), with a non-empty title, gives its process's file name (as the hook reads it; a process it cannot open is left out) and the title as the name; Store apps (`ApplicationFrameHost.exe`, one program for all of them) are left out. Codes: `foreground_codes` 11 to 15 (15: `EnumWindows` failed).
- **macOS** (`rbs_input_mac::MacForeground`, name `ns-workspace`). An observer of `NSWorkspaceDidActivateApplicationNotification` on the workspace's notification center, with no queue, so it runs on AppKit's main thread inside the app's own event loop: no thread, timer or polling of its own. The block reads `NSWorkspaceApplicationKey` from the notification, skips RBS's own process id and reports the bundle id. Adding the observer from another thread took 2.5-6 s in a test process (macOS 26, M4 Pro), so `start` and drop only queue the registration and its removal on the main queue (`dispatch_async`) and never block. The sink lives in shared state, not in a queued closure: drop sets a flag and takes the sink on its own thread (waiting at most for a report already running), so it is gone when drop returns even if the main queue never runs again (a quit after the event loop ended). `running_apps` reads `NSWorkspace.runningApplications` on the calling thread (7 ms for 60 processes from a test thread, macOS 26, M4 Pro) and keeps the apps with a Dock icon (activation policy regular) and a bundle id, named by `localizedName` (the bundle id when it is empty), in an autorelease pool of its own since the calling thread lives as long as the app; the app's main run loop keeps that list current.

## Tests

Unit tests in `rbs-input` with a scripted test backend: start on first subscribe and stop on last drop; mask union and `set_mask`; mask filtering per reader; ring full drops the newest and counts; pointer history lookup at, before and after the kept window; a writer thread and a reader thread racing on the history never yield a torn sample, and a producer and a consumer racing on an event ring keep order and account for every event (progress-bounded runs with a hang guard, ADR-0032); events of an earlier generation or another class are skipped; keys without the capability and empty masks refused; `Busy` at `MAX_SUBSCRIPTIONS`; no allocation on `next_event` and `pointer_at` (allocation counter). Keys (`src/keys.rs`, `tests/keys.rs`): the decision 3 table for both policies (AltGr, left Ctrl + left Alt, Ctrl+C's control character, a dead key, Cmd+K, Ctrl+Cmd+K, Win+E, Win+Shift+S, Option, left and right Alt with numpad digits with NumLock on and off, a hex Alt code, F keys, a repeat, a plain key's release, a missed Ctrl release, a Ctrl pressed just after a plain key); keys reach only a `KEYS` subscription; a waker is told after each push into its subscription and never without an event; wakers are kept per run and bounded.

## macOS adapter

`rbs-input-mac`, `MacInput::new(clock)`, name `cg-event-tap`, capabilities `input.pointer`, `input.buttons`, `input.wheel`, `input.keys`. `rbs-platform` sets it as the sources' input monitor when the root passes the engine's master clock (`Options::with_master_clock`; `rbs-app` `platform::adapters_on`, `rbs-cli record`), so pointer times and capture frame times (stamped on the engine's clock through `InstanceContext`) share one clock.

- **Tap.** `CGEventTapCreate` at `kCGSessionEventTap`, head insert, `kCGEventTapOptionListenOnly`, asking only for the types the mask needs: `POINTER` mouse moved and left, right and other dragged; `BUTTONS` left, right and other down and up; `WHEEL` scroll wheel; `KEYS` key down, key up and flags changed (only while `KEYS` is wanted). With `POINTER` in the mask, button and wheel events also write a pointer sample (at most one per OS event). A NULL tap is `PermissionDenied`.
- **Permission (observed on macOS 26.7.1, Apple M4 Pro, 2026-11-22).** A listen-only tap for mouse events only needs **Input Monitoring**. In a process without the grant (spawned with its responsibility disclaimed, `CGPreflightListenEventAccess` false) the tap was created but received no event in 10 s, while a granted process saw 10,477 (posted and real). So `start` first calls `CGPreflightListenEventAccess`, which never shows a prompt, and returns `PermissionDenied` when it is false instead of running a silent tap. `permission` reads the preflight: granted is `Granted`; otherwise `NotDetermined` until a request ran in this process and `Denied` after it, because the preflight cannot tell "not asked" from "refused" and the system prompts only once (the ScreenCaptureKit rule of ADR-0141 decision 5). `request_permission` calls `CGRequestListenEventAccess`, which shows the system's alert and returns at once, so the answer right after it is still `Denied` until the user allows RBS and restarts it. The adapter declares `input.permission`, `.restart` (a grant applies after RBS restarts) and `.prompt` only when RBS is its own responsible app (`rbs_system_probe::app_identity::is_own_app`, ADR-0141 decision 10): Input Monitoring has no `Info.plist` usage key, so the prompt cannot end the process, but from a terminal it would ask for, and grant, the terminal's access; without `.prompt` `request_permission` returns the current status. To check on the Mac: whether the preflight turns true before a restart once the user allows RBS (the row would then read Allowed while the running tap still hears nothing). When and where RBS asks is the host's job (ADR-0141; ADR-0165 decision 1 moved the Permissions row into phase 1, owner's decision 2026-11-22). Accessibility is not needed. A terminal-started build inherits the terminal's (or the Claude app's) grant.
- **Thread.** `start` spawns `rbs-input-mac`, which creates the tap, adds its run-loop source to its own run loop in the common modes, enables the tap and reports ready or the error; `start` waits at most 500 ms (`Backend { code: 2 }` on a timeout, the thread then removes its tap without running it: it checks the stop flag `start` set right after it reports, so a report that lands just after the timeout does not leave a tap running). `stop` sets the flag, wakes the loop and joins the thread; it returns as soon as a mask rebuild in progress (`CGEventTapCreate`, a window-server call) returns, which is not bounded by RBS. The thread runs `CFRunLoopRunInMode(default, 2 s)` in a loop.
- **Stop and mask changes.** `set_mask` and `stop` store an atomic (wanted mask, stop flag) and post a block that calls `CFRunLoopStop` on the loop it runs on (`CFRunLoopPerformBlock` + `CFRunLoopWakeUp`); a block posted before the loop runs is run by its first run, so neither is lost. After each return the thread checks the stop flag (remove the source, invalidate the tap, exit) and the mask: a changed mask builds a new tap with the new types and then removes the old one; if the new tap is refused the old one stays. The callback also filters by the wanted mask, so a narrower mask applies at once. `stop` joins the thread. A run that returns `Finished` (the system invalidated the tap) ends the thread with a Warn line.
- **Callback.** On `kCGEventTapDisabledByTimeout` or `ByUserInput` it enables the tap again and counts it. Location from `CGEventGetLocation` (global display points, top-left of the main display, the `DesktopPoint` space). Other buttons by `kCGMouseEventButtonNumber`: 2 `Middle`, 3 `Back`, 4 `Forward`, others ignored. Wheel `dy` from `kCGScrollWheelEventFixedPtDeltaAxis1`, `dx` from axis 2, in lines. No allocation, lock or log; a panic is caught and never unwinds into Core Graphics.
- **Keys (ADR-0266).** The key is `kCGKeyboardEventKeycode` mapped by position to `KeyCode` (`model::key_of`, ANSI positions, JIS keys, F1 to F20, keypad; Fn and media keys give none). The modifiers are the event's own flags (`model::modifiers`: the generic Control, Option, Command and Shift bits with the device-dependent side bits; a generic bit alone reads as the left key), so they cannot stick. A flags-changed event updates the filter's key-down bitset for the modifier key and pushes nothing. `ShortcutFilter` with `COMMAND_KEYS` decides; only a pushed shortcut's base character is read, with `UCKeyTranslate` (display action, no modifiers, no dead keys, a stack buffer) on the layout cache. The cache (`layout.rs`): the first time keys are wanted the main queue reads `TISCopyCurrentKeyboardLayoutInputSource` and its `kTISPropertyUnicodeKeyLayoutData` and observes `kTISNotifySelectedKeyboardInputSourceChanged` on the distributed notification center; each read is swapped into an atomic pointer the tap reads; a replaced layout is kept until the adapter stops, then the main queue removes the observer and frees them. Until a layout is cached the tap pushes nothing (fails closed; a test process without a main loop never gets one). A keys subscription opening clears the filter. Secure input (password fields) keeps key events from every tap. On macOS 12.3 to 15 a key tap may need Input Monitoring where the mouse tap did not; the same preflight covers it.
- **Wheel signs.** A posted `CGEventCreateScrollWheelEvent2(Line, 2, +3, -2)` reads `dy` +3, `dx` -2: the field keeps the sign of the event (positive axis 1 is up, away from the user, for a wheel without natural scrolling). Whether a physical wheel's sign follows the user's natural-scrolling setting is not checked yet.
- **Time.** `CGEventGetTimestamp` is documented in nanoseconds but is mach ticks on some hardware. A pure function picks the reading nearer the host time at arrival: raw as nanoseconds, or `raw * numer / denom` (`mach_timebase_info`); when both are more than 1 s away it uses the arrival time. On the M4 Pro (timebase 125/3) posted events carry **nanoseconds** of `CLOCK_UPTIME_RAW`. Each event then observes the adapter's `EdgeClock` with (`CLOCK_UPTIME_RAW` now, master now) and is stamped with `to_master`, so its time is at most `clock.now()` (one nanosecond past it only when the previous stamp is already `now`, the `EdgeClock` floor). A button event with the pointer class writes its sample and its event with one stamp.
- **Counts.** `MacInput::stats()` gives events handled, re-enables and the ended tap threads' CPU time; each stop logs one `capture` line at Info (events, re-enables, mask changes, CPU), never event contents.
- **Cost (decision 8, M4 Pro, release, 10 s, `examples/tap_cost.rs`).** Idle: 0 events, tap thread CPU 1.3 ms (thread start included). 1,000 posted moves a second (swallowed after the tap): 999 events/s, tap thread CPU 607 ms, 6.1 % of one core; with an empty callback 6.4 %, so the cost is the OS delivery to the tap thread, not the callback. Delivery: the callback runs about 0.2-0.3 ms after the post.

## Windows adapter

`rbs-input-win`, `WinInput::new(clock)`, name `raw-input`, capabilities `input.pointer`, `input.buttons`, `input.wheel`, `input.keys`, no permission keys (Raw Input needs none, so `permission` is the default `Granted`). `rbs-platform` sets it as the sources' input monitor on Windows the same way as the macOS adapter (`Options::with_master_clock`).

- **Thread.** `start` spawns `rbs-input-win`, which makes itself per-monitor DPI aware v2 (the WGC mapping thread's context, capture-port.md picture mapping rule 5), creates a message-only window (class `RbsRawInputSink`, parent `HWND_MESSAGE`), registers it with `RIDEV_INPUTSINK` (so reports arrive while another app has the focus) for the mouse (usage page 1, usage 2) only while a mouse class is wanted and for the keyboard (usage 6) only while `KEYS` is, asks for session notifications (`WTSRegisterSessionNotification`, this session), reports ready or the error and runs `GetMessageW`. `start` waits at most 500 ms (`Backend { code: 2 }` on a timeout: `start` sets the stop flag and posts the stop message if the window exists, and the thread checks the flag right after it reports, both sides sequentially consistent, so a late report never leaves the thread running). `set_mask` stores an atomic the handler reads at once and posts a private message (`WM_APP + 2`) on which the thread registers or removes each usage to match (ADR-0266 decision 4; a refused change keeps the old one and logs a Warn line); keys newly wanted clear the key state. `stop` sets the flag, posts a private message to the window and joins the thread, which removes the registrations it made (`RIDEV_REMOVE`), the session notification, and destroys the window. The window class stays registered for the process's life and is reused by the next start. A Raw Input registration is per process and usage: one running adapter per process (the `InputMonitor` shares it, ADR-0165), and any other code in RBS that registers the mouse would take the reports from it. winit (under Slint) registers raw mouse and keyboard input for its own window: while RBS's registration of a usage exists it replaces that target, and its removal removes it for the process; Slint's text input uses only window messages (`WM_KEYDOWN`, `WM_CHAR`), which Raw Input does not change (checked on SC-PC: RBS's own text fields with a `keys` source on air and after it is removed).
- **Handler.** `WM_INPUT` is read in the loop with `GetRawInputData` into a stack `RAWINPUT` (no allocation), then still dispatched so `DefWindowProcW` frees the system's copy. The position is `GetCursorPos` (physical pixels of the virtual screen, the `DesktopPoint` space; a report that cannot read it is skipped). `usButtonFlags` give one event per transition flag, in a fixed order: left, right, middle (`RI_MOUSE_MIDDLE_*`), button 4 `Back`, button 5 `Forward`. `RI_MOUSE_WHEEL` and `RI_MOUSE_HWHEEL` give `Wheel` with `usButtonData` as a signed count of 120ths of a notch (positive away from the user, and to the right), the port's signs. With `POINTER` in the mask every report writes one pointer sample. No allocation, lock or log.
- **Keys (ADR-0266).** A keyboard report (`RAWKEYBOARD`) with the E1 prefix (Pause) or virtual key 0xFF (fake key, overrun) is skipped. The key is the scan code by position (`model::key_of`, set 1 with the E0 prefix; fake Shifts give none; in a numpad position a navigation virtual key reads as that key). Modifiers are tracked from the reports' own downs and ups and count only while `GetAsyncKeyState` also says down; a tracked one the async state calls up is forgotten (a missed release under UIPI or Win+L). Only while Ctrl is held, `ToUnicodeEx` (flag 0x4: no keyboard-state change; the foreground window thread's layout, `GetKeyboardLayout(GetWindowThreadProcessId(GetForegroundWindow()))`; a stack buffer) says whether the held state types a printable character or a dead key. `ShortcutFilter` with `CONTROL_KEYS` and the numpad position decides; only a pushed shortcut's base character is read (the same call with no modifiers). Plain typing is never translated or kept. `WM_WTSSESSION_CHANGE` (lock, unlock, user switch) clears the key state. No allocation, lock or log (`stamping_does_not_allocate` drives the key path too).
- **Time.** QPC read when the report is handled (`GetMessageTime` has only millisecond resolution), observed with the master clock now by the adapter's `EdgeClock` and stamped with `to_master`. WGC frame times are QPC too, so both meet on the engine's clock.
- **Limits.** Raw Input sees neither the secure desktop (UAC, sign-in) nor, from a process that is not elevated, input to an elevated window (UIPI); the effects then show nothing there. No low-level hook is used (ADR-0165, alternatives).
- **Counts.** `WinInput::stats()` gives mouse reports, keyboard reports (`key_reports`) and the ended threads' CPU time; each stop logs one `capture` line at Info, never event contents.
- **Cost.** Not measured on hardware yet (decision 8): to be measured on SC-PC at 1,000 Hz before the hot-path approval.

## Implementation status

- Port crate `rbs-input`: types, shared monitor, rings, history, tests (ADR-0165 PR 1). The cursor shape call (`current_cursor`, `current_cursor_key`, `cursor_hidden`, `CursorShape`, the two keys; ADR-0247) is in the port with `None` defaults and `InputMonitor` forwarding (a malformed image is dropped); tests `cursor_shape_is_forwarded_and_a_malformed_one_is_dropped`, `a_backend_without_cursor_support_answers_none`. Adapters: `rbs-input-win` reads the shown `HCURSOR` (`GetCursorInfo`; key and `cursor_hidden`) and its image (`GetIconInfo`, `GetDIBits`; colour with alpha, colour with AND mask, monochrome; inverting pixels black with a one-pixel white outline, `cursor_model` tests; standard names from the shared `IDC_*` handles; `scale` = system DPI / 96). `rbs-input-mac` draws `NSCursor.currentSystem`'s best representation at 2 pixels per point into a CoreGraphics bitmap, straight alpha, key = FNV-1a of size, hot spot and pixels (`cursor_model` tests); no `cursor_hidden`. Both are checked only by cross-target clippy and hardware-guarded tests (`cursor_shape_reads_the_current_cursor`, `cursor_shape_draws_at_two_pixels_per_point`) until the device build; whether the macOS call works off the main thread is checked there (ADR-0247 decision 7).
- `rbs-input-mac`: built and registered on macOS (section above); unit tests for the pure helpers (`src/model.rs`, every OS), device tests on the Mac (`tests/device.rs`: start and stop through the monitor, mask change by a second subscription; `slow_` (ignored by default, the first post takes 0.7 s): posted move, left and middle click and wheel reaching the reader, swallowed so no app sees them; a manual real-click test).
- Permission (`permission`, `request_permission`, the `input.permission*` keys): port, macOS adapter, `rbs_sources::permissions::PermissionKind::InputMonitoring` and the host's ask when the window adds the first pointer filter (ADR-0141 decision 4); the macOS prompt and the restart are to be checked on the Mac with a bundled RBS.app.
- Foreground watch (ADR-0200 decision 7): the port trait with a unit test of `Watch`; `MacForeground` with a test that `start` and drop never block (delivery needs the app's main loop: checked in the app); `WinForeground` with `starts_and_stops_twice` (Windows, not yet run on hardware; checked with clippy for `x86_64-pc-windows-msvc`) and a test of the program file name on every OS; the host's use in `rbs-studio-host` `tests/studio/automation.rs` with a scripted watch.
- `rbs-input-win`: built and registered on Windows (section above); unit tests for the pure helpers (`src/model.rs`, every OS); Windows tests `starts_and_stops_twice`, `keys_and_mouse_register_per_class` and `stamping_does_not_allocate` (`src/win.rs`). Not yet run on Windows hardware.
- Keys (ADR-0266, 2026-12-18): port types, `ShortcutFilter`, rings, `subscribe_waking` and both adapters built; the adapters' key paths are checked by cross-target clippy and the pure table tests (`model.rs` of each adapter) until the device build. Owed on devices: SC-PC typing into RBS's own text fields with a `keys` source on air and after, key-to-picture delay and the waker's cost (P15 numbers), the Mac prompt on macOS 12.3 to 15 and the layout cache on a layout switch.

- **Mouse input on the picture (ADR-0165 phase 1)** (from the status page, 2026-12-04): `rbs-input` port (types, shared monitor, rings, pointer history) and the capture port's picture mapping (types, switch, conformance check, reference adapter), and its host wiring: one switch and mapping cell per studio source entry, lent to every capture instance, the capture node writing the cell; the filter contract's pointer host service (`Needs::POINTER`, `PointerView`, effect buffer, pass-through when idle) and the two pointer types `click-rings` and `pointer-halo` (`rbs_filters::pointer_types`, in the catalogue, offered where the host serves the pointer), and the studio lending the feed to them. The macOS input adapter `rbs-input-mac` (listen-only `CGEventTap`) is built and set as the studio's and `rbs-cli record`'s input monitor on the engine's clock; on macOS 26 it needs Input Monitoring even for the mouse, which is the fifth row of Settings › Permissions and is asked when the first pointer filter is added; a pointer filter that cannot see clicks says why with Allow or Fix permission, Move up and Move down stop at the pointer filters' line, and Pointer halo has a Laser look. ScreenCaptureKit publishes the picture mapping for displays and windows (window frame and covered test from its watcher thread while the switch is on; conformance and device tests passed on a Mac). The Windows adapter `rbs-input-win` (Raw Input on a message-only window) and the WGC mapping (displays and windows, `rbs-wgc-watch` thread with window event hooks while the switch is on) are built and checked on Windows hardware (2026-11-22: conformance, Raw Input cost, hidden-cursor fix; merged). Pointer zoom (`org.rbs.filter.pointer-zoom`, ADR-0202, protocol 1.118, scene format 33) is built on both systems; SC-PC numbers for it are still open
