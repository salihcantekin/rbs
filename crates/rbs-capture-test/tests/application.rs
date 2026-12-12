//! The test adapter's application target (ADR-0212): return watches and options.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use rbs_capture::{CaptureFactory, CaptureOptions, CaptureRequest, TargetId, TargetKind};
use rbs_capture_test::{TEST_APPLICATION, TestCaptureFactory};
use rbs_core::media::{MemoryKind, PixelFormat};
use rbs_core::time::TestClock;

fn counter() -> (Arc<AtomicUsize>, rbs_capture::ReturnWake) {
    let count = Arc::new(AtomicUsize::new(0));
    let c = Arc::clone(&count);
    (
        count,
        Arc::new(move || {
            c.fetch_add(1, Ordering::AcqRel);
        }),
    )
}

#[test]
fn the_application_is_listed_with_its_display() {
    let f = TestCaptureFactory::new();
    let apps = f.enumerate(TargetKind::Application).unwrap();
    assert_eq!(apps.len(), 1);
    assert_eq!(apps[0].id.as_str(), TEST_APPLICATION);
    assert_eq!(
        apps[0].display.as_ref().map(TargetId::as_str),
        Some("test-display-0")
    );
}

#[test]
fn a_return_watch_wakes_at_registration_when_present_and_on_each_return() {
    let f = TestCaptureFactory::new();
    let id = TargetId::new(TEST_APPLICATION);
    let (count, wake) = counter();
    let watch = f.watch_return(&id, wake).unwrap();
    assert_eq!(count.load(Ordering::Acquire), 1, "present at registration");
    assert!(f.remove_target(&id));
    assert!(f.restore_target(&id));
    assert_eq!(count.load(Ordering::Acquire), 2, "came back");
    assert!(!f.restore_target(&id), "already present: no second wake");
    assert_eq!(count.load(Ordering::Acquire), 2);
    drop(watch);
    assert_eq!(f.return_watches(), 0);
    assert!(f.remove_target(&id));
    assert!(f.restore_target(&id));
    assert_eq!(count.load(Ordering::Acquire), 2, "no wake after the drop");
}

#[test]
fn a_missing_application_wakes_only_when_it_comes_back() {
    let f = TestCaptureFactory::new();
    let id = TargetId::new(TEST_APPLICATION);
    assert!(f.remove_target(&id));
    let (count, wake) = counter();
    let _watch = f.watch_return(&id, wake).unwrap();
    assert_eq!(count.load(Ordering::Acquire), 0);
    assert!(f.restore_target(&id));
    assert_eq!(count.load(Ordering::Acquire), 1);
}

#[test]
fn other_kinds_have_no_return_watch() {
    let f = TestCaptureFactory::new();
    let (_, wake) = counter();
    assert!(
        f.watch_return(&TargetId::new("test-window-0"), wake)
            .is_err()
    );
}

#[test]
fn open_passes_the_options_through() {
    let f = TestCaptureFactory::new();
    let request = CaptureRequest::new(TargetId::new(TEST_APPLICATION), Arc::new(TestClock::new()))
        .with_pixel_formats(&[PixelFormat::Bgra8])
        .with_memory(&[MemoryKind::System])
        .with_options(CaptureOptions::new(Some(true), Some(false)));
    let _session = f.open(&request).unwrap();
    assert_eq!(
        f.last_options(),
        Some(CaptureOptions::new(Some(true), Some(false)))
    );
}
