//! Turning a message into words, and the gettext template of the table (ADR-0215
//! decisions 7 and 8).

use std::collections::HashMap;
use std::fmt::Write as _;

use super::po::Translation;
use super::{Arg, Entry, Message, entries};

/// The words of one language. [`Catalogue::english`] uses the table's templates; a
/// translation replaces some of them by id and brings its own plural rule.
#[derive(Debug, Clone)]
pub struct Catalogue {
    /// Translated forms by id: the singular (or only) form first, then plural forms.
    forms: HashMap<&'static str, Vec<String>>,
    /// Which form a count picks.
    plural: fn(u64) -> usize,
    /// The decimal separator of numbers, sizes and durations (ADR-0273 decision 8).
    separator: char,
}

fn english_plural(n: u64) -> usize {
    usize::from(n != 1)
}

impl Catalogue {
    /// The built-in English.
    #[must_use]
    pub fn english() -> Self {
        Self {
            forms: HashMap::new(),
            plural: english_plural,
            separator: '.',
        }
    }

    /// A translation. Each [`Translated`] names a message by id and carries the English
    /// text it was translated from; it is kept only when that text (and its plural)
    /// equals the table's template today (ADR-0273 decision 3), so a reworded template
    /// shows in English until it is translated again. Unknown ids and entries without a
    /// form are left out too. `plural` picks the form for a count.
    #[must_use]
    pub fn translated<I>(translated: I, plural: fn(u64) -> usize) -> Self
    where
        I: IntoIterator<Item = Translated>,
    {
        let forms = translated
            .into_iter()
            .filter(|t| !t.forms.is_empty())
            .filter_map(|t| {
                let e = super::entry(&t.id)?;
                (t.msgid == e.template && t.msgid_plural.as_deref() == e.plural)
                    .then_some((e.id, t.forms))
            })
            .collect();
        Self {
            forms,
            plural,
            separator: '.',
        }
    }

    /// The host text of a `.po` translation: each message is looked up by its id as
    /// context and its current English template (ADR-0273 decisions 1 and 3).
    #[must_use]
    pub fn from_translation(translation: &Translation) -> Self {
        let forms = entries()
            .filter_map(|e| {
                let forms = translation.forms(Some(e.id), e.template, e.plural)?;
                Some((e.id, forms.to_vec()))
            })
            .collect();
        Self {
            forms,
            plural: translation.rules().plural,
            separator: translation.rules().decimal_separator,
        }
    }

    /// This catalogue with `separator` as its decimal separator, for a language whose
    /// numbers differ from its [`Translation`]'s table entry (a test, an override).
    #[must_use]
    pub fn with_decimal_separator(mut self, separator: char) -> Self {
        self.separator = separator;
        self
    }

    /// The decimal separator numbers are written with.
    #[must_use]
    pub fn decimal_separator(&self) -> char {
        self.separator
    }

    /// The template for `entry`, choosing the plural form for `count`.
    fn template(&self, entry: &'static Entry, count: Option<u64>) -> &str {
        if let Some(forms) = self.forms.get(entry.id) {
            let at = count.map_or(0, |n| (self.plural)(n));
            return forms
                .get(at)
                .or_else(|| forms.last())
                .map_or(entry.template, String::as_str);
        }
        match (count, entry.plural) {
            (Some(n), Some(plural)) if english_plural(n) == 1 => plural,
            _ => entry.template,
        }
    }
}

/// One translated message given to [`Catalogue::translated`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Translated {
    /// The message id (the `.po` context).
    pub id: String,
    /// The English template the translation was made from (`msgid`).
    pub msgid: String,
    /// The English plural it was made from (`msgid_plural`).
    pub msgid_plural: Option<String>,
    /// The forms: the singular (or only) form first, then plural forms.
    pub forms: Vec<String>,
}

impl Default for Catalogue {
    fn default() -> Self {
        Self::english()
    }
}

/// `message` in the words of `catalogue`.
#[must_use]
pub fn render(message: &Message, catalogue: &Catalogue) -> String {
    let count = message.args().iter().find_map(|a| match a {
        Arg::Count(n) => Some(*n),
        _ => None,
    });
    let template = catalogue.template(message.entry(), count);
    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    while let Some(at) = rest.find(['{', '}']) {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        if tail.starts_with("{{") || tail.starts_with("}}") {
            out.push_str(&tail[..1]);
            rest = &tail[2..];
        } else if let Some(end) = tail.find('}').filter(|_| tail.starts_with('{')) {
            let name = &tail[1..end];
            match message.arg(name) {
                Some(arg) => write_arg(&mut out, arg, catalogue),
                // The table check makes this unreachable; keep the placeholder
                // visible rather than drop words.
                None => out.push_str(&tail[..=end]),
            }
            rest = &tail[end + 1..];
        } else {
            out.push_str(&tail[..1]);
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    out
}

/// `message` in English.
#[must_use]
pub fn render_english(message: &Message) -> String {
    render(message, &Catalogue::english())
}

fn write_arg(out: &mut String, arg: &Arg, catalogue: &Catalogue) {
    // Writing to a `String` cannot fail.
    let _ = match arg {
        Arg::Name(s) | Arg::Shortcut(s) | Arg::Path(s) | Arg::Detail(s) => {
            out.push_str(s);
            Ok(())
        }
        Arg::Count(n) => write!(out, "{n}"),
        Arg::Int(n) => write!(out, "{n}"),
        Arg::Number(d) => {
            out.push_str(&decimal_text_with(d.value, d.decimals, catalogue.separator));
            Ok(())
        }
        Arg::Duration(ms) => write_duration(out, *ms, catalogue.separator),
        Arg::Bytes(n) => write_bytes(out, *n, catalogue.separator),
        Arg::Message(m) => {
            out.push_str(&render(m, catalogue));
            Ok(())
        }
    };
}

/// `value` divided by ten to the power of `decimals`, with exactly that many decimals.
pub(crate) fn decimal_text(value: i64, decimals: u8) -> String {
    decimal_text_with(value, decimals, '.')
}

/// [`decimal_text`] with `separator` between the whole and the fraction.
pub(crate) fn decimal_text_with(value: i64, decimals: u8, separator: char) -> String {
    if decimals == 0 {
        return value.to_string();
    }
    let digits = value.unsigned_abs().to_string();
    let width = usize::from(decimals) + 1;
    let digits = format!("{digits:0>width$}");
    let (int, frac) = digits.split_at(digits.len() - usize::from(decimals));
    let sign = if value < 0 { "-" } else { "" };
    format!("{sign}{int}{separator}{frac}")
}

/// Under a second in milliseconds, else seconds with at most one decimal.
fn write_duration(out: &mut String, ms: u64, sep: char) -> std::fmt::Result {
    if ms < 1000 {
        return write!(out, "{ms} ms");
    }
    let tenths = (ms + 50) / 100;
    if tenths.is_multiple_of(10) {
        write!(out, "{} s", tenths / 10)
    } else {
        write!(out, "{}{sep}{} s", tenths / 10, tenths % 10)
    }
}

/// Bytes, KB, MB or GB (powers of 1000), one decimal above bytes.
fn write_bytes(out: &mut String, n: u64, sep: char) -> std::fmt::Result {
    const UNITS: [&str; 3] = ["KB", "MB", "GB"];
    if n < 1000 {
        return write!(out, "{n} bytes");
    }
    let mut unit = 0;
    let mut scale = 1000u64;
    while unit + 1 < UNITS.len() && n >= scale * 1000 {
        unit += 1;
        scale *= 1000;
    }
    let tenths = (u128::from(n) * 10 + u128::from(scale) / 2) / u128::from(scale);
    write!(out, "{}{sep}{} {}", tenths / 10, tenths % 10, UNITS[unit])
}

/// The gettext template (`.pot` entries) of the whole table: `msgctxt` is the id,
/// `msgid` the English template, `msgid_plural` its plural form (decision 8).
#[must_use]
pub fn export_pot() -> String {
    let mut out = String::new();
    for e in entries() {
        out.push_str(&pot_entry(e.id, e.template, e.plural));
    }
    out
}

/// One `.pot` entry: `context`, the English `msgid` and its plural, with empty
/// translations and a blank line after it. Used for the catalogue and for the labels
/// of ADR-0273 decision 7.
#[must_use]
pub fn pot_entry(context: &str, msgid: &str, plural: Option<&str>) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "msgctxt {}", po_quote(context));
    let _ = writeln!(out, "msgid {}", po_quote(msgid));
    if let Some(plural) = plural {
        let _ = writeln!(out, "msgid_plural {}", po_quote(plural));
        let _ = writeln!(out, "msgstr[0] \"\"\nmsgstr[1] \"\"\n");
    } else {
        let _ = writeln!(out, "msgstr \"\"\n");
    }
    out
}

fn po_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
