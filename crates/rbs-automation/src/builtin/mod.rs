//! The built-in trigger and condition types (ADR-0200 decision 4, spec
//! `automation.md`).

use std::sync::Arc;

use crate::registry::AutomationRegistry;

mod app_focus;
mod audio_level;
mod conditions;
mod manual;
mod media_ended;
mod state_trigger;
mod time_trigger;

pub use app_focus::AppFocus;
pub use audio_level::AudioLevel;
pub use conditions::{OutputRunning, ProgramScene, TimeWindow};
pub use manual::Manual;
pub use media_ended::MediaEnded;
pub use state_trigger::StateTrigger;
pub use time_trigger::TimeTrigger;

/// `org.rbs.trigger.manual`.
pub const MANUAL: &str = "org.rbs.trigger.manual";
/// `org.rbs.trigger.app-focus`.
pub const APP_FOCUS: &str = "org.rbs.trigger.app-focus";
/// `org.rbs.trigger.audio-level`.
pub const AUDIO_LEVEL: &str = "org.rbs.trigger.audio-level";
/// `org.rbs.trigger.state`.
pub const STATE: &str = "org.rbs.trigger.state";
/// `org.rbs.trigger.time`.
pub const TIME: &str = "org.rbs.trigger.time";
/// `org.rbs.trigger.media-ended`.
pub const MEDIA_ENDED: &str = "org.rbs.trigger.media-ended";
/// `org.rbs.condition.program-scene`.
pub const PROGRAM_SCENE: &str = "org.rbs.condition.program-scene";
/// `org.rbs.condition.output`.
pub const OUTPUT: &str = "org.rbs.condition.output";
/// `org.rbs.condition.time-window`.
pub const TIME_WINDOW: &str = "org.rbs.condition.time-window";

pub(crate) fn register(registry: &mut AutomationRegistry) {
    // Distinct ids and valid schemas; `every_builtin_registers_with_a_valid_schema`
    // fails if one is refused.
    let triggers: [Arc<dyn crate::registry::TriggerType>; 6] = [
        Arc::new(Manual),
        Arc::new(AppFocus),
        Arc::new(AudioLevel),
        Arc::new(StateTrigger),
        Arc::new(TimeTrigger),
        Arc::new(MediaEnded),
    ];
    for kind in triggers {
        let _ = registry.add_trigger(kind);
    }
    let conditions: [Arc<dyn crate::registry::ConditionType>; 3] = [
        Arc::new(ProgramScene),
        Arc::new(OutputRunning),
        Arc::new(TimeWindow),
    ];
    for kind in conditions {
        let _ = registry.add_condition(kind);
    }
}

#[cfg(test)]
mod tests {
    use crate::registry::AutomationRegistry;

    #[test]
    fn every_builtin_registers_with_a_valid_schema() {
        let r = AutomationRegistry::with_builtins();
        assert_eq!(r.triggers().count(), 6);
        assert_eq!(r.conditions().count(), 3);
    }
}
