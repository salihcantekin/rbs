//! A camera whose picture changes shape re-fits its unlocked items inside their own
//! boxes: never larger, same centre, one undo step (2026-12-25 Mac device check: a
//! full-screen camera grew past the canvas and a locked item moved).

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
fn a_reshaped_camera_fits_inside_its_box_and_a_locked_item_stays() {
    let Some(mut host) = publish_cost::host(2) else {
        return;
    };
    let source = first_source(&host);
    host.set_source_box(source, None, [0.0, 0.0], [1920.0, 1080.0], 1)
        .unwrap();
    // The picture turned from 16:9 to 4:3.
    host.sizes.insert(source, (640, 480));
    assert!(host.refit_reshaped(source));
    let (item, fitted) = placed(&host, source);
    assert!((fitted.size[0].abs() - 1440.0).abs() < 0.5, "{fitted:?}");
    assert!((fitted.size[1] - 1080.0).abs() < 0.5, "{fitted:?}");
    assert!((fitted.centre()[0] - 960.0).abs() < 0.5);
    assert!((fitted.centre()[1] - 540.0).abs() < 0.5);
    assert_eq!(
        host.edits.history.next_undo().map(|s| s.kind),
        Some(EditKind::Region)
    );
    // Locked: the next change of shape leaves the box alone.
    host.set_item_locked(item, true, 2).unwrap();
    host.sizes.insert(source, (1920, 1080));
    assert!(!host.refit_reshaped(source));
    assert_eq!(placed(&host, source).1, fitted);
}
