#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

//! The placement snapshot (ADR-0247 decision 3): scaled, cropped, rotated, flipped,
//! masked and covered layers, stale mappings, pixel-moving filters and animations.

use std::time::Duration;

use rbs_capture::{Cover, MappingCell, PictureMapping};
use rbs_core::media::video::Size;
use rbs_core::time::Timestamp;
use rbs_input::DesktopPoint;
use rbs_scene::flatten::Affine2;
use rbs_scene::model::{Crop, Layout, Shape};

use super::placement::{Geometry, LayerSource, Snapshot, in_shape};

const CANVAS: [u32; 2] = [1920, 1080];
const NOW: Timestamp = Timestamp::from_nanos(1_000_000_000);
const STALE: Duration = Duration::from_millis(33);

/// A full-display capture: desktop = picture pixels.
fn screen() -> LayerSource {
    let cell = MappingCell::new();
    cell.publish(Some(PictureMapping::new(
        NOW,
        [0.0, 0.0],
        [1.0, 1.0],
        Size::new(1920, 1080),
    )));
    LayerSource {
        cell,
        moves_pixels: false,
    }
}

fn geometry(layout: Layout, crop: Crop, shape: Shape) -> Geometry {
    Geometry {
        transform: Affine2::of_layout(&layout),
        crop,
        shape,
        box_size: layout.size.map(f32::abs),
    }
}

fn plain(position: [f32; 2], size: [f32; 2]) -> Geometry {
    geometry(
        Layout::new(position, size),
        Crop::new(0, 0, 0, 0),
        Shape::Rectangle { radius: 0.0 },
    )
}

fn place(s: &Snapshot, x: f64, y: f64) -> (Option<[f64; 2]>, bool) {
    let p = s.place(DesktopPoint::new(x, y), NOW, STALE);
    (
        p.at.map(|[x, y]| [(x * 100.0).round() / 100.0, (y * 100.0).round() / 100.0]),
        p.v,
    )
}

#[test]
fn a_full_canvas_screen_maps_to_output_pixels() {
    let s = Snapshot::new(
        [(plain([0.0, 0.0], [1920.0, 1080.0]), Some(screen()))],
        CANVAS,
        [1280, 720],
        false,
    );
    assert_eq!(place(&s, 960.0, 540.0), (Some([640.0, 360.0]), true));
    assert_eq!(place(&s, 0.0, 0.0), (Some([0.0, 0.0]), true));
    // Another aspect is letterboxed, as the scaled download does.
    let s = Snapshot::new(
        [(plain([0.0, 0.0], [1920.0, 1080.0]), Some(screen()))],
        CANVAS,
        [1280, 1280],
        false,
    );
    assert_eq!(place(&s, 0.0, 0.0), (Some([0.0, 280.0]), true));
}

#[test]
fn a_scaled_and_moved_item_maps_through_its_box() {
    let s = Snapshot::new(
        [(plain([100.0, 100.0], [960.0, 540.0]), Some(screen()))],
        CANVAS,
        CANVAS,
        false,
    );
    assert_eq!(place(&s, 960.0, 540.0), (Some([580.0, 370.0]), true));
}

#[test]
fn a_cropped_item_maps_only_its_visible_part() {
    let g = geometry(
        Layout::new([0.0, 0.0], [960.0, 1080.0]),
        Crop::new(960, 0, 0, 0),
        Shape::Rectangle { radius: 0.0 },
    );
    let s = Snapshot::new([(g, Some(screen()))], CANVAS, CANVAS, false);
    assert_eq!(
        place(&s, 100.0, 100.0),
        (None, false),
        "the cut-away half maps nowhere"
    );
    assert_eq!(place(&s, 1440.0, 540.0), (Some([480.0, 540.0]), true));
}

#[test]
fn rotated_and_flipped_items_follow_the_compositor_transform() {
    let mut layout = Layout::new([0.0, 0.0], [200.0, 100.0]);
    layout.rotation = 90.0;
    let rotated = geometry(
        layout,
        Crop::new(0, 0, 0, 0),
        Shape::Rectangle { radius: 0.0 },
    );
    let s = Snapshot::new([(rotated, Some(screen()))], CANVAS, CANVAS, false);
    assert_eq!(
        place(&s, 0.0, 0.0),
        (Some([150.0, -50.0]), true),
        "top-left goes to the top-right"
    );
    assert_eq!(
        place(&s, 960.0, 540.0),
        (Some([100.0, 50.0]), true),
        "centre stays"
    );

    let flipped = plain([200.0, 0.0], [-200.0, 100.0]);
    let s = Snapshot::new([(flipped, Some(screen()))], CANVAS, CANVAS, false);
    assert_eq!(
        place(&s, 0.0, 0.0).0,
        Some([200.0, 0.0]),
        "a mirrored item puts the left edge right"
    );
}

#[test]
fn a_layer_above_covers_the_point_and_a_circle_mask_hides_its_corners() {
    let camera = plain([1600.0, 800.0], [320.0, 280.0]);
    let s = Snapshot::new(
        [
            (plain([0.0, 0.0], [1920.0, 1080.0]), Some(screen())),
            (camera, None),
        ],
        CANVAS,
        CANVAS,
        false,
    );
    assert_eq!(
        place(&s, 1700.0, 900.0),
        (Some([1700.0, 900.0]), false),
        "under the camera"
    );
    assert_eq!(place(&s, 100.0, 900.0), (Some([100.0, 900.0]), true));

    let circle = geometry(
        Layout::new([0.0, 0.0], [1920.0, 1080.0]),
        Crop::new(0, 0, 0, 0),
        Shape::Circle,
    );
    let s = Snapshot::new([(circle, Some(screen()))], CANVAS, CANVAS, false);
    assert!(!place(&s, 10.0, 10.0).1, "outside the circle");
    assert!(place(&s, 960.0, 540.0).1);
}

#[test]
fn the_topmost_capture_containing_the_point_wins() {
    let cell = MappingCell::new();
    // A window picture covering desktop 100..500 x 100..400.
    cell.publish(Some(PictureMapping::new(
        NOW,
        [100.0, 100.0],
        [1.0, 1.0],
        Size::new(400, 300),
    )));
    let window = LayerSource {
        cell,
        moves_pixels: false,
    };
    let s = Snapshot::new(
        [
            (plain([0.0, 0.0], [1920.0, 1080.0]), Some(screen())),
            (plain([1000.0, 0.0], [400.0, 300.0]), Some(window)),
        ],
        CANVAS,
        CANVAS,
        false,
    );
    assert_eq!(
        place(&s, 150.0, 150.0),
        (Some([1050.0, 50.0]), true),
        "through the window item"
    );
    assert_eq!(
        place(&s, 1100.0, 50.0),
        (Some([1100.0, 50.0]), false),
        "the screen spot under the window item"
    );
}

#[test]
fn stale_covered_zoomed_and_animating_points_are_not_drawn() {
    let old = MappingCell::new();
    old.publish(Some(PictureMapping::new(
        Timestamp::from_nanos(0),
        [0.0, 0.0],
        [1.0, 1.0],
        Size::new(1920, 1080),
    )));
    let full = plain([0.0, 0.0], [1920.0, 1080.0]);
    let stale = Snapshot::new(
        [(
            full,
            Some(LayerSource {
                cell: old,
                moves_pixels: false,
            }),
        )],
        CANVAS,
        CANVAS,
        false,
    );
    assert_eq!(place(&stale, 10.0, 10.0), (Some([10.0, 10.0]), false));

    let covered = MappingCell::new();
    covered.publish(Some(
        PictureMapping::new(NOW, [0.0, 0.0], [1.0, 1.0], Size::new(1920, 1080))
            .with_cover(Cover::Covered),
    ));
    let s = Snapshot::new(
        [(
            full,
            Some(LayerSource {
                cell: covered,
                moves_pixels: false,
            }),
        )],
        CANVAS,
        CANVAS,
        false,
    );
    assert!(!place(&s, 10.0, 10.0).1);

    let zoomed = LayerSource {
        moves_pixels: true,
        ..screen()
    };
    let s = Snapshot::new([(full, Some(zoomed))], CANVAS, CANVAS, false);
    assert!(!place(&s, 10.0, 10.0).1);

    let s = Snapshot::new([(full, Some(screen()))], CANVAS, CANVAS, true);
    assert!(!place(&s, 10.0, 10.0).1);

    let empty = MappingCell::new();
    let s = Snapshot::new(
        [(
            full,
            Some(LayerSource {
                cell: empty,
                moves_pixels: false,
            }),
        )],
        CANVAS,
        CANVAS,
        false,
    );
    assert_eq!(
        place(&s, 10.0, 10.0),
        (None, false),
        "no mapping published yet"
    );
}

#[test]
fn shape_tests_match_the_compositor_outlines() {
    let b = [100.0, 100.0];
    let rounded = Shape::Rectangle { radius: 20.0 };
    assert!(in_shape(rounded, b, [0.5, 0.5]));
    assert!(!in_shape(rounded, b, [0.01, 0.01]), "a rounded corner");
    assert!(in_shape(Shape::Rectangle { radius: 0.0 }, b, [0.01, 0.01]));
    assert!(in_shape(Shape::Ellipse, [200.0, 100.0], [0.95, 0.5]));
    assert!(!in_shape(Shape::Ellipse, [200.0, 100.0], [0.95, 0.1]));
    assert!(in_shape(Shape::Triangle, b, [0.5, 0.9]));
    assert!(!in_shape(Shape::Triangle, b, [0.05, 0.1]), "beside the tip");
    assert!(in_shape(Shape::Arrow, b, [0.95, 0.5]), "the tip");
    assert!(in_shape(Shape::Arrow, b, [0.1, 0.5]), "the shaft");
    assert!(!in_shape(Shape::Arrow, b, [0.1, 0.05]), "above the shaft");
}

/// A display whose content stands still sends no frames: its node republishes the
/// last frame's mapping every tick, `frame_time` stays old, and the point is still
/// drawn. A cell nobody publishes to any more stays stale (owner's Mac take
/// 2026-12-15: every position of a still screen was written hidden).
#[test]
fn a_republished_mapping_of_a_still_screen_stays_fresh_and_a_stopped_one_goes_stale() {
    let mapping = PictureMapping::new(
        Timestamp::from_nanos(0),
        [0.0, 0.0],
        [1.0, 1.0],
        Size::new(1920, 1080),
    );
    let cell = MappingCell::new();
    cell.publish(Some(mapping));
    let s = Snapshot::new(
        [(
            plain([0.0, 0.0], [1920.0, 1080.0]),
            Some(LayerSource {
                cell: cell.clone(),
                moves_pixels: false,
            }),
        )],
        CANVAS,
        CANVAS,
        false,
    );
    assert_eq!(
        place(&s, 10.0, 10.0),
        (Some([10.0, 10.0]), false),
        "never republished"
    );

    // A frame-less tick: the same mapping, its frame time unchanged.
    cell.publish(Some(mapping));
    assert_eq!(place(&s, 10.0, 10.0), (Some([10.0, 10.0]), true));
    let later = |s: &Snapshot, ms: u64| {
        s.place(
            DesktopPoint::new(10.0, 10.0),
            NOW + Duration::from_millis(ms),
            STALE,
        )
        .v
    };
    assert!(later(&s, 20), "within two frames of the last publish");
    // The capture stopped: no more publishes.
    assert!(!later(&s, 100), "stale two frames after the last publish");
    cell.publish(Some(mapping));
    assert!(later(&s, 120), "a publish again makes it fresh");
}
