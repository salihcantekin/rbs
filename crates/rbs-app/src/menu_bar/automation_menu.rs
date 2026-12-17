//! A rule's row menu and Pause automation (ADR-0200 phase 2): whether each can run,
//! its check, and the `automation.*` request it sends, or the Rule window it opens. The rules' state is the last
//! `automation.changed` the window has (`automation_page`).

use rbs_api::request::{AutomationCommand, RuleRef, SetRuleEnabled};
use rbs_ui::command::{CommandId, Disabled};

use super::{Run, Shown};
use crate::automation_page::{self, RuleFacts};

/// Whether `base` is an automation entry.
pub(super) fn is_automation(base: &str) -> bool {
    matches!(
        base,
        "automation.run"
            | "ui.automation.edit"
            | "ui.automation.duplicate"
            | "automation.enabled.toggle"
            | "automation.remove"
            | "automation.paused.toggle"
    )
}

fn rule_of(id: &CommandId) -> Option<u32> {
    id.param("id")?.parse().ok()
}

fn facts(id: &CommandId) -> Result<RuleFacts, Disabled> {
    rule_of(id)
        .and_then(automation_page::facts)
        .ok_or_else(|| "The rule is gone.".into())
}

impl Shown<'_> {
    /// Whether an automation entry can run now.
    pub(super) fn automation_enabled(&self, id: &CommandId) -> Result<(), Disabled> {
        self.running()?;
        if !crate::automation_page::on() {
            return Err("Automation is off. Turn it on in Settings › Automation.".into());
        }
        match id.base() {
            "automation.paused.toggle" => Ok(()),
            "automation.run" => {
                let f = facts(id)?;
                if automation_page::paused() {
                    Err("Automation is paused.".into())
                } else if !f.enabled {
                    Err("The rule is off.".into())
                } else if !f.runnable {
                    Err("The rule cannot run; edit it to see why.".into())
                } else {
                    Ok(())
                }
            }
            _ => facts(id).map(|_| ()),
        }
    }

    /// The check of a toggle entry.
    pub(super) fn automation_checked(&self, id: &CommandId) -> bool {
        match id.base() {
            "automation.paused.toggle" => automation_page::paused(),
            _ => facts(id).is_ok_and(|f| f.enabled),
        }
    }
}

/// What an automation entry sends; `on` is its check before the click.
pub(super) fn run(id: &CommandId, on: bool) -> Option<Run> {
    match id.base() {
        "ui.automation.edit" => return Some(Run::OpenRule(rule_of(id)?, false)),
        "ui.automation.duplicate" => return Some(Run::OpenRule(rule_of(id)?, true)),
        _ => {}
    }
    Some(Run::Automation(match id.base() {
        "automation.run" => AutomationCommand::Run(RuleRef { id: rule_of(id)? }),
        "automation.remove" => AutomationCommand::Remove(RuleRef { id: rule_of(id)? }),
        "automation.enabled.toggle" => AutomationCommand::SetEnabled(SetRuleEnabled {
            id: rule_of(id)?,
            enabled: !on,
        }),
        "automation.paused.toggle" if on => AutomationCommand::Resume,
        "automation.paused.toggle" => AutomationCommand::Pause,
        _ => return None,
    }))
}
