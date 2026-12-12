//! `org.rbs.trigger.manual`: runs only from `automation.run`, so a key, a Stream Deck
//! button or an AI tool can run the rule as a macro.

use rbs_core::time::Timestamp;
use rbs_params::doc::{DocField, DocValues};

use crate::error::SettingsError;
use crate::registry::{Context, Needs, Signal, Trigger, TriggerType};

/// The manual trigger type.
#[derive(Debug, Clone, Copy)]
pub struct Manual;

struct Compiled;

impl TriggerType for Manual {
    fn id(&self) -> &'static str {
        super::MANUAL
    }

    fn name(&self) -> &'static str {
        "Run by hand"
    }

    fn fields(&self) -> &'static [DocField] {
        &[]
    }

    fn compile(&self, _values: &DocValues) -> Result<Box<dyn Trigger>, SettingsError> {
        Ok(Box::new(Compiled))
    }
}

impl Trigger for Compiled {
    fn needs(&self) -> Needs {
        Needs::default()
    }

    fn fire(&mut self, _cx: &Context<'_>, signal: Signal<'_>) -> bool {
        matches!(signal, Signal::Manual)
    }

    fn deadline(&self, _cx: &Context<'_>) -> Option<Timestamp> {
        None
    }
}
