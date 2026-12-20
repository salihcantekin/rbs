//! The main window's `Studio` callbacks, one module per area of the window. Each
//! callback hands its arguments to `App` on the UI thread through `Ctx::update`.

mod browser;
mod canvas;
mod items;
mod look;
mod mixer;
mod outputs;
mod scenes;
mod settings;
mod source_settings;
mod srt;

use crate::Ctx;
use crate::ui::Globals;

/// Every area's callbacks, on one window's global.
pub(super) fn install(g: &Globals<'_>, ctx: &Ctx) {
    source_settings::install(g, ctx);
    canvas::install(g, ctx);
    mixer::install(g, ctx);
    look::install(g, ctx);
    scenes::install(g, ctx);
    items::install(g, ctx);
    browser::install(g, ctx);
    outputs::install(g, ctx);
    settings::install(g, ctx);
    srt::install(g, ctx);
}
