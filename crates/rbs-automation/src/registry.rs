//! The registry of trigger and condition types (ADR-0200 decision 12, ADR-0162). A
//! type is addressed by its id, checks its own settings, and evaluates with no I/O.
//! The built-ins are registered at start-up; a plugin type later registers the same
//! way.

use std::collections::BTreeMap;
use std::sync::Arc;

use rbs_api::types::SourceLevels;
use rbs_core::time::Timestamp;
use rbs_params::doc::{DocField, DocValues};

use crate::error::{Part, RegisterError, RuleError, SettingsError};
use crate::state::{Change, StudioCopy};
use crate::time::Moment;

/// The inputs a trigger or condition needs. The engine feeds only what its enabled
/// rules declare, so an unused input costs nothing (ADR-0013).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Needs {
    /// Control API state events (always read by the engine for its state copy).
    pub events: bool,
    /// Audio levels of heard sources, at 10 Hz.
    pub levels: bool,
    /// The foreground application.
    pub foreground: bool,
    /// A deadline on the master clock.
    pub deadline: bool,
    /// The local wall time (the engine re-plans at least every 15 minutes).
    pub wall_time: bool,
}

impl Needs {
    /// Both sets.
    pub fn union(self, other: Needs) -> Needs {
        Needs {
            events: self.events || other.events,
            levels: self.levels || other.levels,
            foreground: self.foreground || other.foreground,
            deadline: self.deadline || other.deadline,
            wall_time: self.wall_time || other.wall_time,
        }
    }
}

/// What a trigger is shown.
#[derive(Debug, Clone, Copy)]
pub enum Signal<'a> {
    /// The state changes one event made.
    Changes(&'a [Change]),
    /// A level sample of the heard sources.
    Levels(&'a [SourceLevels]),
    /// The foreground application changed: its id, `None` when unknown.
    Foreground(Option<&'a str>),
    /// A deadline passed, or the engine woke to re-plan.
    Tick,
    /// `automation.run`.
    Manual,
}

/// What a trigger or condition may read.
#[derive(Debug, Clone, Copy)]
pub struct Context<'a> {
    /// The time of the input.
    pub at: Moment,
    /// The engine's copy of the studio.
    pub studio: &'a StudioCopy,
}

/// Scenes and sources a rule part names; the rule is not runnable while one is gone.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Refs {
    /// Scene ids.
    pub scenes: Vec<u32>,
    /// Source ids.
    pub sources: Vec<u32>,
}

/// A compiled trigger of one rule. It keeps its own state (hold timers, the last
/// app seen) between inputs.
pub trait Trigger: Send {
    /// The inputs it needs.
    fn needs(&self) -> Needs;
    /// Whether this input fires it.
    fn fire(&mut self, cx: &Context<'_>, signal: Signal<'_>) -> bool;
    /// When it next wants a [`Signal::Tick`], if ever.
    fn deadline(&self, cx: &Context<'_>) -> Option<Timestamp>;
    /// It fired but its rule was skipped for a passing reason (cooldown, a scene
    /// changed by hand, a run still going). A trigger that fires once per edge may
    /// arm itself again so the rule can run when the reason is gone.
    fn skipped(&mut self, cx: &Context<'_>) {
        let _ = cx;
    }
    /// What it names.
    fn refs(&self) -> Refs {
        Refs::default()
    }
}

/// A compiled condition of one rule.
pub trait Condition: Send {
    /// The inputs it needs.
    fn needs(&self) -> Needs {
        Needs::default()
    }
    /// Whether it holds now.
    fn holds(&self, cx: &Context<'_>) -> bool;
    /// What it names.
    fn refs(&self) -> Refs {
        Refs::default()
    }
}

/// A trigger type.
pub trait TriggerType: Send + Sync {
    /// Its id, `org.rbs.trigger.<name>` for the built-ins.
    fn id(&self) -> &'static str;
    /// Its English name for the UI.
    fn name(&self) -> &'static str;
    /// Its settings, as an `rbs-params` document schema (ADR-0200 decision 12).
    fn fields(&self) -> &'static [DocField];
    /// Builds a trigger from settings the schema has checked, or says which setting
    /// is refused and why.
    fn compile(&self, values: &DocValues) -> Result<Box<dyn Trigger>, SettingsError>;
}

/// A condition type.
pub trait ConditionType: Send + Sync {
    /// Its id, `org.rbs.condition.<name>` for the built-ins.
    fn id(&self) -> &'static str;
    /// Its English name for the UI.
    fn name(&self) -> &'static str;
    /// Its settings, as an `rbs-params` document schema.
    fn fields(&self) -> &'static [DocField];
    /// Builds a condition from settings the schema has checked, or says which
    /// setting is refused and why.
    fn compile(&self, values: &DocValues) -> Result<Box<dyn Condition>, SettingsError>;
}

/// The trigger and condition types, by id.
#[derive(Default, Clone)]
pub struct AutomationRegistry {
    triggers: BTreeMap<&'static str, Arc<dyn TriggerType>>,
    conditions: BTreeMap<&'static str, Arc<dyn ConditionType>>,
}

impl std::fmt::Debug for AutomationRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AutomationRegistry")
            .field("triggers", &self.triggers.keys().collect::<Vec<_>>())
            .field("conditions", &self.conditions.keys().collect::<Vec<_>>())
            .finish()
    }
}

impl AutomationRegistry {
    /// No types.
    pub fn empty() -> Self {
        Self::default()
    }

    /// The built-in types (ADR-0200 decision 4).
    pub fn with_builtins() -> Self {
        let mut registry = Self::empty();
        crate::builtin::register(&mut registry);
        registry
    }

    /// Adds a trigger type. A second type with the same id, or a schema that
    /// `check_doc_fields` refuses, is refused.
    pub fn add_trigger(&mut self, kind: Arc<dyn TriggerType>) -> Result<(), RegisterError> {
        let id = kind.id();
        rbs_params::doc::check_doc_fields(kind.fields())
            .map_err(|why| RegisterError::Schema { id, why })?;
        if self.triggers.contains_key(id) {
            return Err(RegisterError::Duplicate {
                part: Part::Trigger,
                id,
            });
        }
        self.triggers.insert(id, kind);
        Ok(())
    }

    /// Adds a condition type; a repeated id or a refused schema is refused.
    pub fn add_condition(&mut self, kind: Arc<dyn ConditionType>) -> Result<(), RegisterError> {
        let id = kind.id();
        rbs_params::doc::check_doc_fields(kind.fields())
            .map_err(|why| RegisterError::Schema { id, why })?;
        if self.conditions.contains_key(id) {
            return Err(RegisterError::Duplicate {
                part: Part::Condition,
                id,
            });
        }
        self.conditions.insert(id, kind);
        Ok(())
    }

    /// A trigger type by id.
    pub fn trigger(&self, id: &str) -> Option<&Arc<dyn TriggerType>> {
        self.triggers.get(id)
    }

    /// A condition type by id.
    pub fn condition(&self, id: &str) -> Option<&Arc<dyn ConditionType>> {
        self.conditions.get(id)
    }

    /// Every trigger type, by id.
    pub fn triggers(&self) -> impl Iterator<Item = &Arc<dyn TriggerType>> {
        self.triggers.values()
    }

    /// Every condition type, by id.
    pub fn conditions(&self) -> impl Iterator<Item = &Arc<dyn ConditionType>> {
        self.conditions.values()
    }
}

/// Checks a rule part's settings against its type's schema: JSON onto
/// [`rbs_params::doc::Raw`], then [`rbs_params::doc::parse`]. A `null` is refused:
/// leave the key out instead.
pub fn values(
    fields: &[DocField],
    params: &serde_json::Map<String, serde_json::Value>,
) -> Result<DocValues, RuleError> {
    let raw = params
        .iter()
        .map(|(k, v)| {
            raw(v)
                .map(|r| (k.clone(), r))
                .ok_or_else(|| RuleError::WrongKind(k.clone()))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rbs_params::doc::parse(fields, &raw)?)
}

fn raw(v: &serde_json::Value) -> Option<rbs_params::doc::Raw> {
    use rbs_params::doc::Raw;
    use serde_json::Value;
    Some(match v {
        Value::Null | Value::Object(_) => return None,
        Value::Bool(b) => Raw::Bool(*b),
        Value::Number(n) => match n.as_i64() {
            Some(i) => Raw::Int(i),
            None => Raw::Float(n.as_f64()?),
        },
        Value::String(s) => Raw::Text(s.clone()),
        Value::Array(items) => Raw::List(items.iter().map(raw).collect::<Option<_>>()?),
    })
}
