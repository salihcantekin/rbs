//! Scene › Transition outside studio mode (ADR-0153).

use super::text::{Message, m, show, show_entry};
/// Scene › Transition outside studio mode: `(title, kind, current)`. Each title
/// names the kind's duration, which both modes share (Move's is the glide), and says
/// when the kind cuts (0 ms, or a Stinger with no file), so a choice that looks like a
/// Cut is never a surprise (owner, 2026-11-19). While the stored kind is not installed
/// (`missing`, ADR-0221) a checked first row says so; its value names no kind, so
/// choosing it changes nothing, and choosing any kind, Cut included, replaces it.
pub(super) fn direct_choices(
    t: rbs_scene::CollectionTransition,
    missing: bool,
    glide_ms: u32,
) -> Vec<(String, String, bool)> {
    use rbs_scene::TransitionKind as K;
    let missing_row = missing.then(|| (missing_title(), MISSING_VALUE.to_owned(), true));
    // The kinds in the rail's order, from their one source (ADR-0153 decision 6,
    // ADR-0213 decision 7).
    let kinds = rbs_app::option_lists::TRANSITION_KINDS
        .items()
        .iter()
        .map(|&(k, _)| {
            let name = rbs_app::option_lists::TRANSITION_KINDS.shown_label(k);
            let name = name.as_str();
            let ms = match k {
                K::Fade => Some(t.fade.duration_ms),
                K::Move => Some(glide_ms),
                K::Swipe => Some(t.swipe.duration_ms),
                K::Slide => Some(t.slide.duration_ms),
                _ => None,
            };
            let title = match ms {
                Some(0) => show(&Message::menu_transition_cut(name)),
                Some(ms) => show(&Message::menu_transition_ms(name, ms)),
                None if k == K::Stinger && t.stinger.source.is_none() => {
                    show(&Message::menu_transition_no_file(name))
                }
                None => name.to_owned(),
            };
            (title, k.as_str().to_owned(), !missing && k == t.direct)
        });
    missing_row.into_iter().chain(kinds).collect()
}

/// The first row while the kind outside studio mode is not installed (ADR-0221).
pub(super) fn missing_title() -> String {
    show_entry(&m::menu_not_installed_plays_as_a_cut)
}
/// Its value: no kind parses from it, so choosing the row does nothing.
const MISSING_VALUE: &str = "missing";
