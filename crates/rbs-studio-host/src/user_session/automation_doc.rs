//! The automation rules of the collection a [`CollectionSaver`] saves (ADR-0200
//! decision 10): read and written by the user data writer thread, in order with the
//! collection's own saves.

use std::sync::mpsc;

use rbs_user_data::AutomationRules;

use super::{CollectionSaver, Job};

impl CollectionSaver {
    /// Reads the collection's automation rules; waits for the writer thread, so the
    /// saves asked for before are written first. A file that cannot be read gives no
    /// rules and the reason.
    pub fn automation(&self) -> (AutomationRules, Option<String>) {
        let (tx, rx) = mpsc::channel();
        let id = self.id.clone();
        self.shared
            .push(Job::Run(Box::new(move |data, _lock, _names| {
                let (rules, error) = data.automation(&id);
                let _ = tx.send((rules, error.map(|e| e.to_string())));
            })));
        rx.recv().unwrap_or_else(|_| {
            (
                AutomationRules::default(),
                Some("the user data writer stopped".to_owned()),
            )
        })
    }

    /// Asks the writer thread to save the collection's automation rules; a failed
    /// save is logged.
    pub fn save_automation(&self, rules: AutomationRules) {
        let id = self.id.clone();
        self.shared
            .push(Job::Run(Box::new(move |data, lock, _names| {
                if let Err(e) = data.set_automation(lock, &id, &rules) {
                    rbs_core::error!(
                        rbs_core::log::Area::Automation,
                        "the automation rules were not saved: {e}"
                    );
                }
            })));
    }
}
