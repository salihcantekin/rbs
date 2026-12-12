//! `source.targets`, and `source.types` and `source.field_options` (protocol 1.130,
//! ADR-0213 decision 8): what a source type captures, its settings schema, and the
//! values a server offers for a field.

use serde::{Deserialize, Serialize};

use super::{SettingField, SettingOption};
use crate::types::SourceKind;

/// `source.targets`, `settings.recent_targets` and `settings.clear_recent_targets`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TargetsParams {
    /// The kind whose capture targets to list. Give this, `type_id`, or both naming
    /// the same type (protocol 1.137, ADR-0221 decision 6).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<SourceKind>,
    /// The type id (protocol 1.137); older servers ignore it and need `kind`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub type_id: Option<String>,
}

impl TargetsParams {
    /// The parameters for a kind, as clients before 1.137 send them.
    pub fn of_kind(kind: SourceKind) -> Self {
        Self {
            kind: Some(kind),
            type_id: None,
        }
    }
}

/// A call that describes source settings (protocol 1.130, ADR-0213 decision 8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceSchemaCommand {
    /// `source.types`.
    Types,
    /// `source.field_options`.
    FieldOptions(FieldOptionsParams),
}

impl SourceSchemaCommand {
    /// The method's wire name.
    pub fn method(&self) -> &'static str {
        match self {
            Self::Types => "source.types",
            Self::FieldOptions(_) => "source.field_options",
        }
    }
}

/// `source.field_options` (protocol 1.130, ADR-0213 decision 8).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FieldOptionsParams {
    /// The source type id, as `source.types` lists it.
    #[serde(rename = "type")]
    pub type_id: String,
    /// The setting key; its field has `suggest`.
    pub key: String,
    /// The capture target, for a camera list (an id from `source.targets`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// With `height`, `camera_rates` lists only the modes of this size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    /// With `width`, `camera_rates` lists only the modes of this size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

/// `source.types` (protocol 1.130): the source types this server can add now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SourceTypeList {
    /// In the server's registry order (protocol 1.137, ADR-0221; before it, the
    /// order of `studio.info.kinds`).
    pub types: Vec<SourceTypeInfo>,
}

/// A source type and its settings schema (protocol 1.130).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SourceTypeInfo {
    /// The type id, such as `org.rbs.source.camera`.
    #[serde(rename = "type")]
    pub type_id: String,
    /// The `studio.info.kinds` name; absent for a type without one (a later plugin
    /// type).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<SourceKind>,
    /// English name.
    pub name: String,
    /// Its ADR-0195 category id; `other` when none fits.
    pub category: String,
    /// The settings it stores, in display order.
    pub fields: Vec<SettingField>,
    /// Keys stored as text outside the schema, set by `source.add` and the window.
    /// The type's identity keys are these and its fields without `option`.
    pub outside: Vec<String>,
    /// Checks the fields cannot say, one English sentence each.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<String>,
}

/// `source.field_options`: the values this server offers now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FieldOptionList {
    /// Each a stored value and its English label.
    pub options: Vec<SettingOption>,
}
