//! [`WinShell`]: the port's methods on the modules of this crate, each window method
//! behind the thread proof of [`owned`].

use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use raw_window_handle::RawWindowHandle;
use rbs_shell::caption::Regions;
use rbs_shell::tray::LiveState;
use rbs_shell::{Button, CaptionEvent, Held, PlatformShell, ShellError, TrayIcon, WindowHandle};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

use crate::{awake, badge, caption, redraw, show_event, system, tray};

/// The Windows shell. Building it makes no system call (P13). Not `Send`: each thread
/// that asks gets its own, and window methods still check the window's thread.
#[derive(Debug, Default)]
pub struct WinShell {
    _not_send: PhantomData<*const ()>,
}

impl WinShell {
    /// The shell; no system call.
    pub fn new() -> Self {
        Self::default()
    }
}

/// The hwnd of `window` if it is a Win32 window owned by the calling thread.
fn owned(window: WindowHandle<'_>) -> Result<HWND, ShellError> {
    let RawWindowHandle::Win32(win32) = window.as_raw() else {
        return Err(ShellError::Os("not a Win32 window".into()));
    };
    let hwnd = win32.hwnd.get() as HWND;
    // SAFETY: plain queries; a handle that is not a window answers thread 0, which never
    // equals the calling thread's id. No pointer is written (the process id is not
    // asked).
    let (owner, me) = unsafe {
        (
            GetWindowThreadProcessId(hwnd, std::ptr::null_mut()),
            GetCurrentThreadId(),
        )
    };
    if owner == me {
        Ok(hwnd)
    } else {
        Err(ShellError::WrongThread)
    }
}

impl PlatformShell for WinShell {
    fn set_app_name(&self, _name: &str) -> Result<(), ShellError> {
        Err(ShellError::NotYet)
    }
    fn set_icon(&self, _png: &'static [u8]) -> Result<(), ShellError> {
        Err(ShellError::NotYet)
    }
    fn set_badge(&self, window: WindowHandle<'_>, state: LiveState) -> Result<(), ShellError> {
        badge::set(owned(window)?, state).map_err(ShellError::Os)
    }
    fn request_attention(&self) -> Result<(), ShellError> {
        Err(ShellError::NotYet)
    }
    fn set_hidden(&self, _hidden: bool) {}
    fn begin_quit_activity(&self) -> Result<(), ShellError> {
        Err(ShellError::NotYet)
    }
    fn keep_awake(&self, reason: &str) -> Result<Held, ShellError> {
        // A power request is a handle: any thread may make and drop it.
        awake::create(reason)
            .map(|r| Box::new(r) as Held)
            .map_err(ShellError::Os)
    }
    fn route_show(&self, _show: fn()) -> Result<(), ShellError> {
        Err(ShellError::NotYet)
    }
    fn route_quit(&self, _quit: fn()) -> Result<(), ShellError> {
        Err(ShellError::NotYet)
    }
    fn install_tray_handlers(&self, show: fn(), quit: fn()) -> Result<(), ShellError> {
        tray::install_handlers(show, quit);
        Ok(())
    }
    fn tray(
        &self,
        state: LiveState,
        status: &str,
        tooltip: &str,
    ) -> Result<Box<dyn TrayIcon>, ShellError> {
        tray::Tray::new(state, status, tooltip)
            .map(|t| Box::new(t) as Box<dyn TrayIcon>)
            .map_err(ShellError::Os)
    }
    fn reopen_running(&self, _pid: u32, _exe: &Path) -> Result<bool, ShellError> {
        Err(ShellError::NotYet)
    }
    fn launch_second_copy(&self) -> Result<(), ShellError> {
        let exe = std::env::current_exe()
            .map_err(|e| ShellError::Os(format!("cannot find RBS executable: {e}")))?;
        std::process::Command::new(exe)
            .arg("--second-copy")
            .spawn()
            .map_err(|e| ShellError::Os(format!("could not launch second copy: {e}")))?;
        Ok(())
    }
    fn attach_parent_console(&self) -> bool {
        use windows_sys::Win32::System::Console::{
            ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE,
        };
        // SAFETY: FFI calls with constant arguments; they take no pointers and no
        // ownership and are sound from any thread. AttachConsole fails harmlessly when
        // the parent has no console or this process already has one; it never replaces
        // an inherited (redirected) standard handle.
        unsafe {
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
            !GetStdHandle(STD_OUTPUT_HANDLE).is_null()
        }
    }
    fn signal_running(&self, folder: &str) -> Result<bool, ShellError> {
        Ok(show_event::signal_running(folder))
    }
    fn show_event(&self, show: fn(), folder: &str) -> Result<Held, ShellError> {
        show_event::ShowEvent::create(show, folder)
            .map(|e| Box::new(e) as Held)
            .ok_or_else(|| ShellError::Os("the show event could not be set up".into()))
    }
    fn exclude_from_capture(
        &self,
        window: WindowHandle<'_>,
        exclude: bool,
    ) -> Result<bool, ShellError> {
        Ok(system::exclude_from_capture(owned(window)?, exclude))
    }
    fn bring_forward(&self, window: WindowHandle<'_>) -> Result<(), ShellError> {
        system::bring_forward(owned(window)?);
        Ok(())
    }
    fn forget_saved_frame(&self, _window: WindowHandle<'_>) -> Result<(), ShellError> {
        Err(ShellError::NotYet)
    }
    fn keep_visible(&self, window: WindowHandle<'_>) -> Result<(), ShellError> {
        if redraw::keep_visible(owned(window)?) {
            Ok(())
        } else {
            Err(ShellError::Os("the redraw subclass was refused".into()))
        }
    }
    fn screen_work_area(&self, window: WindowHandle<'_>) -> Result<[u32; 2], ShellError> {
        system::work_area(owned(window)?)
            .ok_or_else(|| ShellError::Os("no monitor information".into()))
    }
    fn cursor_pos(&self) -> Option<(i32, i32)> {
        system::cursor_pos()
    }
    fn primary_button_up(&self) -> Option<bool> {
        Some(system::primary_button_up())
    }
    fn os_scheme_slot(&self) -> Option<i32> {
        Some(system::os_scheme_slot())
    }
    fn watch_os_scheme(&self, on_change: Box<dyn Fn() + Send>) -> Result<(), ShellError> {
        system::watch_os_scheme(on_change);
        Ok(())
    }
    fn native_menu(&self, dark: bool) -> Result<(), ShellError> {
        system::native_menu(dark);
        Ok(())
    }
    fn videos_folder(&self) -> Option<PathBuf> {
        system::videos_folder()
    }
    fn in_window(&self, _window: WindowHandle<'_>) -> bool {
        true
    }
    fn attach_title_bar(
        &self,
        _window: WindowHandle<'_>,
        _on_full_screen: fn(bool),
    ) -> Result<f64, ShellError> {
        Err(ShellError::NotYet)
    }
    fn hide_buttons_again(&self, _window: WindowHandle<'_>) -> Result<(), ShellError> {
        Err(ShellError::NotYet)
    }
    fn title_band_height(&self, _window: WindowHandle<'_>) -> f64 {
        0.0
    }
    fn press(&self, window: WindowHandle<'_>, button: Button) -> Result<(), ShellError> {
        caption::press(owned(window)?, button);
        Ok(())
    }
    fn toggle_full_screen(&self, _window: WindowHandle<'_>) -> Result<(), ShellError> {
        Err(ShellError::NotYet)
    }
    fn hide_system_full_screen_item(&self) -> Result<(), ShellError> {
        Err(ShellError::NotYet)
    }
    fn zoomed(&self, window: WindowHandle<'_>) -> bool {
        owned(window).is_ok_and(caption::zoomed)
    }
    fn full_screen(&self, _window: WindowHandle<'_>) -> bool {
        false
    }
    fn is_double_click(&self) -> bool {
        false
    }
    fn double_click_setting(&self) -> (Option<String>, Option<bool>) {
        (None, None)
    }
    fn install_caption(
        &self,
        window: WindowHandle<'_>,
        sink: Rc<dyn Fn(CaptionEvent)>,
        popup_open: Rc<dyn Fn() -> bool>,
    ) -> Result<(), ShellError> {
        if caption::install(owned(window)?, sink, popup_open) {
            Ok(())
        } else {
            Err(ShellError::Os(std::io::Error::last_os_error().to_string()))
        }
    }
    fn caption_on(&self, window: WindowHandle<'_>) -> bool {
        owned(window).is_ok_and(|h| caption::window() == Some(h))
    }
    fn caption_installed(&self) -> bool {
        caption::window().is_some()
    }
    fn set_caption_regions(&self, regions: Regions) {
        caption::set_regions(regions);
    }
    fn set_caption_full_screen(&self, on: bool) {
        caption::set_full_screen(on);
    }
}
