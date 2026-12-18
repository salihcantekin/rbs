//! The English labels of a schema, collected for a translation catalogue (ADR-0213
//! decision 9, ADR-0273 decisions 1 and 7).
//!
//! Every label is one [`LabelEntry`]: a `msgctxt` and the English `msgid`. The contexts
//! are dotted and built from the owner's id, so they never equal a Slint component
//! name:
//!
//! | Text | Context |
//! | --- | --- |
//! | a type's name | `param.<type id>` |
//! | a field's label | `param.<type id>.<key>` |
//! | a field's help sentence | `param.<type id>.<key>.help` |
//! | a choice option's label | `param.<type id>.<key>.option.<option key>` |
//!
//! Units ("px", "dB") and the rules a type states for the control API are not labels.
//! The collection allocates and runs only when the catalogue is exported or checked,
//! never on a hot path.

use crate::doc::{DocField, DocKind};
use crate::{Field, FieldKind};

/// One translatable English text and the context it belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabelEntry {
    /// The gettext `msgctxt`, dotted (see the module docs).
    pub context: String,
    /// The English text, the `msgid`.
    pub msgid: String,
}

impl LabelEntry {
    /// An entry with this context and English text.
    pub fn new(context: impl Into<String>, msgid: impl Into<String>) -> Self {
        Self {
            context: context.into(),
            msgid: msgid.into(),
        }
    }
}

/// The name of a type with id `type_id`: `param.<type id>`.
pub fn push_name(out: &mut Vec<LabelEntry>, type_id: &str, name: &str) {
    if !name.is_empty() {
        out.push(LabelEntry::new(format!("param.{type_id}"), name));
    }
}

/// The labels of run-time `fields` of the type `type_id`.
pub fn push_fields(out: &mut Vec<LabelEntry>, type_id: &str, fields: &[Field]) {
    for f in fields {
        push_field(out, type_id, &f.key, &f.label, &f.help, Some(&f.kind));
    }
}

/// The labels of document `fields` of the type `type_id`.
pub fn push_doc_fields(out: &mut Vec<LabelEntry>, type_id: &str, fields: &[DocField]) {
    for f in fields {
        let kind = match &f.kind {
            DocKind::Plain { kind } => Some(kind),
            _ => None,
        };
        push_field(out, type_id, f.key, f.label, f.help, kind);
    }
}

fn push_field(
    out: &mut Vec<LabelEntry>,
    type_id: &str,
    key: &str,
    label: &str,
    help: &str,
    kind: Option<&FieldKind>,
) {
    let base = format!("param.{type_id}.{key}");
    if !label.is_empty() {
        out.push(LabelEntry::new(base.clone(), label));
    }
    if !help.is_empty() {
        out.push(LabelEntry::new(format!("{base}.help"), help));
    }
    if let Some(FieldKind::Choice { options, .. }) = kind {
        for (option_key, option_label) in options.iter() {
            if !option_label.is_empty() {
                out.push(LabelEntry::new(
                    format!("{base}.option.{option_key}"),
                    option_label,
                ));
            }
        }
    }
}

/// Sorts `entries` by context and drops exact repeats, so a label shared by two
/// places (the same field in two types is a different context, so only a type listed
/// twice repeats).
pub fn tidy(entries: &mut Vec<LabelEntry>) {
    entries.sort_by(|a, b| a.context.cmp(&b.context).then(a.msgid.cmp(&b.msgid)));
    entries.dedup();
}

/// A context that two different English texts claim, if any. A context names one
/// text, so this is a bug in a schema (two options with one key, say).
pub fn conflict(entries: &[LabelEntry]) -> Option<&str> {
    let mut seen = std::collections::HashMap::new();
    for e in entries {
        if let Some(prev) = seen.insert(e.context.as_str(), e.msgid.as_str())
            && prev != e.msgid
        {
            return Some(&e.context);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::DocKind;

    #[test]
    fn a_field_gives_label_help_and_options() {
        const FIELDS: &[DocField] = &[
            DocField::new(
                "mode",
                "Mode",
                DocKind::choice(&[("a", "Alpha"), ("b", "Beta")], "a"),
            )
            .with_help("Which one."),
            DocField::new("on", "On", DocKind::toggle(false)),
        ];
        let mut out = Vec::new();
        push_name(&mut out, "t.x", "Thing");
        push_doc_fields(&mut out, "t.x", FIELDS);
        let got: Vec<(&str, &str)> = out
            .iter()
            .map(|e| (e.context.as_str(), e.msgid.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                ("param.t.x", "Thing"),
                ("param.t.x.mode", "Mode"),
                ("param.t.x.mode.help", "Which one."),
                ("param.t.x.mode.option.a", "Alpha"),
                ("param.t.x.mode.option.b", "Beta"),
                ("param.t.x.on", "On"),
            ]
        );
    }

    #[test]
    fn run_time_fields_give_the_same_contexts() {
        let fields = [Field::toggle("on", "On", true)];
        let mut out = Vec::new();
        push_fields(&mut out, "t.y", &fields);
        assert_eq!(out, [LabelEntry::new("param.t.y.on", "On")]);
    }

    #[test]
    fn tidy_sorts_and_drops_repeats_and_conflict_finds_clashes() {
        let mut e = vec![
            LabelEntry::new("b", "B"),
            LabelEntry::new("a", "A"),
            LabelEntry::new("a", "A"),
        ];
        tidy(&mut e);
        assert_eq!(e.len(), 2);
        assert_eq!(e[0].context, "a");
        assert_eq!(conflict(&e), None);
        e.push(LabelEntry::new("a", "Other"));
        assert_eq!(conflict(&e), Some("a"));
    }
}
