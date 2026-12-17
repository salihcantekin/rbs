//! Every RBS window fits on its screen (design system, "Window size and the screen";
//! owner 2026-12-11).
//!
//! A window opens at the size it asks for, but never larger than the area windows
//! may use on its display (without the menu bar, Dock or taskbar), and never smaller
//! than what its layout needs. What does not fit then scrolls inside the window: no
//! window's layout may need more than [`SMALLEST_WORK_AREA`], so on the smallest
//! screen RBS supports every window still fits and nothing is cut off below the
//! screen's edge. A test holds every window to it (`tests/all/window_fit.rs`).

use i_slint_core::item_tree::ItemTreeRc;
use i_slint_core::layout::Orientation;
use i_slint_core::window::WindowInner;
use slint::winit_030::WinitWindowAccessor;
use slint::{LogicalSize, PhysicalPosition, PhysicalSize};

/// The smallest area, in points, a window's content may need: a 1920 x 1080 laptop
/// display at 150 % (1280 x 720 points) without a Windows taskbar and a title bar.
/// A window whose layout needs more cannot be made to fit there: the system keeps it
/// at its minimum, its lower part below the screen's edge.
pub const SMALLEST_WORK_AREA: LogicalSize = LogicalSize {
    width: 1280.0,
    height: 640.0,
};

/// The least and the preferred size of a window's content, from its layout, in
/// logical pixels. The least is what the OS keeps the window at or above.
pub fn content_sizes(window: &slint::Window) -> (LogicalSize, LogicalSize) {
    let component = WindowInner::from_pub(window).component();
    let component = ItemTreeRc::borrow_pin(&component);
    let h = component.as_ref().layout_info(Orientation::Horizontal);
    let v = component.as_ref().layout_info(Orientation::Vertical);
    (
        LogicalSize::new(h.min, v.min),
        LogicalSize::new(h.preferred_bounded(), v.preferred_bounded()),
    )
}

/// The size a window opens at: `wanted`, at least the layout's `least`, and at most
/// the `room` its screen has for the window's content (when known).
pub fn fit(wanted: LogicalSize, least: LogicalSize, room: Option<LogicalSize>) -> LogicalSize {
    let mut w = wanted.width.max(least.width);
    let mut h = wanted.height.max(least.height);
    if let Some(room) = room
        && room.width > 0.0
        && room.height > 0.0
    {
        w = w.min(room.width);
        h = h.min(room.height);
    }
    LogicalSize::new(w, h)
}

/// The screen area a window's frame may use, in physical pixels: its top-left
/// corner (of the display the window is on) and its size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    /// The display's top-left corner in desktop pixels.
    pub at: PhysicalPosition,
    /// The size windows may use, without the menu bar, Dock or taskbar.
    pub size: PhysicalSize,
    /// What the system's frame adds to a window's content (the title bar), in
    /// pixels, as `window` shows it now.
    pub frame: PhysicalSize,
    /// The display's scale.
    pub scale: f32,
}

impl Screen {
    /// The room for a window's content on this screen, in points: the usable area
    /// less the frame.
    pub fn room(&self) -> LogicalSize {
        let s = if self.scale.is_finite() && self.scale > 0.0 {
            self.scale
        } else {
            1.0
        };
        LogicalSize::new(
            self.size.width.saturating_sub(self.frame.width) as f32 / s,
            self.size.height.saturating_sub(self.frame.height) as f32 / s,
        )
    }

    /// Moves a frame of `outer` pixels at `at` so that it lies on this screen, where
    /// it can: the top-left corner wins when the frame is larger.
    pub fn keep_on(&self, at: PhysicalPosition, outer: PhysicalSize) -> PhysicalPosition {
        let axis = |pos: i32, start: i32, room: u32, size: u32| {
            let last = i64::from(start) + i64::from(room) - i64::from(size);
            let moved = i64::from(pos).min(last).max(i64::from(start));
            i32::try_from(moved).unwrap_or(pos)
        };
        PhysicalPosition::new(
            axis(at.x, self.at.x, self.size.width, outer.width),
            axis(at.y, self.at.y, self.size.height, outer.height),
        )
    }
}

/// The screen `window` is on: the shell's usable area for it, else the whole display
/// (Linux, or a system that cannot say). `None` before the window has an OS window.
pub fn screen_of(window: &slint::Window) -> Option<Screen> {
    use raw_window_handle::HasWindowHandle;
    let work = {
        let binding = window.window_handle();
        binding
            .window_handle()
            .ok()
            .and_then(|h| crate::shell::current().screen_work_area(h).ok())
    };
    window.with_winit_window(|w| {
        let m = w.current_monitor()?;
        let at = m.position();
        let whole = m.size();
        let [width, height] = work.unwrap_or([whole.width, whole.height]);
        let (inner, outer) = (w.inner_size(), w.outer_size());
        // The usable area starts below a menu bar or a taskbar at the top: macOS and
        // Windows keep the rest of the display below it, so the area ends where the
        // display does unless a Dock or taskbar takes the bottom. Without the area's
        // corner, the display's corner is used; the system moves a frame off its
        // menu bar or taskbar itself.
        Some(Screen {
            at: PhysicalPosition::new(at.x, at.y),
            size: PhysicalSize::new(width.min(whole.width), height.min(whole.height)),
            frame: PhysicalSize::new(
                outer.width.saturating_sub(inner.width),
                outer.height.saturating_sub(inner.height),
            ),
            scale: m.scale_factor() as f32,
        })
    })?
}

/// Shrinks a shown window that is larger than its screen's usable area, and moves it
/// back onto that screen. A window that fits stays as it is.
pub fn keep_on_screen(window: &slint::Window) {
    let Some(screen) = screen_of(window) else {
        return;
    };
    let scale = window.scale_factor();
    let now = window.size().to_logical(scale);
    let (least, _) = content_sizes(window);
    let at = window.position();
    let (size, moved) = placed(&screen, at, now, least, scale);
    if (size.width - now.width).abs() > 0.5 || (size.height - now.height).abs() > 0.5 {
        window.set_size(size);
    }
    if moved != at {
        window.set_position(moved);
    }
}

/// Where and how large a window of `now` points at `at` ends up on `screen`: shrunk
/// to the room there (never below the layout's `least`), then moved so that its
/// frame lies on the screen. `scale` is the window's own scale.
pub fn placed(
    screen: &Screen,
    at: PhysicalPosition,
    now: LogicalSize,
    least: LogicalSize,
    scale: f32,
) -> (LogicalSize, PhysicalPosition) {
    let size = fit(now, least, Some(screen.room()));
    let outer = PhysicalSize::new(
        (size.width * scale).round() as u32 + screen.frame.width,
        (size.height * scale).round() as u32 + screen.frame.height,
    );
    (size, screen.keep_on(at, outer))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_keeps_the_wanted_size_when_it_fits() {
        let s = fit(
            LogicalSize::new(920.0, 680.0),
            LogicalSize::new(400.0, 300.0),
            Some(LogicalSize::new(1440.0, 860.0)),
        );
        assert_eq!(s, LogicalSize::new(920.0, 680.0));
    }

    #[test]
    fn fit_grows_to_the_layout_and_shrinks_to_the_screen() {
        // The layout needs more than asked for: it wins.
        let s = fit(
            LogicalSize::new(600.0, 400.0),
            LogicalSize::new(640.0, 560.0),
            None,
        );
        assert_eq!(s, LogicalSize::new(640.0, 560.0));
        // The screen has less room than asked for: the window fits the screen.
        let s = fit(
            LogicalSize::new(1440.0, 900.0),
            LogicalSize::new(880.0, 520.0),
            Some(LogicalSize::new(1366.0, 698.0)),
        );
        assert_eq!(s, LogicalSize::new(1366.0, 698.0));
        // An unknown (zero) room changes nothing.
        let s = fit(
            LogicalSize::new(900.0, 700.0),
            LogicalSize::new(0.0, 0.0),
            Some(LogicalSize::new(0.0, 0.0)),
        );
        assert_eq!(s, LogicalSize::new(900.0, 700.0));
    }

    #[test]
    fn room_takes_off_the_frame_at_the_screen_scale() {
        let screen = Screen {
            at: PhysicalPosition::new(0, 0),
            size: PhysicalSize::new(1920, 1032),
            frame: PhysicalSize::new(0, 46),
            scale: 1.5,
        };
        let room = screen.room();
        assert!((room.width - 1280.0).abs() < 0.01, "{room:?}");
        assert!((room.height - 986.0 / 1.5).abs() < 0.01, "{room:?}");
    }

    #[test]
    fn a_first_run_main_window_fits_a_scaled_laptop_screen() {
        // A 14-inch laptop at 1920 x 1080 and 150 %, Windows taskbar 48 points (72 px)
        // at the bottom: the usable area is 1920 x 1008 pixels. The main window opens
        // at its preferred 1440 x 900 points (2160 x 1350 px, clamped by nothing) where
        // Windows puts a new window, down and right of the corner.
        let screen = Screen {
            at: PhysicalPosition::new(0, 0),
            size: PhysicalSize::new(1920, 1008),
            frame: PhysicalSize::new(0, 45),
            scale: 1.5,
        };
        let (size, at) = placed(
            &screen,
            PhysicalPosition::new(78, 78),
            LogicalSize::new(1440.0, 900.0),
            LogicalSize::new(880.0, 520.0),
            1.5,
        );
        // As large as the area allows, its frame on the area: nothing under the taskbar.
        assert_eq!(size, LogicalSize::new(1280.0, 642.0));
        assert_eq!(at, PhysicalPosition::new(0, 0));
        let bottom = at.y + (size.height * 1.5).round() as i32 + 45;
        assert!(bottom <= 1008, "{bottom}");
    }

    #[test]
    fn keep_on_moves_a_frame_back_onto_the_screen() {
        let screen = Screen {
            at: PhysicalPosition::new(-1920, 0),
            size: PhysicalSize::new(1920, 1040),
            frame: PhysicalSize::new(0, 40),
            scale: 1.0,
        };
        // Below the bottom: moved up so its lower edge is the area's.
        let at = screen.keep_on(
            PhysicalPosition::new(-1500, 400),
            PhysicalSize::new(900, 800),
        );
        assert_eq!(at, PhysicalPosition::new(-1500, 240));
        // Left of the display: moved right onto it.
        let at = screen.keep_on(
            PhysicalPosition::new(-2000, 10),
            PhysicalSize::new(900, 800),
        );
        assert_eq!(at, PhysicalPosition::new(-1920, 10));
        // Larger than the area: its top-left corner stays on the screen.
        let at = screen.keep_on(
            PhysicalPosition::new(-1800, 300),
            PhysicalSize::new(2000, 1200),
        );
        assert_eq!(at, PhysicalPosition::new(-1920, 0));
        // A frame that fits stays where it is.
        let at = screen.keep_on(
            PhysicalPosition::new(-1000, 100),
            PhysicalSize::new(600, 400),
        );
        assert_eq!(at, PhysicalPosition::new(-1000, 100));
    }
}
