//! The platform shell of this system (ADR-0222): the adapter `rbs-app` picks, so that
//! no other file names an operating system's shell API. `MacShell` on macOS,
//! `WinShell` on Windows, `NullShell` elsewhere. A shell value is `!Send` and costs
//! nothing to build (P13), so each thread that asks gets its own; its window methods
//! still prove the thread themselves.

use std::rc::Rc;

pub use rbs_shell::{Button, CaptionEvent, Held, PlatformShell, ShellError, TrayIcon};

thread_local! {
    static CURRENT: Rc<dyn PlatformShell> = make();
}

/// This thread's shell.
pub fn current() -> Rc<dyn PlatformShell> {
    CURRENT.with(Rc::clone)
}

fn make() -> Rc<dyn PlatformShell> {
    #[cfg(windows)]
    {
        Rc::new(rbs_shell_win::WinShell::new())
    }
    #[cfg(target_os = "macos")]
    {
        Rc::new(rbs_shell_mac::MacShell::new())
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Rc::new(rbs_shell::NullShell)
    }
}
