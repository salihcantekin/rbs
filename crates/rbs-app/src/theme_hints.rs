//! Words for the theme editor (themes spec, "Settings › Appearance").

/// What a length token shapes, in words, for its row in the theme editor: the user
/// sees which parts of the window move when it changes. Empty when the label says it.
pub fn shapes(name: &str) -> String {
    match name {
        "radius.sm" => rbs_ui::text::show(
            &rbs_ui::text::Message::app_w_fields_drop_downs_checkboxes_list_rows(),
        ),
        "radius.md" => rbs_ui::text::show(
            &rbs_ui::text::Message::app_w_switches_segmented_controls_tabs_menus_selected(),
        ),
        "radius.lg" => {
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_settings_cards_and_dialog_cards())
        }
        "radius.button" => {
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_buttons_with_text_at_most_half_the())
        }
        "size.button.chip" => {
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_the_plate_behind_a_button_s_icon())
        }
        "size.border" => rbs_ui::text::show(
            &rbs_ui::text::Message::app_w_outlines_of_fields_and_cards_and_dividers(),
        ),
        "space.1" => {
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_the_smallest_gaps_inside_controls())
        }
        "space.2" => {
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_gaps_inside_controls_and_rows())
        }
        "space.3" => {
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_gaps_between_the_parts_of_a_control())
        }
        "space.4" => rbs_ui::text::show(&rbs_ui::text::Message::app_w_gaps_around_groups_of_rows()),
        "space.6" | "space.8" => {
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_large_gaps_in_pages_and_popups())
        }
        "size.panel.pad" => rbs_ui::text::show(
            &rbs_ui::text::Message::app_w_inside_docked_panels_and_settings_cards(),
        ),
        "size.section.gap" => rbs_ui::text::show(
            &rbs_ui::text::Message::app_w_between_sections_of_the_studio_panels(),
        ),
        "size.field.gap" => {
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_between_rows_of_fields())
        }
        "size.control.sm" => rbs_ui::text::show(
            &rbs_ui::text::Message::app_w_dense_buttons_icon_buttons_small_fields(),
        ),
        "size.control.md" => {
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_buttons_fields_drop_downs_list_rows())
        }
        "size.control.lg" => {
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_large_rows_and_buttons())
        }
        _ => String::new(),
    }
}
