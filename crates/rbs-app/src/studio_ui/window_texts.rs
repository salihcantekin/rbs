//! What `StudioUi` pushes once per window: the fixed word lists in the language shown
//! (ADR-0273 decision 6) and the list filters of the Scenes and Sources lists.

use super::*;

/// Why "Go live vertical" cannot start without a server (the toast adds "Vertical canvas: ").
pub(super) fn vertical_setup() -> String {
    host_text(&Msg::app_w_set_up_the_vertical_stream_in_settings())
}

/// An access level's label in the language shown (`access.<word>`).
pub(super) fn access_label(a: Access) -> String {
    rbs_ui::text::label(&format!("access.{}", a.word()), a.label())
}

/// An access level's one-line hint in the language shown (`access.<word>.hint`).
fn access_hint(a: Access) -> String {
    rbs_ui::text::label(&format!("access.{}.hint", a.word()), a.hint())
}

impl StudioUi {
    /// The fixed word lists a window shows (option lists, access levels), in the
    /// language shown: once per window, and again on every language switch
    /// (ADR-0273 decision 6).
    pub fn attach_texts(g: &Globals<'_>) {
        g.set_rc_accesses(strings(Access::ALL.iter().map(|a| access_label(*a))));
        g.set_rc_access_hints(strings(Access::ALL.iter().map(|a| access_hint(*a))));
        option_choices::attach_option_lists(g);
        // The Library's built-in looks: their names are in the language shown.
        g.sources
            .set_library_looks(ModelRc::new(VecModel::from(library_looks())));
        g.sources
            .set_library_look_names(ModelRc::new(VecModel::from(library_look_names())));
    }

    /// The list filters of the Scenes and Sources lists (ADR-0195), and the card of the
    /// SRT source Properties shows (ADR-0275).
    pub(super) fn push_list_filters(&self, g: &Globals<'_>) {
        self.push_srt_card(g);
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
