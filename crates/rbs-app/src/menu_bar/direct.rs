//! Scene › Transition outside studio mode (ADR-0153).

/// Scene › Transition outside studio mode: `(title, kind, current)`. Each title
/// names the kind's duration, which both modes share (Move's is the glide), and says
/// when the kind cuts (0 ms, or a Stinger with no file), so a choice that looks like a
/// Cut is never a surprise (owner, 2026-11-19).
pub(super) fn direct_choices(
    t: rbs_scene::CollectionTransition,
    glide_ms: u32,
) -> Vec<(String, String, bool)> {
    use rbs_scene::TransitionKind as K;
    // The kinds in the rail's order, from their one source (ADR-0153 decision 6,
    // ADR-0213 decision 7).
    rbs_app::option_lists::TRANSITION_KINDS
        .items()
        .iter()
        .map(|&(k, name)| {
            let ms = match k {
                K::Fade => Some(t.fade.duration_ms),
                K::Move => Some(glide_ms),
                K::Swipe => Some(t.swipe.duration_ms),
                K::Slide => Some(t.slide.duration_ms),
                _ => None,
            };
            let title = match ms {
                Some(0) => format!("{name} (0 ms: a cut)"),
                Some(ms) => format!("{name} ({ms} ms)"),
                None if k == K::Stinger && t.stinger.source.is_none() => {
                    format!("{name} (no file: a cut)")
                }
                None => name.to_owned(),
            };
            (title, k.as_str().to_owned(), k == t.direct)
        })
        .collect()
}
