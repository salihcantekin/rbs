//! A rule: trigger, conditions, actions and guards (ADR-0200 decision 4), as stored in
//! the automation document and sent by `automation.set`.

use rbs_api::{Command, Request, Scope, request::method_scope};
use serde::{Deserialize, Serialize};

use crate::error::{ActionError, RuleError};
use serde_json::{Map, Value};

/// A rule's id, unique in its scene collection's automation document.
pub type RuleId = u32;

/// Cooldown when a rule does not set one (ADR-0200 decision 4).
pub const DEFAULT_COOLDOWN_MS: u32 = 2_000;

/// Most actions one rule may hold.
pub const MAX_ACTIONS: usize = 32;

/// Most conditions one rule may hold.
pub const MAX_CONDITIONS: usize = 8;

/// Longest delay before one action: one hour.
pub const MAX_DELAY_MS: u32 = 3_600_000;

/// Longest cooldown after a run: one hour.
pub const MAX_COOLDOWN_MS: u32 = 3_600_000;

/// Lowest and highest priority of a rule.
pub const MIN_PRIORITY: i32 = -100;
/// See [`MIN_PRIORITY`].
pub const MAX_PRIORITY: i32 = 100;

/// Methods whose action may put another scene on air. A rule with one of them is a
/// scene-switching rule, which holds after a scene change made by hand (decision 4).
pub const SCENE_SWITCHING: [&str; 3] = ["scene.switch", "scene.step", "canvas.transition"];

/// One automation rule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    /// Its id in the document.
    pub id: RuleId,
    /// The name the user gave it.
    pub name: String,
    /// Off rules are kept but never run.
    #[serde(default = "yes")]
    pub enabled: bool,
    /// What starts it.
    pub trigger: TypeRef,
    /// What must all hold for it to run.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conditions: Vec<TypeRef>,
    /// What it does, in order.
    pub actions: Vec<Action>,
    /// After a run, the rule does not fire again for this long.
    #[serde(default = "default_cooldown")]
    pub cooldown_ms: u32,
    /// When several rules fire on one input, the highest priority runs.
    #[serde(default)]
    pub priority: i32,
    /// Skip while a stream or a recording runs on the main canvas.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not_while_live: bool,
    /// Who saved it; the rule never runs with more than its author has (decision 5).
    pub author: Author,
}

/// A registered trigger or condition type and its settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TypeRef {
    /// The type's id, `org.rbs.trigger.state` for example.
    #[serde(rename = "type")]
    pub type_id: String,
    /// Its settings, checked by the type.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub params: Map<String, Value>,
}

/// One action: a control API request, with an optional wait before it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Action {
    /// The control API method.
    pub method: String,
    /// Its parameters, as on the wire.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub params: Map<String, Value>,
    /// Milliseconds to wait after the previous action (or the trigger) first.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub delay_ms: u32,
}

/// Who saved a rule (ADR-0200 decision 5).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Author {
    /// The window or a same-user IPC peer without a token.
    ThisComputer,
    /// A control API token, by name. The rule runs with that token's current scopes.
    Token(String),
}

impl Action {
    /// The request this action sends, or why it cannot be sent: an unknown method, a
    /// method rules may not call, or parameters the method refuses.
    pub fn command(&self) -> Result<Command, ActionError> {
        check_method(&self.method)?;
        let request = serde_json::json!({ "method": self.method, "params": self.params });
        match serde_json::from_value::<Request>(request) {
            Ok(Request::Command(command)) => Ok(command),
            Ok(_) => Err(ActionError::NotAllowed(self.method.clone())),
            Err(e) => Err(ActionError::Params {
                method: self.method.clone(),
                why: e.to_string(),
            }),
        }
    }

    /// Whether this action may put another scene on air.
    pub fn switches_scene(&self) -> bool {
        SCENE_SWITCHING.contains(&self.method.as_str())
    }
}

/// Refuses methods a rule may not call (ADR-0200 decision 5): only `read` and
/// `control` methods, never `ui.*`, `automation.*` or the session's own methods.
pub fn check_method(method: &str) -> Result<(), ActionError> {
    let refused = || ActionError::NotAllowed(method.to_owned());
    if method.starts_with("ui.") || method.starts_with("automation.") {
        return Err(refused());
    }
    if method.starts_with("events.") {
        return Err(refused());
    }
    match method_scope(method) {
        None => Err(ActionError::UnknownMethod(method.to_owned())),
        Some(Some(Scope::Read | Scope::Control)) => Ok(()),
        Some(_) => Err(refused()),
    }
}

impl Rule {
    /// Checks what does not need the registry: a name, at least one action, every
    /// action a request a rule may send, and the limits.
    pub fn check_shape(&self) -> Result<(), RuleError> {
        if self.name.trim().is_empty() {
            return Err(RuleError::NoName);
        }
        if self.actions.is_empty() {
            return Err(RuleError::NoActions);
        }
        if self.actions.len() > MAX_ACTIONS {
            return Err(RuleError::TooManyActions);
        }
        if self.conditions.len() > MAX_CONDITIONS {
            return Err(RuleError::TooManyConditions);
        }
        if self.cooldown_ms > MAX_COOLDOWN_MS {
            return Err(RuleError::CooldownTooLong);
        }
        if !(MIN_PRIORITY..=MAX_PRIORITY).contains(&self.priority) {
            return Err(RuleError::PriorityOutOfRange);
        }
        for action in &self.actions {
            if action.delay_ms > MAX_DELAY_MS {
                return Err(RuleError::DelayTooLong);
            }
            action.command()?;
        }
        Ok(())
    }

    /// Whether one of its actions may put another scene on air.
    pub fn switches_scene(&self) -> bool {
        self.actions.iter().any(Action::switches_scene)
    }

    /// Whether running it would change nothing on the main canvas because every action
    /// puts `program` on air with `scene.switch`, and `program` is on air already. Such
    /// a firing is dropped before the guards: it neither runs nor starts a cooldown.
    pub fn only_switches_to(&self, program: Option<u32>) -> bool {
        let Some(program) = program else {
            return false;
        };
        !self.actions.is_empty()
            && self.actions.iter().all(|a| {
                a.method == "scene.switch"
                    && a.params.get("scene").and_then(Value::as_u64) == Some(u64::from(program))
            })
    }

    /// Whether any action waits.
    pub fn has_delay(&self) -> bool {
        self.actions.iter().any(|a| a.delay_ms > 0)
    }

    /// Whether any action waits: for its delay, or for the transition a scene switch
    /// before it started.
    pub fn waits(&self) -> bool {
        self.has_delay()
            || self
                .actions
                .iter()
                .rev()
                .skip(1)
                .any(Action::switches_scene)
    }
}

fn yes() -> bool {
    true
}

fn default_cooldown() -> u32 {
    DEFAULT_COOLDOWN_MS
}

fn is_zero(v: &u32) -> bool {
    *v == 0
}
