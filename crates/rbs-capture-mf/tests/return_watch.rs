//! The Media Foundation camera return watch (ADR-0264) against the real configuration
//! manager. Needs no camera: the watched camera is a well-formed id that is never
//! connected, so registering and dropping the watch must give no wake. The settle
//! schedule and the registry rules are unit tests of `src/arrival.rs` on every OS.

#[cfg(windows)]
#[test]
fn an_absent_camera_is_watched_and_dropped_without_a_wake() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use rbs_capture::{CaptureError, CaptureFactory, ReturnWake, TargetId, caps};
    use rbs_capture_mf::MfCaptureFactory;
    use rbs_core::capability::CapabilityValue;
    use rbs_core::registry::AdapterFactory;

    let factory = MfCaptureFactory::new();
    let Ok(set) = factory.probe() else {
        panic!("the probe succeeds on Windows");
    };
    assert_eq!(
        set.get(&caps::RETURN_EVENT),
        Some(&CapabilityValue::Set(vec!["camera".to_owned()]))
    );

    let wakes = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&wakes);
    let wake: ReturnWake = Arc::new(move || {
        count.fetch_add(1, Ordering::SeqCst);
    });
    let absent = TargetId::new(
        r"camera:\\?\usb#vid_0000&pid_0000&mi_00#rbs-return-watch-test#{e5323777-f976-4f5b-9b55-b94699c46e44}\global",
    );
    let watch = match factory.watch_return(&absent, Arc::clone(&wake)) {
        Ok(watch) => watch,
        Err(e) => panic!("an absent camera can be watched: {e:?}"),
    };
    // A second watch of the same class shares the registration.
    let second = match factory.watch_return(&absent, Arc::clone(&wake)) {
        Ok(watch) => watch,
        Err(e) => panic!("a second watch can be taken: {e:?}"),
    };
    drop(second);
    drop(watch);
    assert_eq!(wakes.load(Ordering::SeqCst), 0);

    let unparsable = TargetId::new("camera:no-interface-class");
    assert!(matches!(
        factory.watch_return(&unparsable, Arc::clone(&wake)),
        Err(CaptureError::TargetNotFound)
    ));
    let display = TargetId::new("display:1");
    assert!(matches!(
        factory.watch_return(&display, wake),
        Err(CaptureError::Unsupported(_))
    ));
}
