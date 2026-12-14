//! Reading a cursor file.

use std::fmt;
use std::io::BufRead;

use serde_json::{Map, Value};

use crate::line::{Button, Header, Line, Position, ShapeDef};
use crate::{FORMAT, KIND};

/// Why a cursor file cannot be read.
#[derive(Debug)]
pub enum ReadError {
    /// The file could not be read.
    Io(std::io::Error),
    /// The file is empty or its first line is not a cursor header.
    NotCursor,
    /// The header's `format` is higher than this reader knows.
    Format(u64),
    /// A known line kind has a missing or mistyped field (1-based line number).
    Field {
        /// The 1-based line number.
        line: usize,
        /// The key that is missing or has the wrong type.
        key: &'static str,
    },
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReadError::Io(e) => write!(f, "cursor file: {e}"),
            ReadError::NotCursor => f.write_str("not a cursor file"),
            ReadError::Format(n) => write!(f, "cursor file format {n} is newer than {FORMAT}"),
            ReadError::Field { line, key } => write!(f, "cursor file line {line}: bad `{key}`"),
        }
    }
}

impl std::error::Error for ReadError {}

/// Reads the header, then yields lines. Unknown kinds, unknown keys and a last line
/// cut short by a crash are skipped.
pub struct Reader<R: BufRead> {
    lines: std::io::Lines<R>,
    header: Header,
    number: usize,
    last_v: bool,
}

impl<R: BufRead> Reader<R> {
    /// Reads and checks the header line.
    pub fn new(input: R) -> Result<Self, ReadError> {
        let mut lines = input.lines();
        let first = lines
            .next()
            .ok_or(ReadError::NotCursor)?
            .map_err(ReadError::Io)?;
        let value: Value = serde_json::from_str(&first).map_err(|_| ReadError::NotCursor)?;
        let map = value.as_object().ok_or(ReadError::NotCursor)?;
        if map.get("kind").and_then(Value::as_str) != Some(KIND) {
            return Err(ReadError::NotCursor);
        }
        let format = map
            .get("format")
            .and_then(Value::as_u64)
            .ok_or(ReadError::Field {
                line: 1,
                key: "format",
            })?;
        if format > u64::from(FORMAT) {
            return Err(ReadError::Format(format));
        }
        let header = Header {
            canvas: str_field(map, "canvas", 1)?.to_owned(),
            size: pair_u32(map, "size", 1)?,
            frame_duration: str_field(map, "frame_duration", 1)?.to_owned(),
        };
        Ok(Self {
            lines,
            header,
            number: 1,
            last_v: false,
        })
    }

    /// The header.
    pub fn header(&self) -> &Header {
        &self.header
    }

    /// The next known line, `None` at the end.
    pub fn next_line(&mut self) -> Option<Result<Line, ReadError>> {
        loop {
            let text = match self.lines.next()? {
                Ok(text) => text,
                Err(e) => return Some(Err(ReadError::Io(e))),
            };
            self.number += 1;
            // A line cut short by a crash is not JSON: skip it.
            let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            match self.parse(&map) {
                Ok(Some(line)) => return Some(Ok(line)),
                Ok(None) => continue,
                Err(e) => return Some(Err(e)),
            }
        }
    }

    fn at(&mut self, map: &Map<String, Value>, explicit_v: bool) -> Result<Position, ReadError> {
        let n = self.number;
        let v = match map.get("v") {
            Some(v) => v.as_bool().ok_or(ReadError::Field { line: n, key: "v" })?,
            None if explicit_v => return Err(ReadError::Field { line: n, key: "v" }),
            None => self.last_v,
        };
        Ok(Position {
            x: f64_field(map, "x", n)?,
            y: f64_field(map, "y", n)?,
            v,
        })
    }

    fn parse(&mut self, map: &Map<String, Value>) -> Result<Option<Line>, ReadError> {
        let n = self.number;
        if let Some(id) = map.get("shape_def") {
            let id = id.as_str().ok_or(ReadError::Field {
                line: n,
                key: "shape_def",
            })?;
            return Ok(Some(Line::ShapeDef(ShapeDef {
                id: id.to_owned(),
                png: str_field(map, "png", n)?.to_owned(),
                size: pair_f32(map, "size", n)?,
                hot: pair_f32(map, "hot", n)?,
                scale: f64_field(map, "scale", n)? as f32,
                name: map.get("name").and_then(Value::as_str).map(str::to_owned),
                invert: map.get("invert").and_then(Value::as_bool).unwrap_or(false),
            })));
        }
        let Some(t) = map.get("t") else {
            return Ok(None);
        };
        let t = t.as_u64().ok_or(ReadError::Field { line: n, key: "t" })?;
        let line = if let Some(b) = map.get("down") {
            let button = button(b, n, "down")?;
            Line::Down {
                t,
                button,
                at: self.at(map, false)?,
            }
        } else if let Some(b) = map.get("up") {
            let button = button(b, n, "up")?;
            Line::Up {
                t,
                button,
                at: self.at(map, false)?,
            }
        } else if map.contains_key("wheel") {
            Line::Wheel {
                t,
                delta: pair_f32(map, "wheel", n)?,
                at: self.at(map, false)?,
            }
        } else if let Some(id) = map.get("shape") {
            let id = id.as_str().ok_or(ReadError::Field {
                line: n,
                key: "shape",
            })?;
            Line::Shape {
                t,
                id: id.to_owned(),
            }
        } else if let Some(h) = map.get("hidden") {
            let hidden = h.as_bool().ok_or(ReadError::Field {
                line: n,
                key: "hidden",
            })?;
            Line::Hidden { t, hidden }
        } else if let Some(g) = map.get("gap") {
            let gap = g.as_u64().ok_or(ReadError::Field {
                line: n,
                key: "gap",
            })?;
            Line::Gap { t, n: gap }
        } else if map.contains_key("x") {
            let at = self.at(map, true)?;
            self.last_v = at.v;
            Line::Move { t, at }
        } else {
            return Ok(None);
        };
        Ok(Some(line))
    }
}

impl<R: BufRead> Iterator for Reader<R> {
    type Item = Result<Line, ReadError>;
    fn next(&mut self) -> Option<Self::Item> {
        self.next_line()
    }
}

fn button(value: &Value, line: usize, key: &'static str) -> Result<Button, ReadError> {
    value
        .as_str()
        .and_then(Button::parse)
        .ok_or(ReadError::Field { line, key })
}

fn str_field<'a>(
    map: &'a Map<String, Value>,
    key: &'static str,
    line: usize,
) -> Result<&'a str, ReadError> {
    map.get(key)
        .and_then(Value::as_str)
        .ok_or(ReadError::Field { line, key })
}

fn f64_field(map: &Map<String, Value>, key: &'static str, line: usize) -> Result<f64, ReadError> {
    map.get(key)
        .and_then(Value::as_f64)
        .ok_or(ReadError::Field { line, key })
}

fn pair(map: &Map<String, Value>, key: &'static str, line: usize) -> Result<[f64; 2], ReadError> {
    let err = ReadError::Field { line, key };
    match map.get(key).and_then(Value::as_array).map(Vec::as_slice) {
        Some([a, b]) => match (a.as_f64(), b.as_f64()) {
            (Some(a), Some(b)) => Ok([a, b]),
            _ => Err(err),
        },
        _ => Err(err),
    }
}

fn pair_f32(
    map: &Map<String, Value>,
    key: &'static str,
    line: usize,
) -> Result<[f32; 2], ReadError> {
    pair(map, key, line).map(|[a, b]| [a as f32, b as f32])
}

fn pair_u32(
    map: &Map<String, Value>,
    key: &'static str,
    line: usize,
) -> Result<[u32; 2], ReadError> {
    let err = ReadError::Field { line, key };
    match map.get(key).and_then(Value::as_array).map(Vec::as_slice) {
        Some([a, b]) => match (a.as_u64(), b.as_u64()) {
            (Some(a), Some(b)) => Ok([
                u32::try_from(a).map_err(|_| ReadError::Field { line, key })?,
                u32::try_from(b).map_err(|_| ReadError::Field { line, key })?,
            ]),
            _ => Err(err),
        },
        _ => Err(err),
    }
}
