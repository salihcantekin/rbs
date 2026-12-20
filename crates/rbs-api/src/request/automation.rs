//! `automation.*` (protocol 1.129, ADR-0200 decision 11): automation rules of the
//! scene collection in use. A rule is sent and returned as JSON in the form the
//! automation spec gives (`docs/specs/automation.md`); its trigger and condition
//! settings are checked against their type's schema, which `automation.types` lists.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// A call of the `automation` namespace.
#[derive(Debug, Clone, PartialEq)]
pub enum AutomationCommand {
    /// `automation.list`.
    List,
    /// `automation.set`.
    Set(SetRule),
    /// `automation.remove`.
    Remove(RuleRef),
    /// `automation.set_enabled`.
    SetEnabled(SetRuleEnabled),
    /// `automation.pause`.
    Pause,
    /// `automation.resume`.
    Resume,
    /// `automation.run`.
    Run(RuleRef),
    /// `automation.types`.
    Types,
    /// `automation.field_options` (protocol 1.132).
    FieldOptions(AutomationFieldOptions),
    /// `automation.set_manual_hold` (protocol 1.148).
    SetManualHold(SetManualHold),
}

impl AutomationCommand {
    /// The method's wire name.
    pub fn method(&self) -> &'static str {
        match self {
            Self::List => "automation.list",
            Self::Set(_) => "automation.set",
            Self::Remove(_) => "automation.remove",
            Self::SetEnabled(_) => "automation.set_enabled",
            Self::Pause => "automation.pause",
            Self::Resume => "automation.resume",
            Self::Run(_) => "automation.run",
            Self::Types => "automation.types",
            Self::FieldOptions(_) => "automation.field_options",
            Self::SetManualHold(_) => "automation.set_manual_hold",
        }
    }
}

/// `automation.set`: adds a rule (no `id`, or `id` 0) or replaces the rule with its
/// `id`. The author is the caller: a token's name, or this computer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetRule {
    /// The rule: `name`, `enabled`, `trigger`, `conditions`, `actions`, `cooldown_ms`,
    /// `priority`, `not_while_live`. An `author` given here is ignored.
    pub rule: Map<String, Value>,
}

/// `automation.field_options` (protocol 1.132): the values this server offers now for
/// a trigger or condition setting whose field has `suggest`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AutomationFieldOptions {
    /// The trigger or condition type id, as `automation.types` lists it.
    #[serde(rename = "type")]
    pub type_id: String,
    /// The setting key; its field has `suggest`.
    pub key: String,
}

/// A rule by id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct RuleRef {
    /// The rule's id.
    pub id: u32,
}

/// `automation.set_enabled`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetRuleEnabled {
    /// The rule's id.
    pub id: u32,
    /// On or off.
    pub enabled: bool,
}

/// `automation.set_manual_hold` (protocol 1.148): how long scene-switching rules wait
/// after a scene change by hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetManualHold {
    /// Milliseconds, 0 to 600000; 0 turns the hold off.
    pub ms: u32,
}

/// `automation.set`'s answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RuleSaved {
    /// The rule's id (new for an added rule).
    pub id: u32,
}

/// `automation.list` and `automation.changed`: the rules of the collection in use.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AutomationState {
    /// Automation is paused: by `automation.pause`, or by the action limit.
    pub paused: bool,
    /// The action limit paused it (more than 20 actions in 10 s).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub paused_by_limit: bool,
    /// After a scene change by hand, scene-switching rules wait this long.
    pub manual_hold_ms: u32,
    /// The rules, in list order.
    pub rules: Vec<RuleState>,
}

/// One rule and what happened to it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RuleState {
    /// The rule as stored, with its `id` and `author`.
    pub rule: Map<String, Value>,
    /// Whether it can run now.
    pub runnable: bool,
    /// Why not, in one sentence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_runnable: Option<String>,
    /// When its last run started, in milliseconds since the Unix epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_run_ms: Option<u64>,
    /// Why its last run failed, if it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    /// Why it last fired without running: `cooldown`, `running`, `live`,
    /// `manual_hold`, `conditions`, `priority`, `chain`, `paused` or `not_runnable`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_skip: Option<String>,
}

/// `automation.types`: the registered trigger and condition types.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AutomationTypes {
    /// Trigger types.
    pub triggers: Vec<AutomationType>,
    /// Condition types.
    pub conditions: Vec<AutomationType>,
}

/// One type and its settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AutomationType {
    /// Its id (`org.rbs.trigger.state`).
    pub id: String,
    /// Its English name.
    pub name: String,
    /// Its settings.
    pub fields: Vec<SettingField>,
}

/// One setting of a document schema (`rbs-params` document fields).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SettingField {
    /// Its key in `params`.
    pub key: String,
    /// English label.
    pub label: String,
    /// `number`, `int`, `toggle`, `color`, `choice`, `host_choice`, `text`, `source`,
    /// `scene`, `scenes`, `sources`, `time_of_day` or `weekdays`.
    pub kind: String,
    /// One sentence shown with the control.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub help: String,
    /// May be left out (Automatic).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub optional: bool,
    /// Must be given.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub required: bool,
    /// The value when left out, as stored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
    /// Smallest number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    /// Largest number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    /// Shown after a number.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub unit: String,
    /// Most characters of a text, or entries of a list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_len: Option<u32>,
    /// A text's form: `single_line`, `multi_line`, `path` or `url`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// A choice's options.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<SettingOption>,
    /// A host choice's list id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list: Option<String>,
    /// Shown only while the choice `key` holds the option `option` (or one of `also`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown_when: Option<ShownWhen>,
    /// A source setting Reset source and Paste attributes change (protocol 1.130,
    /// ADR-0133); absent (false) elsewhere.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub option: bool,
    /// The source setting set or removed together with this one (protocol 1.130).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pair: Option<String>,
    /// The list a server offers for this setting: `source.field_options` for a source
    /// setting (protocol 1.130), `automation.field_options` for a trigger or condition
    /// setting (protocol 1.132).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggest: Option<String>,
}

/// An option of a choice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SettingOption {
    /// What is stored.
    pub key: String,
    /// English label.
    pub label: String,
}

/// When a field is shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ShownWhen {
    /// The choice field's key.
    pub key: String,
    /// The option's key.
    pub option: String,
    /// Further option keys that also show the field (protocol 1.173); absent for one.
    /// An older client shows the field for `option` only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<String>,
}
