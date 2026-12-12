//! The first-run page's answer (ADR-0113 decision 5, ADR-0227).

use slint::ComponentHandle;

use super::*;

/// The first-run page's answer (ADR-0113 decision 5). Skip (`choice` -1) means Standard
/// and changes nothing else; a choice sets the level, the density, the theme and adjusts
/// the current workspace once: Simple closes the Stats and Outputs tabs, Pro turns studio
/// mode on.
pub(crate) fn install(g: &Overlays<'_>, ctx: &Ctx) {
    // The samples switch shows only on a first run, and only when the package has the
    // folder (ADR-0227).
    if ctx.app.borrow().bg.first_run_done == Some(false) {
        g.set_first_run_samples_available(rbs_app::samples::dir().is_some());
    }
    let c = ctx.clone();
    g.on_first_run_done(move |choice, theme| {
        let ctx = c.clone();
        c.update(move |app: &mut App| {
            // The access step follows once the statuses are read (ADR-0141 decision
            // 11); `permissions_page::push` shows it or closes the page.
            if app.studio.host.is_some() {
                app.first_run_access = Some(app.studio.permissions_serial);
                app.studio
                    .send(rbs_app::studio_host::Command::ReadPermissions);
            } else {
                app.main.global::<Overlays>().set_first_run_open(false);
            }
            let level = if choice < 0 {
                background::Experience::Standard
            } else {
                background::Experience::from_index(choice)
            };
            app.bg.first_run_done = Some(true);
            app.bg.experience = Some(level);
            // Skip adds nothing: the Scene collection menu has the command (ADR-0227).
            let o = app.main.global::<Overlays>();
            if choice >= 0 && o.get_first_run_samples_available() && o.get_first_run_samples() {
                app.add_samples(true);
            }
            if let Err(e) = background::save(&app.config, &app.bg) {
                app.show_error(UiError::Other(format!("The setting was not saved: {e}")));
            }
            Ctx::push_experience(app);
            if choice < 0 {
                return;
            }
            let density = match level {
                background::Experience::Simple => rbs_ui::tokens::Density::Roomy,
                background::Experience::Standard => rbs_ui::tokens::Density::Regular,
                background::Experience::Pro => rbs_ui::tokens::Density::Compact,
            };
            appearance_page::select_density(&ctx, app, density);
            appearance_page::first_run_theme(&ctx, app, theme);
            match level {
                background::Experience::Simple => {
                    for id in ["rbs.stats", "rbs.outputs"] {
                        if let Some(id) = panel(id)
                            && app.session.workspace().is_open(&id)
                        {
                            app.command(LayoutCommand::ClosePanel(id), Origin::Command);
                        }
                    }
                }
                background::Experience::Standard => {}
                background::Experience::Pro => {
                    if !app.studio.studio_mode {
                        app.studio.set_studio_mode(true);
                    }
                }
            }
        });
    });
}
