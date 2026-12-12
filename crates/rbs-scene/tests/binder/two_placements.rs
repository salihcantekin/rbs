//! A source placed twice (a guest in two boxes, spec `guest-source.md`).

use super::*;

/// A picture-and-sound source placed twice in the shown scene (a guest in two boxes,
/// spec `guest-source.md`): one picture node draws both layers, and its sound node
/// is mixed once.
#[test]
fn two_placements_draw_one_picture_node_and_are_heard_once() {
    let (mut s, _) = audio_setup();
    let (film, _) = s
        .col
        .add_source("Film", ty("org.rbs.source.browser"), Settings::new())
        .unwrap();
    for _ in 0..2 {
        s.col
            .add_item(s.live, ItemContent::Source(film), full(), None)
            .unwrap();
    }
    let report = s.binder.sync(&s.col, &mut s.graph).unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    let picture = s.binder.source_node(film).unwrap();
    let sound = s.binder.sound_node(film).unwrap();
    assert_eq!(report.picture_sound.len(), 1);
    let layers = &report.compositors[&(s.wide, Role::Program)].layers;
    let drawn = layers.iter().filter(|l| l.producer == picture).count();
    assert_eq!(drawn, 2, "both boxes draw the one picture node");
    let heard = report.mixers[&s.wide]
        .inputs
        .iter()
        .filter(|i| i.source == film)
        .count();
    assert_eq!(heard, 1, "the sound is mixed once");
    let mixer = s.binder.mixer(s.wide).unwrap();
    let links = links_into(&s, mixer);
    assert_eq!(links.iter().filter(|n| **n == sound).count(), 1);
}
