//! Checks of a whole `.po` file against the `.pot` (ADR-0273 decisions 5 and 9).
//!
//! Used by the tests of every committed `translations/<tag>/<n>.po`, and by the
//! "offered only when the first-run page and menus are covered" rule of decision 5.
//! Nothing here runs while the program draws: a file is audited when it is committed or
//! chosen.

use std::collections::HashSet;

use super::{PoError, Translation, parse_entries};

/// The identity of one entry: its context and English text.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EntryKey {
    /// The `msgctxt`, when the entry has one.
    pub context: Option<String>,
    /// The English `msgid`.
    pub msgid: String,
    /// The English `msgid_plural`, when the entry has one.
    pub msgid_plural: Option<String>,
}

impl std::fmt::Display for EntryKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.context {
            Some(c) => write!(f, "[{c}] {:?}", self.msgid),
            None => write!(f, "{:?}", self.msgid),
        }
    }
}

/// The entries of a `.pot` or `.po` text, without the header and obsolete ones.
///
/// # Errors
/// [`PoError::Syntax`] when the text is not valid `.po`.
pub fn entry_keys(text: &str) -> Result<Vec<EntryKey>, PoError> {
    Ok(
        parse_entries(text.strip_prefix('\u{feff}').unwrap_or(text))?
            .into_iter()
            .filter(|e| !e.obsolete && !(e.msgctxt.is_none() && e.msgid.is_empty()))
            .map(|e| EntryKey {
                context: e.msgctxt,
                msgid: e.msgid,
                msgid_plural: e.msgid_plural,
            })
            .collect(),
    )
}

/// What a `.po` file holds, measured against a template.
#[derive(Debug, Default)]
pub struct Audit {
    /// Entries of the template the file translates and the checks keep.
    pub translated: usize,
    /// Entries of the template the file leaves empty or `fuzzy` (English shows).
    pub untranslated: usize,
    /// Entries the file translates but the per-entry checks refuse: placeholders that
    /// differ, a wrong number of plural forms, too long, or unsafe characters. A
    /// committed file must have none.
    pub refused: Vec<EntryKey>,
    /// Entries of the file that the template no longer has (an id that was removed or
    /// an English text that changed). Reported, not a failure (decision 9).
    pub unknown: Vec<EntryKey>,
}

/// Audits the `.po` text `po` of language `tag` against the template entries `pot`.
///
/// # Errors
/// [`PoError`] when the whole file is refused.
pub fn audit(tag: &str, po: &str, pot: &[EntryKey]) -> Result<Audit, PoError> {
    let translation = Translation::parse(tag, po)?;
    let known: HashSet<&EntryKey> = pot.iter().collect();
    let mut out = Audit::default();
    for key in entry_keys(po)? {
        if !known.contains(&key) {
            out.unknown.push(key);
        }
    }
    let written: HashSet<EntryKey> = entry_keys(po)?.into_iter().collect();
    let empty = |raw: &super::RawEntry| {
        raw.fuzzy || raw.msgstr.is_empty() || raw.msgstr.iter().any(String::is_empty)
    };
    let raw = parse_entries(po.strip_prefix('\u{feff}').unwrap_or(po))?;
    for key in pot {
        let kept = translation
            .forms(
                key.context.as_deref(),
                &key.msgid,
                key.msgid_plural.as_deref(),
            )
            .is_some();
        if kept {
            out.translated += 1;
        } else if written.contains(key)
            && raw.iter().any(|r| {
                !r.obsolete
                    && r.msgctxt == key.context
                    && r.msgid == key.msgid
                    && r.msgid_plural == key.msgid_plural
                    && !empty(r)
            })
        {
            out.refused.push(key.clone());
        } else {
            out.untranslated += 1;
        }
    }
    Ok(out)
}

/// Why a `required.toml` was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequiredError(pub String);

impl std::fmt::Display for RequiredError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "required.toml: {}", self.0)
    }
}

impl std::error::Error for RequiredError {}

/// What a language must cover before it is offered (decision 5): every entry of the
/// listed Slint components and of the listed dotted context prefixes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Required {
    components: Vec<String>,
    prefixes: Vec<String>,
}

/// The one format number of `required.toml` this reader knows.
const REQUIRED_FORMAT: i64 = 1;

impl Required {
    /// Reads `translations/required.toml`:
    ///
    /// ```toml
    /// format = 1
    /// components = ["OverlayHost"]   # Slint component names (msgctxt)
    /// prefixes = ["command."]        # dotted msgctxt prefixes of Rust-built text
    /// ```
    ///
    /// # Errors
    /// [`RequiredError`] on a wrong format number, a missing or empty list, or an
    /// entry that is not a plain string.
    pub fn parse(text: &str) -> Result<Self, RequiredError> {
        let table: toml::Table = text
            .parse()
            .map_err(|e: toml::de::Error| RequiredError(e.message().to_owned()))?;
        if table.get("format").and_then(toml::Value::as_integer) != Some(REQUIRED_FORMAT) {
            return Err(RequiredError(format!("format must be {REQUIRED_FORMAT}")));
        }
        let list = |key: &str| -> Result<Vec<String>, RequiredError> {
            table
                .get(key)
                .and_then(toml::Value::as_array)
                .ok_or_else(|| RequiredError(format!("{key} must be a list")))?
                .iter()
                .map(|v| {
                    v.as_str()
                        .filter(|s| !s.trim().is_empty())
                        .map(str::to_owned)
                        .ok_or_else(|| RequiredError(format!("{key} holds a non-text entry")))
                })
                .collect()
        };
        let components = list("components")?;
        let prefixes = list("prefixes")?;
        if components.is_empty() && prefixes.is_empty() {
            return Err(RequiredError("lists nothing".to_owned()));
        }
        Ok(Self {
            components,
            prefixes,
        })
    }

    /// Whether `key` must be translated.
    #[must_use]
    pub fn needs(&self, key: &EntryKey) -> bool {
        let Some(ctx) = key.context.as_deref() else {
            return false;
        };
        self.components.iter().any(|c| c == ctx)
            || self.prefixes.iter().any(|p| ctx.starts_with(p.as_str()))
    }

    /// The required entries of the template `pot`.
    #[must_use]
    pub fn entries<'a>(&self, pot: &'a [EntryKey]) -> Vec<&'a EntryKey> {
        pot.iter().filter(|k| self.needs(k)).collect()
    }

    /// The required entries `translation` does not translate (empty, `fuzzy`, refused
    /// by the per-entry checks, or with changed English).
    #[must_use]
    pub fn missing<'a>(&self, pot: &'a [EntryKey], translation: &Translation) -> Vec<&'a EntryKey> {
        self.entries(pot)
            .into_iter()
            .filter(|k| {
                translation
                    .forms(k.context.as_deref(), &k.msgid, k.msgid_plural.as_deref())
                    .is_none()
            })
            .collect()
    }
}
