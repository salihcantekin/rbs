//! Sources rebuilt on request with unchanged settings (ADR-0249).

use super::*;

/// ADR-0249 decision 2: a source the application asks to rebuild gets a new node at
/// the next sync with unchanged settings, also for a type with live settings; only
/// once, and an unbound id is ignored.
#[test]
fn a_rebuilt_source_gets_a_new_node_once_without_a_settings_change() {
    let mut s = setup();
    s.binder = SceneBinder::new(LiveCamera);
    s.binder.sync(&s.col, &mut s.graph).unwrap();
    let old = s.binder.source_node(s.cam).unwrap();
    let screen = s.binder.source_node(s.screen).unwrap();
    s.binder
        .rebuild_sources([s.cam, rbs_scene::model::SourceId::from_raw(9_999)]);
    let report = s.binder.sync(&s.col, &mut s.graph).unwrap();
    let new = s.binder.source_node(s.cam).unwrap();
    assert_ne!(new, old);
    assert_eq!(report.replaced_sources, [(s.cam, old, new)]);
    assert!(report.changed_sources.is_empty(), "not a live change");
    assert_eq!(s.binder.source_node(s.screen), Some(screen), "others stay");
    let report = s.binder.sync(&s.col, &mut s.graph).unwrap();
    assert!(report.replaced_sources.is_empty(), "only once");
}
