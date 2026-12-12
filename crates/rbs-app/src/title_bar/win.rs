//! The Windows window frame (ADR-0071): the caption removed by the shell adapter's
//! window subclass (`PlatformShell::install_caption`, ADR-0222); the OS answers drags
//! and double-clicks in the row's flexible space through its hit test.

use crate::entry;
use crate::ui::{MainWindow, Shell};
use rbs_app::caption::Regions;
use slint::ComponentHandle;

use super::{Button, WindowFrame};

/// The Windows frame.
pub struct Frame;

impl WindowFrame for Frame {
    fn attach_after_show(&self, main: &MainWindow) {
        attach_after_show(main);
    }

    fn press(&self, main: &MainWindow, button: Button) {
        use raw_window_handle::HasWindowHandle;
        use rbs_app::shell::Button as B;
        let shell = rbs_app::shell::current();
        if !shell.caption_installed() {
            return super::toolkit_press(main, button);
        }
        let binding = main.window().window_handle();
        let Ok(handle) = binding.window_handle() else {
            return;
        };
        let _ = shell.press(
            handle,
            match button {
                Button::Minimize => B::Minimize,
                Button::Maximize => B::Maximize,
                Button::Close => B::Close,
            },
        );
    }

    fn set_regions(&self, r: Regions) {
        rbs_app::shell::current().set_caption_regions(r);
    }

    /// Borderless full screen on the window's display; the subclass steps aside first
    /// (ADR-0180 decision 5).
    fn toggle_full_screen(&self, main: &MainWindow) {
        let on = !super::is_full_screen();
        rbs_app::shell::current().set_caption_full_screen(on);
        main.window().set_fullscreen(on);
        super::note_full_screen(main, on);
    }
}

/// After the main window is shown: once its Win32 window exists (and again whenever
/// it is a new one), removes the caption. Not from a rendering notifier: Slint's
/// Direct3D surface, which Windows falls back to, never calls one. The window is made
/// once the event loop runs, so this looks again a few times, briefly.
fn attach_after_show(main: &MainWindow) {
    schedule(main.as_weak(), 0);
}

/// About two seconds of looking (40 x 50 ms); after that the OS title bar stays.
const TRIES: u32 = 40;

fn schedule(weak: slint::Weak<MainWindow>, tries: u32) {
    let after = std::time::Duration::from_millis(if tries == 0 { 0 } else { 50 });
    entry::single_shot(after, move || {
        let Some(main) = weak.upgrade() else {
            return;
        };
        use raw_window_handle::HasWindowHandle;
        let binding = main.window().window_handle();
        match binding.window_handle() {
            Ok(handle) => {
                if !rbs_app::shell::current().caption_on(handle) {
                    install(&main, handle);
                }
            }
            Err(_) if tries < TRIES => schedule(weak, tries + 1),
            Err(_) => rbs_core::warn!(
                rbs_core::log::Area::Ui,
                "title bar: the main window has no Win32 handle"
            ),
        }
    });
}

fn install(main: &MainWindow, handle: raw_window_handle::WindowHandle<'_>) {
    use std::cell::RefCell;
    use std::rc::Rc;

    use rbs_app::shell::CaptionEvent as Event;

    thread_local! {
        // The open popups, refilled for each hit test without allocating again.
        static POPUPS: RefCell<Vec<rbs_ui::layout::Rect>> = const { RefCell::new(Vec::new()) };
    }
    let weak = main.as_weak();
    let sink = Rc::new(move |e: Event| {
        if let Some(main) = weak.upgrade() {
            let g = main.global::<Shell>();
            match e {
                Event::MaxHover(on) => g.set_caption_max_hover(on),
                Event::MaxPressed(on) => g.set_caption_max_pressed(on),
                Event::Maximized(on) => g.set_window_maximized(on),
            }
        }
    });
    let weak = main.as_weak();
    let popup_open = Rc::new(move || {
        let Some(main) = weak.upgrade() else {
            return false;
        };
        POPUPS.with(|p| {
            let Ok(mut p) = p.try_borrow_mut() else {
                return true;
            };
            p.clear();
            rbs_app::popups::open_in(main.window(), &mut p);
            !p.is_empty()
        })
    });
    let shell = rbs_app::shell::current();
    match shell.install_caption(handle, sink, popup_open) {
        Ok(()) => {
            let g = main.global::<Shell>();
            g.set_window_maximized(shell.zoomed(handle));
            g.set_custom_caption(true);
        }
        Err(e) => rbs_core::warn!(
            rbs_core::log::Area::Ui,
            "title bar: cannot remove the caption: {e}"
        ),
    }
}
