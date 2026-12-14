//! A Region grab of a window or application the OS does not draw now, because it is
//! in full screen on a desktop (Space) that is not shown (ADR-0212): bring its
//! application forward, so macOS shows that desktop, grab, and bring RBS forward again.
//! Only on the user's request; the user sees the switch.

#[allow(clippy::wildcard_imports)]
use super::*;
use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication};

/// How long the desktop switch may take before the grab gives up. The macOS Space
/// animation takes about half a second.
const SHOW_WAIT: Duration = Duration::from_millis(3000);

/// How often a grab is tried again while the desktop switches.
const SHOW_POLL: Duration = Duration::from_millis(150);

/// The processes that own `parsed`'s picture: a window's application, or every
/// process of an application target.
fn owners(parsed: &Parsed) -> Result<Vec<libc::pid_t>, CaptureError> {
    let content = shareable_content()?;
    let (resolved, _) = resolve(&content, parsed).ok_or(CaptureError::TargetNotFound)?;
    // SAFETY: plain property reads of immutable shareable-content objects.
    let pids = unsafe {
        match &resolved {
            Resolved::Window(window) => window
                .owningApplication()
                .map(|app| vec![app.processID()])
                .unwrap_or_default(),
            Resolved::Application(_, apps) => apps.iter().map(|app| app.processID()).collect(),
            Resolved::Display(..) => Vec::new(),
        }
    };
    if pids.is_empty() {
        return Err(CaptureError::Unsupported("region_grab_shown"));
    }
    Ok(pids)
}

/// Whether a grab shows anything: an application's picture is clear where it has no
/// window, so a desktop that is not shown yet gives an all-clear picture.
fn shows_something(grab: &RegionGrab) -> bool {
    grab.rgba().chunks_exact(4).any(|px| px[3] != 0)
}

pub(super) fn grab_region_shown(
    target: &TargetId,
    max_long: u32,
) -> Result<RegionGrab, CaptureError> {
    let parsed = parse(target).ok_or(CaptureError::TargetNotFound)?;
    if !matches!(parsed, Parsed::Window(_) | Parsed::Application { .. }) {
        return Err(CaptureError::Unsupported("region_grab_shown"));
    }
    let pids = owners(&parsed)?;
    let Some(app) = pids
        .iter()
        .find_map(|pid| NSRunningApplication::runningApplicationWithProcessIdentifier(*pid))
    else {
        return Err(CaptureError::TargetNotFound);
    };
    let me = NSRunningApplication::currentApplication();
    if !app.activateWithOptions(NSApplicationActivationOptions::ActivateAllWindows) {
        // macOS refused to bring it forward: nothing was shown.
        return Err(timed_out());
    }
    let until = Instant::now() + SHOW_WAIT;
    // A window's pixels are opaque even mid-animation: take the second picture in a
    // row that shows something, so the desktop switch has settled.
    let mut seen = false;
    let grabbed = loop {
        match grab_region(target, max_long) {
            Ok(grab) if shows_something(&grab) && seen => break Ok(grab),
            Ok(grab) if shows_something(&grab) && Instant::now() >= until => break Ok(grab),
            Ok(grab) if shows_something(&grab) => seen = true,
            Err(e @ (CaptureError::PermissionDenied | CaptureError::PermissionNotDetermined)) => {
                break Err(e);
            }
            Ok(_) | Err(_) if Instant::now() >= until => {
                // No picture while it was shown: never an empty one as a success.
                break Err(timed_out());
            }
            Ok(_) | Err(_) => seen = false,
        }
        std::thread::sleep(SHOW_POLL);
    };
    // Back to RBS. From macOS 14 activation is cooperative: ask to take it from the
    // app now in front, then plainly; before that RBS takes it.
    let back = if os_at_least(14, 0) {
        me.activateFromApplication_options(&app, NSApplicationActivationOptions::ActivateAllWindows)
            || me.activateWithOptions(NSApplicationActivationOptions::ActivateAllWindows)
    } else {
        #[allow(deprecated)]
        me.activateWithOptions(NSApplicationActivationOptions::ActivateIgnoringOtherApps)
    };
    if !back {
        rbs_core::warn!(
            rbs_core::log::Area::Capture,
            "region grab: macOS did not bring RBS forward again after showing the application"
        );
    }
    grabbed
}
