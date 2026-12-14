//! The cursor file format (ADR-0247 decision 5): a golden file, a round trip and the
//! reader rules.

#![allow(clippy::expect_used)]

use std::io::Cursor;

use rbs_cursor::{Button, Header, Line, Position, ReadError, Reader, ShapeDef, Writer};

fn header() -> Header {
    Header {
        canvas: "main".into(),
        size: [1920, 1080],
        frame_duration: "1001/60000".into(),
    }
}

fn at(x: f64, y: f64, v: bool) -> Position {
    Position { x, y, v }
}

fn sample() -> Vec<Line> {
    vec![
        Line::ShapeDef(ShapeDef {
            id: "s1".into(),
            png: "s1.png".into(),
            size: [28.0, 40.0],
            hot: [5.0, 5.0],
            scale: 2.0,
            name: Some("arrow".into()),
            invert: false,
        }),
        Line::Shape {
            t: 0,
            id: "s1".into(),
        },
        Line::Move {
            t: 0,
            at: at(100.0, 200.5, true),
        },
        Line::Move {
            t: 4_000_000,
            at: at(101.25, 200.75, true),
        },
        Line::Down {
            t: 5_000_000,
            button: Button::Left,
            at: at(101.25, 200.75, true),
        },
        Line::Up {
            t: 90_000_000,
            button: Button::Left,
            at: at(101.25, 200.75, true),
        },
        Line::Wheel {
            t: 120_000_000,
            delta: [0.0, -1.0],
            at: at(101.25, 200.75, true),
        },
        Line::Move {
            t: 124_000_000,
            at: at(1919.99, 0.0, false),
        },
        Line::Hidden {
            t: 130_000_000,
            hidden: true,
        },
        Line::Gap {
            t: 132_000_000,
            n: 3,
        },
    ]
}

fn write(lines: &[Line]) -> String {
    let mut w = Writer::new(Vec::new(), &header()).expect("header");
    for line in lines {
        w.line(line).expect("line");
    }
    String::from_utf8(w.into_inner()).expect("utf8")
}

fn read(text: &str) -> Result<(Header, Vec<Line>), ReadError> {
    let reader = Reader::new(Cursor::new(text.as_bytes()))?;
    let header = reader.header().clone();
    let lines = reader.collect::<Result<Vec<_>, _>>()?;
    Ok((header, lines))
}

#[test]
fn the_writer_matches_the_golden_file() {
    let golden = include_str!("golden/sample.cursor.jsonl");
    let text = write(&sample());
    if std::env::var_os("RBS_BLESS").is_some() {
        std::fs::write(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/golden/sample.cursor.jsonl"
            ),
            &text,
        )
        .expect("bless");
        return;
    }
    assert_eq!(text, golden);
}

#[test]
fn a_written_file_reads_back_equal() {
    let (read_header, lines) = read(&write(&sample())).expect("read");
    assert_eq!(read_header, header());
    assert_eq!(lines, sample());
}

#[test]
fn positions_are_rounded_to_a_hundredth() {
    let text = write(&[Line::Move {
        t: 1,
        at: at(10.004_9, 20.126, true),
    }]);
    let (_, lines) = read(&text).expect("read");
    assert_eq!(
        lines,
        vec![Line::Move {
            t: 1,
            at: at(10.0, 20.13, true)
        }]
    );
}

#[test]
fn unknown_kinds_and_keys_are_ignored_and_a_cut_last_line_is_skipped() {
    let mut text = write(&[Line::Move {
        t: 1,
        at: at(1.0, 2.0, true),
    }]);
    text.push_str("{\"t\":2,\"future\":true}\n");
    text.push_str("{\"t\":3,\"x\":4,\"y\":5,\"v\":false,\"extra\":1}\n");
    text.push_str("{\"t\":4,\"x\":6,\"y\""); // cut by a crash
    let (_, lines) = read(&text).expect("read");
    assert_eq!(
        lines,
        vec![
            Line::Move {
                t: 1,
                at: at(1.0, 2.0, true)
            },
            Line::Move {
                t: 3,
                at: at(4.0, 5.0, false)
            },
        ]
    );
}

#[test]
fn a_click_without_v_takes_the_last_positions_v() {
    let mut text = write(&[Line::Move {
        t: 1,
        at: at(1.0, 2.0, false),
    }]);
    text.push_str("{\"t\":2,\"down\":\"right\",\"x\":1,\"y\":2}\n");
    let (_, lines) = read(&text).expect("read");
    assert_eq!(
        lines[1],
        Line::Down {
            t: 2,
            button: Button::Right,
            at: at(1.0, 2.0, false)
        }
    );
}

#[test]
fn a_newer_format_and_other_files_are_refused() {
    let newer = "{\"kind\":\"rbs-cursor\",\"format\":2,\"canvas\":\"main\",\"size\":[1,1],\"frame_duration\":\"1/30\"}\n";
    assert!(matches!(read(newer), Err(ReadError::Format(2))));
    assert!(matches!(read(""), Err(ReadError::NotCursor)));
    assert!(matches!(
        read("{\"kind\":\"other\"}\n"),
        Err(ReadError::NotCursor)
    ));
    let bad_move = format!("{}{{\"t\":1,\"x\":\"a\",\"y\":2,\"v\":true}}\n", write(&[]));
    assert!(matches!(
        read(&bad_move),
        Err(ReadError::Field { line: 2, key: "x" })
    ));
}
