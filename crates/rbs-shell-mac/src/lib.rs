//! The macOS platform shell adapter (ADR-0222): `MacShell` implements
//! `rbs_shell::PlatformShell` through AppKit and Foundation. It holds what
//! `rbs-app/src/native` held: the quit route (ADR-0055), the way back from the
//! background and the Dock (ADR-0056), the second launch's reopen (ADR-0181), the
//! toolbar row as the title bar (ADR-0180), capture exclusion, the screen's work
//! area and keeping the Mac awake while an output runs (ADR-0263). Marked low-level crate (P11): every `unsafe` block states its invariant, and
//! every method that touches AppKit proves it runs on the main thread first
//! (`MainThreadMarker`).
//!
//! Empty on other systems, so the workspace builds everywhere.

#[cfg(target_os = "macos")]
mod awake;
#[cfg(target_os = "macos")]
mod background;
#[cfg(target_os = "macos")]
mod capture;
#[cfg(target_os = "macos")]
mod instance;
#[cfg(target_os = "macos")]
mod quit;
#[cfg(target_os = "macos")]
mod screen;
#[cfg(target_os = "macos")]
mod shell;
#[cfg(target_os = "macos")]
mod titlebar;

#[cfg(target_os = "macos")]
pub use shell::MacShell;
