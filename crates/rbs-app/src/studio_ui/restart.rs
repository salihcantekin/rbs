//! Edits in flight are dropped when the studio restarts, and a picture that rests or
//! wakes is connected again (ADR-0223).

use super::{Applied, StudioUi, Update};

impl StudioUi {
    /// A studio that starts, stops or restarts answers nothing sent before.
    pub(super) fn forget_edits_on_restart(&mut self, u: &Update) {
        if matches!(
            u,
            Update::Started { .. } | Update::Failed(_) | Update::Canvas { .. }
        ) {
            self.edit.reset();
            self.vedit.reset();
            self.reset_pace();
        }
    }
}

impl StudioUi {
    /// The main picture rested (`None`), woke with a new endpoint or failed (ADR-0223
    /// decisions 4 and 5): the shell closes it or connects again.
    pub(super) fn preview_replaced(
        &mut self,
        endpoint: Option<rbs_gpu::share::PreviewEndpoint>,
        failed: bool,
        out: &mut Applied,
    ) {
        self.preview_ready = false;
        self.preview_failed = failed;
        out.preview = Some(endpoint);
    }
}
