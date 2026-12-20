//! The Rule window's model (ADR-0200 phase 2, proposal approved 2026-12-03): a rule
//! being written, read from and written back to the stored form the automation spec
//! gives (`docs/specs/automation.md`, "Rules"). Pure; the window draws it with the
//! shared settings fields (`setting_fields`).
//!
//! Actions come from a short list of everyday commands ("Switch scene", "Go live"),
//! each with its settings as an `rbs-params` document schema; any other control API
//! request is "Any command", written as its method and JSON parameters (Advanced).
//! A stored action that is not exactly one of the list opens as "Any command", so
//! nothing of it is lost.

use rbs_api::request::SettingField;
use rbs_params::doc::{DocField, DocKind};
use serde_json::{Map, Value, json};

/// The trigger `automation.run` alone fires.
pub const MANUAL: &str = "org.rbs.trigger.manual";

/// Stored keys the window edits; others are kept as they are.
const KNOWN: [&str; 10] = [
    "id",
    "name",
    "enabled",
    "trigger",
    "conditions",
    "actions",
    "cooldown_ms",
    "priority",
    "not_while_live",
    "author",
];

/// One of the everyday actions.
#[derive(Debug)]
pub struct Curated {
    /// Its name in the action list.
    pub name: &'static rbs_ui::text::Entry,
    /// The control API method it sends.
    pub method: &'static str,
    /// Its settings.
    pub fields: &'static [DocField],
    /// A value it always sends, `(key, value)`.
    pub fixed: Option<(&'static str, Fixed)>,
}

/// A value a curated action always sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fixed {
    /// A switch, such as `muted`.
    Switch(bool),
    /// A text, such as the recording profile's id.
    Text(&'static str),
}

impl Fixed {
    fn json(self) -> Value {
        match self {
            Fixed::Switch(on) => json!(on),
            Fixed::Text(t) => json!(t),
        }
    }
}

const SCENE: &[DocField] = &[DocField::new("scene", "Scene", DocKind::scene()).required()];
const SOURCE: &[DocField] = &[DocField::new("source", "Source", DocKind::source()).required()];
/// A scene item: the host list `scene_items` names each as "Scene: Source".
const ITEM: &[DocField] =
    &[DocField::new("item", "Source", DocKind::host_choice("scene_items")).required()];

/// The label type id of the curated actions' settings (`param.<this>.<key>`).
pub const ACTION_TYPE: &str = "org.rbs.automation.action";

/// The settings labels of the curated actions and of every registered trigger and
/// condition type, for the translation template.
pub fn label_entries() -> Vec<rbs_params::labels::LabelEntry> {
    let mut out = Vec::new();
    for c in CURATED {
        rbs_params::labels::push_doc_fields(&mut out, ACTION_TYPE, c.fields);
    }
    let registry = rbs_automation::AutomationRegistry::with_builtins();
    for t in registry.triggers() {
        rbs_params::labels::push_name(&mut out, t.id(), t.name());
        rbs_params::labels::push_doc_fields(&mut out, t.id(), t.fields());
    }
    for c in registry.conditions() {
        rbs_params::labels::push_name(&mut out, c.id(), c.name());
        rbs_params::labels::push_doc_fields(&mut out, c.id(), c.fields());
    }
    out
}

/// The everyday actions, in list order (ADR-0200 phase 2 decision 4; glossary terms).
pub const CURATED: &[Curated] = &[
    Curated {
        name: &rbs_ui::text::catalogue::app_words::entry::app_w_switch_scene,
        method: "scene.switch",
        fields: SCENE,
        fixed: None,
    },
    Curated {
        name: &rbs_ui::text::catalogue::app_words::entry::app_w_start_recording,
        method: "record.start",
        fields: &[],
        // The saved recording settings, as the Record button starts them.
        fixed: Some((
            "profile",
            Fixed::Text(crate::record_profile::API_PROFILE_ID),
        )),
    },
    Curated {
        name: &rbs_ui::text::catalogue::app_words::entry::app_w_stop_recording,
        method: "record.stop",
        fields: &[],
        fixed: None,
    },
    Curated {
        name: &rbs_ui::text::catalogue::app_words::entry::app_w_go_live,
        method: "stream.start",
        fields: &[],
        fixed: None,
    },
    Curated {
        name: &rbs_ui::text::catalogue::app_words::entry::app_w_end_stream,
        method: "stream.stop",
        fields: &[],
        fixed: None,
    },
    Curated {
        name: &rbs_ui::text::catalogue::app_words::entry::app_w_mute_source,
        method: "source.set_muted",
        fields: SOURCE,
        fixed: Some(("muted", Fixed::Switch(true))),
    },
    Curated {
        name: &rbs_ui::text::catalogue::app_words::entry::app_w_unmute_source,
        method: "source.set_muted",
        fields: SOURCE,
        fixed: Some(("muted", Fixed::Switch(false))),
    },
    Curated {
        name: &rbs_ui::text::catalogue::app_words::entry::app_w_show_source,
        method: "item.set_visible",
        fields: ITEM,
        fixed: Some(("visible", Fixed::Switch(true))),
    },
    Curated {
        name: &rbs_ui::text::catalogue::app_words::entry::app_w_hide_source,
        method: "item.set_visible",
        fields: ITEM,
        fixed: Some(("visible", Fixed::Switch(false))),
    },
    Curated {
        name: &rbs_ui::text::catalogue::app_words::entry::app_w_save_replay,
        method: "replay.save",
        fields: &[],
        fixed: None,
    },
];

/// The name of the last entry of the action list, after [`CURATED`].
pub const ANY_COMMAND: &rbs_ui::text::Entry =
    &rbs_ui::text::catalogue::app_words::entry::app_w_any_command;

/// A trigger or a condition: its type and settings.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    /// The type id.
    pub type_id: String,
    /// Its settings.
    pub params: Map<String, Value>,
}

/// One action being written.
#[derive(Clone, Debug, PartialEq)]
pub struct ActionDraft {
    /// Index into [`CURATED`], or `None` for Any command.
    pub curated: Option<usize>,
    /// The settings of a curated action (without its fixed switch).
    pub params: Map<String, Value>,
    /// Any command: the method.
    pub method: String,
    /// Any command: the parameters as JSON text.
    pub params_text: String,
    /// The wait before it, in milliseconds.
    pub delay_ms: u64,
}

impl ActionDraft {
    /// A curated action with empty settings.
    pub fn curated(i: usize) -> Self {
        ActionDraft {
            curated: Some(i),
            params: Map::new(),
            method: String::new(),
            params_text: String::new(),
            delay_ms: 0,
        }
    }

    /// Any command, as the action holds it now.
    pub fn to_any(&mut self) {
        if let Some(c) = self.curated.and_then(|i| CURATED.get(i)) {
            self.method = c.method.to_owned();
            self.params_text = Value::Object(self.full_params()).to_string();
        }
        self.curated = None;
    }

    fn full_params(&self) -> Map<String, Value> {
        let mut p = self.params.clone();
        if let Some((k, v)) = self
            .curated
            .and_then(|i| CURATED.get(i))
            .and_then(|c| c.fixed)
        {
            p.insert(k.to_owned(), v.json());
        }
        p
    }

    fn read(v: &Value) -> Self {
        let method = v.get("method").and_then(Value::as_str).unwrap_or_default();
        let params = v
            .get("params")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let delay_ms = v.get("delay_ms").and_then(Value::as_u64).unwrap_or(0);
        let curated = CURATED.iter().position(|c| {
            c.method == method
                && params.keys().all(|k| {
                    c.fields.iter().any(|f| f.key == k) || c.fixed.is_some_and(|(f, _)| f == k)
                })
                && c.fixed
                    .is_none_or(|(k, v)| params.get(k) == Some(&v.json()))
        });
        let mut a = ActionDraft {
            curated,
            params: Map::new(),
            method: method.to_owned(),
            params_text: Value::Object(params.clone()).to_string(),
            delay_ms,
        };
        if let Some(c) = curated.and_then(|i| CURATED.get(i)) {
            a.params = params;
            if let Some((k, _)) = c.fixed {
                a.params.remove(k);
            }
            a.method.clear();
            a.params_text.clear();
        }
        a
    }

    fn write(&self) -> Result<Value, String> {
        let (method, params) = match self.curated.and_then(|i| CURATED.get(i)) {
            Some(c) => (c.method.to_owned(), self.full_params()),
            None => {
                let method = self.method.trim();
                if method.is_empty() {
                    return Err(rbs_ui::text::show(
                        &rbs_ui::text::Message::app_w_an_action_has_no_command(),
                    )
                    .to_owned());
                }
                let text = self.params_text.trim();
                let params = if text.is_empty() {
                    Map::new()
                } else {
                    match serde_json::from_str::<Value>(text) {
                        Ok(Value::Object(m)) => m,
                        _ => {
                            return Err(rbs_ui::text::show(
                                &rbs_ui::text::Message::app_w_params_not_object(method),
                            ));
                        }
                    }
                };
                (method.to_owned(), params)
            }
        };
        let mut a = json!({ "method": method, "params": params });
        if self.delay_ms > 0 {
            a["delay_ms"] = json!(self.delay_ms);
        }
        Ok(a)
    }
}

/// A rule being written.
#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    /// The stored rule's id; `None` for a new one.
    pub id: Option<u64>,
    /// Its name.
    pub name: String,
    /// It is on.
    pub enabled: bool,
    /// Its trigger.
    pub trigger: Part,
    /// Its conditions.
    pub conditions: Vec<Part>,
    /// Its actions.
    pub actions: Vec<ActionDraft>,
    /// The cooldown, in milliseconds.
    pub cooldown_ms: u64,
    /// The priority.
    pub priority: i64,
    /// Not while a stream or recording runs.
    pub not_while_live: bool,
    /// Stored keys the window does not edit.
    rest: Map<String, Value>,
}

fn part(v: &Value) -> Part {
    Part {
        type_id: v
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        params: v
            .get("params")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default(),
    }
}

fn part_value(p: &Part) -> Value {
    json!({ "type": p.type_id, "params": p.params })
}

impl Draft {
    /// A new rule: run by hand, switching to no scene yet.
    pub fn new() -> Self {
        Draft {
            id: None,
            name: String::new(),
            enabled: true,
            trigger: Part {
                type_id: MANUAL.to_owned(),
                params: Map::new(),
            },
            conditions: Vec::new(),
            actions: vec![ActionDraft::curated(0)],
            cooldown_ms: 2000,
            priority: 0,
            not_while_live: false,
            rest: Map::new(),
        }
    }

    /// A stored rule (`automation.list`'s form).
    pub fn read(rule: &Map<String, Value>) -> Self {
        let list = |k: &str| {
            rule.get(k)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        };
        Draft {
            id: rule.get("id").and_then(Value::as_u64),
            name: rule
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            enabled: rule.get("enabled").and_then(Value::as_bool).unwrap_or(true),
            trigger: rule.get("trigger").map(part).unwrap_or(Part {
                type_id: MANUAL.to_owned(),
                params: Map::new(),
            }),
            conditions: list("conditions").iter().map(part).collect(),
            actions: list("actions").iter().map(ActionDraft::read).collect(),
            cooldown_ms: rule
                .get("cooldown_ms")
                .and_then(Value::as_u64)
                .unwrap_or(2000),
            priority: rule.get("priority").and_then(Value::as_i64).unwrap_or(0),
            not_while_live: rule
                .get("not_while_live")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            rest: rule
                .iter()
                .filter(|(k, _)| !KNOWN.contains(&k.as_str()))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        }
    }

    /// The rule as `automation.set` takes it, or the sentence that says what to fix
    /// first. The host checks the rest (types, settings, methods).
    pub fn write(&self) -> Result<Map<String, Value>, String> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err(
                rbs_ui::text::show(&rbs_ui::text::Message::app_w_give_the_rule_a_name()).to_owned(),
            );
        }
        if self.actions.is_empty() {
            return Err(
                rbs_ui::text::show(&rbs_ui::text::Message::app_w_add_an_action()).to_owned(),
            );
        }
        let actions = self
            .actions
            .iter()
            .map(ActionDraft::write)
            .collect::<Result<Vec<_>, _>>()?;
        let mut m = self.rest.clone();
        if let Some(id) = self.id {
            m.insert("id".into(), json!(id));
        }
        m.insert("name".into(), json!(name));
        m.insert("enabled".into(), json!(self.enabled));
        m.insert("trigger".into(), part_value(&self.trigger));
        m.insert(
            "conditions".into(),
            Value::Array(self.conditions.iter().map(part_value).collect()),
        );
        m.insert("actions".into(), Value::Array(actions));
        m.insert("cooldown_ms".into(), json!(self.cooldown_ms));
        m.insert("priority".into(), json!(self.priority));
        m.insert("not_while_live".into(), json!(self.not_while_live));
        Ok(m)
    }
}

impl Default for Draft {
    fn default() -> Self {
        Self::new()
    }
}

/// The settings of a curated action, as the control API describes a schema.
pub fn curated_fields(i: usize) -> Vec<SettingField> {
    CURATED
        .get(i)
        .map(|c| {
            c.fields
                .iter()
                .map(rbs_automation::describe::setting_field)
                .map(|f| crate::setting_fields::translated(ACTION_TYPE, &f))
                .collect()
        })
        .unwrap_or_default()
}

/// The action list's names: the curated ones, then Any command.
/// In the language shown.
pub fn action_names() -> Vec<String> {
    CURATED
        .iter()
        .map(|c| c.name)
        .chain(std::iter::once(ANY_COMMAND))
        .map(rbs_ui::text::show_entry)
        .collect()
}

/// A stored rule as an unsaved copy (`ui.automation.duplicate`): no `id` or `author`
/// (the saver becomes the author), the name followed by " copy", the rest as stored.
pub fn copy_rule(mut rule: Map<String, Value>) -> Map<String, Value> {
    rule.remove("id");
    rule.remove("author");
    let name = rule.get("name").and_then(Value::as_str).unwrap_or_default();
    let name = rbs_ui::text::show(&rbs_ui::text::Message::app_entry_copy(name));
    rule.insert("name".into(), Value::String(name));
    rule
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    #[test]
    fn a_stored_rule_reads_and_writes_back_unchanged() {
        let stored = map(json!({
            "id": 4, "name": "Zoom", "enabled": false,
            "trigger": {"type": "org.rbs.trigger.app-focus", "params": {"app": "zoom.exe"}},
            "conditions": [{"type": "org.rbs.condition.output", "params": {"output": "stream"}}],
            "actions": [
                {"method": "scene.switch", "params": {"scene": 3}},
                {"method": "source.set_muted", "params": {"source": 1, "muted": false}, "delay_ms": 500},
                {"method": "scene.switch", "params": {"scene": 3, "kind": "cut"}}
            ],
            "cooldown_ms": 2000, "priority": 1, "not_while_live": true,
            "author": "this_computer", "later_key": 1
        }));
        let d = Draft::read(&stored);
        assert_eq!(d.actions[0].curated, Some(0));
        assert_eq!(d.actions[1].curated, Some(6));
        // A switch with a transition kind is not the everyday action: Any command.
        assert_eq!(d.actions[2].curated, None);
        assert_eq!(d.actions[2].method, "scene.switch");
        let mut back = d.write().unwrap();
        let mut want = stored.clone();
        // The author is the caller's, never sent.
        want.remove("author");
        back.remove("author");
        assert_eq!(Value::Object(back), Value::Object(want));
    }

    #[test]
    fn a_new_rule_needs_a_name_and_any_command_needs_an_object() {
        let mut d = Draft::new();
        assert_eq!(d.write().unwrap_err(), "Give the rule a name.");
        d.name = "Intro".into();
        d.actions[0].params.insert("scene".into(), json!(2));
        assert!(d.write().is_ok());
        d.actions[0].to_any();
        assert_eq!(d.actions[0].method, "scene.switch");
        d.actions[0].params_text = "[1]".into();
        assert!(d.write().unwrap_err().contains("not a JSON object"));
    }

    #[test]
    fn every_curated_action_sends_a_request_its_method_accepts() {
        // Regression: "Start recording" sent `record.start` without its `profile`, so
        // the Rule window refused to save it (2026-12-20).
        for (i, c) in CURATED.iter().enumerate() {
            let mut a = ActionDraft::curated(i);
            for f in c.fields {
                a.params.insert(f.key.to_owned(), json!(1));
            }
            let Value::Object(v) = a.write().unwrap() else {
                unreachable!("an action is an object")
            };
            let action: rbs_automation::rule::Action =
                serde_json::from_value(Value::Object(v.clone())).unwrap();
            assert!(
                action.command().is_ok(),
                "{}: {:?}",
                c.method,
                action.command()
            );
            // Read back, it is the same everyday action.
            assert_eq!(ActionDraft::read(&Value::Object(v)).curated, Some(i));
        }
    }

    #[test]
    fn a_copy_is_a_new_rule_of_whoever_saves_it() {
        let stored = json!({
            "id": 4, "name": "Zoom", "enabled": false, "author": "Deck",
            "trigger": {"type": "manual", "params": {}}, "later_key": 1
        });
        let Value::Object(stored) = stored else {
            unreachable!("an object literal")
        };
        let copy = copy_rule(stored.clone());
        assert_eq!(copy.get("id"), None);
        assert_eq!(copy.get("author"), None);
        assert_eq!(copy.get("name"), Some(&json!("Zoom copy")));
        assert_eq!(copy.get("trigger"), stored.get("trigger"));
        assert_eq!(copy.get("later_key"), Some(&json!(1)));
        // Saved, the draft has no id, so `automation.set` adds a new rule.
        assert_eq!(Draft::read(&copy).id, None);
    }
}
