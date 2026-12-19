//! What `StudioUi` pushes once per window: the fixed word lists in the language shown
//! (ADR-0273 decision 6) and the list filters of the Scenes and Sources lists.

use super::*;

/// Why "Go live vertical" cannot start without a server (the toast adds "Vertical canvas: ").
pub(super) fn vertical_setup() -> String {
    host_text(&Msg::app_w_set_up_the_vertical_stream_in_settings())
}

impl StudioUi {
    /// The fixed word lists a window shows (option lists, access levels), in the
    /// language shown: once per window, and again on every language switch
    /// (ADR-0273 decision 6).
    pub fn attach_texts(g: &Globals<'_>) {
        g.set_rc_accesses(strings(Access::ALL.iter().map(|a| a.label().to_owned())));
        g.set_rc_access_hints(strings(Access::ALL.iter().map(|a| a.hint().to_owned())));
        option_choices::attach_option_lists(g);
    }

    /// The list filters of the Scenes and Sources lists (ADR-0195).
    pub(super) fn push_list_filters(&self, g: &Globals<'_>) {
        g.set_show_inactive_scenes(self.filters.show_inactive_scenes);
        g.sources
            .set_show_hidden_sources(self.filters.show_hidden_sources);
        g.sources
            .set_source_category_shown(slint::ModelRc::new(slint::VecModel::from(
                self.source_category_shown(),
            )));
        g.sources.set_sources_filtered(
            !self.filters.show_hidden_sources || !self.filters.hidden_source_categories.is_empty(),
        );
        g.sources
            .set_source_category_present(slint::ModelRc::new(slint::VecModel::from(
                list_filter::categories_present(&self.rows, &self.filters),
            )));
    }
}
