//! The platform shell port (ADR-0222): everything RBS asks of the operating system
//! around its windows that is not drawing or media. The Dock and the app's identity on
//! macOS, the tray icon on Windows, the toolbar row as the title bar (ADR-0071,
//! ADR-0180), leaving a window out of screen capture, the second launch (ADR-0181),
//! the way back from the background (ADR-0056), a few reads of the system's state and
//! keeping the computer awake while an output runs (ADR-0263).
//!
//! The adapters `rbs-shell-mac` and `rbs-shell-win` implement [`PlatformShell`] and
//! hold all of its `unsafe` code; [`NullShell`] answers on every other system. Only
//! the composition root `rbs-app` picks one (xtask class ShellPort).
//!
//! Rules every implementation keeps (spec `docs/specs/platform-shell.md`):
//!
//! - **Thread proof.** A method that touches a window or the application object checks
//!   its thread itself (the main thread on macOS, the window's thread on Windows) and
//!   answers [`ShellError::WrongThread`] otherwise; it never trusts the caller.
//! - **Borrowed windows.** A window is passed as [`WindowHandle`], borrowed for the
//!   call, so the handle is live while the method runs; nothing keeps it.
//! - **No cost until used (P13).** Building a shell makes no OS call and creates no
//!   observer, subclass, wait, icon or thread; each is made by the method that needs
//!   it.
//! - **No panic across the port** (rule 8): errors are [`ShellError`] values, and OS
//!   callbacks contain panics (ADR-0055).
//! - **What a system lacks** is [`ShellError::NotYet`] or a documented no-op answer,
//!   never a `cfg` in the caller.

#![forbid(unsafe_code)]

use std::any::Any;
use std::fmt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub use raw_window_handle::WindowHandle;

pub mod caption;
mod null;
pub mod tray;

pub use null::NullShell;

use caption::Regions;
use tray::LiveState;

/// Why a shell call did nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShellError {
    /// Called from a thread the OS object does not belong to (macOS: not the main
    /// thread; Windows: not the window's thread). Nothing was touched.
    WrongThread,
    /// This system has no such behaviour, or RBS does not do it here yet.
    NotYet,
    /// The OS refused or could not answer; the text says what failed.
    Os(String),
}

impl fmt::Display for ShellError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WrongThread => f.write_str("called from a thread that does not own the window"),
            Self::NotYet => f.write_str("not available on this system"),
            Self::Os(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for ShellError {}

/// A window button of the toolbar row (ADR-0071 decision 2, ADR-0180 decision 4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    /// Minimize.
    Minimize,
    /// Maximize or restore (macOS: zoom without AppKit's animation).
    Maximize,
    /// A close request, the app's close path (ADR-0056).
    Close,
}

/// What the Windows caption subclass tells the UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptionEvent {
    /// The pointer is over the maximize button, or left it.
    MaxHover(bool),
    /// The maximize button is held down, or let go.
    MaxPressed(bool),
    /// The window was maximized, or restored.
    Maximized(bool),
}

/// Something the shell keeps alive for as long as the caller holds it (the Windows
/// show event and its wait); dropping it releases it.
pub type Held = Box<dyn Any>;

/// The tray icon while RBS keeps running without a window (Windows, ADR-0056
/// decisions 6 to 9). Dropping it removes the icon.
pub trait TrayIcon {
    /// Shows `state`: the icon's variant, the menu's status line and the tooltip, and
    /// a new problem as a silent system notification. Only what differs is changed.
    fn set_state(&mut self, state: LiveState, status: &str, tooltip: &str);
}

/// What RBS asks of the OS around its windows. One implementation per system; methods
/// a system lacks answer [`ShellError::NotYet`] (or the documented no-op value). Each
/// method's precondition, thread and callbacks are in the spec's inventory.
pub trait PlatformShell {
    // --- The app's identity and the Dock (macOS) ---

    /// Sets the name the system shows for the app (menu bar, About, Dock). Before the
    /// event loop starts; main thread.
    fn set_app_name(&self, name: &str) -> Result<(), ShellError>;
    /// Sets the Dock icon from a PNG at run time (a bare executable has none); main
    /// thread.
    fn set_icon(&self, png: &'static [u8]) -> Result<(), ShellError>;
    /// Shows the live state on the app's icon (ADR-0056 decisions 7 and 8): the Dock
    /// tile's badge text ([`tray::badge_text`]) on macOS, where `window` is not used;
    /// on Windows `window`'s own icons, which the taskbar button shows, become the RBS
    /// icon with that text ([`tray::badge_pixels`]). A state with nothing to show
    /// removes it. Main thread (macOS), the window's thread (Windows).
    fn set_badge(&self, window: WindowHandle<'_>, state: LiveState) -> Result<(), ShellError>;
    /// Bounces the Dock icon once if RBS is not the active app. Main thread.
    fn request_attention(&self) -> Result<(), ShellError>;
    /// Whether the main window is hidden by Close (any thread; no OS call). Showing it
    /// again by any path calls this with false.
    fn set_hidden(&self, hidden: bool);
    /// Tells the system that user-initiated work runs until the process ends, so it is
    /// not throttled while hidden (ADR-0156 decision 3). Main thread.
    fn begin_quit_activity(&self) -> Result<(), ShellError>;

    // --- Power (ADR-0263) ---

    /// Keeps the system from sleeping while the user is idle, for as long as the
    /// returned value is held (macOS: App Nap stays off too); the display may still
    /// sleep. Dropping the value lets the system sleep again, and so does the end of
    /// the process. `reason` is the text the system shows (`pmset -g assertions`,
    /// `powercfg /requests`). Any thread; the value is dropped on the thread that
    /// holds it.
    fn keep_awake(&self, reason: &str) -> Result<Held, ShellError>;

    // --- The way back from the background and quitting ---

    /// Lets the Dock icon, a second launch and Cmd+Tab call `show` (macOS, ADR-0056
    /// decision 6). After the event loop exists, before the first show; main thread.
    /// `show` runs on the main thread and must only queue work. An error means there
    /// is no way back: closing the window must quit.
    fn route_show(&self, show: fn()) -> Result<(), ShellError>;
    /// Makes the system's quit (Cmd+Q, Dock > Quit, logout) call `quit` instead of
    /// ending the process (macOS, ADR-0055 decision 5). After the event loop exists,
    /// before it runs; main thread. `quit` runs inside the system's terminate and must
    /// only queue the app's quit path.
    fn route_quit(&self, quit: fn()) -> Result<(), ShellError>;
    /// Routes the tray icon (Windows): a left click calls `show`, the menu's items
    /// `show` and `quit`, on the UI thread; both must only queue work. Once at start.
    fn install_tray_handlers(&self, show: fn(), quit: fn()) -> Result<(), ShellError>;
    /// Adds the tray icon (Windows). An error says why it could not be added: closing
    /// the window must then quit.
    fn tray(
        &self,
        state: LiveState,
        status: &str,
        tooltip: &str,
    ) -> Result<Box<dyn TrayIcon>, ShellError>;

    // --- A second launch (ADR-0181) ---

    /// Asks the running RBS with process id `pid`, if it runs `exe`, to show its main
    /// window (macOS: the reopen Apple event). Before any toolkit; main thread. `true`
    /// when the request was handed to the system.
    fn reopen_running(&self, pid: u32, exe: &Path) -> Result<bool, ShellError>;
    /// Like [`reopen_running`](Self::reopen_running), but never falls back to opening a
    /// shared bundle URL (ADR-0230 decision 4, used when bringing an already-running
    /// second copy forward).
    fn reopen_other_copy(&self, pid: u32, exe: &Path) -> Result<bool, ShellError> {
        self.reopen_running(pid, exe)
    }
    /// Starts a second copy of RBS with `--second-copy` (ADR-0230 decision 4).
    fn launch_second_copy(&self) -> Result<(), ShellError>;
    /// Lets lines written to standard output and error reach the console RBS was
    /// started from, for the answer to `--help` and `--version` (platform-shell spec,
    /// "Command line"). Windows: a window app has no console of its own, so it attaches
    /// to its parent's; elsewhere standard output already goes there. Before any
    /// toolkit; main thread. `false` when standard output goes nowhere (Windows,
    /// started from Explorer); the default answers `true` and leaves it to the system.
    fn attach_parent_console(&self) -> bool {
        true
    }
    /// Signals the RBS that holds the settings folder `folder` (its key) to show its
    /// window (Windows). Any thread, before any toolkit. `true` when it was signalled.
    fn signal_running(&self, folder: &str) -> Result<bool, ShellError>;
    /// Waits for a second launch's signal for `folder` (Windows); `show` runs on a
    /// system wait-pool thread and must only queue work on the UI thread. The wait
    /// lasts while the returned value is held.
    fn show_event(&self, show: fn(), folder: &str) -> Result<Held, ShellError>;

    // --- Windows of this process ---

    /// Leaves the window out of screen capture, or puts it back. `Ok(false)` when the
    /// window is not ready yet (the caller tries again). Window's thread.
    fn exclude_from_capture(
        &self,
        window: WindowHandle<'_>,
        exclude: bool,
    ) -> Result<bool, ShellError>;
    /// Brings an open window in front of the others without moving it (restores it
    /// when minimized on Windows). Window's thread.
    fn bring_forward(&self, window: WindowHandle<'_>) -> Result<(), ShellError>;
    /// Drops the frame the system saved for the window, so the next placement is
    /// RBS's (macOS). Window's thread.
    fn forget_saved_frame(&self, window: WindowHandle<'_>) -> Result<(), ShellError>;
    /// Keeps the window drawn while a native context menu is built (Windows: ignores
    /// `WM_SETREDRAW FALSE` until the window is destroyed). Window's thread.
    fn keep_visible(&self, window: WindowHandle<'_>) -> Result<(), ShellError>;
    /// The size in physical pixels of the area windows may use on the window's
    /// display, without the menu bar, Dock or taskbar. Window's thread.
    fn screen_work_area(&self, window: WindowHandle<'_>) -> Result<[u32; 2], ShellError>;

    // --- The system's state ---

    /// The system cursor in screen pixels; `None` if the system cannot say or has no
    /// such read here.
    fn cursor_pos(&self) -> Option<(i32, i32)>;
    /// Whether the primary mouse button is up now; `None` where there is no such read.
    fn primary_button_up(&self) -> Option<bool>;
    /// The theme slot the system's app setting asks for: 0 dark, 1 light or high
    /// contrast. `None` where RBS reads the toolkit's scheme instead.
    fn os_scheme_slot(&self) -> Option<i32>;
    /// Calls `on_change` when the system's app theme or high contrast changes, on the
    /// UI thread (Windows: from the main window's procedure). Once per process.
    fn watch_os_scheme(&self, on_change: Box<dyn Fn() + Send>) -> Result<(), ShellError>;
    /// Asks the system to draw its own menus dark or light (Windows).
    fn native_menu(&self, dark: bool) -> Result<(), ShellError>;
    /// The user's Videos folder as the system knows it; `None` if it cannot say.
    fn videos_folder(&self) -> Option<PathBuf>;

    // --- The toolbar row as the title bar ---

    /// Whether the window's view is in a system window yet (macOS; elsewhere true).
    fn in_window(&self, window: WindowHandle<'_>) -> bool;
    /// Turns the window's title bar into RBS's row (macOS, ADR-0180 decision 2) and
    /// observes it; `on_full_screen` hears full screen change on the main thread. After
    /// every show. The system title band's height in points, which the row covers.
    fn attach_title_bar(
        &self,
        window: WindowHandle<'_>,
        on_full_screen: fn(bool),
    ) -> Result<f64, ShellError>;
    /// Hides the system's window buttons again (macOS, after a resize).
    fn hide_buttons_again(&self, window: WindowHandle<'_>) -> Result<(), ShellError>;
    /// The system title band's height in points (macOS; 0 elsewhere or while the view
    /// is in no window).
    fn title_band_height(&self, window: WindowHandle<'_>) -> f64;
    /// Runs a window button as the system's own buttons do.
    fn press(&self, window: WindowHandle<'_>, button: Button) -> Result<(), ShellError>;
    /// Puts the window into the system's full screen or out of it (macOS: its own
    /// Space). Windows uses the toolkit's borderless full screen instead.
    fn toggle_full_screen(&self, window: WindowHandle<'_>) -> Result<(), ShellError>;
    /// Turns off the system's own "Enter Full Screen" menu item (macOS, ADR-0180
    /// decision 5). Before the event loop starts.
    fn hide_system_full_screen_item(&self) -> Result<(), ShellError>;
    /// Whether the window is zoomed (macOS) or maximized (Windows) now.
    fn zoomed(&self, window: WindowHandle<'_>) -> bool;
    /// Whether the window is in the system's full screen now (macOS).
    fn full_screen(&self, window: WindowHandle<'_>) -> bool;
    /// Whether the press being handled now is the second of a double-click (macOS).
    fn is_double_click(&self) -> bool;
    /// The system's "double-click a title bar" setting (macOS): the action value and
    /// the older minimize flag, for [`caption::double_click`].
    fn double_click_setting(&self) -> (Option<String>, Option<bool>);
    /// Removes the caption of the main window and answers its hit test from the
    /// regions (Windows, ADR-0071). `sink` hears the maximize button and state, and
    /// `popup_open` says whether a popup is open; both run on the UI thread. Again for
    /// the same window does nothing; a new window moves the subclass to it.
    fn install_caption(
        &self,
        window: WindowHandle<'_>,
        sink: Rc<dyn Fn(CaptionEvent)>,
        popup_open: Rc<dyn Fn() -> bool>,
    ) -> Result<(), ShellError>;
    /// Whether the caption is removed from this window (Windows).
    fn caption_on(&self, window: WindowHandle<'_>) -> bool;
    /// Whether the caption is removed from any window (Windows).
    fn caption_installed(&self) -> bool;
    /// The row's regions the hit test answers from (Windows; UI thread).
    fn set_caption_regions(&self, regions: Regions);
    /// Whether the main window is borderless full screen, so the caption subclass
    /// leaves frame and hit test to the system (Windows). Before changing it.
    fn set_caption_full_screen(&self, on: bool);
}
