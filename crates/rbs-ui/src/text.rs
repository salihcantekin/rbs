//! Text the host sends as a message id with typed arguments, and the catalogue that
//! turns it into words (ADR-0215).
//!
//! The studio host and the OBS importer never build a user-facing sentence: they make a
//! [`Message`] with one of the typed constructors the [`catalogue`] table generates
//! (`Message::scene_not_found(7)`), and the UI layer renders it with [`render`]. The
//! English templates exist only in that table. A message crosses the control API as
//! `{ "id": "...", "args": { ... } }` in `error.data.text` (decision 6), which is the
//! serde form of [`Message`], so the window can rebuild and render a refusal it got as
//! an API error.
//!
//! - [`catalogue`]: the table of every message, by area.
//! - [`Catalogue`]: the words for one language; [`Catalogue::english`] is built in.
//! - [`export_pot`]: the gettext template of the table (decision 8).
//! - [`po`]: a `.po` file read into a [`Translation`] (ADR-0273).

mod args;
pub mod catalogue;
pub mod fold;
pub mod number;
pub mod po;
mod render;
mod serde_form;

pub use args::{Arg, Decimal, Kind, param};
pub use po::{PoError, Translation};
pub use render::{Catalogue, Translated, export_pot, pot_entry, render, render_english};

/// One message of the table: its id, English template and arguments.
#[derive(Debug)]
pub struct Entry {
    /// The stable id (`scene.not-found`, decision 4).
    pub id: &'static str,
    /// The English template, with `{name}` placeholders.
    pub template: &'static str,
    /// The English plural form, for a message with a [`Kind::Count`] argument.
    pub plural: Option<&'static str>,
    /// The arguments' names and kinds, in the constructor's order.
    pub args: &'static [(&'static str, Kind)],
}

/// Entries are equal when their ids are (ids are unique, a test checks it).
impl PartialEq for Entry {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for Entry {}

/// A user-facing sentence as an id and typed arguments (ADR-0215 decision 1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    entry: &'static Entry,
    args: Vec<Arg>,
}

impl Message {
    /// A message of `entry` with `args`, in the entry's order. Only the generated
    /// constructors and the serde form call this, so the kinds always match.
    pub(crate) fn new(entry: &'static Entry, args: Vec<Arg>) -> Self {
        Self { entry, args }
    }

    /// The message's stable id.
    #[must_use]
    pub fn id(&self) -> &'static str {
        self.entry.id
    }

    /// The table entry.
    #[must_use]
    pub fn entry(&self) -> &'static Entry {
        self.entry
    }

    /// The arguments, in the entry's order.
    #[must_use]
    pub fn args(&self) -> &[Arg] {
        &self.args
    }

    /// The argument called `name`.
    #[must_use]
    pub fn arg(&self, name: &str) -> Option<&Arg> {
        let at = self.entry.args.iter().position(|(n, _)| *n == name)?;
        self.args.get(at)
    }

    /// Several sentences shown one after the other, in order, or `None` when there
    /// are none (an import entry's notes, for example).
    #[must_use]
    pub fn joined(parts: impl IntoIterator<Item = Message>) -> Option<Message> {
        let mut parts: Vec<Message> = parts.into_iter().collect();
        let mut out = parts.pop()?;
        while let Some(before) = parts.pop() {
            out = Message::pair(before, out);
        }
        Some(out)
    }

    /// The English words: the control API's `error.message` and the window until a
    /// translation exists.
    #[must_use]
    pub fn english(&self) -> String {
        render_english(self)
    }
}

impl std::fmt::Display for Message {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.english())
    }
}

/// A message equals text when its English rendering does (for tests and checks that
/// compare with today's wording).
impl PartialEq<str> for Message {
    fn eq(&self, other: &str) -> bool {
        self.english() == other
    }
}

/// See `PartialEq<str>`.
impl PartialEq<&str> for Message {
    fn eq(&self, other: &&str) -> bool {
        self.english() == *other
    }
}

/// The language the windows show: English until one is set (ADR-0273 decision 6).
/// Read on the UI thread when text is built, never on a hot path.
struct Shown {
    /// The messages' words.
    catalogue: std::sync::Arc<Catalogue>,
    /// The file it came from, for the labelled entries of decision 7 ([`label`]).
    translation: Option<std::sync::Arc<Translation>>,
}

static SHOWN: std::sync::RwLock<Option<Shown>> = std::sync::RwLock::new(None);

fn shown<R>(f: impl FnOnce(Option<&Shown>) -> R) -> R {
    f(SHOWN
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref())
}

/// Shows every message and label from now on in `translation`'s language, or in
/// English with `None` (ADR-0273 decision 6).
pub fn set_language(translation: Option<std::sync::Arc<Translation>>) {
    let new = translation.map(|t| Shown {
        catalogue: std::sync::Arc::new(Catalogue::from_translation(&t)),
        translation: Some(t),
    });
    *SHOWN
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = new;
}

/// `message` as the window shows it: in the language set with [`set_language`],
/// English until one is. Every piece of shell text goes through here, so the language
/// switch has one place to change.
#[must_use]
pub fn show(message: &Message) -> String {
    let catalogue = shown(|s| s.map(|s| s.catalogue.clone()));
    show_in(message, catalogue.as_deref())
}

/// A labelled entry of ADR-0273 decision 7 (a schema label `param.<type id>.<key>`,
/// an option `option.<list id>.<key>`) as the window shows it: the translation of
/// `english` under `context`, else `english` itself.
#[must_use]
pub fn label(context: &str, english: &str) -> String {
    shown(|s| label_in(s.and_then(|s| s.translation.as_deref()), context, english))
}

/// `value` with `decimals` digits after the decimal separator of the language shown
/// (ADR-0273 decision 8): `1,4` in Turkish, `1.4` in English.
#[must_use]
pub fn decimal(value: f64, decimals: usize) -> String {
    let separator = shown(|s| {
        s.and_then(|s| s.translation.as_deref())
            .map_or('.', |t| t.rules().decimal_separator)
    });
    number::format_decimal(value, decimals, separator)
}

/// A schema type's name (`param.<type id>`) in the language shown.
#[must_use]
pub fn param_name(type_id: &str, english: &str) -> String {
    label(&format!("param.{type_id}"), english)
}

/// A schema field's label (`param.<type id>.<key>`) in the language shown.
#[must_use]
pub fn param_label(type_id: &str, key: &str, english: &str) -> String {
    label(&format!("param.{type_id}.{key}"), english)
}

/// A schema field's help sentence (`param.<type id>.<key>.help`) in the language shown.
#[must_use]
pub fn param_help(type_id: &str, key: &str, english: &str) -> String {
    label(&format!("param.{type_id}.{key}.help"), english)
}

/// A choice option's label (`param.<type id>.<key>.option.<option>`) in the language
/// shown.
#[must_use]
pub fn param_option(type_id: &str, key: &str, option: &str, english: &str) -> String {
    label(&format!("param.{type_id}.{key}.option.{option}"), english)
}

/// [`label`] in `translation`'s words, English for `None`: without the global.
#[must_use]
pub fn label_in(translation: Option<&Translation>, context: &str, english: &str) -> String {
    translation
        .and_then(|t| t.translate(Some(context), english))
        .unwrap_or(english)
        .to_owned()
}

/// `message` in `shown`'s words, English for `None`: [`show`] without the global.
#[must_use]
pub fn show_in(message: &Message, shown: Option<&Catalogue>) -> String {
    match shown {
        Some(catalogue) => render(message, catalogue),
        None => render_english(message),
    }
}

/// The text of an entry that takes no arguments (a command title, a key name), as the
/// window shows it ([`show`]).
#[must_use]
pub fn show_entry(entry: &'static Entry) -> String {
    show(&Message::new(entry, Vec::new()))
}

/// Every entry of the table, for checks and the export.
pub fn entries() -> impl Iterator<Item = &'static Entry> {
    catalogue::AREAS
        .iter()
        .flat_map(|area| area.iter().copied())
}

/// The entry with this id.
#[must_use]
pub fn entry(id: &str) -> Option<&'static Entry> {
    use std::collections::HashMap;
    use std::sync::OnceLock;
    static INDEX: OnceLock<HashMap<&'static str, &'static Entry>> = OnceLock::new();
    INDEX
        .get_or_init(|| entries().map(|e| (e.id, e)).collect())
        .get(id)
        .copied()
}

#[cfg(test)]
mod tests;
