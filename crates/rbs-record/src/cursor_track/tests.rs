#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

//! The writer against a fake input, look and placement on an injected time (ADR-0247
//! Consequences, "Tests"). No thread, no sleep, no file.

use std::cell::{Cell, RefCell};
use std::io;

use rbs_core::time::Timestamp;
use rbs_cursor::{Header, Line, Reader};
use rbs_input::{Button, CursorShape, DesktopPoint, InputEvent, PointerSample, TimedEvent};

use super::writer::{CursorLook, GRID, Place, Placed, PointerInput, ShapeStore, Track, WAKE};

const MS: u64 = 1_000_000;

fn at(ms: u64) -> Timestamp {
    Timestamp::from_nanos(ms * MS)
}

/// A pointer history that keeps the newest `keep` samples, like the monitor's.
#[derive(Default)]
struct FakeInput {
    samples: Vec<PointerSample>,
    keep: usize,
    events: Vec<TimedEvent>,
    dropped: u64,
}

impl FakeInput {
    fn new() -> Self {
        Self {
            keep: 64,
            ..Self::default()
        }
    }
    fn kept(&self) -> &[PointerSample] {
        &self.samples[self.samples.len().saturating_sub(self.keep)..]
    }
    fn move_to(&mut self, ms: u64, x: f64, y: f64) {
        self.samples.push(PointerSample {
            time: at(ms),
            at: DesktopPoint::new(x, y),
        });
    }
    fn click(&mut self, ms: u64, down: bool, x: f64, y: f64) {
        let at_ = DesktopPoint::new(x, y);
        let event = if down {
            InputEvent::ButtonDown {
                button: Button::Left,
                at: at_,
            }
        } else {
            InputEvent::ButtonUp {
                button: Button::Left,
                at: at_,
            }
        };
        self.events.push(TimedEvent {
            time: at(ms),
            event,
        });
    }
}

impl PointerInput for FakeInput {
    fn next_event(&mut self) -> Option<TimedEvent> {
        (!self.events.is_empty()).then(|| self.events.remove(0))
    }
    fn pointer_at(&self, time: Timestamp) -> Option<PointerSample> {
        self.kept().iter().rev().find(|s| s.time <= time).copied()
    }
    fn latest_pointer(&self) -> Option<PointerSample> {
        self.kept().last().copied()
    }
    fn dropped(&self) -> u64 {
        self.dropped
    }
}

/// Desktop = master, with `x >= cover_from` covered (`v: false`).
struct FakePlace {
    cover_from: f64,
}

impl Place for FakePlace {
    fn place(&self, at: DesktopPoint, _: Timestamp) -> Placed {
        Placed {
            at: Some([at.x, at.y]),
            v: at.x < self.cover_from,
        }
    }
}

const OPEN: FakePlace = FakePlace {
    cover_from: f64::INFINITY,
};

#[derive(Default)]
struct FakeLook {
    key: Cell<Option<u64>>,
    hidden: Cell<Option<bool>>,
    reads: Cell<u32>,
}

impl CursorLook for FakeLook {
    fn key(&self) -> Option<u64> {
        self.key.get()
    }
    fn shape(&self) -> Option<CursorShape> {
        self.reads.set(self.reads.get() + 1);
        let key = self.key.get()?;
        Some(CursorShape {
            key,
            size_pt: [2.0, 2.0],
            hot_pt: [0.0, 0.0],
            scale: 1.0,
            width: 2,
            height: 2,
            rgba: vec![255; 16],
            name: Some("arrow"),
            invert: false,
        })
    }
    fn hidden(&self) -> Option<bool> {
        self.hidden.get()
    }
}

#[derive(Default)]
struct FakeStore(RefCell<Vec<String>>);

impl ShapeStore for &FakeStore {
    fn save(&mut self, id: &str, _: &CursorShape) -> io::Result<String> {
        self.0.borrow_mut().push(id.to_owned());
        Ok(format!("{id}.png"))
    }
}

fn header() -> Header {
    Header {
        canvas: "main".into(),
        size: [1920, 1080],
        frame_duration: "1/60".into(),
    }
}

/// Runs ticks every 8 ms from 0 through `until_ms` and returns the lines after the
/// header.
fn run(
    input: &mut FakeInput,
    look: &FakeLook,
    place: &FakePlace,
    store: &FakeStore,
    until_ms: u64,
    mut between: impl FnMut(u64, &mut FakeInput, &FakeLook),
) -> Vec<Line> {
    let mut track = Track::new(Vec::new(), &header(), store, at(0), at(0)).unwrap();
    let wake = WAKE.as_millis() as u64;
    let mut now = wake;
    while now <= until_ms {
        between(now, input, look);
        track.tick(at(now), input, look, place).unwrap();
        now += wake;
    }
    let (bytes, _) = track.finish(place).unwrap();
    Reader::new(bytes.as_slice())
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn moves(lines: &[Line]) -> Vec<(u64, f64, bool)> {
    lines
        .iter()
        .filter_map(|l| match l {
            Line::Move { t, at } => Some((*t, at.x, at.v)),
            _ => None,
        })
        .collect()
}

#[test]
fn motion_at_1000_hz_is_thinned_to_the_4_ms_grid() {
    let mut input = FakeInput::new();
    // Samples arrive as they happen: every 1 ms up to the tick's time.
    let mut next = 0;
    let lines = run(
        &mut input,
        &FakeLook::default(),
        &OPEN,
        &FakeStore::default(),
        104,
        |now, input, _| {
            while next <= now.min(100) {
                input.move_to(next, next as f64, 0.0);
                next += 1;
            }
        },
    );
    let m = moves(&lines);
    assert_eq!(m.len(), 26, "0..=100 ms every 4 ms");
    for (i, (t, x, v)) in m.iter().enumerate() {
        assert_eq!(*t, i as u64 * GRID.as_nanos() as u64);
        assert_eq!(*x, (i * 4) as f64, "the sample at or before the grid time");
        assert!(*v);
    }
}

#[test]
fn a_still_pointer_writes_one_position_and_nothing_more() {
    let mut input = FakeInput::new();
    input.move_to(0, 10.0, 10.0);
    let lines = run(
        &mut input,
        &FakeLook::default(),
        &OPEN,
        &FakeStore::default(),
        2000,
        |_, _, _| {},
    );
    assert_eq!(moves(&lines).len(), 1);
    assert_eq!(lines.len(), 1);
}

#[test]
fn clicks_keep_their_order_between_positions_and_carry_v() {
    let mut input = FakeInput::new();
    input.move_to(0, 10.0, 0.0);
    input.move_to(9, 20.0, 0.0);
    input.click(5, true, 10.0, 0.0);
    input.click(10, false, 900.0, 0.0);
    let place = FakePlace { cover_from: 500.0 };
    let lines = run(
        &mut input,
        &FakeLook::default(),
        &place,
        &FakeStore::default(),
        24,
        |_, _, _| {},
    );
    let kinds: Vec<String> = lines
        .iter()
        .map(|l| match l {
            Line::Move { t, .. } => format!("move {}", t / MS),
            Line::Down { t, at, .. } => format!("down {} {}", t / MS, at.v),
            Line::Up { t, at, .. } => format!("up {} {} {}", t / MS, at.x, at.v),
            other => format!("{other:?}"),
        })
        .collect();
    assert_eq!(
        kinds,
        ["move 0", "down 5 true", "up 10 900 false", "move 12"]
    );
}

#[test]
fn a_covered_point_writes_v_false_and_a_move_back_writes_v_true() {
    let mut input = FakeInput::new();
    input.move_to(0, 100.0, 0.0);
    input.move_to(10, 600.0, 0.0);
    input.move_to(20, 100.0, 0.0);
    let place = FakePlace { cover_from: 500.0 };
    let lines = run(
        &mut input,
        &FakeLook::default(),
        &place,
        &FakeStore::default(),
        40,
        |_, _, _| {},
    );
    let v: Vec<bool> = moves(&lines).iter().map(|m| m.2).collect();
    assert_eq!(v, [true, false, true]);
}

#[test]
fn lost_history_and_dropped_events_write_gaps() {
    let mut input = FakeInput::new();
    input.keep = 2;
    let store = FakeStore::default();
    let mut track = Track::new(Vec::new(), &header(), &store, at(0), at(0)).unwrap();
    // A late wake: 40 ms of 1 ms samples, of which only the last two are kept.
    for ms in 0..40 {
        input.move_to(ms, ms as f64, 0.0);
    }
    input.dropped = 3;
    let look = FakeLook::default();
    track.tick(at(40), &mut input, &look, &OPEN).unwrap();
    let stats = track.stats();
    let (bytes, _) = track.finish(&OPEN).unwrap();
    let lines: Vec<Line> = Reader::new(bytes.as_slice())
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let gaps: Vec<(u64, u64)> = lines
        .iter()
        .filter_map(|l| match l {
            Line::Gap { t, n } => Some((*t / MS, *n)),
            _ => None,
        })
        .collect();
    // Grid times 0..=36 are all older than the two kept samples (38 and 39 ms).
    assert_eq!(gaps[0], (0, 10), "every grid time 0..=36 lost: {gaps:?}");
    assert_eq!(gaps[1].1, 3, "dropped events");
    assert_eq!(stats.gaps, 13);
}

#[test]
fn shapes_are_stored_once_per_key_and_named_by_a_shape_line_on_each_change() {
    let mut input = FakeInput::new();
    let look = FakeLook::default();
    let store = FakeStore::default();
    let lines = run(&mut input, &look, &OPEN, &store, 400, |now, input, look| {
        input.move_to(now - 5, now as f64, 0.0);
        let key = match now {
            0..=100 => 1,
            101..=200 => 2,
            _ => 1,
        };
        look.key.set(Some(key));
    });
    let shapes: Vec<&str> = lines
        .iter()
        .filter_map(|l| match l {
            Line::Shape { id, .. } => Some(id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(shapes, ["s1", "s2", "s1"]);
    assert_eq!(*store.0.borrow(), ["s1", "s2"]);
    assert_eq!(look.reads.get(), 2, "an image is read only for a new key");
    let defs = lines
        .iter()
        .filter(|l| matches!(l, Line::ShapeDef(_)))
        .count();
    assert_eq!(defs, 2);
}

#[test]
fn the_look_is_read_only_after_activity_and_at_most_30_times_a_second() {
    struct Counting(FakeLook, Cell<u32>);
    impl CursorLook for Counting {
        fn key(&self) -> Option<u64> {
            self.1.set(self.1.get() + 1);
            self.0.key()
        }
        fn shape(&self) -> Option<CursorShape> {
            self.0.shape()
        }
        fn hidden(&self) -> Option<bool> {
            self.0.hidden()
        }
    }
    let look = Counting(FakeLook::default(), Cell::new(0));
    look.0.key.set(Some(7));
    let mut input = FakeInput::new();
    let store = FakeStore::default();
    let mut track = Track::new(Vec::new(), &header(), &store, at(0), at(0)).unwrap();
    // One second of motion, then one still second.
    let mut now = 8;
    while now <= 2000 {
        if now <= 1000 {
            input.move_to(now - 1, now as f64, 0.0);
        }
        track.tick(at(now), &mut input, &look, &OPEN).unwrap();
        now += 8;
    }
    let reads = look.1.get();
    assert!(
        (25..=31).contains(&reads),
        "{reads} reads in one moving second"
    );
}

#[test]
fn the_hidden_state_is_written_when_it_changes() {
    let mut input = FakeInput::new();
    let look = FakeLook::default();
    let lines = run(
        &mut input,
        &look,
        &OPEN,
        &FakeStore::default(),
        300,
        |now, input, look| {
            input.move_to(now - 5, now as f64, 0.0);
            look.hidden.set(Some((100..200).contains(&now)));
        },
    );
    let hidden: Vec<bool> = lines
        .iter()
        .filter_map(|l| match l {
            Line::Hidden { hidden, .. } => Some(*hidden),
            _ => None,
        })
        .collect();
    assert_eq!(hidden, [false, true, false]);
}

#[test]
fn paths_sit_beside_the_master_and_a_shape_is_a_png_that_decodes_back() {
    use super::run::{PngShapes, TrackPaths};
    let paths = TrackPaths::beside(std::path::Path::new("/rec/Take 1.mp4"));
    assert_eq!(paths.file, std::path::Path::new("/rec/Take 1.cursor.jsonl"));
    assert_eq!(paths.shapes, std::path::Path::new("/rec/Take 1.cursors"));
    assert_eq!(paths.file_name(), "Take 1.cursor.jsonl");

    let dir = std::env::temp_dir().join(format!("rbs-cursor-shapes-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let shape = FakeLook {
        key: Cell::new(Some(1)),
        ..FakeLook::default()
    }
    .shape()
    .unwrap();
    let name = PngShapes::new(dir.clone()).save("s1", &shape).unwrap();
    assert_eq!(name, "s1.png");
    let decoder = png::Decoder::new(std::io::BufReader::new(
        std::fs::File::open(dir.join(&name)).unwrap(),
    ));
    let mut reader = decoder.read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    assert_eq!((info.width, info.height), (2, 2));
    assert_eq!(&buf[..info.buffer_size()], shape.rgba.as_slice());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_stop_counts_tell_shown_covered_and_hidden_apart() {
    // An empty layer cannot be explained once its cursor file is removed (ADR-0255),
    // so the stop log line counts drawn and undrawn positions and OS hides.
    let mut input = FakeInput::new();
    input.move_to(0, 100.0, 0.0);
    input.move_to(10, 600.0, 0.0);
    input.move_to(20, 100.0, 0.0);
    let look = FakeLook::default();
    look.hidden.set(Some(true));
    let store = FakeStore::default();
    let place = FakePlace { cover_from: 500.0 };
    let mut track = Track::new(Vec::new(), &header(), &store, at(0), at(0)).unwrap();
    track.tick(at(40), &mut input, &look, &place).unwrap();
    let stats = track.stats();
    assert_eq!((stats.shown, stats.not_shown, stats.hidden), (2, 1, 1));
}
