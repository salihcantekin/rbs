//! The foreground watch on Windows (ADR-0200 decision 7, `docs/specs/input-port.md`,
//! "Foreground watch"): `SetWinEventHook(EVENT_SYSTEM_FOREGROUND)` out of context on
//! the thread `rbs-foreground-win`, which blocks in `GetMessageW` with no timeout.

use std::cell::RefCell;
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::thread::JoinHandle;
use std::time::Duration;

use rbs_input::{ForegroundSink, ForegroundWatch, InputError, RunningApp, Watch};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::System::Threading::{
    GetCurrentThreadId, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW,
};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_SYSTEM_FOREGROUND, EnumWindows, GW_OWNER, GWL_EXSTYLE, GetMessageW, GetShellWindow,
    GetWindow, GetWindowLongW, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible, MSG,
    PM_NOREMOVE, PeekMessageW, PostThreadMessageW, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
    WM_QUIT, WS_EX_TOOLWINDOW,
};
use windows::core::BOOL;
use windows::core::PWSTR;

use crate::model;

/// Adapter name reported by [`ForegroundWatch::name`].
pub const FOREGROUND_NAME: &str = "win-event-hook";

/// How long `start` waits for the watch thread to report.
const READY_WAIT: Duration = Duration::from_millis(500);

/// `InputError::Backend` codes of the foreground watch.
pub mod foreground_codes {
    /// The thread could not be spawned.
    pub const SPAWN: i64 = 11;
    /// The watch thread did not report within 500 ms.
    pub const READY_TIMEOUT: i64 = 12;
    /// The watch thread ended without reporting.
    pub const THREAD_ENDED: i64 = 13;
    /// `SetWinEventHook` refused.
    pub const NO_HOOK: i64 = 14;
    /// `EnumWindows` failed while listing the running apps.
    pub const NO_LIST: i64 = 15;
}

/// Foreground changes from a WinEvent hook. Needs no permission.
#[derive(Debug, Default)]
pub struct WinForeground;

impl WinForeground {
    /// The adapter. Constructing it starts nothing.
    pub fn new() -> Self {
        Self
    }
}

thread_local! {
    /// The sink of the watch running on this thread: the hook procedure has no
    /// user data.
    static SINK: RefCell<Option<ForegroundSink>> = const { RefCell::new(None) };
}

impl ForegroundWatch for WinForeground {
    fn name(&self) -> &'static str {
        FOREGROUND_NAME
    }

    fn start(&self, sink: ForegroundSink) -> Result<Watch, InputError> {
        // A rendezvous channel: once `start` gave up, the thread's send fails.
        let (ready_tx, ready_rx) = mpsc::sync_channel(0);
        let thread = std::thread::Builder::new()
            .name("rbs-foreground-win".into())
            .spawn(move || watch(sink, ready_tx))
            .map_err(|_| InputError::Backend {
                code: foreground_codes::SPAWN,
            })?;
        match ready_rx.recv_timeout(READY_WAIT) {
            Ok(Ok(id)) => Ok(Watch::new(move || stop(id, thread))),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(RecvTimeoutError::Timeout) => {
                // The receiver is dropped on return; with no buffer the thread's send
                // then fails, and it unhooks and ends without running its loop.
                Err(InputError::Backend {
                    code: foreground_codes::READY_TIMEOUT,
                })
            }
            Err(RecvTimeoutError::Disconnected) => {
                let _ = thread.join();
                Err(InputError::Backend {
                    code: foreground_codes::THREAD_ENDED,
                })
            }
        }
    }

    /// The programs with a visible top-level window that is not owned, not a tool
    /// window, not cloaked (another virtual desktop, a suspended Store app) and not the
    /// desktop, named by their first such window's title. Store apps share one host
    /// program (`ApplicationFrameHost.exe`), so they are left out: picking it would
    /// match every Store app. One `EnumWindows` pass on the calling thread; a process
    /// it cannot open (an elevated one) is left out.
    fn running_apps(&self) -> Result<Vec<RunningApp>, InputError> {
        let mut found = Found {
            own: std::process::id(),
            apps: Vec::new(),
        };
        // SAFETY: `each_window` runs on this thread during the call and gets a pointer
        // to `found`, which outlives it.
        unsafe {
            EnumWindows(
                Some(each_window),
                LPARAM(std::ptr::from_mut(&mut found) as isize),
            )
        }
        .map_err(|_| InputError::Backend {
            code: foreground_codes::NO_LIST,
        })?;
        Ok(rbs_input::sorted_apps(found.apps))
    }
}

/// What `EnumWindows` collects.
struct Found {
    own: u32,
    apps: Vec<RunningApp>,
}

/// One top-level window. Cannot unwind into the system: a panic is caught.
unsafe extern "system" fn each_window(window: HWND, data: LPARAM) -> BOOL {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: `running_apps` passed a pointer to its `Found`, alive and not
        // otherwise borrowed while `EnumWindows` runs.
        let found = unsafe { &mut *(data.0 as *mut Found) };
        if let Some(app) = app_of(window, found.own) {
            found.apps.push(app);
        }
    }));
    BOOL::from(true)
}

/// The app of a window a person could bring to the front, `None` for other windows.
fn app_of(window: HWND, own: u32) -> Option<RunningApp> {
    // SAFETY: plain queries of a window handle `EnumWindows` gave; a window that is
    // gone answers false, an error or 0.
    let shown = unsafe { IsWindowVisible(window) }.as_bool()
        && unsafe { GetWindow(window, GW_OWNER) }.is_err()
        && (unsafe { GetWindowLongW(window, GWL_EXSTYLE) } as u32 & WS_EX_TOOLWINDOW.0) == 0
        && window != unsafe { GetShellWindow() };
    if !shown || cloaked(window) {
        return None;
    }
    let mut pid = 0u32;
    // SAFETY: a valid out pointer.
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    if pid == own {
        return None;
    }
    let mut title = [0u16; 256];
    // SAFETY: `title` is a writable buffer of its own length.
    let len = unsafe { GetWindowTextW(window, &mut title) };
    let title = String::from_utf16_lossy(&title[..usize::try_from(len).ok()?]);
    if title.trim().is_empty() {
        return None;
    }
    let mut path = [0u16; 1024];
    let path = image_path(window, &mut path)?;
    let id = model::file_name(&path)?.to_owned();
    if id.eq_ignore_ascii_case(STORE_HOST) {
        return None;
    }
    Some(RunningApp { id, name: title })
}

/// The program every Store (UWP) app's window belongs to.
const STORE_HOST: &str = "ApplicationFrameHost.exe";

/// Whether DWM hides the window (another virtual desktop, a suspended Store app).
fn cloaked(window: HWND) -> bool {
    let mut value = 0u32;
    // SAFETY: `value` is a writable `u32`, the size `DWMWA_CLOAKED` writes.
    let read = unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_CLOAKED,
            std::ptr::from_mut(&mut value).cast(),
            std::mem::size_of::<u32>() as u32,
        )
    };
    read.is_ok() && value != 0
}

/// Ends the watch thread's loop and waits for it.
fn stop(thread_id: u32, thread: JoinHandle<()>) {
    // SAFETY: posting to a thread whose queue exists (made before it reported ready);
    // if it has ended already the call fails harmlessly.
    let _ = unsafe { PostThreadMessageW(thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
    let _ = thread.join();
}

/// The watch thread.
fn watch(sink: ForegroundSink, ready: SyncSender<Result<u32, InputError>>) {
    SINK.with(|s| *s.borrow_mut() = Some(sink));
    let mut message = MSG::default();
    // SAFETY: a valid out pointer; makes this thread's message queue, so a
    // `PostThreadMessageW` after the ready report is never lost.
    let _ = unsafe { PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE) };
    // SAFETY: an out-of-context hook for one event of every process but this one; the
    // procedure is a plain function and runs on this thread inside `GetMessageW`.
    let hook = unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(on_foreground),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        )
    };
    if hook.is_invalid() {
        let _ = ready.send(Err(InputError::Backend {
            code: foreground_codes::NO_HOOK,
        }));
        return;
    }
    // SAFETY: no preconditions.
    let id = unsafe { GetCurrentThreadId() };
    if ready.send(Ok(id)).is_ok() {
        drop(ready);
        loop {
            // SAFETY: a valid out pointer. 0 is WM_QUIT, -1 an error: both end it.
            let got = unsafe { GetMessageW(&mut message, None, 0, 0) };
            if got.0 <= 0 {
                break;
            }
        }
    }
    // SAFETY: the hook this thread installed.
    let _ = unsafe { UnhookWinEvent(hook) };
    SINK.with(|s| s.borrow_mut().take());
}

/// The hook procedure. Cannot unwind into the system: a panic is caught.
unsafe extern "system" fn on_foreground(
    _hook: HWINEVENTHOOK,
    _event: u32,
    window: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    let _ = std::panic::catch_unwind(|| {
        let mut name = [0u16; 1024];
        let app = image_path(window, &mut name);
        let app = app.as_deref().and_then(model::file_name);
        SINK.with(|s| {
            if let Ok(sink) = s.try_borrow()
                && let Some(sink) = sink.as_ref()
            {
                sink(app);
            }
        });
    });
}

/// The full image path of the process that owns `window`, `None` when it cannot be
/// read (an elevated process, for example).
fn image_path(window: HWND, buffer: &mut [u16]) -> Option<String> {
    let mut pid = 0u32;
    // SAFETY: a valid out pointer; a window that is gone gives 0.
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    if pid == 0 {
        return None;
    }
    // SAFETY: limited query rights, enough for the image name.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut len = buffer.len() as u32;
    // SAFETY: `buffer` holds `len` UTF-16 units; the handle is closed right after.
    let read = unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut len,
        )
    };
    // SAFETY: the handle `OpenProcess` returned.
    let _ = unsafe { CloseHandle(process) };
    read.ok()?;
    Some(String::from_utf16_lossy(&buffer[..len as usize]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_and_stops_twice() {
        for _ in 0..2 {
            let watch = WinForeground::new().start(Box::new(|_| {}));
            assert!(watch.is_ok());
            drop(watch);
        }
    }
}
