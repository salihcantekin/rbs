//! RBS automation rules (ADR-0200, spec `docs/specs/automation.md`).
//!
//! A rule is a trigger, conditions, actions and guards. When its trigger fires, its
//! guards pass and its conditions hold, its actions run as control API requests, with
//! no more rights than the rule's author has. The engine is event driven: it reacts
//! to control API state events, level samples, foreground-app changes and its own
//! deadline, and never polls (decision 1).
//!
//! This crate is pure: the [`Engine`] is a state machine, and trigger and condition
//! types come from an [`AutomationRegistry`]. The composition roots own the thread,
//! the request queue, the level reader and the foreground watch (decision 12).

#![forbid(unsafe_code)]

pub mod builtin;
pub mod describe;
pub mod engine;
pub mod error;
pub mod registry;
pub mod rule;
pub mod state;
pub mod time;

pub use engine::{
    ActionRequest, CompiledRule, Engine, Input, Output, RuleSet, RunId, Settings, Skip,
};
pub use error::{
    ActionError, ActionFailed, NotRunnable, RegisterError, RuleError, SettingsError, TokenProblem,
};
pub use registry::{AutomationRegistry, Needs};
pub use rule::{Action, Author, Rule, RuleId, TypeRef};
pub use time::{LocalTime, Moment};
