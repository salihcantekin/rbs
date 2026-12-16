#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::time::Duration;

use rbs_core::timing::FrameRate;
use rbs_manifest::Pause;

use super::*;
use crate::draw::Image;

const MS: u64 = 1_000_000;

/// 1920x1080 at 50 fps (20 ms pictures), 1 s long.
fn size() -> LayerSize {
    LayerSize::for_duration(1920, 1080, FrameRate::FPS_50, 1_000 * MS)
}

fn timeline(lines: &str) -> Timeline {
    let file = format!(
        "{{\"kind\":\"rbs-cursor\",\"format\":1,\"canvas\":\"main\",\"size\":[1920,1080],\"frame_duration\":\"1/50\"}}\n{lines}"
    );
    Timeline::read(file.as_bytes()).unwrap()
}

/// A 4x4 point white square shape at scale 1, hot spot at its top-left.
fn square() -> (String, Image) {
    let def = "{\"shape_def\":\"s1\",\"png\":\"s1.png\",\"size\":[4.0,4.0],\"hot\":[0.0,0.0],\"scale\":1.0,\"invert\":false}\n{\"shape\":\"s1\",\"t\":0}\n";
    let image = Image {
        width: 4,
        height: 4,
        rgba: [255u8, 255, 255, 255].repeat(16),
    };
    (def.to_owned(), image)
}

fn layer(lines: &str, style: Style, clock: FileClock) -> Layer {
    let (def, image) = square();
    let t = timeline(&format!("{def}{lines}"));
    Layer::new(t, vec![Some(image)], style, clock, size())
}

#[test]
fn picture_times_are_exact_and_the_length_is_the_nearest_whole_frame() {
    let s = LayerSize::for_duration(1920, 1080, FrameRate::FPS_59_94, 1_000 * MS);
    assert_eq!(s.frames, 60, "59.94 pictures in a second round to 60");
    // The owner's take (2026-12-16): a 599-frame master at 30 fps whose manifest says
    // 19.978 s. Rounding up made the layer a frame longer than the master.
    let take = LayerSize::for_duration(1920, 1080, FrameRate::FPS_30, 19_978_378_000);
    assert_eq!(take.frames, 599);
    assert_eq!(s.time_ns(1), 16_683_333);
    assert_eq!(
        s.time_ns(60_000),
        1_001_000_000_000,
        "no accumulated rounding"
    );
    assert_eq!(size().frames, 50);
}

#[test]
fn the_clock_skips_paused_spans() {
    // Paused from 300 ms to 800 ms of master time; the files join at 300 ms.
    let pause = Pause {
        at_file_ns: 300 * MS,
        from_ns: 300 * MS,
        to_ns: 800 * MS,
        join_error_ns: None,
    };
    let clock = FileClock::new(100 * MS, &[pause]);
    assert_eq!(clock.master_ns(0), 100 * MS, "start offset");
    assert_eq!(clock.master_ns(199 * MS), 299 * MS);
    assert_eq!(
        clock.master_ns(200 * MS),
        800 * MS,
        "the join shows the time after the pause"
    );
    assert_eq!(clock.master_ns(300 * MS), 900 * MS);
}

#[test]
fn a_still_pointer_keeps_one_state_and_motion_changes_it() {
    let l = layer(
        "{\"t\":0,\"x\":100.0,\"y\":100.0,\"v\":true}\n{\"t\":500000000,\"x\":110.0,\"y\":100.0,\"v\":true}\n{\"t\":504000000,\"x\":114.0,\"y\":100.0,\"v\":true}\n",
        Style::default(),
        FileClock::default(),
    );
    assert_eq!(l.state(0), l.state(24), "still until 500 ms");
    assert_ne!(l.state(24), l.state(25));
    assert_eq!(
        l.state(25).cursor,
        Some((440, 400, 0)),
        "quarter pixels, shape 0"
    );
}

#[test]
fn grid_samples_are_interpolated_but_a_jump_after_stillness_is_not() {
    let t = timeline(
        "{\"t\":0,\"x\":0.0,\"y\":0.0,\"v\":true}\n{\"t\":4000000,\"x\":8.0,\"y\":0.0,\"v\":true}\n{\"t\":100000000,\"x\":50.0,\"y\":0.0,\"v\":true}\n",
    );
    assert_eq!(t.position(2 * MS), Some(([4.0, 0.0], true)));
    assert_eq!(
        t.position(50 * MS),
        Some(([8.0, 0.0], true)),
        "still, then a jump"
    );
    assert_eq!(t.moved_at(50 * MS), Some(4 * MS));
}

#[test]
fn hidden_invisible_and_still_cursors_draw_nothing() {
    let lines = "{\"t\":0,\"x\":10.0,\"y\":10.0,\"v\":true}\n{\"t\":100000000,\"x\":10.0,\"y\":10.0,\"v\":false}\n{\"t\":200000000,\"x\":12.0,\"y\":10.0,\"v\":true}\n{\"hidden\":true,\"t\":300000000}\n{\"hidden\":false,\"t\":400000000}\n";
    let l = layer(lines, Style::default(), FileClock::default());
    assert!(l.state(0).cursor.is_some());
    assert!(l.state(5).cursor.is_none(), "v false (covered)");
    assert!(l.state(10).cursor.is_some());
    assert!(l.state(15).cursor.is_none(), "the OS hid it");
    assert!(l.state(20).cursor.is_some());

    let still = Style {
        hide_when_still: Some(Duration::from_millis(500)),
        ..Style::default()
    };
    let l = layer(lines, still, FileClock::default());
    assert!(l.state(20).cursor.is_some(), "moved at 200 ms");
    assert!(l.state(35).cursor.is_none(), "still for 500 ms at 700 ms");

    let none = Style {
        opacity: 0.0,
        ..Style::default()
    };
    assert!(
        layer(lines, none, FileClock::default())
            .state(0)
            .cursor
            .is_none()
    );
}

#[test]
fn a_press_grows_a_ring_for_its_length_only_when_asked() {
    let lines = "{\"t\":0,\"x\":10.0,\"y\":10.0,\"v\":true}\n{\"t\":100000000,\"down\":\"left\",\"x\":10.0,\"y\":10.0,\"v\":true}\n";
    let rings = Style {
        click_rings: true,
        ..Style::default()
    };
    let l = layer(lines, rings, FileClock::default());
    assert!(l.state(4).rings.is_empty());
    assert_eq!(l.state(5).rings, vec![(40, 40, 0)]);
    assert_eq!(l.state(10).rings, vec![(40, 40, 250)]);
    assert!(l.state(25).rings.is_empty(), "400 ms later it is gone");
    // The default draws no rings: the Click rings filter is the way to show clicks.
    assert!(
        layer(lines, Style::default(), FileClock::default())
            .state(5)
            .rings
            .is_empty()
    );
}

#[test]
fn the_arrow_stands_in_for_a_missing_shape_or_on_request() {
    let lines = "{\"t\":0,\"x\":10.0,\"y\":10.0,\"v\":true}\n";
    let (def, _) = square();
    let missing = Layer::new(
        timeline(&format!("{def}{lines}")),
        vec![None],
        Style::default(),
        FileClock::default(),
        size(),
    );
    assert_eq!(missing.state(0).cursor.unwrap().2, ARROW);
    let arrow = Style {
        shape: ShapeChoice::Arrow,
        ..Style::default()
    };
    assert_eq!(
        layer(lines, arrow, FileClock::default())
            .state(0)
            .cursor
            .unwrap()
            .2,
        ARROW
    );
}

#[test]
fn the_shape_is_drawn_at_its_hot_spot_and_cleared_afterwards() {
    let mut l = layer(
        "{\"t\":0,\"x\":100.0,\"y\":50.0,\"v\":true}\n{\"t\":500000000,\"x\":300.0,\"y\":50.0,\"v\":true}\n",
        Style::default(),
        FileClock::default(),
    );
    let first = l.state(0);
    l.draw(&first).unwrap();
    // 1080 lines: one pixel per point, so the 4-point square covers 100..104.
    assert_eq!(l.canvas.pixel(101, 51), [255, 255, 255, 255]);
    assert_eq!(l.canvas.pixel(99, 51)[3], 0);
    assert_eq!(l.canvas.pixel(105, 51)[3], 0);
    let moved = l.state(25);
    l.draw(&moved).unwrap();
    assert_eq!(l.canvas.pixel(101, 51)[3], 0, "the old place is cleared");
    assert_eq!(l.canvas.pixel(301, 51), [255, 255, 255, 255]);
}

#[test]
fn size_and_opacity_scale_around_the_hot_spot() {
    let style = Style {
        size: 2.0,
        opacity: 0.5,
        ..Style::default()
    };
    let mut l = layer(
        "{\"t\":0,\"x\":100.0,\"y\":50.0,\"v\":true}\n",
        style,
        FileClock::default(),
    );
    let s = l.state(0);
    l.draw(&s).unwrap();
    assert_eq!(
        l.canvas.pixel(106, 56),
        [255, 255, 255, 128],
        "8 pixels wide, half opaque"
    );
    assert_eq!(l.canvas.pixel(109, 56)[3], 0);
}

#[test]
fn the_arrow_is_black_inside_with_a_light_edge() {
    let (image, size, hot) = crate::draw::arrow(4.0);
    assert_eq!((image.width, image.height), (56, 88));
    assert_eq!((size, hot), ([14.0, 22.0], [1.0, 1.0]));
    let at = |x: u32, y: u32| {
        let i = (y as usize * image.width as usize + x as usize) * 4;
        [image.rgba[i], image.rgba[i + 3]]
    };
    assert_eq!(at(14, 40), [0, 255], "inside: black, opaque");
    assert_eq!(at(4, 40)[0], 255, "at the edge: white");
    assert_eq!(at(50, 80)[1], 0, "outside: transparent");
}
