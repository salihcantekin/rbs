//! `automation.types` (ADR-0200 decision 11): the registered trigger and condition
//! types with their settings, as the control API describes a document schema.

use rbs_api::request::{AutomationType, AutomationTypes, SettingField, SettingOption, ShownWhen};
use rbs_params::FieldKind;
use rbs_params::doc::{DocField, DocKind, TextHint, WEEKDAYS, time_text};
use serde_json::{Value, json};

use crate::registry::AutomationRegistry;

/// Every registered type, triggers and conditions, in registration order.
pub fn types(registry: &AutomationRegistry) -> AutomationTypes {
    AutomationTypes {
        triggers: registry
            .triggers()
            .map(|t| described(t.id(), t.name(), t.fields()))
            .collect(),
        conditions: registry
            .conditions()
            .map(|c| described(c.id(), c.name(), c.fields()))
            .collect(),
    }
}

fn described(id: &str, name: &str, fields: &[DocField]) -> AutomationType {
    AutomationType {
        id: id.to_owned(),
        name: name.to_owned(),
        fields: fields.iter().map(setting_field).collect(),
    }
}

/// One document field as the control API lists it.
pub fn setting_field(f: &DocField) -> SettingField {
    let mut s = SettingField {
        key: f.key.to_owned(),
        label: f.label.to_owned(),
        kind: String::new(),
        help: f.help.to_owned(),
        optional: f.optional,
        required: f.required,
        default: None,
        min: None,
        max: None,
        unit: String::new(),
        max_len: None,
        hint: None,
        options: Vec::new(),
        list: None,
        shown_when: f.shown_when.map(|(key, option)| ShownWhen {
            key: key.to_owned(),
            option: option.to_owned(),
            also: f.shown_also.iter().map(|o| (*o).to_owned()).collect(),
        }),
        option: false,
        pair: None,
        suggest: f.suggest.map(str::to_owned),
    };
    let (kind, default) = match f.kind {
        DocKind::Plain { ref kind, .. } => plain(kind, &mut s),
        DocKind::Int {
            min,
            max,
            default,
            unit,
            ..
        } => {
            s.min = Some(min as f64);
            s.max = Some(max as f64);
            s.unit = unit.to_owned();
            ("int", Some(json!(default)))
        }
        DocKind::Text {
            max_len,
            hint,
            default,
            ..
        } => {
            s.max_len = Some(max_len);
            s.hint = Some(hint_name(hint).to_owned());
            ("text", Some(json!(default)))
        }
        DocKind::HostChoice { list, .. } => {
            s.list = Some(list.to_owned());
            ("host_choice", None)
        }
        DocKind::Scene { .. } => ("scene", None),
        DocKind::Scenes { max, .. } => {
            s.max_len = Some(u32::from(max));
            ("scenes", None)
        }
        DocKind::Sources { max, .. } => {
            s.max_len = Some(u32::from(max));
            ("sources", None)
        }
        DocKind::TimeOfDay { default, .. } => ("time_of_day", Some(json!(time_text(default)))),
        DocKind::Weekdays { default, .. } => {
            let days: Vec<&str> = WEEKDAYS
                .iter()
                .enumerate()
                .filter(|(i, _)| default & (1 << i) != 0)
                .map(|(_, d)| *d)
                .collect();
            ("weekdays", Some(json!(days)))
        }
        _ => ("unknown", None),
    };
    s.kind = kind.to_owned();
    // A required or optional field takes no default.
    if !f.required && !f.optional {
        s.default = default;
    }
    s
}

fn plain(kind: &FieldKind, s: &mut SettingField) -> (&'static str, Option<Value>) {
    match *kind {
        FieldKind::Number {
            min,
            max,
            default,
            ref unit,
            ..
        } => {
            s.min = Some(f64::from(min));
            s.max = Some(f64::from(max));
            s.unit = unit.to_string();
            ("number", Some(json!(default)))
        }
        FieldKind::Color { default } => {
            let [r, g, b, a] = default;
            (
                "color",
                Some(json!(format!("#{r:02x}{g:02x}{b:02x}{a:02x}"))),
            )
        }
        FieldKind::Toggle { default } => ("toggle", Some(json!(default))),
        FieldKind::Choice {
            ref options,
            ref default,
        } => {
            s.options = options
                .iter()
                .map(|(key, label)| SettingOption {
                    key: key.to_owned(),
                    label: label.to_owned(),
                })
                .collect();
            ("choice", Some(json!(default.as_ref())))
        }
        FieldKind::Source => ("source", None),
        _ => ("unknown", None),
    }
}

fn hint_name(hint: TextHint) -> &'static str {
    match hint {
        TextHint::SingleLine => "single_line",
        TextHint::MultiLine => "multi_line",
        TextHint::Path => "path",
        TextHint::Url => "url",
        TextHint::Secret => "secret",
        _ => "single_line",
    }
}
