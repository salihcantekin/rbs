//! The cursor track's override of *Show the cursor* (ADR-0249): while Settings ›
//! Recording › *Cursor as a separate track* is on, every source whose type has the
//! `cursor` field captures without the cursor. A change replaces those sources once,
//! at the next update, as a changed setting does; their saved settings are never
//! written.

use super::Studio;

impl Studio {
    /// The override in force: `Some(false)` while the cursor track feature is on.
    pub fn cursor_override(&self) -> Option<bool> {
        self.cursor_override
    }

    /// Sets the override. When it changed, every bound source whose type has the
    /// `cursor` field gets a new instance at the next [`Studio::update`] (the host
    /// runs one right after); sources added later are instantiated with it. Returns
    /// whether it changed.
    pub fn set_cursor_override(&mut self, cursor: Option<bool>) -> bool {
        if cursor == self.cursor_override {
            return false;
        }
        self.cursor_override = cursor;
        let affected: Vec<_> = self
            .entries
            .iter()
            .filter(|e| {
                self.collection
                    .source(e.source)
                    .is_some_and(|s| rbs_sources::schema::has_cursor(&s.type_id))
            })
            .map(|e| e.source)
            .collect();
        self.binder.rebuild_sources(affected);
        true
    }
}
