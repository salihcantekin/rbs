//! The option lists the window shows, set once on the `Studio` global from
//! `rbs_app::option_lists` and the source settings schemas (ADR-0213 decisions 6
//! and 7).

use rbs_app::option_lists::{
    self, EASING, SCROLL_DIRECTIONS, SCROLL_REPEATS, SCROLL_RETURNS, SCROLL_STARTS,
    SWIPE_DIRECTIONS, TRANSITION_KINDS,
};
use slint::{ModelRc, SharedString};

use super::strings;
use rbs_ui::text::Message as Msg;

/// `message` in the window's words.
fn t(message: &Msg) -> String {
    rbs_app::host_text::text(message)
}

use crate::ui::Globals;

/// The option lists from `rbs_app::option_lists` (ADR-0213 decision 7), once per window.
pub(super) fn attach_option_lists(g: &Globals<'_>) {
    let labels = |l: &mut dyn Iterator<Item = &'static str>| strings(l.map(str::to_owned));
    g.set_easing_options(labels(&mut EASING.labels()));
    g.set_transition_kind_options(labels(&mut TRANSITION_KINDS.labels()));
    g.set_swipe_direction_options(labels(&mut SWIPE_DIRECTIONS.labels()));
    g.set_show_motion_options(labels(&mut option_lists::SHOW_MOTIONS.labels()));
    g.set_show_motion_slide(
        option_lists::SHOW_MOTIONS
            .items()
            .iter()
            .position(|(id, _)| *id == rbs_scene::SHOW_MOTION_SLIDE)
            .and_then(|i| i32::try_from(i).ok())
            .unwrap_or(-1),
    );
    g.set_scroll_direction_options(labels(&mut SCROLL_DIRECTIONS.labels()));
    g.set_scroll_repeat_options(labels(&mut SCROLL_REPEATS.labels()));
    g.set_scroll_start_options(labels(&mut SCROLL_STARTS.labels()));
    g.set_scroll_return_options(labels(&mut SCROLL_RETURNS.labels()));
    g.set_placed_run_options(labels(&mut option_lists::PLACED_RUNS.labels()));
    g.set_media_run_options(labels(&mut option_lists::MEDIA_RUNS.labels()));
    g.set_media_return_options(labels(&mut option_lists::MEDIA_RETURNS.labels()));
    g.set_browser_return_options(labels(&mut option_lists::BROWSER_RETURNS.labels()));
    g.set_linger_options(labels(&mut option_lists::LINGERS.labels()));
    g.set_vertical_size_options(labels(
        &mut option_lists::VERTICAL_SIZES
            .labels()
            .chain([option_lists::CUSTOM_SIZE]),
    ));
    g.set_log_detail_options(labels(&mut option_lists::LOG_DETAILS.labels()));
    g.set_log_area_options(labels(
        &mut std::iter::once(option_lists::LOG_AREA_SAME).chain(option_lists::LOG_DETAILS.labels()),
    ));
    // A camera's colour choices come from its settings schema (ADR-0213).
    let choice = |c| labels(&mut rbs_sources::schema::choice_labels(c).into_iter());
    g.set_color_matrix_options(choice(rbs_sources::schema::COLOR_MATRICES));
    g.set_color_range_options(choice(rbs_sources::schema::COLOR_RANGES));
    // A text's kinds and alignments, labels and stored names (ADR-0213 step d).
    let names = |l: &'static [(&'static str, &'static str)]| {
        (
            labels(&mut l.iter().map(|(_, label)| *label)),
            labels(&mut l.iter().map(|(name, _)| *name)),
        )
    };
    g.set_text_kind_options(names(rbs_sources::text::KINDS).0);
    let (align_labels, align_values) = names(rbs_sources::text::ALIGNS);
    g.set_text_align_options(align_labels);
    g.set_text_align_values(align_values);
}

/// A scene's own transition choices: "Default (<the collection's kind>)", then the kinds.
pub(super) fn scene_transition_options(
    collection: rbs_scene::TransitionKind,
    missing: bool,
) -> ModelRc<SharedString> {
    let default = TRANSITION_KINDS
        .items()
        .iter()
        .find(|(k, _)| *k == collection)
        .map_or("Move", |(_, l)| *l);
    // A missing kind plays as its Cut stand-in (ADR-0221): Default says so.
    let default = if missing {
        t(&Msg::app_sm_default_named(MISSING_KIND))
    } else {
        t(&Msg::app_sm_default_named(default))
    };
    strings(std::iter::once(default).chain(TRANSITION_KINDS.labels().map(str::to_owned)))
}

/// A missing kind in words, as the transition Selects show it (their placeholder in
/// `main_window.slint` says the same): no kind is chosen, and choosing any, Cut
/// included, replaces the missing one (ADR-0221 decision 12).
pub(super) const MISSING_KIND: &str = "Not installed, plays as a Cut";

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
