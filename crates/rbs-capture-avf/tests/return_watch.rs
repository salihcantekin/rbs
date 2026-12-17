//! Camera return watches against AVFoundation (ADR-0264 decision 4). Neither test opens
//! a device or needs camera permission: a watch only looks devices up. The registry
//! logic and the settle schedule are unit tests of `src/returns.rs`, run on every
//! system; a camera that is unplugged and plugged in again is a device check.
//!
//! On other systems the factory refuses every watch (`Unsupported`).

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use rbs_capture::{CaptureError, CaptureFactory, ReturnWake, TargetId};
use rbs_capture_avf::AvfCaptureFactory;

fn counter() -> (Arc<AtomicUsize>, ReturnWake) {
    let count = Arc::new(AtomicUsize::new(0));
    let c = Arc::clone(&count);
    let wake: ReturnWake = Arc::new(move || {
        c.fetch_add(1, Ordering::SeqCst);
    });
    (count, wake)
}

#[cfg(not(target_os = "macos"))]
#[test]
fn watches_are_refused_off_macos() {
    let (_, wake) = counter();
    let result = AvfCaptureFactory::new().watch_return(&TargetId::new("camera:x"), wake);
    assert!(matches!(result, Err(CaptureError::Unsupported(_))));
}

#[cfg(target_os = "macos")]
#[test]
fn ids_of_other_kinds_or_without_a_device_are_refused() {
    let factory = AvfCaptureFactory::new();
    for (id, want) in [
        ("display:1", CaptureError::Unsupported("watch_return")),
        ("camera:", CaptureError::TargetNotFound),
        ("nonsense", CaptureError::TargetNotFound),
    ] {
        let (_, wake) = counter();
        match factory.watch_return(&TargetId::new(id), wake) {
            Err(error) => assert_eq!(error, want, "{id}"),
            Ok(_) => panic!("{id} was accepted"),
        }
    }
}

#[cfg(target_os = "macos")]
#[test]
fn a_watch_for_a_camera_that_is_not_connected_does_not_wake() {
    let factory = AvfCaptureFactory::new();
    let (count, wake) = counter();
    // A well-formed id no device has: accepted, since the point is to wait for it.
    let watch = match factory.watch_return(
        &TargetId::new("camera:rbs-test-camera-that-is-not-connected"),
        wake,
    ) {
        Ok(watch) => watch,
        Err(e) => panic!("watch_return: {e}"),
    };
    assert_eq!(count.load(Ordering::SeqCst), 0);
    drop(watch);
    assert_eq!(count.load(Ordering::SeqCst), 0);
}

#[cfg(target_os = "macos")]
#[test]
fn a_watch_for_a_connected_camera_wakes_at_registration() {
    use rbs_capture::TargetKind;

    let factory = AvfCaptureFactory::new();
    let targets = match factory.enumerate(TargetKind::Camera) {
        Ok(t) => t,
        Err(e) => panic!("enumerate: {e}"),
    };
    // Listing needs no permission; CI runners have no camera.
    let Some(target) = targets.first() else {
        eprintln!("skipped: no camera connected");
        return;
    };
    let (count, wake) = counter();
    let watch = match factory.watch_return(&target.id, wake) {
        Ok(watch) => watch,
        Err(e) => panic!("watch_return: {e}"),
    };
    // The registration wake runs before `watch_return` returns.
    assert_eq!(count.load(Ordering::SeqCst), 1);
    drop(watch);
    assert_eq!(count.load(Ordering::SeqCst), 1);
}
