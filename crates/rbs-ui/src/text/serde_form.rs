//! A message's wire form, `{ "id": "...", "args": { "<name>": <value> } }` (ADR-0215
//! decision 6): names, shortcuts, paths, details and decimals as strings (a decimal
//! keeps its shown decimals that way), whole numbers and milliseconds as numbers, a
//! nested message as the same object.

use std::collections::BTreeMap;

use serde::de::Error as _;
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::{Arg, Decimal, Kind, Message, entry};

struct Args<'a>(&'a Message);

impl Serialize for Args<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let names = self.0.entry().args;
        let mut map = s.serialize_map(Some(names.len()))?;
        for ((name, _), arg) in names.iter().zip(self.0.args()) {
            match arg {
                Arg::Name(t) | Arg::Shortcut(t) | Arg::Path(t) | Arg::Detail(t) => {
                    map.serialize_entry(name, t)?;
                }
                Arg::Count(n) | Arg::Duration(n) | Arg::Bytes(n) => map.serialize_entry(name, n)?,
                Arg::Int(n) => map.serialize_entry(name, n)?,
                Arg::Number(d) => {
                    map.serialize_entry(name, &super::render::decimal_text(d.value, d.decimals))?;
                }
                Arg::Message(m) => map.serialize_entry(name, m.as_ref())?,
            }
        }
        map.end()
    }
}

impl Serialize for Message {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(Some(2))?;
        map.serialize_entry("id", self.id())?;
        map.serialize_entry("args", &Args(self))?;
        map.end()
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum WireValue {
    Signed(i64),
    Unsigned(u64),
    Float(f64),
    Text(String),
    Message(Box<Wire>),
}

#[derive(Deserialize)]
struct Wire {
    id: String,
    #[serde(default)]
    args: BTreeMap<String, WireValue>,
}

impl Wire {
    fn into_message(self) -> Result<Message, String> {
        let entry = entry(&self.id).ok_or_else(|| format!("unknown message id `{}`", self.id))?;
        let mut values = self.args;
        let mut args = Vec::with_capacity(entry.args.len());
        for (name, kind) in entry.args {
            let value = values
                .remove(*name)
                .ok_or_else(|| format!("`{}` lacks argument `{name}`", entry.id))?;
            args.push(
                arg_of(*kind, value)
                    .ok_or_else(|| format!("`{}` argument `{name}` is not a {kind:?}", entry.id))?,
            );
        }
        if let Some(extra) = values.keys().next() {
            return Err(format!("`{}` has no argument `{extra}`", entry.id));
        }
        Ok(Message::new(entry, args))
    }
}

fn unsigned(v: &WireValue) -> Option<u64> {
    match v {
        WireValue::Signed(n) => u64::try_from(*n).ok(),
        WireValue::Unsigned(n) => Some(*n),
        _ => None,
    }
}

fn arg_of(kind: Kind, value: WireValue) -> Option<Arg> {
    Some(match (kind, value) {
        (Kind::Name, WireValue::Text(t)) => Arg::Name(t),
        (Kind::Shortcut, WireValue::Text(t)) => Arg::Shortcut(t),
        (Kind::Path, WireValue::Text(t)) => Arg::Path(t),
        (Kind::Detail, WireValue::Text(t)) => Arg::Detail(t),
        (Kind::Count, v) => Arg::Count(unsigned(&v)?),
        (Kind::Duration, v) => Arg::Duration(unsigned(&v)?),
        (Kind::Bytes, v) => Arg::Bytes(unsigned(&v)?),
        (Kind::Int, WireValue::Signed(n)) => Arg::Int(n),
        (Kind::Int, WireValue::Unsigned(n)) => Arg::Int(i64::try_from(n).ok()?),
        (Kind::Number, WireValue::Text(t)) => Arg::Number(parse_decimal(&t)?),
        (Kind::Number, WireValue::Signed(n)) => Arg::Number(Decimal {
            value: n,
            decimals: 0,
        }),
        (Kind::Number, WireValue::Float(f)) => Arg::Number(Decimal::new(f, 3)),
        (Kind::Message, WireValue::Message(w)) => Arg::Message(Box::new(w.into_message().ok()?)),
        _ => return None,
    })
}

/// `"-12.50"` as 1250 with two decimals; at most nine decimals.
fn parse_decimal(t: &str) -> Option<Decimal> {
    let (int, frac) = t.split_once('.').unwrap_or((t, ""));
    if frac.len() > 9 || !frac.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let negative = int.starts_with('-');
    let digits = format!("{}{frac}", int.trim_start_matches('-'));
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let magnitude: i64 = digits.parse().ok()?;
    let decimals = u8::try_from(frac.len()).ok()?;
    Some(Decimal {
        value: if negative { -magnitude } else { magnitude },
        decimals,
    })
}

impl<'de> Deserialize<'de> for Message {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Wire::deserialize(d)?
            .into_message()
            .map_err(D::Error::custom)
    }
}
