//! Why a rule, a rule part or an action is refused (ADR-0200, spec
//! `docs/specs/automation.md` "Errors").
//!
//! Each kind keeps the sentence the control API and the window showed before these
//! types existed; the host maps them to an `ApiError` kind and the window shows
//! their text (the UI edge).

use std::fmt;

use rbs_api::ApiError;

/// Why a trigger or condition type refuses its settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsError {
    /// A setting the type needs is not set.
    Missing {
        /// The setting's key in the type's schema.
        field: &'static str,
        /// What the user should do, in a few words ("choose a source").
        ask: &'static str,
    },
    /// A setting's value does not go with the others.
    Invalid {
        /// The setting's key in the type's schema.
        field: &'static str,
        /// Why, in a few words.
        why: &'static str,
    },
}

impl SettingsError {
    /// The setting the error is about.
    pub fn field(&self) -> &'static str {
        match self {
            SettingsError::Missing { field, .. } | SettingsError::Invalid { field, .. } => field,
        }
    }
}

impl fmt::Display for SettingsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SettingsError::Missing { ask, .. } => f.write_str(ask),
            SettingsError::Invalid { why, .. } => f.write_str(why),
        }
    }
}

impl std::error::Error for SettingsError {}

/// Why an action is not a request a rule may send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionError {
    /// No control API method has this name.
    UnknownMethod(String),
    /// A rule may not call this method (ADR-0200 decision 5).
    NotAllowed(String),
    /// The method refuses these parameters: the parser's message.
    Params {
        /// The method.
        method: String,
        /// The parser's message.
        why: String,
    },
}

impl fmt::Display for ActionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ActionError::UnknownMethod(m) => write!(f, "no method {m}"),
            ActionError::NotAllowed(m) => write!(f, "{m} cannot be an action"),
            ActionError::Params { method, why } => write!(f, "{method}: {why}"),
        }
    }
}

impl std::error::Error for ActionError {}

/// Why a rule cannot be compiled: its shape, an action, an unregistered type or
/// refused settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleError {
    /// The name is empty.
    NoName,
    /// The rule has no action.
    NoActions,
    /// More than [`MAX_ACTIONS`](crate::rule::MAX_ACTIONS) actions.
    TooManyActions,
    /// More than [`MAX_CONDITIONS`](crate::rule::MAX_CONDITIONS) conditions.
    TooManyConditions,
    /// An action waits longer than [`MAX_DELAY_MS`](crate::rule::MAX_DELAY_MS).
    DelayTooLong,
    /// The cooldown is longer than [`MAX_COOLDOWN_MS`](crate::rule::MAX_COOLDOWN_MS).
    CooldownTooLong,
    /// The priority is outside [`MIN_PRIORITY`](crate::rule::MIN_PRIORITY) to
    /// [`MAX_PRIORITY`](crate::rule::MAX_PRIORITY).
    PriorityOutOfRange,
    /// An action is refused.
    Action(ActionError),
    /// No trigger type has this id.
    UnknownTrigger(String),
    /// No condition type has this id.
    UnknownCondition(String),
    /// A setting's JSON value is not a kind the schema reads (an object or `null`).
    WrongKind(String),
    /// The type's schema refuses the settings.
    Schema(rbs_params::doc::DocError),
    /// The type refuses the settings.
    Settings(SettingsError),
}

impl fmt::Display for RuleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use crate::rule::{
            MAX_ACTIONS, MAX_CONDITIONS, MAX_COOLDOWN_MS, MAX_DELAY_MS, MAX_PRIORITY, MIN_PRIORITY,
        };
        match self {
            RuleError::NoName => f.write_str("a rule needs a name"),
            RuleError::NoActions => f.write_str("a rule needs at least one action"),
            RuleError::TooManyActions => write!(f, "a rule holds at most {MAX_ACTIONS} actions"),
            RuleError::TooManyConditions => {
                write!(f, "a rule holds at most {MAX_CONDITIONS} conditions")
            }
            RuleError::DelayTooLong => write!(f, "an action waits at most {MAX_DELAY_MS} ms"),
            RuleError::CooldownTooLong => {
                write!(f, "the cooldown is at most {MAX_COOLDOWN_MS} ms")
            }
            RuleError::PriorityOutOfRange => {
                write!(f, "the priority is from {MIN_PRIORITY} to {MAX_PRIORITY}")
            }
            RuleError::Action(e) => e.fmt(f),
            RuleError::UnknownTrigger(id) => {
                write!(f, "This automation does not know the trigger {id}.")
            }
            RuleError::UnknownCondition(id) => {
                write!(f, "This automation does not know the condition {id}.")
            }
            RuleError::WrongKind(key) => write!(f, "setting {key:?}: wrong kind of value"),
            RuleError::Schema(e) => e.fmt(f),
            RuleError::Settings(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for RuleError {}

impl From<ActionError> for RuleError {
    fn from(e: ActionError) -> Self {
        RuleError::Action(e)
    }
}

impl From<SettingsError> for RuleError {
    fn from(e: SettingsError) -> Self {
        RuleError::Settings(e)
    }
}

impl From<rbs_params::doc::DocError> for RuleError {
    fn from(e: rbs_params::doc::DocError) -> Self {
        RuleError::Schema(e)
    }
}

/// Which registry list a type goes in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// A trigger type.
    Trigger,
    /// A condition type.
    Condition,
}

/// Why the registry refuses a type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegisterError {
    /// `check_doc_fields` refuses its schema.
    Schema {
        /// The type's id.
        id: &'static str,
        /// The schema check's message.
        why: String,
    },
    /// A type with this id is already registered.
    Duplicate {
        /// The list.
        part: Part,
        /// The id.
        id: &'static str,
    },
}

impl fmt::Display for RegisterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RegisterError::Schema { id, why } => write!(f, "{id}: {why}"),
            RegisterError::Duplicate { part, id } => {
                let part = match part {
                    Part::Trigger => "trigger",
                    Part::Condition => "condition",
                };
                write!(f, "{part} type {id} is already registered")
            }
        }
    }
}

impl std::error::Error for RegisterError {}

/// Why the token that saved a rule cannot vouch for it (ADR-0200 decision 5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenProblem {
    /// Remote control is off, so the tokens cannot be read.
    Unchecked,
    /// The token was removed: its name.
    Gone(String),
}

impl fmt::Display for TokenProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TokenProblem::Unchecked => f.write_str(
                "Remote control is off, so the access token that saved this rule cannot be \
                 checked.",
            ),
            TokenProblem::Gone(name) => {
                write!(f, "The access token \"{name}\" no longer exists.")
            }
        }
    }
}

impl std::error::Error for TokenProblem {}

/// Why a rule cannot run now (ADR-0200 decision 10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotRunnable {
    /// The stored rule cannot be read: the parser's message.
    Unreadable(String),
    /// The rule does not compile.
    Rule(RuleError),
    /// A scene it names is gone.
    SceneGone(u32),
    /// A source it names is gone.
    SourceGone(u32),
    /// Its token cannot vouch for it.
    Token(TokenProblem),
    /// No rule has this id.
    NoSuchRule,
}

impl fmt::Display for NotRunnable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotRunnable::Unreadable(why) => write!(f, "This rule cannot be read: {why}"),
            NotRunnable::Rule(e) => e.fmt(f),
            NotRunnable::SceneGone(s) => write!(f, "The scene {s} no longer exists."),
            NotRunnable::SourceGone(s) => write!(f, "The source {s} no longer exists."),
            NotRunnable::Token(t) => t.fmt(f),
            NotRunnable::NoSuchRule => f.write_str("No such rule."),
        }
    }
}

impl std::error::Error for NotRunnable {}

impl From<RuleError> for NotRunnable {
    fn from(e: RuleError) -> Self {
        NotRunnable::Rule(e)
    }
}

impl From<TokenProblem> for NotRunnable {
    fn from(e: TokenProblem) -> Self {
        NotRunnable::Token(e)
    }
}

/// Why an action of a run failed; the run stops.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionFailed {
    /// The action is not a request a rule may send.
    Refused(ActionError),
    /// The rule's token cannot vouch for the request.
    Token(TokenProblem),
    /// The control API refused or failed the request.
    Api(ApiError),
    /// The rules changed before the action ran.
    RulesChanged,
}

impl fmt::Display for ActionFailed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ActionFailed::Refused(e) => e.fmt(f),
            ActionFailed::Token(t) => t.fmt(f),
            ActionFailed::Api(e) => f.write_str(&e.message),
            ActionFailed::RulesChanged => f.write_str("The rules changed before this action ran."),
        }
    }
}

impl std::error::Error for ActionFailed {}

impl From<ActionError> for ActionFailed {
    fn from(e: ActionError) -> Self {
        ActionFailed::Refused(e)
    }
}

impl From<TokenProblem> for ActionFailed {
    fn from(e: TokenProblem) -> Self {
        ActionFailed::Token(e)
    }
}

impl From<ApiError> for ActionFailed {
    fn from(e: ApiError) -> Self {
        ActionFailed::Api(e)
    }
}
