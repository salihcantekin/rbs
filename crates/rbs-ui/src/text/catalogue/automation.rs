//! Automation.

messages! {
    #[doc = "The running apps could not be listed."]
    automation_running_apps_listed = "automation.running-apps-listed": "The running apps could not be listed.";
    /// The toast when the automation rate limit pauses rules.
    automation_paused_too_many_actions = "automation.paused-too-many-actions": "Automation paused: too many actions in a short time.";
    #[doc = "Automation could not start: {e}"]
    automation_automation_start = "automation.automation-start": "Automation could not start: {e}", e: Detail;
}
