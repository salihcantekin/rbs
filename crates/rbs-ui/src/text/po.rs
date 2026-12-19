//! Reading a gettext `.po` file into a [`Translation`] (ADR-0273 decisions 1-3).
//!
//! One file holds every translated string of one language: the Slint `@tr` entries,
//! the [`super::catalogue`] messages and the dotted labels of decision 1. An entry is
//! found by its context (`msgctxt`) and its English `msgid` (and `msgid_plural`), so a
//! reworded English text stops matching and shows in English.
//!
//! The reader is toolkit-neutral: `rbs-app` hands the result to Slint, and
//! [`super::Catalogue::from_translation`] to the host text. A file is read once, when
//! the language is chosen, never per frame or per string.
//!
//! Refusals:
//! - the whole file (an error) when it is too large, not UTF-8, not valid `.po`, for a
//!   language missing from the [`language_rules`] table, or when its `Plural-Forms`
//!   header is missing or does not agree with that table (decision 3);
//! - one entry (English is shown for it, decisions 2 and 10) when it is empty, `fuzzy`,
//!   has placeholders other than the English ones, has the wrong number of plural forms,
//!   is longer than four times its English text (or 32 characters when that is more),
//!   or holds control characters, bidi
//!   override characters or line breaks the English does not have.

use std::collections::{BTreeSet, HashMap};
use std::fmt;

mod audit;

pub use audit::{Audit, EntryKey, Required, RequiredError, audit, entry_keys};

/// Largest `.po` file read (decision 10).
pub const MAX_FILE_BYTES: usize = 4 * 1024 * 1024;

/// How many times longer than its English text a translation may be (decision 10).
const MAX_GROWTH: usize = 4;

/// The length in characters a translation may always reach, so short labels such as
/// "Go" can become "Yayına başla" (decision 10).
const MIN_CAP: usize = 32;

/// What one language needs that a `.po` file cannot be trusted to say: its plural rule
/// and its decimal separator (decisions 3 and 8).
#[derive(Debug)]
pub struct LanguageRules {
    /// The BCP 47 tag, lower case (`tr`, `pt-br`).
    pub tag: &'static str,
    /// The number of plural forms.
    pub nplurals: usize,
    /// The `plural=` expression a file must carry, without spaces or outer brackets.
    plural_expr: &'static str,
    /// Which form a count picks.
    pub plural: fn(u64) -> usize,
    /// The decimal separator of numbers (decision 8).
    pub decimal_separator: char,
}

fn one_form(_: u64) -> usize {
    0
}

fn not_one(n: u64) -> usize {
    usize::from(n != 1)
}

fn above_one(n: u64) -> usize {
    usize::from(n > 1)
}

/// Russian and Ukrainian: 1, 21, 31 ...; 2-4, 22-24 ...; the rest.
fn east_slavic(n: u64) -> usize {
    if n % 10 == 1 && n % 100 != 11 {
        0
    } else if (2..=4).contains(&(n % 10)) && !(12..=14).contains(&(n % 100)) {
        1
    } else {
        2
    }
}

/// Polish: 1; 2-4, 22-24 ... (not 12-14); the rest.
fn polish(n: u64) -> usize {
    if n == 1 {
        0
    } else if (2..=4).contains(&(n % 10)) && !(12..=14).contains(&(n % 100)) {
        1
    } else {
        2
    }
}

const NOT_ONE: &str = "n!=1";
const ABOVE_ONE: &str = "n>1";
const EAST_SLAVIC: &str = "n%10==1&&n%100!=11?0:n%10>=2&&n%10<=4&&(n%100<10||n%100>=20)?1:2";
const POLISH: &str = "n==1?0:n%10>=2&&n%10<=4&&(n%100<10||n%100>=20)?1:2";

macro_rules! rules {
    ($($tag:literal: $n:literal, $expr:expr, $fn:ident, $sep:literal;)*) => {
        &[$(LanguageRules {
            tag: $tag,
            nplurals: $n,
            plural_expr: $expr,
            plural: $fn,
            decimal_separator: $sep,
        }),*]
    };
}

/// Every language a file may be for (decision 3). A language not here is refused until
/// a line is added; its plural rule and separator come from CLDR.
static RULES: &[LanguageRules] = rules! {
    "en": 2, NOT_ONE, not_one, '.';
    "tr": 2, NOT_ONE, not_one, ',';
    "de": 2, NOT_ONE, not_one, ',';
    "es": 2, NOT_ONE, not_one, ',';
    "it": 2, NOT_ONE, not_one, ',';
    "nl": 2, NOT_ONE, not_one, ',';
    "pt": 2, NOT_ONE, not_one, ',';
    "pt-br": 2, ABOVE_ONE, above_one, ',';
    "fr": 2, ABOVE_ONE, above_one, ',';
    "ru": 3, EAST_SLAVIC, east_slavic, ',';
    "uk": 3, EAST_SLAVIC, east_slavic, ',';
    "pl": 3, POLISH, polish, ',';
    "ja": 1, "0", one_form, '.';
    "ko": 1, "0", one_form, '.';
    "zh": 1, "0", one_form, '.';
};

/// Every language of the table.
pub fn languages() -> impl Iterator<Item = &'static LanguageRules> {
    RULES.iter()
}

/// The rules for `tag`: the full tag first (`pt-BR`), then the language alone (`pt`).
/// Case and `_` versus `-` do not matter.
#[must_use]
pub fn language_rules(tag: &str) -> Option<&'static LanguageRules> {
    let tag = tag.trim().replace('_', "-").to_ascii_lowercase();
    let find = |t: &str| RULES.iter().find(|r| r.tag == t);
    find(&tag).or_else(|| find(tag.split('-').next().unwrap_or_default()))
}

/// Why a whole file was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PoError {
    /// Larger than [`MAX_FILE_BYTES`].
    TooLarge {
        /// The file's size in bytes.
        bytes: usize,
    },
    /// Not UTF-8, or a `charset` other than UTF-8.
    NotUtf8,
    /// No line of [`language_rules`] for this tag.
    UnknownLanguage {
        /// The tag asked for.
        tag: String,
    },
    /// No `Plural-Forms` header.
    MissingPluralForms,
    /// The `Plural-Forms` header differs from the table.
    PluralFormsDisagree {
        /// The header as written.
        found: String,
    },
    /// Not valid `.po`.
    Syntax {
        /// The 1-based line.
        line: usize,
        /// What was wrong.
        what: &'static str,
    },
}

impl fmt::Display for PoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge { bytes } => write!(f, "file of {bytes} bytes is too large"),
            Self::NotUtf8 => f.write_str("file is not UTF-8"),
            Self::UnknownLanguage { tag } => write!(f, "no plural rule for language {tag:?}"),
            Self::MissingPluralForms => f.write_str("no Plural-Forms header"),
            Self::PluralFormsDisagree { found } => {
                write!(f, "Plural-Forms {found:?} differs from the language table")
            }
            Self::Syntax { line, what } => write!(f, "line {line}: {what}"),
        }
    }
}

impl std::error::Error for PoError {}

/// One kept entry: its English plural (when it has one) and its translated forms.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Kept {
    msgid_plural: Option<String>,
    forms: Vec<String>,
}

/// The words of one language, read from a `.po` file (decision 3).
#[derive(Debug, Clone)]
pub struct Translation {
    rules: &'static LanguageRules,
    /// Entries by context (`""` for none), then by English `msgid`.
    entries: HashMap<String, HashMap<String, Kept>>,
    /// The `X-RBS-Pack-Version` header (decision 10), when the file has one.
    pack_version: Option<u32>,
    /// Entries left out by the per-entry checks.
    dropped: usize,
}

impl Translation {
    /// Reads `bytes`, a `.po` file for the language `tag`.
    ///
    /// # Errors
    /// [`PoError`] when the whole file is refused.
    pub fn from_bytes(tag: &str, bytes: &[u8]) -> Result<Self, PoError> {
        if bytes.len() > MAX_FILE_BYTES {
            return Err(PoError::TooLarge { bytes: bytes.len() });
        }
        let text = std::str::from_utf8(bytes).map_err(|_| PoError::NotUtf8)?;
        Self::parse(tag, text)
    }

    /// Reads `text`, a `.po` file for the language `tag`.
    ///
    /// # Errors
    /// [`PoError`] when the whole file is refused.
    pub fn parse(tag: &str, text: &str) -> Result<Self, PoError> {
        if text.len() > MAX_FILE_BYTES {
            return Err(PoError::TooLarge { bytes: text.len() });
        }
        let rules = language_rules(tag).ok_or_else(|| PoError::UnknownLanguage {
            tag: tag.to_owned(),
        })?;
        let raw = parse_entries(text.strip_prefix('\u{feff}').unwrap_or(text))?;
        let mut header = None;
        let mut out = Self {
            rules,
            entries: HashMap::new(),
            pack_version: None,
            dropped: 0,
        };
        for e in raw {
            if e.obsolete {
                continue;
            }
            if e.msgctxt.is_none() && e.msgid.is_empty() {
                header = Some(e.single_form().unwrap_or_default().to_owned());
                continue;
            }
            match keep(&e, rules) {
                Some(kept) => {
                    out.entries
                        .entry(e.msgctxt.unwrap_or_default())
                        .or_default()
                        .insert(e.msgid, kept);
                }
                None => out.dropped += 1,
            }
        }
        out.pack_version = check_header(header.as_deref(), rules)?;
        Ok(out)
    }

    /// The language's rules (plural, decimal separator).
    #[must_use]
    pub fn rules(&self) -> &'static LanguageRules {
        self.rules
    }

    /// The language's tag, lower case, as in the table.
    #[must_use]
    pub fn tag(&self) -> &'static str {
        self.rules.tag
    }

    /// The file's `X-RBS-Pack-Version` (decision 10).
    #[must_use]
    pub fn pack_version(&self) -> Option<u32> {
        self.pack_version
    }

    /// How many entries were kept.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.values().map(HashMap::len).sum()
    }

    /// True when no entry was kept.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// How many entries the per-entry checks left out (English shows for them).
    #[must_use]
    pub fn dropped(&self) -> usize {
        self.dropped
    }

    fn find(&self, context: Option<&str>, msgid: &str) -> Option<&Kept> {
        self.entries.get(context.unwrap_or_default())?.get(msgid)
    }

    /// The translation of a text without plural, or `None` for English.
    #[must_use]
    pub fn translate(&self, context: Option<&str>, msgid: &str) -> Option<&str> {
        let kept = self.find(context, msgid)?;
        if kept.msgid_plural.is_some() {
            return None;
        }
        kept.forms.first().map(String::as_str)
    }

    /// The translation of a text with plural for the count `n`, or `None` for English.
    /// The entry must have the same English plural.
    #[must_use]
    pub fn ntranslate(
        &self,
        context: Option<&str>,
        msgid: &str,
        msgid_plural: &str,
        n: u64,
    ) -> Option<&str> {
        let kept = self.find(context, msgid)?;
        if kept.msgid_plural.as_deref() != Some(msgid_plural) {
            return None;
        }
        kept.forms.get((self.rules.plural)(n)).map(String::as_str)
    }

    /// The translated forms of an entry when its English text (and plural) is exactly
    /// `msgid` (and `msgid_plural`): the singular or only form first.
    #[must_use]
    pub fn forms(
        &self,
        context: Option<&str>,
        msgid: &str,
        msgid_plural: Option<&str>,
    ) -> Option<&[String]> {
        let kept = self.find(context, msgid)?;
        (kept.msgid_plural.as_deref() == msgid_plural).then_some(kept.forms.as_slice())
    }
}

/// The header's checks: `charset`, `Plural-Forms` against the table, and the pack
/// version.
fn check_header(header: Option<&str>, rules: &LanguageRules) -> Result<Option<u32>, PoError> {
    let mut plural_forms = None;
    let mut pack_version = None;
    for line in header.unwrap_or_default().lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match key.trim().to_ascii_lowercase().as_str() {
            "plural-forms" => plural_forms = Some(value.to_owned()),
            "x-rbs-pack-version" => pack_version = value.parse::<u32>().ok(),
            "content-type" => {
                let charset = value
                    .split(';')
                    .filter_map(|p| p.trim().split_once('='))
                    .find(|(k, _)| k.trim().eq_ignore_ascii_case("charset"))
                    .map(|(_, v)| v.trim().to_owned());
                if let Some(c) = charset
                    && !c.eq_ignore_ascii_case("utf-8")
                    && !c.eq_ignore_ascii_case("utf8")
                {
                    return Err(PoError::NotUtf8);
                }
            }
            _ => {}
        }
    }
    let found = plural_forms.ok_or(PoError::MissingPluralForms)?;
    if plural_forms_agree(&found, rules) {
        Ok(pack_version)
    } else {
        Err(PoError::PluralFormsDisagree { found })
    }
}

/// `nplurals=2; plural=(n != 1);` against the table, ignoring spaces, a final `;` and
/// brackets around the whole expression.
fn plural_forms_agree(header: &str, rules: &LanguageRules) -> bool {
    let squeezed: String = header.chars().filter(|c| !c.is_whitespace()).collect();
    let mut nplurals = None;
    let mut expr = None;
    for part in squeezed.split(';').filter(|p| !p.is_empty()) {
        if let Some(n) = part.strip_prefix("nplurals=") {
            nplurals = n.parse::<usize>().ok();
        } else if let Some(e) = part.strip_prefix("plural=") {
            expr = Some(strip_outer_brackets(e));
        }
    }
    nplurals == Some(rules.nplurals) && expr == Some(rules.plural_expr)
}

fn strip_outer_brackets(mut e: &str) -> &str {
    while let Some(inner) = e.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
        // Only when the first bracket closes at the very end: `(a)?(b):(c)` stays.
        let mut depth = 0i32;
        let wraps = e.char_indices().all(|(i, c)| {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            depth > 0 || i == e.len() - 1
        });
        if !wraps {
            break;
        }
        e = inner;
    }
    e
}

/// The per-entry checks of decisions 2 and 10: the kept entry, or `None` for English.
fn keep(e: &RawEntry, rules: &LanguageRules) -> Option<Kept> {
    if e.fuzzy || e.msgstr.is_empty() || e.msgstr.iter().any(String::is_empty) {
        return None;
    }
    let english: Vec<&str> = std::iter::once(e.msgid.as_str())
        .chain(e.msgid_plural.as_deref())
        .collect();
    match &e.msgid_plural {
        None => {
            if e.msgstr.len() != 1 || e.plural_indexed {
                return None;
            }
            if placeholders(&e.msgstr[0]) != placeholders(&e.msgid) {
                return None;
            }
        }
        Some(plural) => {
            if e.msgstr.len() != rules.nplurals {
                return None;
            }
            // A form may leave out what only one English form has (`One item` /
            // `{n} items`), but never adds a placeholder or drops a shared one.
            let a = placeholders(&e.msgid);
            let b = placeholders(plural);
            let any: BTreeSet<_> = a.union(&b).cloned().collect();
            let both: BTreeSet<_> = a.intersection(&b).cloned().collect();
            if e.msgstr.iter().any(|f| {
                let p = placeholders(f);
                !p.is_subset(&any) || !both.is_subset(&p)
            }) {
                return None;
            }
        }
    }
    let longest = english.iter().map(|s| s.chars().count()).max().unwrap_or(0);
    let cap = (longest * MAX_GROWTH).max(MIN_CAP);
    if e.msgstr
        .iter()
        .any(|f| f.chars().count() > cap || !safe_characters(f, &english))
    {
        return None;
    }
    Some(Kept {
        msgid_plural: e.msgid_plural.clone(),
        forms: e.msgstr.clone(),
    })
}

/// No control character, except a line break or tab the English also has, and no bidi
/// override or isolate character (decision 10).
fn safe_characters(form: &str, english: &[&str]) -> bool {
    form.chars().all(|c| match c {
        '\n' | '\t' | '\r' => english.iter().any(|s| s.contains(c)),
        '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => false,
        c => !c.is_control(),
    })
}

/// The placeholders of a template, with how often each appears: `{name}`, `{0}` and
/// Slint's positional `{}` (numbered here by order). `{{` and `}}` are literal braces.
fn placeholders(s: &str) -> BTreeSet<(String, usize)> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut positional = 0usize;
    let mut rest = s;
    while let Some(at) = rest.find(['{', '}']) {
        let tail = &rest[at..];
        if tail.starts_with("{{") || tail.starts_with("}}") {
            rest = &tail[2..];
            continue;
        }
        if tail.starts_with('{')
            && let Some(end) = tail.find('}')
        {
            let mut name = tail[1..end].to_owned();
            if name.is_empty() {
                name = format!("#{positional}");
                positional += 1;
            }
            *seen.entry(name).or_default() += 1;
            rest = &tail[end + 1..];
        } else {
            *seen.entry(tail[..1].to_owned()).or_default() += 1;
            rest = &tail[1..];
        }
    }
    seen.into_iter().collect()
}

/// One entry as written, before the checks.
#[derive(Debug, Default)]
struct RawEntry {
    msgctxt: Option<String>,
    msgid: String,
    msgid_plural: Option<String>,
    /// `msgstr` or `msgstr[0]`, `msgstr[1]` ... in index order.
    msgstr: Vec<String>,
    /// The forms were written as `msgstr[i]`.
    plural_indexed: bool,
    fuzzy: bool,
    obsolete: bool,
}

impl RawEntry {
    fn single_form(&self) -> Option<&str> {
        self.msgstr.first().map(String::as_str)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Ctxt,
    Id,
    IdPlural,
    Str(usize),
}

/// The entries of a `.po` file, in order.
fn parse_entries(text: &str) -> Result<Vec<RawEntry>, PoError> {
    let mut out = Vec::new();
    let mut cur = RawEntry::default();
    // False until the entry's `msgid` is seen.
    let mut has_id = false;
    let mut field: Option<Field> = None;
    let mut pending_fuzzy = false;

    // Ends the entry being read; `line` is where the next one starts.
    let finish = |cur: &mut RawEntry, has_id: &mut bool, out: &mut Vec<RawEntry>, line| {
        if *has_id {
            if cur.msgstr.is_empty() {
                return Err(PoError::Syntax {
                    line,
                    what: "msgid without msgstr",
                });
            }
            out.push(std::mem::take(cur));
        }
        *cur = RawEntry::default();
        *has_id = false;
        Ok(())
    };

    for (i, raw_line) in text.lines().enumerate() {
        let line_no = i + 1;
        let syntax = |what| PoError::Syntax {
            line: line_no,
            what,
        };
        let mut line = raw_line.trim();
        let mut obsolete = false;
        if let Some(rest) = line.strip_prefix("#~") {
            // An obsolete entry: read it like any other, then drop it.
            if rest.trim_start().starts_with('|') {
                continue;
            }
            line = rest.trim();
            obsolete = true;
        } else if let Some(flags) = line.strip_prefix("#,") {
            if field.is_some_and(|f| matches!(f, Field::Str(_))) {
                finish(&mut cur, &mut has_id, &mut out, line_no)?;
                field = None;
            }
            if flags.split(',').any(|f| f.trim() == "fuzzy") {
                pending_fuzzy = true;
            }
            continue;
        }
        if line.is_empty() || line.starts_with('#') {
            if line.is_empty() && field.is_some_and(|f| matches!(f, Field::Str(_))) {
                finish(&mut cur, &mut has_id, &mut out, line_no)?;
                field = None;
            }
            continue;
        }
        if line.starts_with('"') {
            let Some(f) = field else {
                return Err(syntax("text with no keyword before it"));
            };
            let s = unquote(line).ok_or_else(|| syntax("bad quoted text"))?;
            append(&mut cur, f, &s);
            continue;
        }
        let (keyword, rest) = line
            .split_once(|c: char| c.is_whitespace())
            .ok_or_else(|| syntax("keyword without text"))?;
        let value = unquote(rest.trim()).ok_or_else(|| syntax("bad quoted text"))?;
        let next = match keyword {
            "msgctxt" => Field::Ctxt,
            "msgid" => Field::Id,
            "msgid_plural" => Field::IdPlural,
            "msgstr" => Field::Str(0),
            k => {
                let index = k
                    .strip_prefix("msgstr[")
                    .and_then(|s| s.strip_suffix(']'))
                    .and_then(|s| s.parse::<usize>().ok())
                    .ok_or_else(|| syntax("unknown keyword"))?;
                Field::Str(index)
            }
        };
        // A new entry starts at `msgctxt`, or at `msgid` with no `msgctxt` before it.
        let starts = match next {
            Field::Ctxt => true,
            Field::Id => field != Some(Field::Ctxt),
            _ => false,
        };
        if starts {
            finish(&mut cur, &mut has_id, &mut out, line_no)?;
            cur.fuzzy = std::mem::take(&mut pending_fuzzy);
            cur.obsolete = obsolete;
        }
        match next {
            Field::Ctxt => {
                if cur.msgctxt.is_some() {
                    return Err(syntax("second msgctxt"));
                }
                cur.msgctxt = Some(String::new());
            }
            Field::Id => {
                if has_id {
                    return Err(syntax("second msgid"));
                }
                has_id = true;
            }
            Field::IdPlural => {
                if !has_id || cur.msgid_plural.is_some() {
                    return Err(syntax("msgid_plural out of place"));
                }
                cur.msgid_plural = Some(String::new());
            }
            Field::Str(index) => {
                if !has_id {
                    return Err(syntax("msgstr before msgid"));
                }
                let indexed = keyword != "msgstr";
                if index != cur.msgstr.len() || (index > 0 && !cur.plural_indexed) {
                    return Err(syntax("msgstr forms out of order"));
                }
                if index == 0 {
                    cur.plural_indexed = indexed;
                }
                cur.msgstr.push(String::new());
            }
        }
        field = Some(next);
        append(&mut cur, next, &value);
    }
    finish(&mut cur, &mut has_id, &mut out, text.lines().count() + 1)?;
    Ok(out)
}

fn append(e: &mut RawEntry, f: Field, s: &str) {
    let target = match f {
        Field::Ctxt => e.msgctxt.get_or_insert_with(String::new),
        Field::Id => &mut e.msgid,
        Field::IdPlural => e.msgid_plural.get_or_insert_with(String::new),
        Field::Str(_) => match e.msgstr.last_mut() {
            Some(s) => s,
            None => return,
        },
    };
    target.push_str(s);
}

/// The text of a `"..."` literal with C escapes, or `None` when it is not one.
fn unquote(s: &str) -> Option<String> {
    let inner = s.strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.push(match chars.next()? {
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                '"' => '"',
                '\\' => '\\',
                'a' => '\u{7}',
                'b' => '\u{8}',
                'f' => '\u{c}',
                'v' => '\u{b}',
                _ => return None,
            }),
            '"' => return None,
            c => out.push(c),
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests;
