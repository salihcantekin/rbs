//! The Windows platform shell adapter (ADR-0222): `WinShell` implements
//! `rbs_shell::PlatformShell` through Win32. It holds what `rbs-app/src/win` held:
//! keeping RBS running without a window (ADR-0056: the tray icon and the named event a
//! second launch signals, ADR-0181), the toolbar row as the title bar (ADR-0071), windows
//! that stay drawn while a native context menu is built, capture exclusion, the
//! system reads and keeping the PC awake while an output runs (ADR-0263). Marked
//! low-level crate (P11): every `unsafe` block states its invariant, and every window
//! method proves its thread first (`GetWindowThreadProcessId`).
//!
//! Empty on other systems, so the workspace builds everywhere.

#[cfg(windows)]
mod awake;
#[cfg(windows)]
mod badge;
#[cfg(windows)]
mod caption;
#[cfg(windows)]
mod redraw;
#[cfg(windows)]
mod shell;
#[cfg(windows)]
mod show_event;
#[cfg(windows)]
mod system;
#[cfg(windows)]
mod tray;

#[cfg(windows)]
pub use shell::WinShell;
