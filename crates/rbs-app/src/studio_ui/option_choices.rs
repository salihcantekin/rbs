//! The option lists the window shows, set once on the `Studio` global from
//! `rbs_app::option_lists` and the source settings schemas (ADR-0213 decisions 6
//! and 7).

use rbs_app::option_lists::{
    self, EASING, SCROLL_DIRECTIONS, SCROLL_REPEATS, SCROLL_RETURNS, SCROLL_STARTS,
    SWIPE_DIRECTIONS, TRANSITION_KINDS,
};
use slint::{ModelRc, SharedString};

use super::strings;
use rbs_ui::text::{Message as Msg, param_option};

/// The source type ids whose schema labels the fixed lists here use.
const CAMERA: &str = rbs_sources::types::CAMERA_SOURCE;
const TEXT: &str = rbs_sources::types::TEXT_SOURCE;

/// `message` in the window's words.
fn t(message: &Msg) -> String {
    rbs_app::host_text::text(message)
}

use crate::ui::Globals;

/// The option lists from `rbs_app::option_lists` (ADR-0213 decision 7), once per window.
pub(super) fn attach_option_lists(g: &Globals<'_>) {
    let labels = |l: &mut dyn Iterator<Item = &'static str>| strings(l.map(str::to_owned));
    g.set_easing_options(strings(EASING.shown_labels()));
    g.set_transition_kind_options(strings(TRANSITION_KINDS.shown_labels()));
    g.set_swipe_direction_options(strings(SWIPE_DIRECTIONS.shown_labels()));
    g.set_show_motion_options(strings(option_lists::SHOW_MOTIONS.shown_labels()));
    g.set_show_motion_slide(
        option_lists::SHOW_MOTIONS
            .items()
            .iter()
            .position(|(id, _)| *id == rbs_scene::SHOW_MOTION_SLIDE)
            .and_then(|i| i32::try_from(i).ok())
            .unwrap_or(-1),
    );
    g.set_scroll_direction_options(strings(SCROLL_DIRECTIONS.shown_labels()));
    g.set_scroll_repeat_options(strings(SCROLL_REPEATS.shown_labels()));
    g.set_scroll_start_options(strings(SCROLL_STARTS.shown_labels()));
    g.set_scroll_return_options(strings(SCROLL_RETURNS.shown_labels()));
    g.set_placed_run_options(strings(option_lists::PLACED_RUNS.shown_labels()));
    g.set_media_run_options(strings(option_lists::MEDIA_RUNS.shown_labels()));
    g.set_media_return_options(strings(option_lists::MEDIA_RETURNS.shown_labels()));
    g.set_browser_return_options(strings(option_lists::BROWSER_RETURNS.shown_labels()));
    g.set_linger_options(strings(option_lists::LINGERS.shown_labels()));
    g.set_vertical_size_options(strings(
        option_lists::VERTICAL_SIZES
            .labels()
            .map(str::to_owned)
            .chain([option_lists::custom_size_label()]),
    ));
    g.set_log_detail_options(strings(option_lists::LOG_DETAILS.shown_labels()));
    g.set_log_area_options(strings(
        std::iter::once(option_lists::log_area_same_label())
            .chain(option_lists::LOG_DETAILS.shown_labels()),
    ));
    // A camera's colour choices come from its settings schema (ADR-0213): Automatic
    // first, then the schema's options.
    let choice = |key: &str, c: &'static [(&'static str, &'static str)]| {
        strings(
            std::iter::once(t(&Msg::menu_automatic())).chain(
                c.iter()
                    .map(|(o, l)| param_option(CAMERA, key, o, l)),
            ),
        )
    };
    g.set_color_matrix_options(choice("color_matrix", rbs_sources::schema::COLOR_MATRICES));
    g.set_color_range_options(choice("color_range", rbs_sources::schema::COLOR_RANGES));
    // A text's kinds and alignments, labels and stored names (ADR-0213 step d).
    let names = |key: &str, l: &'static [(&'static str, &'static str)]| {
        (
            strings(l.iter().map(|(o, label)| param_option(TEXT, key, o, label))),
            labels(&mut l.iter().map(|(name, _)| *name)),
        )
    };
    g.set_text_kind_options(names("kind", rbs_sources::text::KINDS).0);
    let (align_labels, align_values) = names("align", rbs_sources::text::ALIGNS);
    g.set_text_align_options(align_labels);
    g.set_text_align_values(align_values);
}

/// A scene's own transition choices: "Default (<the collection's kind>)", then the kinds.
pub(super) fn scene_transition_options(
    collection: rbs_scene::TransitionKind,
    missing: bool,
) -> ModelRc<SharedString> {
    // A missing kind plays as its Cut stand-in (ADR-0221): Default says so.
    let default = if missing {
        t(&Msg::app_sm_default_named(t(&Msg::app_sm_missing_kind())))
    } else {
        t(&Msg::app_sm_default_named(TRANSITION_KINDS.shown_label(collection)))
    };
    strings(std::iter::once(default).chain(TRANSITION_KINDS.shown_labels()))
}


/// The collection's kind as the rail and the scene card show it: whether it is
/// missing, and the scene card's options, whose Default names it.
pub(super) fn push_transition_kinds(
    g: &Globals<'_>,
    collection: rbs_scene::TransitionKind,
    missing: bool,
) {
    g.set_transition_missing(missing);
    g.set_scene_transition_options(scene_transition_options(collection, missing));
}
