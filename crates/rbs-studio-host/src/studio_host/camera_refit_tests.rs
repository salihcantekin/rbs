//! A camera whose picture changes shape because another source of the same device
//! changed its mode is re-fitted as a mode change in its own settings is: the box
//! stays, the crop cuts the new picture to its shape, going back restores it
//! (2026-12-25 Mac device checks: first the box grew past the canvas, then it shrank
//! with every round trip).

#![allow(clippy::unwrap_used)] // Tests fail by panicking.

use super::*;

fn placed(host: &Host, source: SourceId) -> (ItemId, Layout) {
    let (_, item) = host.item_of(source).unwrap();
    (item.id, host.shown_layout(item))
}

fn first_source(host: &Host) -> SourceId {
    host.collection
        .scene(host.scene)
        .unwrap()
        .items
        .iter()
        .find_map(|i| match i.content {
            ItemContent::Source(id) => Some(id),
            _ => None,
        })
        .unwrap()
}

#[test]
fn a_reshaped_camera_keeps_its_box_and_a_round_trip_restores_it() {
    let Some(mut host) = publish_cost::host(2) else {
        return;
    };
    let source = first_source(&host);
    host.set_source_box(source, None, [0.0, 0.0], [1920.0, 1080.0], 1)
        .unwrap();
    let (_, before) = placed(&host, source);
    // The device's picture turned from 1280x720 to 640x480.
    host.sizes.insert(source, (640, 480));
    assert!(host.refit_reshaped(source, (1280, 720), (640, 480)));
    let (_, cut) = placed(&host, source);
    assert_eq!((cut.position, cut.size), (before.position, before.size));
    assert_eq!(
        (cut.crop.left, cut.crop.top, cut.crop.right, cut.crop.bottom),
        (0, 60, 0, 60)
    );
    assert_eq!(
        host.edits.history.next_undo().map(|s| s.kind),
        Some(EditKind::Region)
    );
    // Back to 16:9: the same box and no crop, nothing shrank.
    host.sizes.insert(source, (1280, 720));
    assert!(host.refit_reshaped(source, (640, 480), (1280, 720)));
    assert_eq!(placed(&host, source).1, before);
}

#[test]
fn a_camera_refitted_by_its_own_settings_is_not_refitted_again() {
    let Some(mut host) = publish_cost::host(2) else {
        return;
    };
    let source = first_source(&host);
    host.camera_watch.mark_refitted_by_settings(source);
    assert!(!host.refit_reshaped(source, (1280, 720), (640, 480)));
}
