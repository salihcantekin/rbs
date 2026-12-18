//! The Raw Input thread and its handler (crate docs, "How events travel").

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU8, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::thread::JoinHandle;
use std::time::Duration;

use rbs_core::capability::{CapabilitySet, CapabilityValue};
use rbs_core::log::Area;
use rbs_core::time::{Clock, Timestamp};
use rbs_core::timing::EdgeClock;
use rbs_input::{
    CursorShape, DesktopPoint, EventMask, InputBackend, InputError, InputEvent, InputSink,
    KeyPress, KeyVerdict, Modifiers, PointerSample, RunningInput, ShortcutFilter, ShortcutPolicy,
    TimedEvent, caps,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::RemoteDesktop::{
    WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows::Win32::System::Threading::{GetCurrentThread, GetThreadTimes};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyboardLayout, ToUnicodeEx,
};
use windows::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RID_INPUT,
    RIDEV_INPUTSINK, RIDEV_REMOVE, RIM_TYPEKEYBOARD, RIM_TYPEMOUSE, RegisterRawInputDevices,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos,
    GetForegroundWindow, GetMessageW, GetWindowThreadProcessId, HWND_MESSAGE, MSG, PostMessageW,
    RegisterClassExW, WINDOW_EX_STYLE, WM_APP, WM_INPUT, WM_WTSSESSION_CHANGE, WNDCLASSEXW,
    WS_OVERLAPPED,
};
use windows::core::{PCWSTR, w};

use crate::model;

/// How long `start` waits for the input thread to report.
const READY_WAIT: Duration = Duration::from_millis(500);
/// The private message that ends the thread's loop.
const WM_STOP: u32 = WM_APP + 1;
/// The private message that applies a changed mask to the OS registration.
const WM_MASK: u32 = WM_APP + 2;
/// HID usage page and usages of a mouse and a keyboard (generic desktop).
const USAGE_PAGE_GENERIC: u16 = 0x01;
const USAGE_MOUSE: u16 = 0x02;
const USAGE_KEYBOARD: u16 = 0x06;
/// `WTSRegisterSessionNotification`: this session only.
const NOTIFY_FOR_THIS_SESSION: u32 = 0;
/// `ToUnicodeEx`: leave the keyboard state (dead keys) unchanged (Windows 10 1607+).
const TO_UNICODE_NO_STATE_CHANGE: u32 = 0x4;
/// The shortcut rule of this platform (ADR-0266 decision 3).
const POLICY: ShortcutPolicy = ShortcutPolicy::CONTROL_KEYS;
/// The window class of the message-only window.
const CLASS: PCWSTR = w!("RbsRawInputSink");

/// `InputError::Backend` codes of this adapter.
pub mod codes {
    /// The thread could not be spawned.
    pub const SPAWN: i64 = 1;
    /// The input thread did not report within 500 ms.
    pub const READY_TIMEOUT: i64 = 2;
    /// The input thread ended without reporting.
    pub const THREAD_ENDED: i64 = 3;
    /// The message-only window could not be created.
    pub const NO_WINDOW: i64 = 4;
    /// `RegisterRawInputDevices` refused the mouse or the keyboard.
    pub const NOT_REGISTERED: i64 = 5;
}

/// Mouse and shortcut key input from Raw Input.
pub struct WinInput {
    clock: Arc<dyn Clock>,
    stats: Arc<InputStats>,
}

impl WinInput {
    /// An adapter stamping events on `clock`, which must be the engine's master clock
    /// so pointer times and capture frame times share one clock (ADR-0004).
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self {
            clock,
            stats: Arc::new(InputStats::default()),
        }
    }

    /// Counters over every run of this adapter, for measurements and the stop log
    /// line. Never event contents.
    pub fn stats(&self) -> Arc<InputStats> {
        Arc::clone(&self.stats)
    }
}

/// Counters of the input thread, summed over every run of one [`WinInput`].
#[derive(Debug, Default)]
pub struct InputStats {
    reports: AtomicU64,
    keys: AtomicU64,
    cpu_nanos: AtomicU64,
}

impl InputStats {
    /// Mouse reports the handler read.
    pub fn reports(&self) -> u64 {
        self.reports.load(Ordering::Relaxed)
    }

    /// Keyboard reports the handler read (key downs and ups, shortcuts or not).
    pub fn key_reports(&self) -> u64 {
        self.keys.load(Ordering::Relaxed)
    }

    /// CPU time of the input threads that have ended, in nanoseconds.
    pub fn cpu_nanos(&self) -> u64 {
        self.cpu_nanos.load(Ordering::Relaxed)
    }
}

impl InputBackend for WinInput {
    fn name(&self) -> &'static str {
        crate::NAME
    }

    fn capabilities(&self) -> CapabilitySet {
        // No permission keys: Raw Input needs none (the default `Granted`).
        CapabilitySet::new()
            .with(caps::POINTER, CapabilityValue::Flag(true))
            .with(caps::BUTTONS, CapabilityValue::Flag(true))
            .with(caps::WHEEL, CapabilityValue::Flag(true))
            .with(caps::CURSOR_SHAPE, CapabilityValue::Flag(true))
            .with(caps::CURSOR_HIDDEN, CapabilityValue::Flag(true))
            .with(caps::KEYS, CapabilityValue::Flag(true))
    }

    fn current_cursor(&self) -> Option<CursorShape> {
        crate::cursor::shape()
    }

    fn current_cursor_key(&self) -> Option<u64> {
        crate::cursor::key()
    }

    fn cursor_hidden(&self) -> Option<bool> {
        crate::cursor::hidden()
    }

    fn start(&self, mask: EventMask, sink: InputSink) -> Result<Box<dyn RunningInput>, InputError> {
        let control = Arc::new(Control {
            stop: AtomicBool::new(false),
            wanted: AtomicU8::new(model::mask_bits(mask)),
            window: AtomicIsize::new(0),
            stats: Arc::clone(&self.stats),
        });
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let thread = std::thread::Builder::new()
            .name("rbs-input-win".into())
            .spawn({
                let control = Arc::clone(&control);
                let clock = Arc::clone(&self.clock);
                move || listen(&control, clock, sink, ready_tx)
            })
            .map_err(|_| InputError::Backend { code: codes::SPAWN })?;
        match ready_rx.recv_timeout(READY_WAIT) {
            Ok(Ok(())) => Ok(Box::new(Running {
                control,
                thread: Some(thread),
            })),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(RecvTimeoutError::Timeout) => {
                // Not joined, so `start` keeps its bound. The flag and the window are
                // SeqCst on both sides: either the thread sees the flag right after it
                // reports, or `wake` sees its window and posts the stop message.
                control.stop.store(true, Ordering::SeqCst);
                control.wake();
                Err(InputError::Backend {
                    code: codes::READY_TIMEOUT,
                })
            }
            Err(RecvTimeoutError::Disconnected) => {
                let _ = thread.join();
                Err(InputError::Backend {
                    code: codes::THREAD_ENDED,
                })
            }
        }
    }
}

/// State shared by the control thread and the input thread.
struct Control {
    stop: AtomicBool,
    /// The wanted mask ([`model::mask_bits`]).
    wanted: AtomicU8,
    /// The message-only window (`HWND` value), 0 before it exists and after it is gone.
    window: AtomicIsize,
    stats: Arc<InputStats>,
}

impl Control {
    /// Ends the thread's message loop. Any thread; never waits.
    fn wake(&self) {
        self.post(WM_STOP);
    }

    /// Posts a private message to the thread's window, if it has one. Any thread;
    /// never waits.
    fn post(&self, message: u32) {
        let window = self.window.load(Ordering::SeqCst);
        if window != 0 {
            // SAFETY: posting to a window of another thread is allowed; a window that
            // is already gone makes the call fail, which is harmless.
            let _ = unsafe {
                PostMessageW(Some(HWND(window as *mut _)), message, WPARAM(0), LPARAM(0))
            };
        }
    }
}

/// A started input thread.
struct Running {
    control: Arc<Control>,
    thread: Option<JoinHandle<()>>,
}

impl RunningInput for Running {
    fn set_mask(&mut self, mask: EventMask) {
        // The handler filters by the atomic at once; the listener thread then
        // registers or removes the mouse and the keyboard to match (ADR-0266
        // decision 4).
        self.control
            .wanted
            .store(model::mask_bits(mask), Ordering::Release);
        self.control.post(WM_MASK);
    }

    fn stop(mut self: Box<Self>) {
        self.halt();
    }
}

impl Running {
    fn halt(&mut self) {
        let Some(thread) = self.thread.take() else {
            return;
        };
        self.control.stop.store(true, Ordering::SeqCst);
        self.control.wake();
        let _ = thread.join();
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.halt();
    }
}

/// Cannot panic: it only forwards to `DefWindowProcW` (a panic must not unwind into
/// the system's frames).
unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: forwards the arguments the system passed, unchanged.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

/// The message-only window and its Raw Input registration; removed on drop, on the
/// thread that made them. The window class stays registered for the process's life:
/// a later start reuses it, and unregistering it while another start creates a window
/// would race.
struct Sink {
    window: HWND,
    /// The mouse registration this sink made. Registration is per process and usage,
    /// so a sink that never registered a usage must not remove someone else's.
    mouse: bool,
    /// The keyboard registration this sink made.
    keys: bool,
    /// The session notification registration succeeded.
    sessions: bool,
}

impl Sink {
    fn create(bits: u8) -> Result<Self, InputError> {
        // SAFETY: a null module name gives this executable's handle.
        let instance = unsafe { GetModuleHandleW(None) }
            .map_err(|_| InputError::Backend {
                code: codes::NO_WINDOW,
            })?
            .into();
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: CLASS,
            ..Default::default()
        };
        // SAFETY: `class` is fully initialised; registering a class that already
        // exists (an earlier start in this process) fails harmlessly and the existing
        // one, with the same procedure, is used.
        let _ = unsafe { RegisterClassExW(&class) };
        // SAFETY: a message-only window (parent `HWND_MESSAGE`) of the class above,
        // owned by this thread.
        let window = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                CLASS,
                w!("RBS input"),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(instance),
                None,
            )
        }
        .map_err(|_| InputError::Backend {
            code: codes::NO_WINDOW,
        })?;
        let mut sink = Sink {
            window,
            mouse: false,
            keys: false,
            sessions: false,
        };
        // A lock or a user switch clears the held keys (ADR-0266 decision 3); without
        // the notification the async key state still clears stuck modifiers.
        // SAFETY: a window this thread owns; undone in `drop`.
        sink.sessions =
            unsafe { WTSRegisterSessionNotification(window, NOTIFY_FOR_THIS_SESSION) }.is_ok();
        if !sink.register(bits) {
            return Err(InputError::Backend {
                code: codes::NOT_REGISTERED,
            });
        }
        Ok(sink)
    }

    /// Registers the mouse and the keyboard usages `bits` wants and removes the ones
    /// it no longer wants, each only if this sink's state differs. False when the OS
    /// refused one; the other is still applied.
    fn register(&mut self, bits: u8) -> bool {
        let mut ok = true;
        let mouse = model::wants_mouse(bits);
        if mouse != self.mouse {
            if self.change(USAGE_MOUSE, mouse) {
                self.mouse = mouse;
            } else {
                ok = false;
            }
        }
        let keys = model::wants_keys(bits);
        if keys != self.keys {
            if self.change(USAGE_KEYBOARD, keys) {
                self.keys = keys;
            } else {
                ok = false;
            }
        }
        ok
    }

    /// Adds (`on`) or removes one usage's registration; true when the OS took it.
    fn change(&self, usage: u16, on: bool) -> bool {
        let device = if on {
            RAWINPUTDEVICE {
                usUsagePage: USAGE_PAGE_GENERIC,
                usUsage: usage,
                dwFlags: RIDEV_INPUTSINK,
                hwndTarget: self.window,
            }
        } else {
            // The target must be null with `RIDEV_REMOVE`.
            RAWINPUTDEVICE {
                usUsagePage: USAGE_PAGE_GENERIC,
                usUsage: usage,
                dwFlags: RIDEV_REMOVE,
                hwndTarget: HWND::default(),
            }
        };
        // SAFETY: one valid device description and its size; the target is this
        // thread's window, or null for a removal.
        unsafe { RegisterRawInputDevices(&[device], std::mem::size_of::<RAWINPUTDEVICE>() as u32) }
            .is_ok()
    }
}

impl Drop for Sink {
    fn drop(&mut self) {
        // Removes only the registrations this sink made, then destroys the window
        // this thread created.
        self.register(0);
        // SAFETY: undoes this sink's session registration and destroys the window
        // this thread created, on that thread.
        unsafe {
            if self.sessions {
                let _ = WTSUnRegisterSessionNotification(self.window);
            }
            let _ = DestroyWindow(self.window);
        }
    }
}

/// The input thread.
fn listen(
    control: &Arc<Control>,
    clock: Arc<dyn Clock>,
    sink: InputSink,
    ready: SyncSender<Result<(), InputError>>,
) {
    // Per-monitor v2, like the capture adapter's mapping thread, so `GetCursorPos`
    // gives physical pixels of the virtual screen (capture-port.md, picture mapping
    // rule 5). Only this thread changes.
    // SAFETY: the constant is a documented sentinel; the call changes this thread only.
    let _ = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let mut window = match Sink::create(control.wanted.load(Ordering::Acquire)) {
        Ok(window) => window,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    control
        .window
        .store(window.window.0 as isize, Ordering::SeqCst);
    // `start` may give up between this send and its receive: the stop flag it sets is
    // checked right after.
    if ready.send(Ok(())).is_err() || control.stop.load(Ordering::SeqCst) {
        control.window.store(0, Ordering::SeqCst);
        return; // `window` drops here: registration removed, window destroyed.
    }
    drop(ready);
    let mut frequency = 0i64;
    // SAFETY: valid out pointer.
    let _ = unsafe { QueryPerformanceFrequency(&mut frequency) };
    let mut state = Handler {
        sink,
        clock,
        edge: EdgeClock::default(),
        frequency,
        control: Arc::clone(control),
        filter: ShortcutFilter::new(),
        tracked: Modifiers::NONE,
    };
    let reports = control.stats.reports();
    let keys = control.stats.key_reports();
    let mut message = MSG::default();
    loop {
        // SAFETY: `message` is a valid out pointer; messages of any window of this
        // thread. 0 is WM_QUIT, -1 an error: both end the loop.
        let got = unsafe { GetMessageW(&mut message, None, 0, 0) };
        if got.0 <= 0 || message.message == WM_STOP || control.stop.load(Ordering::SeqCst) {
            break;
        }
        match message.message {
            WM_INPUT => state.handle(HRAWINPUT(message.lParam.0 as *mut _)),
            WM_MASK => {
                let bits = control.wanted.load(Ordering::Acquire);
                if model::wants_keys(bits) && !window.keys {
                    // A keys subscription opens: nothing held before it counts.
                    state.clear_keys();
                }
                if !window.register(bits) {
                    rbs_core::warn!(Area::Capture, "raw input refused a changed registration");
                }
            }
            WM_WTSSESSION_CHANGE => state.clear_keys(),
            _ => {}
        }
        // `WM_INPUT` still goes to `DefWindowProcW`, which frees the system's copy.
        // SAFETY: a message this thread just received.
        unsafe { DispatchMessageW(&message) };
    }
    control.window.store(0, Ordering::SeqCst);
    drop(window);
    let cpu = thread_cpu_nanos();
    control.stats.cpu_nanos.fetch_add(cpu, Ordering::Relaxed);
    let reports = control.stats.reports() - reports;
    let keys = control.stats.key_reports() - keys;
    let cpu_ms = cpu as f64 / 1e6;
    rbs_core::info!(
        Area::Capture,
        "raw input stopped ({reports} mouse reports, {keys} key reports, {cpu_ms:.1} ms CPU)"
    );
}

/// What the `WM_INPUT` handler works with; lives on the input thread.
struct Handler {
    sink: InputSink,
    clock: Arc<dyn Clock>,
    edge: EdgeClock,
    frequency: i64,
    control: Arc<Control>,
    /// Keys down and shortcuts pushed (ADR-0266 decision 3).
    filter: ShortcutFilter,
    /// Modifiers down as Raw Input's own events tell, before the async check.
    tracked: Modifiers,
}

impl Handler {
    /// One `WM_INPUT`. Real-time: no allocation, lock or log.
    fn handle(&mut self, input: HRAWINPUT) {
        let mut raw = RAWINPUT::default();
        let mut size = std::mem::size_of::<RAWINPUT>() as u32;
        // SAFETY: `raw` is a writable buffer of `size` bytes, large enough for any
        // mouse report; the header size is the one the API expects.
        let read = unsafe {
            GetRawInputData(
                input,
                RID_INPUT,
                Some((&mut raw as *mut RAWINPUT).cast()),
                &mut size,
                std::mem::size_of::<RAWINPUTHEADER>() as u32,
            )
        };
        if read == u32::MAX || read == 0 {
            return;
        }
        if raw.header.dwType == RIM_TYPEKEYBOARD.0 {
            // SAFETY: the header says this report is a keyboard's, so `keyboard` is
            // the union member the system wrote.
            let (make, flags, virtual_key) = unsafe {
                let k = raw.data.keyboard;
                (k.MakeCode, k.Flags, k.VKey)
            };
            self.key(make, flags, virtual_key);
            return;
        }
        if raw.header.dwType != RIM_TYPEMOUSE.0 {
            return;
        }
        self.control.stats.reports.fetch_add(1, Ordering::Relaxed);
        // SAFETY: the header says this report is a mouse's, so `mouse` is the union
        // member the system wrote.
        let (flags, data) = unsafe {
            let buttons = raw.data.mouse.Anonymous.Anonymous;
            (buttons.usButtonFlags, buttons.usButtonData)
        };
        let wanted = model::mask_from_bits(self.control.wanted.load(Ordering::Relaxed));
        let pointer = wanted.contains(EventMask::POINTER);
        let buttons = wanted.contains(EventMask::BUTTONS) && flags & model::BUTTON_FLAGS != 0;
        let wheel = if wanted.contains(EventMask::WHEEL) {
            model::wheel(flags, data)
        } else {
            None
        };
        if !pointer && !buttons && wheel.is_none() {
            return;
        }
        let mut point = POINT::default();
        // SAFETY: valid out pointer.
        if unsafe { GetCursorPos(&mut point) }.is_err() {
            return;
        }
        let at = DesktopPoint::new(f64::from(point.x), f64::from(point.y));
        let time = self.stamp();
        if pointer {
            self.sink.pointer(PointerSample { time, at });
        }
        if buttons {
            for (flag, button, down) in model::TRANSITIONS {
                if flags & flag == 0 {
                    continue;
                }
                let event = if down {
                    InputEvent::ButtonDown { button, at }
                } else {
                    InputEvent::ButtonUp { button, at }
                };
                self.sink.event(TimedEvent { time, event });
            }
        }
        if let Some((dx, dy)) = wheel {
            self.sink.event(TimedEvent {
                time,
                event: InputEvent::Wheel { at, dx, dy },
            });
        }
    }

    /// Forgets every key down and shortcut pushed: a keys subscription opens, the
    /// session locks or switches (ADR-0266 decision 3).
    fn clear_keys(&mut self) {
        self.filter.clear();
        self.tracked = Modifiers::NONE;
    }

    /// One keyboard report. Only shortcuts reach the sink (ADR-0266 decision 3);
    /// plain typing is neither translated nor kept. Real-time: no allocation, lock or
    /// log.
    fn key(&mut self, make: u16, flags: u16, virtual_key: u16) {
        if !model::wants_keys(self.control.wanted.load(Ordering::Relaxed)) {
            return;
        }
        self.control.stats.keys.fetch_add(1, Ordering::Relaxed);
        // E1 is Pause's prefix; 0xFF marks a fake key or an overrun.
        if flags & model::rk::E1 != 0 || virtual_key == model::vk::NONE {
            return;
        }
        let e0 = flags & model::rk::E0 != 0;
        let Some(key) = model::key_of(make, e0, virtual_key) else {
            return;
        };
        let up = flags & model::rk::BREAK != 0;
        if key.is_modifier() {
            self.tracked = if up {
                self.tracked.without(key.modifier())
            } else {
                self.tracked.union(key.modifier())
            };
        }
        let mods = self.held();
        if up {
            if self.filter.key_up(key, mods) == KeyVerdict::Up {
                let time = self.stamp();
                self.sink.event(TimedEvent {
                    time,
                    event: InputEvent::KeyUp { key },
                });
            }
            return;
        }
        let ctrl = mods.any(Modifiers::CTRL);
        let mut press = KeyPress {
            key,
            mods,
            types_char: ctrl && self.translate(make, virtual_key, mods).0,
            numpad_position: model::numpad_position(make, e0),
            base: None,
        };
        if self.filter.key_down(POLICY, &press) != KeyVerdict::Down {
            return;
        }
        press.base = self.translate(make, virtual_key, Modifiers::NONE).1;
        let time = self.stamp();
        self.sink.event(TimedEvent {
            time,
            event: InputEvent::KeyDown {
                key: press.key,
                mods: press.mods,
                base: press.base,
            },
        });
    }

    /// The modifiers that count: down both in the state tracked from Raw Input's
    /// events and in the async key state; a tracked one the async state calls up is
    /// forgotten (a missed release, ADR-0266 decision 3).
    fn held(&mut self) -> Modifiers {
        if self.tracked.is_empty() {
            return Modifiers::NONE;
        }
        for (i, vk) in model::MODIFIER_VKS.iter().enumerate() {
            let bit = Modifiers(1 << i);
            if !self.tracked.any(bit) {
                continue;
            }
            // SAFETY: a plain query of one virtual key's state.
            let down = unsafe { GetAsyncKeyState(i32::from(*vk)) } < 0;
            if !down {
                self.tracked = self.tracked.without(bit);
            }
        }
        self.tracked
    }

    /// `ToUnicodeEx` of a key with `mods` held, on the foreground window's layout,
    /// leaving the keyboard state unchanged: whether it types a character, and the
    /// character it gives.
    fn translate(&self, make: u16, virtual_key: u16, mods: Modifiers) -> (bool, Option<char>) {
        let state = model::key_state(mods);
        let mut buffer = [0u16; 8];
        // SAFETY: plain queries; a missing foreground window gives thread 0, whose
        // layout is this thread's.
        let layout =
            unsafe { GetKeyboardLayout(GetWindowThreadProcessId(GetForegroundWindow(), None)) };
        // SAFETY: a full 256-byte state and a stack buffer the call writes at most
        // `len` units into; flag 0x4 keeps dead-key state unchanged.
        let count = unsafe {
            ToUnicodeEx(
                u32::from(virtual_key),
                u32::from(make),
                &state,
                &mut buffer,
                TO_UNICODE_NO_STATE_CHANGE,
                Some(layout),
            )
        };
        (
            model::types_char(count, buffer[0]),
            model::base_char(count, buffer[0]),
        )
    }

    /// The report's master time: QPC when it was read (`GetMessageTime` has only
    /// millisecond resolution), mapped through the edge clock.
    fn stamp(&mut self) -> Timestamp {
        let mut counter = 0i64;
        // SAFETY: valid out pointer.
        let _ = unsafe { QueryPerformanceCounter(&mut counter) };
        let host = model::qpc_to_nanos(counter, self.frequency);
        let master = self.clock.now();
        self.edge.observe(host, master);
        self.edge.to_master(host, master)
    }
}

/// CPU time (kernel and user) of the calling thread in nanoseconds, 0 on failure.
fn thread_cpu_nanos() -> u64 {
    use windows::Win32::Foundation::FILETIME;
    let (mut created, mut exited, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: the pseudo handle of this thread and four valid out pointers.
    let ok = unsafe {
        GetThreadTimes(
            GetCurrentThread(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    };
    if ok.is_err() {
        return 0;
    }
    let ticks = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
    (ticks(kernel) + ticks(user)).saturating_mul(100)
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use rbs_core::time::MonotonicClock;
    use rbs_input::InputMonitor;

    use super::*;

    /// A backend that hands its sink to the test and starts nothing.
    struct Capture(Arc<Mutex<Option<InputSink>>>);

    struct Idle;

    impl RunningInput for Idle {
        fn set_mask(&mut self, _: EventMask) {}
        fn stop(self: Box<Self>) {}
    }

    impl InputBackend for Capture {
        fn name(&self) -> &'static str {
            "capture"
        }
        fn capabilities(&self) -> CapabilitySet {
            WinInput::new(Arc::new(MonotonicClock::new())).capabilities()
        }
        fn start(
            &self,
            _: EventMask,
            sink: InputSink,
        ) -> Result<Box<dyn RunningInput>, InputError> {
            *self.0.lock().unwrap() = Some(sink);
            Ok(Box::new(Idle))
        }
    }

    /// The cursor shape read (ADR-0247): where the desktop has a cursor, its image is
    /// well formed, its key is the one `current_cursor_key` gives, and a second read
    /// of the same handle gives the same pixels. A session with no cursor (a service
    /// desktop) answers `None` for both and the test has nothing to check.
    #[test]
    fn cursor_shape_reads_the_current_cursor() {
        let input = WinInput::new(Arc::new(MonotonicClock::new()));
        let Some(key) = input.current_cursor_key() else {
            assert!(input.current_cursor().is_none());
            return;
        };
        let (Some(first), Some(second)) = (input.current_cursor(), input.current_cursor()) else {
            return; // the cursor changed or vanished between the calls
        };
        assert!(first.is_well_formed(), "{}x{}", first.width, first.height);
        assert!(first.scale > 0.0);
        if first.key == key && second.key == key {
            assert_eq!(first.rgba, second.rgba);
        }
        assert!(input.cursor_hidden().is_some());
    }

    /// Starting and stopping the real adapter is quick and leaves nothing behind;
    /// a second start in the same process works (the window class is reused).
    #[test]
    fn starts_and_stops_twice() {
        let input = WinInput::new(Arc::new(MonotonicClock::new()));
        let monitor = InputMonitor::new(Box::new(input));
        for _ in 0..2 {
            let (sub, _reader) = monitor.subscribe(EventMask::MOUSE).expect("subscribe");
            assert!(monitor.is_running());
            drop(sub);
        }
    }

    /// A keys-only subscription registers the keyboard alone, a mouse one joins and
    /// leaves through the listener thread's mask message, and stopping removes both.
    #[test]
    fn keys_and_mouse_register_per_class() {
        let input = WinInput::new(Arc::new(MonotonicClock::new()));
        let monitor = InputMonitor::new(Box::new(input));
        let (keys, _keys) = monitor.subscribe(EventMask::KEYS).expect("keys");
        assert!(monitor.is_running());
        let (mouse, _mouse) = monitor.subscribe(EventMask::MOUSE).expect("mouse");
        drop(mouse);
        drop(keys);
        let (again, _again) = monitor.subscribe(EventMask::KEYS).expect("keys again");
        assert!(monitor.is_running());
        drop(again);
    }

    /// The mask filter and stamp allocate nothing (hot-path rule, ADR-0165). The
    /// `GetRawInputData` call itself is the OS's; an invalid handle makes it return
    /// early, so the filter path is measured on a stamp.
    #[test]
    fn stamping_does_not_allocate() {
        let slot = Arc::new(Mutex::new(None));
        let monitor = InputMonitor::new(Box::new(Capture(Arc::clone(&slot))));
        let (_sub, mut reader) = monitor
            .subscribe(EventMask::MOUSE.union(EventMask::KEYS))
            .unwrap();
        let sink = slot.lock().unwrap().take().unwrap();
        let mut frequency = 0i64;
        // SAFETY: valid out pointer.
        let _ = unsafe { QueryPerformanceFrequency(&mut frequency) };
        let mut handler = Handler {
            sink,
            clock: Arc::new(MonotonicClock::new()),
            edge: EdgeClock::default(),
            frequency,
            control: Arc::new(Control {
                stop: AtomicBool::new(false),
                wanted: AtomicU8::new(model::mask_bits(EventMask::MOUSE.union(EventMask::KEYS))),
                window: AtomicIsize::new(0),
                stats: Arc::new(InputStats::default()),
            }),
            filter: ShortcutFilter::new(),
            tracked: Modifiers::NONE,
        };
        let _ = handler.stamp();
        let at = DesktopPoint::new(1.0, 2.0);
        let info = allocation_counter::measure(|| {
            for _ in 0..100 {
                let time = handler.stamp();
                handler.sink.pointer(PointerSample { time, at });
                handler.sink.event(TimedEvent {
                    time,
                    event: InputEvent::ButtonDown {
                        button: rbs_input::Button::Left,
                        at,
                    },
                });
                handler.handle(HRAWINPUT(std::ptr::null_mut()));
                // C down and up, then left Ctrl, F5 and their ups: the key path
                // (async state, layout read, filter) allocates nothing either.
                handler.key(0x2E, 0, 0x43);
                handler.key(0x2E, model::rk::BREAK, 0x43);
                handler.key(0x1D, 0, model::vk::LCONTROL);
                handler.key(0x3F, 0, 0x74);
                handler.key(0x3F, model::rk::BREAK, 0x74);
                handler.key(0x1D, model::rk::BREAK, model::vk::LCONTROL);
            }
        });
        assert_eq!(info.count_total, 0, "{info:?}");
        assert!(reader.latest_pointer().is_some());
        assert!(reader.next_event().is_some());
    }
}
