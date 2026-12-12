//! Which ScreenCaptureKit windows RBS lists (ADR-0212 part A). Platform independent so
//! it is tested everywhere.
//!
//! The window list offers every titled window at the normal layer, on the current
//! desktop or not: a window in native full screen lives in its own Space, and while
//! RBS is shown macOS reports it as not on screen, so an on-screen test hid it. Windows
//! on the current desktop come first. *Crop to window* (ADR-0210) still lists only
//! windows on screen, because a display crop can only show what is on that display.

use rbs_capture::Presence;

/// `SCWindow.windowLayer` of normal application windows.
pub(crate) const NORMAL_WINDOW_LAYER: isize = 0;

/// What the listing needs to know about one `SCWindow`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct WindowFacts {
    /// `windowLayer`.
    pub layer: isize,
    /// The title is present and not empty.
    pub titled: bool,
    /// `isOnScreen`: on the current desktop now.
    pub on_screen: bool,
}

/// Whether the window list (`enumerate(Window)`) offers the window.
pub(crate) fn listed(w: WindowFacts) -> bool {
    w.layer == NORMAL_WINDOW_LAYER && w.titled
}

/// Whether *Crop to window* (`window_areas`) offers the window.
pub(crate) fn has_display_area(w: WindowFacts) -> bool {
    listed(w) && w.on_screen
}

/// Puts windows on the current desktop first, keeping the order within each part
/// (the order ScreenCaptureKit lists them in, which is not documented as a z-order).
pub(crate) fn on_screen_first<T>(items: &mut [(bool, T)]) {
    items.sort_by_key(|(on_screen, _)| !*on_screen);
}

/// A rectangle in global points (`SCWindow.frame`, `SCDisplay.frame`), y down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    fn bottom(self) -> f64 {
        self.y + self.height
    }

    fn contains_centre_of(self, other: Rect) -> bool {
        let (cx, cy) = (other.x + other.width / 2.0, other.y + other.height / 2.0);
        cx >= self.x && cx < self.x + self.width && cy >= self.y && cy < self.bottom()
    }
}

/// Points of slack when comparing a window's edges with a display's.
const EDGE_SLACK: f64 = 1.0;

/// Where a listed window is (ADR-0212 decision 2). A window that is not on screen and
/// covers a display's width and bottom edge with at least 80 % of its height is in
/// native full screen on another Space: macOS leaves the band under a notch out of
/// the frame, so the frame is not the display's. A zoomed window of a hidden app can
/// read the same way; the badge is advice.
pub(crate) fn presence(on_screen: bool, frame: Rect, displays: &[Rect]) -> Presence {
    if on_screen {
        return Presence::Shown;
    }
    let near = |a: f64, b: f64| (a - b).abs() <= EDGE_SLACK;
    let full = displays.iter().any(|d| {
        near(frame.x, d.x)
            && near(frame.width, d.width)
            && near(frame.bottom(), d.bottom())
            && frame.height >= d.height * 0.8
    });
    if full {
        Presence::FullScreenElsewhere
    } else {
        Presence::NotShown
    }
}

/// The index of the display that shows the centre of `frame`.
pub(crate) fn display_of(frame: Rect, displays: &[Rect]) -> Option<usize> {
    displays.iter().position(|d| d.contains_centre_of(frame))
}

/// Prefix of application target ids (ADR-0212 decision 8).
pub(crate) const APP_PREFIX: &str = "app:";

/// The target id of an application on a display: `app:<bundle id>@<display target id>`.
pub(crate) fn app_id(bundle: &str, display: &str) -> String {
    format!("{APP_PREFIX}{bundle}@{display}")
}

/// The bundle id and display target id of an application target id.
pub(crate) fn parse_app_id(id: &str) -> Option<(&str, &str)> {
    let (bundle, display) = id.strip_prefix(APP_PREFIX)?.rsplit_once('@')?;
    (!bundle.is_empty() && !display.is_empty()).then_some((bundle, display))
}

/// Whether an executable path (`proc_pidpath`) is the main executable of the
/// application bundle at `bundle_path`: helpers inside the bundle have their own
/// bundles and ids, so they do not count.
pub(crate) fn is_main_executable(path: &str, bundle_path: &str) -> bool {
    let bundle_path = bundle_path.trim_end_matches('/');
    path.strip_prefix(bundle_path)
        .and_then(|rest| rest.strip_prefix("/Contents/MacOS/"))
        .is_some_and(|name| !name.is_empty() && !name.contains('/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn facts(layer: isize, titled: bool, on_screen: bool) -> WindowFacts {
        WindowFacts {
            layer,
            titled,
            on_screen,
        }
    }

    #[test]
    fn a_full_screen_window_on_another_space_is_listed() {
        // Native full screen: its own Space, so not on screen while RBS is shown.
        assert!(listed(facts(0, true, false)));
        assert!(listed(facts(0, true, true)));
    }

    #[test]
    fn untitled_and_other_layer_windows_are_not_listed() {
        assert!(!listed(facts(0, false, true)));
        assert!(!listed(facts(0, false, false)));
        assert!(!listed(facts(20, true, true)), "Dock level");
        assert!(!listed(facts(25, true, true)), "menu bar level");
        assert!(!listed(facts(-1, true, true)));
    }

    #[test]
    fn crop_to_window_offers_only_windows_on_screen() {
        assert!(has_display_area(facts(0, true, true)));
        assert!(!has_display_area(facts(0, true, false)));
        assert!(!has_display_area(facts(0, false, true)));
        assert!(!has_display_area(facts(3, true, true)));
    }

    #[test]
    fn windows_on_screen_come_first_in_their_own_order() {
        let mut items = [
            (false, "full screen"),
            (true, "editor"),
            (false, "hidden"),
            (true, "browser"),
        ];
        on_screen_first(&mut items);
        let names: Vec<_> = items.iter().map(|(_, n)| *n).collect();
        assert_eq!(names, ["editor", "browser", "full screen", "hidden"]);
    }

    const fn rect(x: f64, y: f64, width: f64, height: f64) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    /// The owner's Mac (spike, 2026-12-03): one 1800 x 1169 point display with a notch.
    const NOTCH: Rect = rect(0.0, 0.0, 1800.0, 1169.0);

    #[test]
    fn a_window_on_screen_is_shown() {
        assert_eq!(
            presence(true, rect(0.0, 120.0, 1800.0, 1049.0), &[NOTCH]),
            Presence::Shown
        );
    }

    #[test]
    fn the_spike_full_screen_frame_is_full_screen_elsewhere() {
        let chrome = rect(0.0, 120.0, 1800.0, 1049.0);
        assert_eq!(
            presence(false, chrome, &[NOTCH]),
            Presence::FullScreenElsewhere
        );
    }

    #[test]
    fn full_screen_on_a_display_without_a_notch() {
        let display = rect(0.0, 0.0, 2560.0, 1440.0);
        assert_eq!(
            presence(false, display, &[display]),
            Presence::FullScreenElsewhere
        );
    }

    #[test]
    fn full_screen_on_a_second_display() {
        let second = rect(-1920.0, -200.0, 1920.0, 1080.0);
        let frame = rect(-1920.0, -200.0, 1920.0, 1080.0);
        assert_eq!(
            presence(false, frame, &[NOTCH, second]),
            Presence::FullScreenElsewhere
        );
    }

    #[test]
    fn a_smaller_hidden_window_is_not_shown() {
        // Another desktop, a hidden app or minimised: not full width.
        assert_eq!(
            presence(false, rect(100.0, 100.0, 1200.0, 800.0), &[NOTCH]),
            Presence::NotShown
        );
        // Full width but above the bottom edge (a window of a hidden app).
        assert_eq!(
            presence(false, rect(0.0, 40.0, 1800.0, 1000.0), &[NOTCH]),
            Presence::NotShown
        );
    }

    #[test]
    fn a_zoomed_window_of_a_hidden_app_reads_as_full_screen() {
        // Dock hidden, zoomed to the menu bar: the edge case decision 2 accepts.
        let zoomed = rect(0.0, 33.0, 1800.0, 1136.0);
        assert_eq!(
            presence(false, zoomed, &[NOTCH]),
            Presence::FullScreenElsewhere
        );
    }

    #[test]
    fn display_of_uses_the_centre() {
        let second = rect(1800.0, 0.0, 1920.0, 1080.0);
        let displays = [NOTCH, second];
        assert_eq!(
            display_of(rect(1700.0, 10.0, 300.0, 300.0), &displays),
            Some(1)
        );
        assert_eq!(
            display_of(rect(10.0, 10.0, 300.0, 300.0), &displays),
            Some(0)
        );
        assert_eq!(display_of(rect(9000.0, 0.0, 10.0, 10.0), &displays), None);
    }

    #[test]
    fn app_ids_round_trip() {
        let id = app_id("com.google.Chrome", "display:1");
        assert_eq!(id, "app:com.google.Chrome@display:1");
        assert_eq!(parse_app_id(&id), Some(("com.google.Chrome", "display:1")));
        assert_eq!(
            parse_app_id("app:org.example.a-b_c@display:4294967295"),
            Some(("org.example.a-b_c", "display:4294967295"))
        );
        assert_eq!(parse_app_id("app:@display:1"), None);
        assert_eq!(parse_app_id("app:com.apple.Safari"), None);
        assert_eq!(parse_app_id("window:12"), None);
    }

    #[test]
    fn only_the_main_executable_counts() {
        let bundle = "/Applications/Google Chrome.app";
        assert!(is_main_executable(
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            bundle
        ));
        assert!(is_main_executable(
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            "/Applications/Google Chrome.app/"
        ));
        assert!(!is_main_executable(
            "/Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Framework.framework/Helpers/Google Chrome Helper.app/Contents/MacOS/Google Chrome Helper",
            bundle
        ));
        assert!(!is_main_executable(
            "/Applications/Google Chrome.app copy/Contents/MacOS/Google Chrome",
            bundle
        ));
        assert!(!is_main_executable(
            "/Applications/Google Chrome.app/Contents/MacOS/",
            bundle
        ));
    }
}
