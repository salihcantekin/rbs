//! What a browser source's page reports: whether it runs and on which path.

use rbs_scene::model::SourceId;

use super::{Studio, browser_claims};

impl Studio {
    /// True while browser source `source` has a running page (a helper process).
    pub fn browser_running(&self, source: SourceId) -> bool {
        self.browser_controls
            .get(&source)
            .is_some_and(|control| control.helper_running())
    }

    /// True while browser source `source` draws on shared memory because its GPU path
    /// failed, until the source is stopped (ADR-0157 decision 9). Never waits.
    pub fn browser_gpu_fell_back(&self, source: SourceId) -> bool {
        self.browser_controls
            .get(&source)
            .is_some_and(|control| control.gpu_fell_back())
    }

    /// Control tick of the browser pages: polls each helper, and starts the tree of a
    /// page whose helper exited again once its back-off is over (slots are granted
    /// again first, as an exit released the page's slot). Control path.
    pub(super) fn restart_browser_pages(&mut self) {
        let now = self.engine.clock().now();
        let mut due = Vec::new();
        for (id, control) in &self.browser_controls {
            control.control_tick();
            if control.restart_step(now) == rbs_sources::RestartStep::Start {
                due.push(*id);
            }
        }
        if due.is_empty() {
            return;
        }
        self.browser_budget.grant(&browser_claims(
            &self.collection,
            &self.shown_by,
            &self.browser_background,
        ));
        for id in due {
            let Some(control) = self.browser_controls.get(&id) else {
                continue;
            };
            let result = control.start();
            control.restart_done(now, &result);
            rbs_core::info!(
                rbs_core::log::Area::Browser,
                "a browser page starts again after its helper exited: {}",
                match &result {
                    Ok(_) => "started".to_owned(),
                    Err(error) => format!("refused ({error:?})"),
                }
            );
        }
    }
}
