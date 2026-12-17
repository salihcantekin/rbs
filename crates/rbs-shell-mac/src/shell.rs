//! [`MacShell`]: the port's methods on the modules of this crate, each AppKit call
//! behind the main-thread proof of [`main`] or [`view`].

use std::ffi::{CString, c_void};
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::rc::Rc;

use objc2::MainThreadMarker;
use raw_window_handle::RawWindowHandle;
use rbs_shell::caption::Regions;
use rbs_shell::tray::LiveState;
use rbs_shell::{Button, CaptionEvent, Held, PlatformShell, ShellError, TrayIcon, WindowHandle};

use crate::{awake, background, capture, instance, quit, screen, titlebar};

/// The macOS shell. Building it makes no system call (P13). Not `Send`: AppKit is
/// used from the main thread only, and every method that touches it checks.
#[derive(Debug, Default)]
pub struct MacShell {
    _not_send: PhantomData<*const ()>,
}

impl MacShell {
    /// The shell; no system call.
    pub fn new() -> Self {
        Self::default()
    }
}

/// Ok on the main thread, the only thread AppKit may be used from.
fn main() -> Result<(), ShellError> {
    MainThreadMarker::new()
        .map(|_| ())
        .ok_or(ShellError::WrongThread)
}

/// The `NSView` of `window` if it is an AppKit window and this is the main thread.
fn view(window: WindowHandle<'_>) -> Result<NonNull<c_void>, ShellError> {
    main()?;
    match window.as_raw() {
        RawWindowHandle::AppKit(v) => Ok(v.ns_view),
        _ => Err(ShellError::Os("not an AppKit window".into())),
    }
}

/// `text` as a C string; an inner NUL is an error, not a cut text.
fn c_string(text: &str) -> Result<CString, ShellError> {
    CString::new(text).map_err(|_| ShellError::Os("text holds a NUL character".into()))
}

/// `Ok` for a true answer, `Os(why)` for a false one.
fn done(ok: bool, why: &str) -> Result<(), ShellError> {
    if ok {
        Ok(())
    } else {
        Err(ShellError::Os(why.into()))
    }
}

impl PlatformShell for MacShell {
    fn set_app_name(&self, name: &str) -> Result<(), ShellError> {
        main()?;
        background::set_app_name(&c_string(name)?);
        Ok(())
    }
    fn set_icon(&self, png: &'static [u8]) -> Result<(), ShellError> {
        main()?;
        done(background::set_icon(png), "the Dock icon could not be made")
    }
    fn set_badge(&self, _window: WindowHandle<'_>, state: LiveState) -> Result<(), ShellError> {
        main()?;
        use rbs_shell::tray::{Badge, BadgeLook, badge};
        let kind = badge(state);
        // The Dock's own badge is always red: the pause sign is drawn on the icon.
        let pause = (kind == Some(Badge::Paused))
            .then_some((BadgeLook::PAUSED.fill, BadgeLook::PAUSED.ink));
        let paused_ok = background::set_paused(pause);
        let text = match kind {
            Some(Badge::Text(t)) => Some(c_string(t)?),
            _ => None,
        };
        background::set_badge(text.as_deref());
        if paused_ok {
            Ok(())
        } else {
            Err(ShellError::Os(
                "the pause sign could not be drawn on the Dock icon".into(),
            ))
        }
    }
    fn request_attention(&self) -> Result<(), ShellError> {
        main()?;
        background::request_attention();
        Ok(())
    }
    fn set_hidden(&self, hidden: bool) {
        // Two atomics, read by the delegate methods; no AppKit call.
        background::set_hidden(hidden);
    }
    fn begin_quit_activity(&self) -> Result<(), ShellError> {
        main()?;
        background::begin_quit_activity();
        Ok(())
    }
    fn keep_awake(&self, reason: &str) -> Result<Held, ShellError> {
        // NSProcessInfo may be used from any thread; no AppKit object is touched.
        awake::begin(&c_string(reason)?)
            .map(|a| Box::new(a) as Held)
            .ok_or_else(|| ShellError::Os("macOS gave no activity to keep awake".into()))
    }
    fn route_show(&self, show: fn()) -> Result<(), ShellError> {
        main()?;
        done(
            background::route_show(show),
            "the way back from the background could not be set up",
        )
    }
    fn route_quit(&self, quit: fn()) -> Result<(), ShellError> {
        main()?;
        done(quit::route_quit(quit), "the quit route could not be set up")
    }
    fn install_tray_handlers(&self, _show: fn(), _quit: fn()) -> Result<(), ShellError> {
        Err(ShellError::NotYet)
    }
    fn tray(
        &self,
        _state: LiveState,
        _status: &str,
        _tooltip: &str,
    ) -> Result<Box<dyn TrayIcon>, ShellError> {
        Err(ShellError::NotYet)
    }
    fn reopen_running(&self, pid: u32, exe: &Path) -> Result<bool, ShellError> {
        // NSRunningApplication and Apple events may be used from any thread; the call
        // drains its own autorelease pool.
        Ok(instance::reopen_running(pid, exe, true))
    }
    fn reopen_other_copy(&self, pid: u32, exe: &Path) -> Result<bool, ShellError> {
        Ok(instance::reopen_running(pid, exe, false))
    }
    fn launch_second_copy(&self) -> Result<(), ShellError> {
        instance::launch_second_copy().map_err(ShellError::Os)
    }
    fn signal_running(&self, _folder: &str) -> Result<bool, ShellError> {
        Err(ShellError::NotYet)
    }
    fn show_event(&self, _show: fn(), _folder: &str) -> Result<Held, ShellError> {
        Err(ShellError::NotYet)
    }
    fn exclude_from_capture(
        &self,
        window: WindowHandle<'_>,
        exclude: bool,
    ) -> Result<bool, ShellError> {
        Ok(capture::exclude_from_capture(view(window)?, exclude))
    }
    fn bring_forward(&self, window: WindowHandle<'_>) -> Result<(), ShellError> {
        capture::bring_forward(view(window)?);
        Ok(())
    }
    fn forget_saved_frame(&self, window: WindowHandle<'_>) -> Result<(), ShellError> {
        capture::forget_saved_frame(view(window)?);
        Ok(())
    }
    fn keep_visible(&self, _window: WindowHandle<'_>) -> Result<(), ShellError> {
        Err(ShellError::NotYet)
    }
    fn screen_work_area(&self, window: WindowHandle<'_>) -> Result<[u32; 2], ShellError> {
        screen::work_area(view(window)?)
            .ok_or_else(|| ShellError::Os("the window is on no screen".into()))
    }
    fn cursor_pos(&self) -> Option<(i32, i32)> {
        None
    }
    fn primary_button_up(&self) -> Option<bool> {
        None
    }
    fn os_scheme_slot(&self) -> Option<i32> {
        None
    }
    fn watch_os_scheme(&self, _on_change: Box<dyn Fn() + Send>) -> Result<(), ShellError> {
        Err(ShellError::NotYet)
    }
    fn native_menu(&self, _dark: bool) -> Result<(), ShellError> {
        Err(ShellError::NotYet)
    }
    fn videos_folder(&self) -> Option<PathBuf> {
        None
    }
    fn in_window(&self, window: WindowHandle<'_>) -> bool {
        view(window).is_ok_and(titlebar::in_window)
    }
    fn attach_title_bar(
        &self,
        window: WindowHandle<'_>,
        on_full_screen: fn(bool),
    ) -> Result<f64, ShellError> {
        titlebar::attach(view(window)?, on_full_screen).map_err(|why| ShellError::Os(why.into()))
    }
    fn hide_buttons_again(&self, window: WindowHandle<'_>) -> Result<(), ShellError> {
        titlebar::hide_buttons_again(view(window)?);
        Ok(())
    }
    fn title_band_height(&self, window: WindowHandle<'_>) -> f64 {
        view(window).map_or(0.0, titlebar::band_height)
    }
    fn press(&self, window: WindowHandle<'_>, button: Button) -> Result<(), ShellError> {
        let button = match button {
            Button::Minimize => titlebar::Button::Minimize,
            Button::Maximize => titlebar::Button::Zoom,
            Button::Close => titlebar::Button::Close,
        };
        titlebar::press(view(window)?, button);
        Ok(())
    }
    fn toggle_full_screen(&self, window: WindowHandle<'_>) -> Result<(), ShellError> {
        titlebar::toggle_full_screen(view(window)?);
        Ok(())
    }
    fn hide_system_full_screen_item(&self) -> Result<(), ShellError> {
        main()?;
        titlebar::hide_system_full_screen_item();
        Ok(())
    }
    fn zoomed(&self, window: WindowHandle<'_>) -> bool {
        view(window).is_ok_and(titlebar::zoomed)
    }
    fn full_screen(&self, window: WindowHandle<'_>) -> bool {
        view(window).is_ok_and(titlebar::full_screen)
    }
    fn is_double_click(&self) -> bool {
        main().is_ok() && titlebar::is_double_click()
    }
    fn double_click_setting(&self) -> (Option<String>, Option<bool>) {
        // NSUserDefaults may be read from any thread.
        titlebar::double_click_setting()
    }
    fn install_caption(
        &self,
        _window: WindowHandle<'_>,
        _sink: Rc<dyn Fn(CaptionEvent)>,
        _popup_open: Rc<dyn Fn() -> bool>,
    ) -> Result<(), ShellError> {
        Err(ShellError::NotYet)
    }
    fn caption_on(&self, _window: WindowHandle<'_>) -> bool {
        false
    }
    fn caption_installed(&self) -> bool {
        false
    }
    fn set_caption_regions(&self, _regions: Regions) {}
    fn set_caption_full_screen(&self, _on: bool) {}
}
