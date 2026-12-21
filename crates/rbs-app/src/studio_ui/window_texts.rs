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

    /// Builds every model row that holds a word in the language shown again from what
    /// the studio last sent, after a language switch (ADR-0273 decision 6): the
    /// Sources rows with Properties' type name and filter chain, the Mixer rows and
    /// the Add source kinds. Rows only change on the studio's next update otherwise,
    /// so these kept the old language until then.
    pub fn relabel(&mut self) {
        self.label_kinds();
        self.refresh_rows();
        self.relabel_heard();
    }

    /// The Add source kinds with their names in the language shown.
    pub(super) fn label_kinds(&self) {
        let rows: Vec<KindData> = self
            .kind_list
            .iter()
            .enumerate()
            .map(|(index, k)| KindData {
                code: index as i32,
                label: k.shown_label().into(),
            })
            .collect();
        self.kinds.set_vec(rows);
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::studio_ui::multi_select::member_tests::row;
    use rbs_app::studio_host::filters::{AnyFilter, FilterRow};
    use rbs_scene::model::FilterId;

    /// Turkish words for the texts Properties showed in English after a switch
    /// (owner, 2026-12-21: "Ses girişi" and the filter names kept the old language).
    const TURKISH: &str = r#"
msgid ""
msgstr ""
"Content-Type: text/plain; charset=UTF-8\n"
"Plural-Forms: nplurals=2; plural=(n != 1);\n"

msgctxt "param.org.rbs.source.audio-input"
msgid "Audio input"
msgstr "Ses girişi"

msgctxt "param.org.rbs.audio-filter.equaliser"
msgid "Equaliser"
msgstr "Dengeleyici"
"#;

    /// What Properties and Add source show for the one source: its type, its first
    /// filter, the first kind.
    fn shown(ui: &StudioUi) -> (String, String, String) {
        let d = ui.sources.row_data(0).unwrap();
        let filter = d.filters.row_data(0).unwrap();
        let kind = ui.kinds.row_data(0).unwrap();
        (d.kind.into(), filter.name.into(), kind.label.into())
    }

    #[test]
    fn a_language_switch_builds_the_studio_rows_again_in_the_new_language() {
        let (mut ui, d) = crate::studio_ui::tests::ui("relabel");
        let ty = rbs_audio_filters::equaliser::EQUALISER;
        let mut r = row(1, None, 0.0);
        r.kind = Some(SourceKind::AudioInput);
        r.type_id = SourceKind::AudioInput.type_id();
        r.layout = None;
        r.vertical_layout = None;
        r.filters = vec![FilterRow {
            id: FilterId::from_raw(1),
            type_id: ty.to_owned(),
            name: AnyFilter::find(ty).unwrap().name().to_owned(),
            enabled: true,
            values: None,
            stored: Default::default(),
            meter: None,
            latency_ns: 0,
        }];
        ui.kind_list = vec![SourceKind::AudioInput];
        ui.label_kinds();
        ui.set_rows(vec![r]);
        let english = shown(&ui);
        assert_eq!(
            english,
            (
                "Audio input".into(),
                "Equaliser".into(),
                "Audio input".into()
            )
        );

        let tr = rbs_ui::text::Translation::parse("tr", TURKISH).unwrap();
        rbs_ui::text::set_language(Some(std::sync::Arc::new(tr)));
        // What the studio sent is not sent again: the switch alone must rebuild.
        ui.relabel();
        let turkish = shown(&ui);
        rbs_ui::text::set_language(None);
        assert_eq!(
            turkish,
            (
                "Ses girişi".into(),
                "Dengeleyici".into(),
                "Ses girişi".into()
            )
        );
        ui.relabel();
        assert_eq!(shown(&ui), english);
        let _ = std::fs::remove_dir_all(&d);
    }
}
