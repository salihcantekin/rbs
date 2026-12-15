//! Resting filter types (ADR-0207 decision 2): a feature whose filter has nothing to
//! do keeps the filter in the collection while the binder gives it no node, so it
//! costs nothing (P13). The host decides which types rest; the studio knows none.

use super::*;

impl Studio {
    /// Sets the filter types that rest (ADR-0207 decision 2): their filters stay in
    /// the collection but get no node, so nothing of them is scheduled, made or held
    /// until the type wakes. The host decides (echo cancellation while no guest return
    /// plays); the studio knows no type. Takes effect at the next [`Studio::update`]; a
    /// repeat of the current set changes nothing and returns false.
    pub fn set_resting_filter_types(
        &mut self,
        types: BTreeSet<rbs_graph::node::NodeTypeId>,
    ) -> bool {
        self.binder.set_resting_filter_types(types)
    }

    /// Whether `filter` has a node in the studio's graph, and if so whether it is in
    /// the running plan: `None` for a filter bound like a removed one (resting or
    /// unknown), `Some(false)` for one that is Standby or disabled.
    pub fn filter_scheduled(&self, filter: FilterId) -> Option<bool> {
        self.filters
            .iter()
            .find(|f| f.filter == filter)
            .map(|f| f.scheduled)
    }
}
