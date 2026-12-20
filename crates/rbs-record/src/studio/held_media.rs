//! Which media files wait for Play: a file the user adds while the studio runs stays
//! on its first picture until Play or Restart; a file the collection already held when
//! the studio started follows its return edge (`restart_when_shown`) from the first
//! time it is shown (owner, 2026-11-20; ADR-0108 decision 10).

use rbs_scene::SceneCollection;
use rbs_scene::model::SourceId;

use super::Studio;

impl Studio {
    /// Notes the media and sound file sources (ADR-0277 decision 5) `next` adds to the running collection and forgets
    /// those it removes. Called by an update before the collection is replaced.
    pub(super) fn note_added_media(&mut self, next: &SceneCollection) {
        let added = next.sources().filter(|source| {
            rbs_sources::source_type(&source.type_id).is_some_and(|t| t.media_player)
                && self.collection.source(source.id).is_none()
        });
        let added: Vec<SourceId> = added.map(|source| source.id).collect();
        self.held_media.retain(|id| next.source(*id).is_some());
        self.held_media.extend(added);
    }

    /// Whether the new instance of `source` waits for Play: true once for a file added
    /// while the studio runs.
    pub(super) fn take_held_media(&mut self, source: SourceId) -> bool {
        self.held_media.remove(&source)
    }
}
