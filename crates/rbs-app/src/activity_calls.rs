//! Properties' activity rows (ADR-0152): "Runs", "When it comes back", "Keep running
//! for" and a scroll's "When it comes back", each a position in its list; and Source
//! settings' "Show it and take a picture" (ADR-0212), also about when a source shows.

use super::{App, Ctx, entry};
use crate::ui::Globals;

/// The Studio callbacks of the activity rows, on one window's global.
pub fn install(g: &Globals<'_>, ctx: &Ctx) {
    let c = ctx.clone();
    g.sources.on_set_source_run(move |id, i| {
        entry::guard(|| c.update(move |app: &mut App| app.studio.set_source_run(id, i)));
    });
    let c = ctx.clone();
    g.sources.on_set_source_on_return(move |id, i| {
        entry::guard(|| c.update(move |app: &mut App| app.studio.set_source_on_return(id, i)));
    });
    let c = ctx.clone();
    g.sources.on_set_source_linger(move |id, i| {
        entry::guard(|| c.update(move |app: &mut App| app.studio.set_source_linger(id, i)));
    });
    let c = ctx.clone();
    g.sources.on_show_for_preview(move |id| {
        entry::guard(|| c.update(move |app: &mut App| app.studio.show_for_preview(id)));
    });
    let c = ctx.clone();
    g.sources.on_set_source_scroll_return(move |id, i| {
        entry::guard(|| {
            c.update(move |app: &mut App| app.studio.set_source_scroll_return(id, i));
        });
    });
}
