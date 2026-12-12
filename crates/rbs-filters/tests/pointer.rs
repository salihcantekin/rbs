//! The pointer host service (spec `video-filters.md`, "Host service: pointer";
//! ADR-0165 decision 3) on a test pointer type, a scripted input backend and a mapping
//! cell. Ticks are driven on the calling thread at 60 fps from time 0, and every input
//! event is stamped by the test, so nothing depends on real time (ADR-0032). Skips
//! without a GPU adapter.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Test code.

mod common;

use std::sync::Arc;

use rbs_capture::{Cover, MappingCell};
use rbs_core::media::PixelFormat;
use rbs_filters::conformance::{Picture, Rig};
use rbs_filters::{FilterType, PointerFeed, Values};
use rbs_input::InputMonitor;

use common::pointer::{LIFE_NS, RingType, Scripted, mapping};

struct Setup {
    ty: RingType,
    rig: Rig,
    script: Scripted,
    monitor: InputMonitor,
    cell: MappingCell,
}

fn setup(fail_start: bool) -> Option<Setup> {
    let ctx = common::gpu()?;
    let script = Scripted::default();
    script.0.lock().unwrap().1 = fail_start;
    let monitor = InputMonitor::new(Box::new(script.clone()));
    let cell = MappingCell::new();
    cell.publish(Some(mapping(Cover::Clear)));
    let ring = RingType::default();
    let ty: Arc<dyn FilterType> = Arc::new(ring.clone());
    let values = Values::defaults(ty.as_ref());
    let feed = PointerFeed::new(monitor.clone(), cell.clone());
    let mut rig = Rig::with_pointer(ctx, ty, values, Some([8, 8]), feed).unwrap();
    // An sRGB-encoded input, so a passed-through frame is told apart by its format.
    rig.set_input(Picture::solid(8, 8, [0.0, 0.5, 0.0, 1.0]).encoded());
    // The first tick starts the schedule; frames flow from the second.
    rig.tick();
    Some(Setup {
        ty: ring,
        rig,
        script,
        monitor,
        cell,
    })
}

fn format(rig: &Rig) -> Option<PixelFormat> {
    rig.output_format().map(|f| f.pixel_format)
}

/// Ticks until the tick's time is past `ns` (60 fps).
fn tick_past(rig: &mut Rig, ns: u64) {
    for _ in 0..100 {
        rig.tick();
        if rig.last_time().as_nanos() > ns {
            return;
        }
    }
    panic!("never reached {ns} ns");
}

#[test]
fn idle_passes_the_input_through_and_a_click_draws() {
    let Some(Setup {
        ty,
        mut rig,
        script,
        monitor,
        ..
    }) = setup(false)
    else {
        return;
    };
    assert!(monitor.is_running(), "subscribed in prepare");
    rig.tick();
    assert_eq!(
        format(&rig),
        Some(PixelFormat::Rgba8),
        "idle: the input itself"
    );
    let idle_key = rig.output_key();
    rig.tick();
    assert_eq!(
        rig.output_key(),
        idle_key,
        "an unchanged idle input is not republished"
    );

    let at = rig.last_time().as_nanos() + 1;
    script.click(at, 102.0, 53.0);
    script.point(at, 104.0, 55.0);
    tick_past(&mut rig, at);
    assert_eq!(
        format(&rig),
        Some(PixelFormat::Rgba16Float),
        "drawing: the type's pass"
    );
    let (picture, _, _) = rig.output().expect("a drawn frame");
    assert_eq!(picture.at(0, 0), [1.0, 0.0, 0.0, 1.0]);
    let s = ty.seen();
    assert_eq!(s.clicks, 1);
    assert_eq!(s.first, Some([2.0, 3.0]), "in picture pixels");
    assert_eq!(s.pointer, Some([4.0, 5.0]));

    // A still input animates: each live tick is a new picture.
    let key = rig.output_key();
    rig.tick();
    assert_ne!(
        rig.output_key(),
        key,
        "a live effect redraws an unchanged input"
    );

    // After the ring's life the input goes out once more, then the node idles.
    tick_past(&mut rig, at + LIFE_NS);
    assert_eq!(
        format(&rig),
        Some(PixelFormat::Rgba8),
        "the last frame is the input"
    );
    let key = rig.output_key();
    rig.tick();
    assert_eq!(rig.output_key(), key);

    rig.disable_filter().unwrap();
    assert!(!monitor.is_running(), "unsubscribed in release");
}

#[test]
fn clicks_outside_the_picture_or_over_a_covering_window_are_dropped() {
    let Some(Setup {
        ty,
        mut rig,
        script,
        cell,
        ..
    }) = setup(false)
    else {
        return;
    };
    rig.tick();
    let at = rig.last_time().as_nanos() + 1;
    script.click(at, 10.0, 10.0);
    tick_past(&mut rig, at);
    assert_eq!(ty.seen().clicks, 0, "outside the picture");
    assert_eq!(format(&rig), Some(PixelFormat::Rgba8));

    cell.publish(Some(mapping(Cover::Covered)));
    let at = rig.last_time().as_nanos() + 1;
    script.click(at, 102.0, 53.0);
    script.point(at, 102.0, 53.0);
    tick_past(&mut rig, at);
    let s = ty.seen();
    assert_eq!((s.clicks, s.pointer), (0, None), "covered");
    assert_eq!(format(&rig), Some(PixelFormat::Rgba8));
}

#[test]
fn a_failed_subscription_is_counted_and_the_node_passes_through() {
    let Some(Setup {
        mut rig, monitor, ..
    }) = setup(true)
    else {
        return;
    };
    assert!(!monitor.is_running());
    assert_eq!(rig.stats.pointer_faults(), 1);
    rig.tick();
    assert_eq!(format(&rig), Some(PixelFormat::Rgba8));
    assert_eq!(rig.filter_health().map(|h| h.0), Some(0), "not an error");
}

#[test]
fn without_a_feed_a_pointer_type_passes_through() {
    let Some(ctx) = common::gpu() else {
        return;
    };
    let ty: Arc<dyn FilterType> = Arc::new(RingType::default());
    let values = Values::defaults(ty.as_ref());
    let mut rig = Rig::new(ctx, ty, values, Some([8, 8])).unwrap();
    rig.set_input(Picture::solid(8, 8, [0.0, 0.5, 0.0, 1.0]).encoded());
    rig.tick();
    rig.tick();
    assert_eq!(format(&rig), Some(PixelFormat::Rgba8));
    assert_eq!(rig.stats.pointer_faults(), 0);
}

#[test]
fn a_pointer_type_passes_the_type_checks_with_the_pointer_prelude() {
    let problems = rbs_filters::conformance::check_type(&RingType::default());
    assert!(problems.is_empty(), "{problems:?}");
}

#[test]
fn clicks_before_the_first_mapping_are_dropped_not_kept() {
    let Some(ctx) = common::gpu() else {
        return;
    };
    let script = Scripted::default();
    let monitor = InputMonitor::new(Box::new(script.clone()));
    let cell = MappingCell::new();
    let ring = RingType::default();
    let ty: Arc<dyn FilterType> = Arc::new(ring.clone());
    let values = Values::defaults(ty.as_ref());
    let feed = PointerFeed::new(monitor, cell.clone());
    let mut rig = Rig::with_pointer(ctx, ty, values, Some([8, 8]), feed).unwrap();
    rig.set_input(Picture::solid(8, 8, [0.0, 0.5, 0.0, 1.0]).encoded());
    rig.tick();
    rig.tick();
    let at = rig.last_time().as_nanos() + 1;
    script.click(at, 102.0, 53.0);
    tick_past(&mut rig, at);
    cell.publish(Some(mapping(Cover::Clear)));
    rig.tick();
    assert_eq!(ring.seen().clicks, 0, "not mapped with the later mapping");
    assert_eq!(format(&rig), Some(PixelFormat::Rgba8));
}

/// A rig of a built-in pointer type with these values, its input and its feed.
fn built_in(ty: &'static dyn FilterType, values: &[(&str, rbs_filters::Value)]) -> Option<Setup2> {
    let ctx = common::gpu()?;
    let script = Scripted::default();
    let monitor = InputMonitor::new(Box::new(script.clone()));
    let cell = MappingCell::new();
    cell.publish(Some(mapping(Cover::Clear)));
    let values = Values::defaults(ty)
        .with(ty, values.iter().copied())
        .unwrap();
    let region = rbs_capture::RegionCell::new();
    let feed = PointerFeed::new(monitor, cell).with_region(region.clone());
    let mut rig = Rig::with_pointer(ctx, Arc::new(ty), values, Some([8, 8]), feed).unwrap();
    rig.set_input(Picture::solid(8, 8, [0.0, 0.5, 0.0, 1.0]).encoded());
    rig.tick();
    Some(Setup2 {
        rig,
        script,
        region,
    })
}

struct Setup2 {
    rig: Rig,
    script: Scripted,
    region: rbs_capture::RegionCell,
}

#[test]
fn click_rings_draw_a_ring_in_the_button_colour() {
    use rbs_filters::Value;
    let Some(Setup2 {
        mut rig, script, ..
    }) = built_in(
        &rbs_filters::ClickRings,
        &[
            ("left_color", Value::Color([255, 0, 0, 255])),
            ("radius", Value::Number(4.0)),
            ("width", Value::Number(4.0)),
        ],
    )
    else {
        return;
    };
    rig.tick();
    let at = rig.last_time().as_nanos() + 1;
    script.click(at, 104.0, 54.0);
    tick_past(&mut rig, at);
    assert_eq!(
        format(&rig),
        Some(PixelFormat::Rgba8),
        "no ring before a frame at or after the click"
    );
    // The ring starts with the first frame stamped at or after the click.
    rig.set_input(Picture::solid(8, 8, [0.0, 0.5, 0.0, 1.0]).encoded());
    rig.tick();
    assert_eq!(format(&rig), Some(PixelFormat::Rgba16Float), "drawing");
    let (picture, _, _) = rig.output().expect("a drawn frame");
    let reddest = (0..8)
        .flat_map(|y| (0..8).map(move |x| (x, y)))
        .map(|(x, y)| picture.at(x, y)[0])
        .fold(0.0_f32, f32::max);
    assert!(reddest > 0.5, "a red ring: {reddest}");
}

#[test]
fn the_pointer_halo_covers_the_pointer() {
    use rbs_filters::Value;
    let Some(Setup2 {
        mut rig, script, ..
    }) = built_in(
        &rbs_filters::PointerHalo,
        &[("color", Value::Color([255, 0, 0, 255]))],
    )
    else {
        return;
    };
    rig.tick();
    assert_eq!(format(&rig), Some(PixelFormat::Rgba8), "no pointer yet");
    let at = rig.last_time().as_nanos() + 1;
    script.point(at, 104.0, 55.0);
    tick_past(&mut rig, at);
    let (picture, _, _) = rig.output().expect("a drawn frame");
    let p = picture.at(4, 5);
    assert!(p[0] > 0.99 && p[1] < 0.01, "red at the pointer: {p:?}");
}

#[test]
fn the_laser_look_draws_a_red_dot_whatever_the_colour() {
    use rbs_filters::Value;
    let Some(Setup2 {
        mut rig, script, ..
    }) = built_in(
        &rbs_filters::PointerHalo,
        &[
            ("color", Value::Color([0, 0, 255, 255])),
            ("size", Value::Number(12.0)),
            ("style", Value::Choice(1)),
        ],
    )
    else {
        return;
    };
    rig.tick();
    let at = rig.last_time().as_nanos() + 1;
    script.point(at, 104.0, 55.0);
    tick_past(&mut rig, at);
    let (picture, _, _) = rig.output().expect("a drawn frame");
    let p = picture.at(4, 5);
    assert!(
        p[0] > 0.9 && p[2] < 0.9,
        "a red-hot dot at the pointer: {p:?}"
    );
    let far = picture.at(0, 0);
    assert!(far[2] < 0.01, "no blue halo: {far:?}");
}

/// A tool, run by hand: writes the halo and the laser over a 480x270 gradient to
/// `RBS_SHOTS_DIR` as raw linear RGBA f32 files, for the owner's approval of the look
/// (CLAUDE.md rule 16).
///
/// `RBS_SHOTS_DIR=/tmp/shots cargo test -p rbs-filters --test pointer -- --ignored`
#[test]
#[ignore = "a tool: writes pictures for the owner's approval"]
fn laser_and_halo_pictures() {
    use rbs_capture::PictureMapping;
    use rbs_core::media::Size;
    use rbs_core::time::Timestamp;
    use rbs_filters::Value;
    let dir = std::path::PathBuf::from(std::env::var_os("RBS_SHOTS_DIR").expect("RBS_SHOTS_DIR"));
    let Some(ctx) = common::gpu() else { return };
    let (w, h) = (480u32, 270u32);
    let pixels = (0..h)
        .flat_map(|y| {
            (0..w).map(move |x| {
                let (fx, fy) = (x as f32 / w as f32, y as f32 / h as f32);
                [0.15 + 0.5 * fx, 0.2 + 0.4 * fy, 0.45, 1.0]
            })
        })
        .collect();
    let input = Picture {
        width: w,
        height: h,
        pixels,
        srgb8: false,
    };
    for (name, style) in [("halo", 0u8), ("laser", 1)] {
        let script = Scripted::default();
        let monitor = InputMonitor::new(Box::new(script.clone()));
        let cell = MappingCell::new();
        cell.publish(Some(PictureMapping::new(
            Timestamp::ZERO,
            [0.0, 0.0],
            [1.0, 1.0],
            Size::new(w, h),
        )));
        let ty: &'static dyn FilterType = &rbs_filters::PointerHalo;
        let values = Values::defaults(ty)
            .with(ty, [("style", Value::Choice(style))])
            .unwrap();
        let feed = PointerFeed::new(monitor, cell);
        let mut rig =
            Rig::with_pointer(ctx.clone(), Arc::new(ty), values, Some([w, h]), feed).unwrap();
        rig.set_input(input.clone().encoded());
        rig.tick();
        let at = rig.last_time().as_nanos() + 1;
        script.point(at, 240.0, 135.0);
        tick_past(&mut rig, at);
        let (picture, _, _) = rig.output().expect("a drawn frame");
        let bytes: Vec<u8> = picture
            .pixels
            .iter()
            .flatten()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        std::fs::write(dir.join(format!("{name}-{w}x{h}.f32")), bytes).unwrap();
    }
}

/// An 8x8 input whose two left columns are red and the rest green (sRGB-encoded).
fn red_edge_input() -> Picture {
    let mut p = Picture::solid(8, 8, [0.0, 0.5, 0.0, 1.0]).encoded();
    for y in 0..8 {
        for x in 0..2 {
            p.pixels[y * 8 + x] = [1.0, 0.0, 0.0, 1.0];
        }
    }
    p
}

#[test]
fn pointer_zoom_passes_through_when_off_and_shows_the_view_when_on_and_idles_when_still() {
    use rbs_filters::Value;
    let Some(Setup2 {
        mut rig, script, ..
    }) = built_in(
        &rbs_filters::PointerZoom,
        &[
            ("zoomed", Value::Toggle(false)),
            ("zoom", Value::Number(2.0)),
            ("zoom_time", Value::Number(0.0)),
        ],
    )
    else {
        return;
    };
    rig.set_input(red_edge_input());
    let at = rig.last_time().as_nanos() + 1;
    script.point(at, 107.0, 54.0);
    tick_past(&mut rig, at);
    assert_eq!(
        format(&rig),
        Some(PixelFormat::Rgba8),
        "off: the input itself"
    );

    let ty: &'static dyn FilterType = &rbs_filters::PointerZoom;
    let on = Values::defaults(ty)
        .with(
            ty,
            [
                ("zoomed", Value::Toggle(true)),
                ("zoom", Value::Number(2.0)),
                ("zoom_time", Value::Number(0.0)),
            ],
        )
        .unwrap();
    rig.set_values(0, on).unwrap();
    rig.tick();
    rig.tick();
    assert_eq!(
        format(&rig),
        Some(PixelFormat::Rgba16Float),
        "zoomed: drawn"
    );
    let (picture, _, _) = rig.output().expect("a zoomed frame");
    let [r, g, ..] = picture.at(0, 0);
    assert!(
        r < 0.01 && (g - 0.214).abs() < 0.02,
        "the green half fills the view: {r} {g}"
    );

    // A still pointer on a still input reaches zero passes: the output is kept.
    let mut settled = None;
    for _ in 0..200 {
        rig.tick();
        let key = rig.output_key();
        if key == settled {
            return;
        }
        settled = key;
    }
    panic!("a still pointer never stopped drawing");
}

#[test]
fn pointer_zoom_keeps_following_to_the_edge_while_the_pointer_is_off_the_picture() {
    use rbs_filters::Value;
    let ty: &'static dyn FilterType = &rbs_filters::PointerZoom;
    let Some(Setup2 {
        mut rig, script, ..
    }) = built_in(
        ty,
        &[
            ("zoomed", Value::Toggle(true)),
            ("zoom", Value::Number(2.0)),
            ("zoom_time", Value::Number(0.0)),
            ("follow_time", Value::Number(0.05)),
        ],
    )
    else {
        return;
    };
    rig.set_input(red_edge_input());
    // Inside the picture, on its left side: the view sits at the left.
    let at = rig.last_time().as_nanos() + 1;
    script.point(at, 101.0, 54.0);
    tick_past(&mut rig, at);
    for _ in 0..20 {
        rig.tick();
    }
    let (left, _, _) = rig.output().expect("a zoomed frame");
    let left = left.at(0, 0);
    // The pointer leaves the picture to the right (desktop x 400, far outside): the
    // view slides to the picture's right edge.
    let at = rig.last_time().as_nanos() + 1;
    script.point(at, 400.0, 54.0);
    tick_past(&mut rig, at);
    for _ in 0..40 {
        rig.tick();
    }
    let (right, _, _) = rig.output().expect("a zoomed frame");
    assert_ne!(
        left,
        right.at(0, 0),
        "the view followed the pointer off the picture"
    );
}

#[test]
fn pointer_zoom_works_on_the_sources_region_not_the_whole_picture() {
    use rbs_filters::Value;
    let ty: &'static dyn FilterType = &rbs_filters::PointerZoom;
    let Some(Setup2 {
        mut rig,
        script,
        region,
    }) = built_in(
        ty,
        &[
            ("zoomed", Value::Toggle(true)),
            ("zoom", Value::Number(2.0)),
            ("zoom_time", Value::Number(0.0)),
            ("follow_time", Value::Number(0.05)),
        ],
    )
    else {
        return;
    };
    // The source shows the right half (4 columns cut from the left); columns 4 and 5,
    // the region's first two, are red.
    region.set([4, 0, 0, 0]);
    let mut input = Picture::solid(8, 8, [0.0, 0.5, 0.0, 1.0]).encoded();
    for y in 0..8 {
        for x in 4..6 {
            input.pixels[y * 8 + x] = [1.0, 0.0, 0.0, 1.0];
        }
    }
    rig.set_input(input);
    // The pointer is at the picture's left edge, outside the region: the view stays
    // inside the region, at its left edge, so the region's first pixels are red.
    let at = rig.last_time().as_nanos() + 1;
    script.point(at, 100.5, 54.0);
    tick_past(&mut rig, at);
    for _ in 0..40 {
        rig.tick();
    }
    let (picture, _, _) = rig.output().expect("a zoomed frame");
    // The region is on screen at the right half of the output (its own pixels 4..8);
    // the view's first columns (red) fill it.
    let [r, g, ..] = picture.at(6, 0);
    assert!(
        r > 0.9 && g < 0.1,
        "the view starts at the region's left edge: {r} {g}"
    );
}

fn linear(v: f32) -> f32 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

/// A 40x20 picture whose red channel is its column (`x / 40`), sRGB-encoded.
fn column_input() -> Picture {
    let mut p = Picture::solid(40, 20, [0.0, 0.0, 0.0, 1.0]).encoded();
    for y in 0..20 {
        for x in 0..40 {
            p.pixels[y * 40 + x] = [x as f32 / 40.0, 0.0, 0.0, 1.0];
        }
    }
    p
}

/// The compositor shows only the crop rectangle of the filter's output (flatten merges
/// the source region and the item crop into one UV rectangle). With a crop of the left
/// 20 columns of a 40-column picture, the zoomed view must stay inside the other 20,
/// wherever the pointer is (owner test, 2026-11-28: the left of the monitor showed).
#[test]
fn pointer_zoom_only_shows_pixels_from_inside_the_crop_wherever_the_pointer_is() {
    use rbs_core::media::Size;
    use rbs_filters::Value;
    let Some(ctx) = common::gpu() else { return };
    let ty: &'static dyn FilterType = &rbs_filters::PointerZoom;
    let values = Values::defaults(ty)
        .with(
            ty,
            [
                ("zoomed", Value::Toggle(true)),
                ("zoom", Value::Number(2.0)),
                ("zoom_time", Value::Number(0.0)),
                ("follow_time", Value::Number(0.05)),
            ],
        )
        .unwrap();
    for (name, pointer_x, first, last) in [
        // Left of the crop, on the picture: the view sits at the crop's left edge.
        ("left of the crop", 105.0, 20.0, 30.0),
        // Far left, off the picture (another monitor).
        ("off the picture", -400.0, 20.0, 30.0),
        // Right edge.
        ("right edge", 139.5, 30.0, 40.0),
    ] {
        let script = Scripted::default();
        let monitor = InputMonitor::new(Box::new(script.clone()));
        let cell = MappingCell::new();
        cell.publish(Some(rbs_capture::PictureMapping::new(
            rbs_core::time::Timestamp::ZERO,
            [100.0, 50.0],
            [1.0, 1.0],
            Size::new(40, 20),
        )));
        let region = rbs_capture::RegionCell::new();
        region.set([20, 0, 0, 0]);
        let feed = PointerFeed::new(monitor, cell).with_region(region);
        let mut rig =
            Rig::with_pointer(ctx.clone(), Arc::new(ty), values, Some([40, 20]), feed).unwrap();
        rig.set_input(column_input());
        rig.tick();
        let at = rig.last_time().as_nanos() + 1;
        script.point(at, pointer_x, 60.0);
        tick_past(&mut rig, at);
        for _ in 0..60 {
            rig.tick();
        }
        let (picture, _, _) = rig.output().expect("a zoomed frame");
        // The first and the last visible column of the crop rectangle (20..40).
        let src = |x: u32| {
            let r = picture.at(x, 10)[0];
            // Invert the encoding of the input to get the source column.
            (0..40)
                .map(|c| (c, (linear(c as f32 / 40.0) - r).abs()))
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .unwrap()
                .0 as f32
        };
        let (a, b) = (src(20), src(39));
        assert!(
            (a - first).abs() <= 1.0 && (b - (last - 0.5)).abs() <= 1.5,
            "{name}: the crop shows source columns {a}..{b}, wanted {first}..{last}"
        );
        for x in 20..40 {
            assert!(
                src(x) >= 19.0,
                "{name}: output column {x} shows source column {} outside the crop",
                src(x)
            );
        }
    }
}
