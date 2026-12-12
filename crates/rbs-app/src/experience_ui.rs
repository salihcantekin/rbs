//! The window's `Experience` global: section levels and what is switched on.

use crate::ui::Experience;
use rbs_app::background;

/// Draws the section levels of `level` in one window (ADR-0113 decision 3); set before
/// a new window shows, so it never shows the sections of another level first.
pub(crate) fn set_levels(g: &Experience<'_>, level: background::Experience) {
    let (advanced, expert) = level.levels();
    g.set_advanced(advanced);
    g.set_expert(expert);
    g.set_guests(rbs_app::guest_feature::enabled());
}
