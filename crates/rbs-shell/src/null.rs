//! The shell of a system without an adapter (Linux today): every action answers
//! [`ShellError::NotYet`] and every read the value that means "the system cannot say",
//! so the app keeps its own fallbacks. It makes no OS call.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::caption::Regions;
use crate::tray::LiveState;
use crate::{Button, CaptionEvent, Held, PlatformShell, ShellError, TrayIcon, WindowHandle};

/// The shell that does nothing (see the module).
#[derive(Clone, Copy, Debug, Default)]
pub struct NullShell;

impl PlatformShell for NullShell {
    fn set_app_name(&self, _name: &str) -> Result<(), ShellError> {
        Err(ShellError::NotYet)
    }
    fn set_icon(&self, _png: &'static [u8]) -> Result<(), ShellError> {
        Err(ShellError::NotYet)
    }
    fn set_badge(&self, _window: WindowHandle<'_>, _state: LiveState) -> Result<(), ShellError> {
        Err(ShellError::NotYet)
    }
    fn request_attention(&self) -> Result<(), ShellError> {
        Err(ShellError::NotYet)
    }
    fn set_hidden(&self, _hidden: bool) {}
    fn begin_quit_activity(&self) -> Result<(), ShellError> {
        Err(ShellError::NotYet)
    }
    fn keep_awake(&self, _reason: &str) -> Result<Held, ShellError> {
        Err(ShellError::NotYet)
    }
    fn route_show(&self, _show: fn()) -> Result<(), ShellError> {
        Err(ShellError::NotYet)
    }
    fn route_quit(&self, _quit: fn()) -> Result<(), ShellError> {
        Err(ShellError::NotYet)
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
    fn reopen_running(&self, _pid: u32, _exe: &Path) -> Result<bool, ShellError> {
        Err(ShellError::NotYet)
    }
    fn launch_second_copy(&self) -> Result<(), ShellError> {
        Err(ShellError::NotYet)
    }
    fn signal_running(&self, _folder: &str) -> Result<bool, ShellError> {
        Err(ShellError::NotYet)
    }
    fn show_event(&self, _show: fn(), _folder: &str) -> Result<Held, ShellError> {
        Err(ShellError::NotYet)
    }
    fn exclude_from_capture(
        &self,
        _window: WindowHandle<'_>,
        _exclude: bool,
    ) -> Result<bool, ShellError> {
        Err(ShellError::NotYet)
    }
    fn bring_forward(&self, _window: WindowHandle<'_>) -> Result<(), ShellError> {
        Err(ShellError::NotYet)
    }
    fn forget_saved_frame(&self, _window: WindowHandle<'_>) -> Result<(), ShellError> {
        Err(ShellError::NotYet)
    }
    fn keep_visible(&self, _window: WindowHandle<'_>) -> Result<(), ShellError> {
        Err(ShellError::NotYet)
    }
    fn screen_work_area(&self, _window: WindowHandle<'_>) -> Result<[u32; 2], ShellError> {
        Err(ShellError::NotYet)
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
    fn press(&self, _window: WindowHandle<'_>, _button: Button) -> Result<(), ShellError> {
        Err(ShellError::NotYet)
    }
    fn toggle_full_screen(&self, _window: WindowHandle<'_>) -> Result<(), ShellError> {
        Err(ShellError::NotYet)
    }
    fn hide_system_full_screen_item(&self) -> Result<(), ShellError> {
        Err(ShellError::NotYet)
    }
    fn zoomed(&self, _window: WindowHandle<'_>) -> bool {
        false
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

#[cfg(test)]
mod tests {
    use super::*;

    // The window methods (`set_badge` too) need a live `WindowHandle`, which only a toolkit or `unsafe`
    // code can make; this crate forbids `unsafe`, so they are covered in `rbs-app`.
    #[test]
    fn every_action_is_not_yet_and_every_read_cannot_say() {
        let s: &dyn PlatformShell = &NullShell;
        let not_yet = Err(ShellError::NotYet);
        assert_eq!(s.set_app_name("RBS"), not_yet);
        assert_eq!(s.set_icon(&[]), not_yet);
        assert_eq!(s.request_attention(), not_yet);
        s.set_hidden(true);
        assert_eq!(s.begin_quit_activity(), not_yet);
        assert!(matches!(s.keep_awake("RBS"), Err(ShellError::NotYet)));
        assert_eq!(s.route_show(|| {}), not_yet);
        assert_eq!(s.route_quit(|| {}), not_yet);
        assert_eq!(s.install_tray_handlers(|| {}, || {}), not_yet);
        assert!(matches!(
            s.tray(LiveState::default(), "", ""),
            Err(ShellError::NotYet)
        ));
        assert_eq!(
            s.reopen_running(1, Path::new("rbs")),
            Err(ShellError::NotYet)
        );
        assert_eq!(s.signal_running("key"), Err(ShellError::NotYet));
        assert!(matches!(
            s.show_event(|| {}, "key"),
            Err(ShellError::NotYet)
        ));
        assert_eq!(s.cursor_pos(), None);
        assert_eq!(s.primary_button_up(), None);
        assert_eq!(s.os_scheme_slot(), None);
        assert_eq!(s.watch_os_scheme(Box::new(|| {})), not_yet);
        assert_eq!(s.native_menu(true), not_yet);
        assert_eq!(s.videos_folder(), None);
        assert_eq!(s.hide_system_full_screen_item(), not_yet);
        assert!(!s.is_double_click());
        assert_eq!(s.double_click_setting(), (None, None));
        assert!(!s.caption_installed());
        s.set_caption_regions(Regions::default());
        s.set_caption_full_screen(true);
    }

    #[test]
    fn errors_say_what_happened() {
        assert!(ShellError::WrongThread.to_string().contains("thread"));
        assert_eq!(ShellError::Os("refused".into()).to_string(), "refused");
    }
}
