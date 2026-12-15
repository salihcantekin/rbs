//! Which pictures the main window shows, told to the control thread (ADR-0223,
//! perf audit U-09 and R-04).
//!
//! The main window shows its pictures while it is not hidden (Keep RBS running,
//! ADR-0056), not minimised and not fully covered by other windows, and a Program or
//! Preview panel is open in it. Covered comes from the window's own events: winit's
//! `Occluded` (macOS: minimise, another Space, fully covered, screen lock; X11) and,
//! on Windows, where winit has no `Occluded`, a minimise read from a resize to an empty
//! size. While covered, a Mixer in the main window counts as not shown, so its meters
//! stop (U-09). The host lets the pictures rest a grace after the window stops showing
//! them and wakes them at once when it shows again; a picture that rests loses its
//! endpoint, and the new one connects when it comes.

use std::cell::Cell;

use rbs_app::studio_host::Command;
use slint::winit_030::EventResult;
use slint::winit_030::winit::event::WindowEvent;

use crate::App;

thread_local! {
    /// The main window is minimised or fully covered.
    static COVERED: Cell<bool> = const { Cell::new(false) };
}

/// The main window is minimised or fully covered (not hidden: that is `App::hidden`).
pub(crate) fn covered() -> bool {
    COVERED.with(Cell::get)
}

/// What the control thread was last told ([`Command::SetPictures`]). The host starts
/// with the main pictures wanted and no vertical picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Sent {
    main: bool,
    vertical: bool,
    grid: bool,
}

impl Default for Sent {
    fn default() -> Self {
        Self {
            main: true,
            vertical: false,
            grid: false,
        }
    }
}

/// Tells the control thread which pictures the window shows, when that changed; `grid`:
/// a shown Scenes panel is in Grid view (ADR-0251 decision 6). A floating window's
/// cover is not tracked yet: a Grid there counts while the app is not hidden.
pub(crate) fn send(app: &mut App, main: bool, vertical: bool, grid: bool) {
    let now = Sent {
        main,
        vertical,
        grid,
    };
    #[cfg(any(target_os = "macos", windows))]
    crate::preview::set_resting(!main);
    if now != app.vertical_picture_sent {
        app.studio.send(Command::SetPictures {
            main,
            vertical,
            grid,
        });
        app.vertical_picture_sent = now;
    }
}

/// The main picture's endpoint changed: connect to the new one (a hidden window
/// connects when it shows again, ADR-0056 decision 5), or close the picture while it
/// rests, so neither a frame thread nor a later show waits on the old one.
pub(crate) fn replace(
    ctx: &crate::Ctx,
    app: &mut App,
    endpoint: Option<rbs_gpu::share::PreviewEndpoint>,
) {
    app.preview_endpoint = endpoint.clone();
    match endpoint {
        Some(endpoint) if !app.hidden => ctx.connect_preview(endpoint),
        Some(_) => {}
        None => {
            #[cfg(any(target_os = "macos", windows))]
            crate::preview::close_one(crate::preview::Picture::Program);
        }
    }
}

/// Wraps the main window's event handler: notes when the window becomes covered or
/// shown again and asks for a sync of the views then.
pub(crate) fn watch(
    mut inner: impl FnMut(&slint::Window, &WindowEvent) -> EventResult + 'static,
) -> impl FnMut(&slint::Window, &WindowEvent) -> EventResult + 'static {
    move |window, event| {
        if let Some(now) = covered_by(event)
            && now != covered()
        {
            COVERED.with(|c| c.set(now));
            if let Some(ctx) = crate::CTX.with(|c| c.borrow().clone()) {
                ctx.update(|_| {});
            }
        }
        inner(window, event)
    }
}

/// Whether `event` says the window is covered now, if it says anything about it.
fn covered_by(event: &WindowEvent) -> Option<bool> {
    match event {
        WindowEvent::Occluded(covered) => Some(*covered),
        // Windows reports a minimise as a resize to an empty size (no `Occluded`).
        #[cfg(windows)]
        WindowEvent::Resized(size) => Some(size.width == 0 || size.height == 0),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn occlusion_and_a_windows_minimise_say_covered() {
        assert_eq!(covered_by(&WindowEvent::Occluded(true)), Some(true));
        assert_eq!(covered_by(&WindowEvent::Occluded(false)), Some(false));
        assert_eq!(covered_by(&WindowEvent::Focused(false)), None);
        let resized =
            |w, h| WindowEvent::Resized(slint::winit_030::winit::dpi::PhysicalSize::new(w, h));
        let (empty, normal) = (covered_by(&resized(0, 0)), covered_by(&resized(800, 600)));
        if cfg!(windows) {
            assert_eq!((empty, normal), (Some(true), Some(false)));
        } else {
            assert_eq!((empty, normal), (None, None));
        }
    }
}
