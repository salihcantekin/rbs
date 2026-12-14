//! The cursor track's override of *Show the cursor* (ADR-0249): while Settings ›
//! Recording › *Cursor as a separate track* is on, every source whose type has the
//! `cursor` field captures without the cursor. A change replaces those sources once,
//! as a changed setting does; their saved settings are never written.

use rbs_scene::SceneCollection;
use rbs_sources::SourceTypes;

use super::{Studio, Updated};
use crate::RecordError;

impl Studio {
    /// The override in force: `Some(false)` while the cursor track feature is on.
    pub fn cursor_override(&self) -> Option<bool> {
        self.cursor_override
    }

    /// Sets the override and, when it changed, gives every bound source whose type
    /// has the `cursor` field a new instance in one update of `collection` (the
    /// collection the host would pass to [`Studio::update`] now). Sources added later
    /// are instantiated with it. An unchanged value does nothing.
    pub fn set_cursor_override(
        &mut self,
        cursor: Option<bool>,
        collection: &SceneCollection,
        sources: &SourceTypes,
    ) -> Result<Updated, RecordError> {
        if cursor == self.cursor_override {
            return Ok(Updated::default());
        }
        self.cursor_override = cursor;
        let affected: Vec<_> = self
            .entries
            .iter()
            .filter(|e| {
                collection
                    .source(e.source)
                    .is_some_and(|s| rbs_sources::schema::has_cursor(&s.type_id))
            })
            .map(|e| e.source)
            .collect();
        self.binder.rebuild_sources(affected);
        self.update(collection, sources)
    }
}
