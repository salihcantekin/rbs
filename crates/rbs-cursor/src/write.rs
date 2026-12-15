//! Writing a cursor file, one line at a time.

use std::io::{self, Write};

use serde_json::{Map, Value, json};

use crate::line::{Header, Line, Position};
use crate::{FORMAT, KIND, round_px};

/// Writes the header on creation and one JSON object per line after it. The caller
/// owns buffering and flushing (the studio host flushes at least once a second).
pub struct Writer<W: Write> {
    out: W,
}

impl<W: Write> Writer<W> {
    /// Writes the header line.
    pub fn new(mut out: W, header: &Header) -> io::Result<Self> {
        let line = json!({
            "kind": KIND,
            "format": FORMAT,
            "canvas": header.canvas,
            "size": header.size,
            "frame_duration": header.frame_duration,
        });
        write_value(&mut out, &line)?;
        Ok(Self { out })
    }

    /// Writes one line.
    pub fn line(&mut self, line: &Line) -> io::Result<()> {
        write_value(&mut self.out, &to_value(line))
    }

    /// Flushes the underlying writer.
    pub fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }

    /// The underlying writer.
    pub fn into_inner(self) -> W {
        self.out
    }
}

fn write_value<W: Write>(out: &mut W, value: &Value) -> io::Result<()> {
    serde_json::to_writer(&mut *out, value).map_err(io::Error::from)?;
    out.write_all(b"\n")
}

fn with_at(mut map: Map<String, Value>, at: &Position) -> Value {
    map.insert("x".into(), json!(round_px(at.x)));
    map.insert("y".into(), json!(round_px(at.y)));
    map.insert("v".into(), json!(at.v));
    Value::Object(map)
}

fn obj(pairs: &[(&str, Value)]) -> Map<String, Value> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), v.clone()))
        .collect()
}

fn to_value(line: &Line) -> Value {
    match line {
        Line::Move { t, at } => with_at(obj(&[("t", json!(t))]), at),
        Line::Down { t, button, at } => with_at(
            obj(&[("t", json!(t)), ("down", json!(button.as_str()))]),
            at,
        ),
        Line::Up { t, button, at } => {
            with_at(obj(&[("t", json!(t)), ("up", json!(button.as_str()))]), at)
        }
        Line::Wheel { t, delta, at } => {
            with_at(obj(&[("t", json!(t)), ("wheel", json!(delta))]), at)
        }
        Line::Shape { t, id } => json!({ "t": t, "shape": id }),
        Line::ShapeDef(def) => {
            let mut map = obj(&[
                ("shape_def", json!(def.id)),
                ("png", json!(def.png)),
                ("size", json!(def.size)),
                ("hot", json!(def.hot)),
                ("scale", json!(def.scale)),
                ("invert", json!(def.invert)),
            ]);
            if let Some(name) = &def.name {
                map.insert("name".into(), json!(name));
            }
            Value::Object(map)
        }
        Line::Hidden { t, hidden } => json!({ "t": t, "hidden": hidden }),
        Line::Gap { t, n } => json!({ "t": t, "gap": n }),
    }
}
