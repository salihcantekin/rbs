//! The area windows may use on the display a window is on (macOS).

use std::ffi::c_void;
use std::ptr::NonNull;

use objc2::msg_send;
use objc2::runtime::AnyObject;
use objc2_core_foundation::CGRect;

/// The visible frame (without the menu bar and Dock) of the screen the window of
/// `ns_view` is on, in physical pixels; `None` while the view is in no window or the
/// window is on no screen. `NSWindow.screen` is the screen winit's `current_monitor`
/// names for the same window.
pub fn work_area(ns_view: NonNull<c_void>) -> Option<[u32; 2]> {
    let view = ns_view.as_ptr().cast::<AnyObject>();
    // SAFETY: `ns_view` is the live NSView of a window of this process, borrowed for
    // the call, on the main thread (the caller's thread proof). `window` and `screen`
    // are getters that may answer nil, checked; `visibleFrame` and `backingScaleFactor`
    // take no arguments and return plain values.
    let (frame, scale): (CGRect, f64) = unsafe {
        let window: *mut AnyObject = msg_send![view, window];
        let window = window.as_ref()?;
        let screen: *mut AnyObject = msg_send![window, screen];
        let screen = screen.as_ref()?;
        (
            msg_send![screen, visibleFrame],
            msg_send![screen, backingScaleFactor],
        )
    };
    Some([
        (frame.size.width * scale) as u32,
        (frame.size.height * scale) as u32,
    ])
}
