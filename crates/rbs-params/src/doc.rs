//! Document fields (ADR-0200 decision 12; owner, 2026-12-03: every source's settings
//! will go through `rbs-params`).
//!
//! `Values` is built for the real-time path: fixed size, `Copy`, no allocation. Settings that live in a file or arrive in a control API call (automation
//! triggers and conditions today, source settings later) also need text, whole numbers,
//! lists of ids, times of day and options the host knows only at run time. A
//! [`DocField`] describes one such setting; [`parse`] checks what a document or a call
//! holds against the fields and gives [`DocValues`]. Nothing here touches the real-time
//! layer, and the crate still has no dependencies: callers map their format (JSON,
//! TOML) onto [`Raw`] and back.

use std::borrow::Cow;
use std::fmt;

use crate::{FieldKind, Options, color_text, parse_color};

/// Most fields one document schema may have.
pub const MAX_DOC_FIELDS: usize = 48;

/// Longest text a field may allow, in characters.
pub const MAX_TEXT: u32 = 65_536;

/// Longest list of ids a field may allow.
pub const MAX_LIST: u16 = 256;

/// Seconds in a day.
const DAY_S: u32 = 86_400;

/// Weekday keys, Monday first; bit `i` of a weekday mask is `WEEKDAYS[i]`.
pub const WEEKDAYS: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];

/// Every weekday as a mask.
pub const ALL_WEEKDAYS: u8 = 0b111_1111;

/// What a text field holds, for the UI's control and the checks.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextHint {
    /// One line: no line breaks or control characters.
    SingleLine,
    /// Several lines: line breaks and tabs allowed.
    MultiLine,
    /// A local file or folder path (one line).
    Path,
    /// A web address (one line).
    Url,
    /// A credential (an SRT stream id or passphrase; ADR-0275 decision 5): one line,
    /// write-only. A host keeps the value in its credential store, never in the
    /// document, an answer, a log or an undo record, and stores a `has_<key>` marker
    /// beside it instead. Its default is always `""`.
    Secret,
}

/// The kind of a document field and its range or default. Build with the
/// constructors, which stay compatible when a kind gains a property.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum DocKind {
    /// A kind of the real-time layer: a number (stored as a float), a colour, a
    /// toggle, a fixed choice (stored by its key) or a source.
    #[non_exhaustive]
    Plain {
        /// The kind.
        kind: FieldKind,
    },
    /// A whole number, stored as an integer.
    #[non_exhaustive]
    Int {
        /// Smallest value.
        min: i64,
        /// Largest value.
        max: i64,
        /// Value when not set.
        default: i64,
        /// Shown after the value ("px", "s"); may be empty.
        unit: &'static str,
    },
    /// Text.
    #[non_exhaustive]
    Text {
        /// Most characters.
        max_len: u32,
        /// What it holds.
        hint: TextHint,
        /// Value when not set.
        default: &'static str,
    },
    /// One of a list the host supplies at run time (camera modes, fonts, capture
    /// targets), stored by the option's key. The schema checks only that a key is
    /// given; the host checks it is one of its options.
    #[non_exhaustive]
    HostChoice {
        /// The id of the host's list.
        list: &'static str,
    },
    /// One scene of the collection, by id.
    #[non_exhaustive]
    Scene {},
    /// Scenes of the collection, by id, without repeats.
    #[non_exhaustive]
    Scenes {
        /// Most scenes.
        max: u16,
    },
    /// Sources of the collection, by id, without repeats.
    #[non_exhaustive]
    Sources {
        /// Most sources.
        max: u16,
    },
    /// A local time of day, stored as `"HH:MM"` or `"HH:MM:SS"`.
    #[non_exhaustive]
    TimeOfDay {
        /// Seconds since midnight when not set.
        default: u32,
    },
    /// Weekdays, stored as a list of [`WEEKDAYS`] keys; at least one.
    #[non_exhaustive]
    Weekdays {
        /// Mask (bit 0 Monday) when not set.
        default: u8,
    },
}

impl DocKind {
    /// A kind of the real-time layer.
    pub const fn plain(kind: FieldKind) -> Self {
        DocKind::Plain { kind }
    }

    /// A number in `min..=max` with UI increment `step`, stored as a float.
    pub const fn number(min: f32, max: f32, default: f32, step: f32, unit: &'static str) -> Self {
        DocKind::Plain {
            kind: FieldKind::Number {
                min,
                max,
                default,
                step,
                unit: Cow::Borrowed(unit),
                curve: crate::Curve::Linear,
            },
        }
    }

    /// An on/off switch.
    pub const fn toggle(default: bool) -> Self {
        DocKind::Plain {
            kind: FieldKind::Toggle { default },
        }
    }

    /// One of a fixed list of `(key, label)` options, stored by key.
    pub const fn choice(
        options: &'static [(&'static str, &'static str)],
        default: &'static str,
    ) -> Self {
        DocKind::Plain {
            kind: FieldKind::Choice {
                options: Options::Static(options),
                default: Cow::Borrowed(default),
            },
        }
    }

    /// Another source of the collection, by id; no default.
    pub const fn source() -> Self {
        DocKind::Plain {
            kind: FieldKind::Source,
        }
    }

    /// A whole number in `min..=max`.
    pub const fn int(min: i64, max: i64, default: i64, unit: &'static str) -> Self {
        DocKind::Int {
            min,
            max,
            default,
            unit,
        }
    }

    /// Text of at most `max_len` characters.
    pub const fn text(max_len: u32, hint: TextHint, default: &'static str) -> Self {
        DocKind::Text {
            max_len,
            hint,
            default,
        }
    }

    /// An option of the host's list `list`.
    pub const fn host_choice(list: &'static str) -> Self {
        DocKind::HostChoice { list }
    }

    /// One scene.
    pub const fn scene() -> Self {
        DocKind::Scene {}
    }

    /// Up to `max` scenes.
    pub const fn scenes(max: u16) -> Self {
        DocKind::Scenes { max }
    }

    /// Up to `max` sources.
    pub const fn sources(max: u16) -> Self {
        DocKind::Sources { max }
    }

    /// A time of day; `default` in seconds since midnight.
    pub const fn time_of_day(default: u32) -> Self {
        DocKind::TimeOfDay { default }
    }

    /// Weekdays; `default` as a mask (bit 0 Monday).
    pub const fn weekdays(default: u8) -> Self {
        DocKind::Weekdays { default }
    }

    /// The value when not set; `None` for a kind without one (a host choice, a
    /// scene, a source, lists of ids).
    pub fn default_value(&self) -> Option<DocValue> {
        Some(match self {
            DocKind::Plain { kind } => match kind {
                FieldKind::Number { default, .. } => DocValue::Number(*default),
                FieldKind::Color { default } => DocValue::Color(*default),
                FieldKind::Toggle { default } => DocValue::Toggle(*default),
                FieldKind::Choice { default, .. } => DocValue::Key(default.to_string()),
                FieldKind::Source => return None,
            },
            DocKind::Int { default, .. } => DocValue::Int(*default),
            DocKind::Text { default, .. } => DocValue::Text((*default).to_owned()),
            DocKind::TimeOfDay { default } => DocValue::TimeOfDay(*default),
            DocKind::Weekdays { default } => DocValue::Weekdays(*default),
            DocKind::Scenes { .. } | DocKind::Sources { .. } => DocValue::Ids(Vec::new()),
            DocKind::HostChoice { .. } | DocKind::Scene {} => return None,
        })
    }
}

/// One setting of a document schema.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct DocField {
    /// Settings key: lowercase ASCII letters, digits and `_`.
    pub key: &'static str,
    /// English label for the UI.
    pub label: &'static str,
    /// What it holds.
    pub kind: DocKind,
    /// One plain sentence the UI shows with the control; may be empty.
    pub help: &'static str,
    /// May be left out; absent means Automatic (or none), and the value stays absent
    /// in [`DocValues`] rather than taking the default.
    pub optional: bool,
    /// Must be given: no default is taken (a URL, an app, the event of a trigger).
    pub required: bool,
    /// Shown only while the plain choice field with this key holds the option with
    /// this key; `None` shows it always. Hidden fields keep their values.
    pub shown_when: Option<(&'static str, &'static str)>,
    /// Further option keys of the same choice that also show the field (protocol
    /// 1.173): shown while the choice holds `shown_when`'s option or any of these.
    pub shown_also: &'static [&'static str],
    /// Set together with the field of this key, or neither is set (a width with its
    /// height, ADR-0213 decision 3 (ii)). Both fields are optional whole numbers and
    /// name each other.
    pub pair: Option<&'static str>,
    /// An option key (ADR-0133 decision 2, ADR-0213 decision 3 (vi)): Reset source and
    /// Paste attributes may change it. A field without the flag is an identity key.
    pub option: bool,
    /// The name of a list of values a running host can suggest for this field (a
    /// camera's sizes, the font families; ADR-0213 decision 8). Unlike a host choice
    /// it does not bind: the field keeps its own kind and range, and any valid value
    /// is accepted. `None` when there is no such list.
    pub suggest: Option<&'static str>,
}

/// The text of a compiled-in schema. Only reached in `const` items, so owned text
/// (a field read at run time) fails the build instead of becoming empty.
const fn borrowed(text: &crate::Text) -> &'static str {
    match text {
        Cow::Borrowed(s) => s,
        Cow::Owned(_) => panic!("DocField::from_static needs a compiled-in field"),
    }
}

impl FieldKind {
    /// A copy made in a `const` context, for a compiled-in schema. Text and options a
    /// kind owns (read at run time) are not carried: they become empty.
    const fn static_copy(&self) -> FieldKind {
        match self {
            FieldKind::Number {
                min,
                max,
                default,
                step,
                unit,
                curve,
            } => FieldKind::Number {
                min: *min,
                max: *max,
                default: *default,
                step: *step,
                unit: Cow::Borrowed(borrowed(unit)),
                curve: *curve,
            },
            FieldKind::Color { default } => FieldKind::Color { default: *default },
            FieldKind::Toggle { default } => FieldKind::Toggle { default: *default },
            FieldKind::Choice { options, default } => FieldKind::Choice {
                options: match options {
                    Options::Static(o) => Options::Static(o),
                    Options::Owned(_) => Options::Static(&[]),
                },
                default: Cow::Borrowed(borrowed(default)),
            },
            FieldKind::Source => FieldKind::Source,
        }
    }
}

impl DocField {
    /// A compiled-in run-time [`crate::Field`] as a document field, in a `const`
    /// context: the same key, label, kind and help. Only for a compiled-in field, in a
    /// `const` item: a field that owns its text fails the build there.
    pub const fn from_static(f: &crate::Field) -> Self {
        Self::new(
            borrowed(&f.key),
            borrowed(&f.label),
            DocKind::Plain {
                kind: f.kind.static_copy(),
            },
        )
        .with_help(borrowed(&f.help))
    }

    /// A field.
    pub const fn new(key: &'static str, label: &'static str, kind: DocKind) -> Self {
        Self {
            key,
            label,
            kind,
            help: "",
            optional: false,
            required: false,
            shown_when: None,
            shown_also: &[],
            pair: None,
            option: false,
            suggest: None,
        }
    }

    /// This field with the host's suggestion list `list` (a list name, see
    /// [`DocField::suggest`]).
    pub const fn suggest(mut self, list: &'static str) -> Self {
        self.suggest = Some(list);
        self
    }

    /// This field set together with the field `key` (both name each other).
    pub const fn paired_with(mut self, key: &'static str) -> Self {
        self.pair = Some(key);
        self
    }

    /// This field as an option key (ADR-0133).
    pub const fn option(mut self) -> Self {
        self.option = true;
        self
    }

    /// This field with `help` text.
    pub const fn with_help(mut self, help: &'static str) -> Self {
        self.help = help;
        self
    }

    /// This field may be left out (Automatic).
    pub const fn optional(mut self) -> Self {
        self.optional = true;
        self
    }

    /// This field must be given.
    pub const fn required(mut self) -> Self {
        self.required = true;
        self
    }

    /// This field shown only while the choice field `key` holds the option `option`
    /// (its key).
    pub const fn shown_when(mut self, key: &'static str, option: &'static str) -> Self {
        self.shown_when = Some((key, option));
        self.shown_also = &[];
        self
    }

    /// This field shown only while the choice field `key` holds one of `options` (their
    /// keys, at least one; protocol 1.173).
    pub const fn shown_when_any(
        mut self,
        key: &'static str,
        options: &'static [&'static str],
    ) -> Self {
        let [first, rest @ ..] = options else {
            // A compiled-in schema is a `const`: an empty list fails the build.
            panic!("shown_when_any needs at least one option");
        };
        self.shown_when = Some((key, first));
        self.shown_also = rest;
        self
    }
}

/// A value as a document or a call holds it, before the schema checks it. Callers
/// map JSON or TOML onto it; there is no null: a left-out key is absent. More forms
/// may come, so a match on it needs a fallback arm.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum Raw {
    /// A boolean.
    Bool(bool),
    /// An integer.
    Int(i64),
    /// A floating-point number.
    Float(f64),
    /// A string.
    Text(String),
    /// A list.
    List(Vec<Raw>),
}

/// A checked value of a document field.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum DocValue {
    /// A number.
    Number(f32),
    /// An sRGB colour with straight alpha.
    Color([u8; 4]),
    /// An on/off switch.
    Toggle(bool),
    /// The key of a fixed or host-supplied option.
    Key(String),
    /// A whole number.
    Int(i64),
    /// Text.
    Text(String),
    /// A scene or source id.
    Id(u32),
    /// Scene or source ids.
    Ids(Vec<u32>),
    /// Seconds since local midnight.
    TimeOfDay(u32),
    /// A weekday mask, bit 0 Monday.
    Weekdays(u8),
}

impl DocValue {
    /// The value as stored, for writing it back.
    pub fn to_raw(&self) -> Raw {
        match self {
            // The shortest text of the f32, so -30.1 is written as -30.1.
            DocValue::Number(v) => Raw::Float(v.to_string().parse().unwrap_or(f64::from(*v))),
            DocValue::Color(c) => Raw::Text(color_text(*c)),
            DocValue::Toggle(b) => Raw::Bool(*b),
            DocValue::Key(k) => Raw::Text(k.clone()),
            DocValue::Int(i) => Raw::Int(*i),
            DocValue::Text(t) => Raw::Text(t.clone()),
            DocValue::Id(id) => Raw::Int(i64::from(*id)),
            DocValue::Ids(ids) => Raw::List(ids.iter().map(|i| Raw::Int(i64::from(*i))).collect()),
            DocValue::TimeOfDay(s) => Raw::Text(time_text(*s)),
            DocValue::Weekdays(mask) => Raw::List(
                WEEKDAYS
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| mask & (1 << i) != 0)
                    .map(|(_, d)| Raw::Text((*d).to_owned()))
                    .collect(),
            ),
        }
    }
}

/// Checked values in field order. A field left out takes its default; an optional
/// field left out, or a field with no default, is absent.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DocValues(Vec<(&'static str, DocValue)>);

impl DocValues {
    /// The value of `key`, if present.
    pub fn get(&self, key: &str) -> Option<&DocValue> {
        self.0.iter().find(|(k, _)| *k == key).map(|(_, v)| v)
    }

    /// Every present value, in field order.
    pub fn iter(&self) -> impl Iterator<Item = (&'static str, &DocValue)> {
        self.0.iter().map(|(k, v)| (*k, v))
    }

    /// A whole number.
    pub fn int(&self, key: &str) -> Option<i64> {
        match self.get(key) {
            Some(DocValue::Int(v)) => Some(*v),
            _ => None,
        }
    }

    /// A number.
    pub fn number(&self, key: &str) -> Option<f32> {
        match self.get(key) {
            Some(DocValue::Number(v)) => Some(*v),
            _ => None,
        }
    }

    /// A toggle.
    pub fn toggle(&self, key: &str) -> Option<bool> {
        match self.get(key) {
            Some(DocValue::Toggle(v)) => Some(*v),
            _ => None,
        }
    }

    /// Text or an option key.
    pub fn text(&self, key: &str) -> Option<&str> {
        match self.get(key) {
            Some(DocValue::Text(t) | DocValue::Key(t)) => Some(t),
            _ => None,
        }
    }

    /// A scene or source id.
    pub fn id(&self, key: &str) -> Option<u32> {
        match self.get(key) {
            Some(DocValue::Id(v)) => Some(*v),
            _ => None,
        }
    }

    /// Scene or source ids.
    pub fn ids(&self, key: &str) -> Option<&[u32]> {
        match self.get(key) {
            Some(DocValue::Ids(v)) => Some(v),
            _ => None,
        }
    }

    /// Seconds since local midnight.
    pub fn time_of_day(&self, key: &str) -> Option<u32> {
        match self.get(key) {
            Some(DocValue::TimeOfDay(v)) => Some(*v),
            _ => None,
        }
    }

    /// A weekday mask.
    pub fn weekdays(&self, key: &str) -> Option<u8> {
        match self.get(key) {
            Some(DocValue::Weekdays(v)) => Some(*v),
            _ => None,
        }
    }
}

/// Why document values were refused: the key and what is wrong, in a short English
/// phrase.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocError {
    /// The field's key, or the unknown key.
    pub key: String,
    /// What is wrong.
    pub reason: &'static str,
}

impl fmt::Display for DocError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "setting {:?}: {}", self.key, self.reason)
    }
}

impl std::error::Error for DocError {}

const UNKNOWN: &str = "no such setting";
const HALF_PAIR: &str = "must be set together with its pair (a width with its height)";
const MISSING: &str = "must be given";
/// Longest option key of a host choice.
const MAX_KEY: usize = 256;

/// Checks what a document or call holds against `fields`: no unknown key, every
/// value of its field's kind and in range. Fields left out take their defaults; a
/// required field left out is refused. A key given twice: the first value counts.
pub fn parse(fields: &[DocField], raw: &[(String, Raw)]) -> Result<DocValues, DocError> {
    if let Some((key, _)) = raw.iter().find(|(k, _)| !fields.iter().any(|f| f.key == k)) {
        return Err(DocError {
            key: key.clone(),
            reason: UNKNOWN,
        });
    }
    let mut out = Vec::with_capacity(fields.len());
    for f in fields {
        match raw.iter().find(|(k, _)| k == f.key) {
            Some((_, value)) => {
                let checked = check_value(&f.kind, value).map_err(|reason| DocError {
                    key: f.key.to_owned(),
                    reason,
                })?;
                out.push((f.key, checked));
            }
            None if f.required => {
                return Err(DocError {
                    key: f.key.to_owned(),
                    reason: MISSING,
                });
            }
            None if f.optional => {}
            None => {
                if let Some(d) = f.kind.default_value() {
                    out.push((f.key, d));
                }
            }
        }
    }
    let given = |key: &str| raw.iter().any(|(k, _)| k == key);
    if let Some(f) = half_pair(fields, given) {
        return Err(DocError {
            key: f.key.to_owned(),
            reason: HALF_PAIR,
        });
    }
    Ok(DocValues(out))
}

/// The first field of a pair that is given while its pair is not.
fn half_pair(fields: &[DocField], given: impl Fn(&str) -> bool) -> Option<&DocField> {
    fields
        .iter()
        .find(|f| f.pair.is_some_and(|other| given(f.key) && !given(other)))
}

/// Reads what a document holds for running it, never refusing (ADR-0213 decision 4):
/// unknown keys are ignored, out-of-range numbers are clamped into range, values of
/// the wrong kind or too long, and a missing required field, fall back as if left out
/// (the default, or absent), and half a pair drops both halves (Automatic). Returns
/// the values and every key it adjusted, for one log line. The document itself is
/// never changed by this: the caller keeps what it stored until that key is edited.
pub fn parse_lenient(fields: &[DocField], raw: &[(String, Raw)]) -> (DocValues, Vec<String>) {
    let mut adjusted: Vec<String> = Vec::new();
    let mut note = |key: &str| {
        if !adjusted.iter().any(|k| k == key) {
            adjusted.push(key.to_owned());
        }
    };
    for (k, _) in raw {
        if !fields.iter().any(|f| f.key == k) {
            note(k);
        }
    }
    // First every field's own value (or `None`: left out, or not usable), then pairs
    // by what survived, so a pair with one bad half drops both halves.
    let mut checked: Vec<Option<DocValue>> = fields
        .iter()
        .map(|f| match raw.iter().find(|(k, _)| k == f.key) {
            Some((_, v)) => check_value(&f.kind, v).ok().or_else(|| {
                note(f.key);
                clamped(&f.kind, v)
            }),
            None => {
                if f.required {
                    note(f.key);
                }
                None
            }
        })
        .collect();
    let at = |key: &str| fields.iter().position(|f| f.key == key);
    let mut halves = Vec::new();
    for (i, f) in fields.iter().enumerate() {
        if let Some(j) = f.pair.and_then(at) {
            if checked[i].is_some() && checked[j].is_none() {
                halves.push(i);
            }
        }
    }
    for i in halves {
        checked[i] = None;
        note(fields[i].key);
    }
    let mut out = Vec::with_capacity(fields.len());
    for (f, value) in fields.iter().zip(checked) {
        match value {
            Some(d) => out.push((f.key, d)),
            None if f.optional || f.required || f.pair.is_some() => {}
            None => {
                if let Some(d) = f.kind.default_value() {
                    out.push((f.key, d));
                }
            }
        }
    }
    (DocValues(out), adjusted)
}

/// A number of the right kind but out of range, clamped into range, or a text too
/// long, cut to its first `max_len` characters; `None` for anything else.
fn clamped(kind: &DocKind, raw: &Raw) -> Option<DocValue> {
    match *kind {
        DocKind::Text { max_len, .. } => match raw {
            Raw::Text(t) if t.chars().count() > max_len as usize => {
                let cut: String = t.chars().take(max_len as usize).collect();
                check_value(kind, &Raw::Text(cut)).ok()
            }
            _ => None,
        },
        DocKind::Int { min, max, .. } => whole(raw).map(|v| DocValue::Int(v.clamp(min, max))),
        DocKind::Plain {
            kind: FieldKind::Number { min, max, .. },
        } => {
            let v = match raw {
                Raw::Int(i) => *i as f64,
                Raw::Float(f) => *f,
                _ => return None,
            } as f32;
            v.is_finite().then(|| DocValue::Number(v.clamp(min, max)))
        }
        _ => None,
    }
}

/// Checks an edit (ADR-0213 decision 3 (v)): only the keys the edit sets or removes.
/// Each set key must be a field of the schema with a valid value; a removed key must
/// not be required; a pair the edit touches must be whole in `merged`, the settings
/// after the edit. Keys the edit leaves alone are not checked, so a kept unknown key
/// or an old out-of-range value never blocks an edit. Returns the checked values of
/// the set keys only: no default is added.
pub fn check_patch(
    fields: &[DocField],
    set: &[(String, Raw)],
    removed: &[String],
    merged: &[(String, Raw)],
) -> Result<DocValues, DocError> {
    let field = |key: &str| fields.iter().find(|f| f.key == key);
    if let Some(key) = removed.iter().find(|k| set.iter().any(|(s, _)| s == *k)) {
        return Err(DocError {
            key: key.clone(),
            reason: "set and removed in one edit",
        });
    }
    let mut out: Vec<(&'static str, DocValue)> = Vec::with_capacity(set.len());
    for (key, value) in set {
        // A key given twice: the first value counts, as in `parse`.
        if out.iter().any(|(k, _)| k == key) {
            continue;
        }
        let f = field(key).ok_or_else(|| DocError {
            key: key.clone(),
            reason: UNKNOWN,
        })?;
        let checked = check_value(&f.kind, value).map_err(|reason| DocError {
            key: f.key.to_owned(),
            reason,
        })?;
        out.push((f.key, checked));
    }
    for key in removed {
        if field(key).is_some_and(|f| f.required) {
            return Err(DocError {
                key: key.clone(),
                reason: MISSING,
            });
        }
    }
    let touched = |key: &str| set.iter().any(|(k, _)| k == key) || removed.iter().any(|k| k == key);
    let given = |key: &str| merged.iter().any(|(k, _)| k == key);
    let broken = fields.iter().find(|f| {
        f.pair.is_some_and(|other| {
            (touched(f.key) || touched(other)) && given(f.key) && !given(other)
        })
    });
    if let Some(f) = broken {
        return Err(DocError {
            key: f.key.to_owned(),
            reason: HALF_PAIR,
        });
    }
    Ok(DocValues(out))
}

fn check_value(kind: &DocKind, raw: &Raw) -> Result<DocValue, &'static str> {
    const WRONG: &str = "wrong kind of value";
    match (kind, raw) {
        (DocKind::Plain { kind }, _) => plain(kind, raw),
        (&DocKind::Int { min, max, .. }, _) => {
            let v = whole(raw).ok_or(WRONG)?;
            if (min..=max).contains(&v) {
                Ok(DocValue::Int(v))
            } else {
                Err("out of range")
            }
        }
        (&DocKind::Text { max_len, hint, .. }, Raw::Text(t)) => {
            if t.chars().count() > max_len as usize {
                return Err("text is too long");
            }
            let line_ok = |c: char| !c.is_control();
            let multi_ok = |c: char| !c.is_control() || c == '\n' || c == '\t' || c == '\r';
            let ok = match hint {
                TextHint::MultiLine => t.chars().all(multi_ok),
                _ => t.chars().all(line_ok),
            };
            if ok {
                Ok(DocValue::Text(t.clone()))
            } else {
                Err("text holds control characters")
            }
        }
        (&DocKind::HostChoice { .. }, Raw::Text(t))
            if !t.is_empty() && t.chars().count() <= MAX_KEY =>
        {
            Ok(DocValue::Key(t.clone()))
        }
        (&DocKind::Scene {}, _) => id(raw).map(DocValue::Id).ok_or(WRONG),
        (&DocKind::Scenes { max } | &DocKind::Sources { max }, Raw::List(items)) => {
            if items.len() > usize::from(max) {
                return Err("too many entries");
            }
            let mut ids = Vec::with_capacity(items.len());
            for item in items {
                let v = id(item).ok_or(WRONG)?;
                if ids.contains(&v) {
                    return Err("an entry is repeated");
                }
                ids.push(v);
            }
            Ok(DocValue::Ids(ids))
        }
        (&DocKind::TimeOfDay { .. }, Raw::Text(t)) => parse_time_of_day(t)
            .map(DocValue::TimeOfDay)
            .ok_or("not a time of day (HH:MM)"),
        (&DocKind::Weekdays { .. }, Raw::List(items)) => {
            let mut mask = 0u8;
            for item in items {
                let Raw::Text(name) = item else {
                    return Err(WRONG);
                };
                let i = WEEKDAYS
                    .iter()
                    .position(|d| d.eq_ignore_ascii_case(name))
                    .ok_or("not a weekday (mon to sun)")?;
                if mask & (1 << i) != 0 {
                    return Err("a weekday is repeated");
                }
                mask |= 1 << i;
            }
            if mask == 0 {
                Err("choose at least one weekday")
            } else {
                Ok(DocValue::Weekdays(mask))
            }
        }
        _ => Err(WRONG),
    }
}

fn plain(kind: &FieldKind, raw: &Raw) -> Result<DocValue, &'static str> {
    const WRONG: &str = "wrong kind of value";
    match (kind, raw) {
        (&FieldKind::Number { min, max, .. }, Raw::Int(_) | Raw::Float(_)) => {
            let v = match raw {
                Raw::Int(i) => *i as f64,
                Raw::Float(f) => *f,
                _ => return Err(WRONG),
            };
            let v = v as f32;
            if v.is_finite() && (min..=max).contains(&v) {
                Ok(DocValue::Number(v))
            } else {
                Err("out of range")
            }
        }
        (FieldKind::Color { .. }, Raw::Text(t)) => parse_color(t)
            .map(DocValue::Color)
            .ok_or("not a colour (#rrggbb)"),
        (FieldKind::Toggle { .. }, Raw::Bool(b)) => Ok(DocValue::Toggle(*b)),
        (FieldKind::Choice { options, .. }, Raw::Text(t)) => {
            if options.position(t).is_some() {
                Ok(DocValue::Key(t.clone()))
            } else {
                Err("no such option")
            }
        }
        (FieldKind::Source, _) => id(raw).map(DocValue::Id).ok_or(WRONG),
        _ => Err(WRONG),
    }
}

/// An integer, or a float with no fraction.
fn whole(raw: &Raw) -> Option<i64> {
    match *raw {
        Raw::Int(i) => Some(i),
        Raw::Float(f) if f.is_finite() && f.fract() == 0.0 && f.abs() < 9.0e15 => Some(f as i64),
        _ => None,
    }
}

fn id(raw: &Raw) -> Option<u32> {
    whole(raw).and_then(|v| u32::try_from(v).ok())
}

/// `"HH:MM"` or `"HH:MM:SS"` (two digits each) to seconds since midnight.
pub fn parse_time_of_day(text: &str) -> Option<u32> {
    let mut parts = text.split(':');
    let mut next = |max: u32| -> Option<Option<u32>> {
        match parts.next() {
            None => Some(None),
            Some(p) if p.len() == 2 && p.bytes().all(|b| b.is_ascii_digit()) => {
                let v: u32 = p.parse().ok()?;
                (v <= max).then_some(Some(v))
            }
            Some(_) => None,
        }
    };
    let h = next(23)??;
    let m = next(59)??;
    let s = next(59)?.unwrap_or(0);
    if parts.next().is_some() {
        return None;
    }
    Some(h * 3600 + m * 60 + s)
}

/// Seconds since midnight as `"HH:MM"`, or `"HH:MM:SS"` when the seconds are not 0.
pub fn time_text(second_of_day: u32) -> String {
    let s = second_of_day % DAY_S;
    let (h, m, sec) = (s / 3600, s / 60 % 60, s % 60);
    if sec == 0 {
        format!("{h:02}:{m:02}")
    } else {
        format!("{h:02}:{m:02}:{sec:02}")
    }
}

/// Checks a document schema: key charset and uniqueness, ranges and defaults,
/// `shown_when` naming an earlier plain choice and one of its options, list and
/// text limits, and the field count.
pub fn check_doc_fields(fields: &[DocField]) -> Result<(), String> {
    if fields.len() > MAX_DOC_FIELDS {
        return Err(format!("{} fields; at most {MAX_DOC_FIELDS}", fields.len()));
    }
    for (i, f) in fields.iter().enumerate() {
        let key_ok = !f.key.is_empty()
            && f.key
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        if !key_ok {
            return Err(format!(
                "field key {:?} is not lowercase ASCII, digits and _",
                f.key
            ));
        }
        if fields[..i].iter().any(|g| g.key == f.key) {
            return Err(format!("field key {:?} is used twice", f.key));
        }
        if f.optional && f.required {
            return Err(format!(
                "{}: a field is optional or required, not both",
                f.key
            ));
        }
        if let Some((key, option)) = f.shown_when {
            let target = fields[..i].iter().find(|g| g.key == key).map(|g| &g.kind);
            let ok = matches!(target, Some(DocKind::Plain { kind: FieldKind::Choice { options, .. } })
                if options.position(option).is_some()
                    && f.shown_also.iter().all(|o| options.position(o).is_some()));
            if !ok {
                return Err(format!(
                    "{}: shown_when must name an earlier choice field and options of it",
                    f.key
                ));
            }
        }
        if let Some(other) = f.pair {
            let mate = fields.iter().find(|g| g.key == other);
            let int = |g: &DocField| matches!(g.kind, DocKind::Int { .. }) && g.optional;
            let ok =
                other != f.key && mate.is_some_and(|g| g.pair == Some(f.key) && int(g)) && int(f);
            if !ok {
                return Err(format!(
                    "{}: a pair names another optional whole-number field that names it back",
                    f.key
                ));
            }
        }
        check_kind(f).map_err(|why| format!("{}: {why}", f.key))?;
    }
    Ok(())
}

fn check_kind(f: &DocField) -> Result<(), &'static str> {
    match f.kind {
        DocKind::Plain { ref kind } => {
            let field = crate::Field {
                key: Cow::Borrowed(f.key),
                label: Cow::Borrowed(f.label),
                kind: kind.clone(),
                help: Cow::Borrowed(""),
                dropdown: false,
                shown_when: None,
                live: false,
            };
            crate::check_fields(&[field], 1).map_err(|_| "plain kind is not valid")
        }
        DocKind::Int {
            min, max, default, ..
        } => {
            if min < max && (min..=max).contains(&default) {
                Ok(())
            } else {
                Err("range or default is not valid")
            }
        }
        DocKind::Text {
            max_len,
            default,
            hint,
        } => {
            let bad_char = default.chars().any(|c| {
                c.is_control() && !(hint == TextHint::MultiLine && matches!(c, '\n' | '\t' | '\r'))
            });
            // A secret has no default but "" (params.md, `TextHint::Secret`).
            let secret_default = hint == TextHint::Secret && !default.is_empty();
            if max_len == 0
                || max_len > MAX_TEXT
                || default.chars().count() > max_len as usize
                || bad_char
                || secret_default
            {
                Err("text limit or default is not valid")
            } else {
                Ok(())
            }
        }
        DocKind::HostChoice { list } => {
            if list.is_empty() {
                Err("a host choice names its list")
            } else {
                Ok(())
            }
        }
        DocKind::Scenes { max } | DocKind::Sources { max } => {
            if max == 0 || max > MAX_LIST {
                Err("list limit is not valid")
            } else {
                Ok(())
            }
        }
        DocKind::TimeOfDay { default } => {
            if default < DAY_S {
                Ok(())
            } else {
                Err("default is not a time of day")
            }
        }
        DocKind::Weekdays { default } => {
            if default != 0 && default <= ALL_WEEKDAYS {
                Ok(())
            } else {
                Err("default weekdays are not valid")
            }
        }
        DocKind::Scene {} => Ok(()),
    }
}
