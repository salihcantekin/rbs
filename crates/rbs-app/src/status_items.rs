//! The status bar's items from every feature (ADR-0254): the studio's notes, disk
//! left and markers, the guest chip, Automation paused and the virtual camera line,
//! published into the main window's one registry ([`BarView`]) on each window sync,
//! and the bar's clicks, dismissals and expiry clock.

use std::cell::OnceCell;

use rbs_app::host_text::text;
use rbs_app::status_bar_view::BarView;
use rbs_ui::status_bar::{Class, StatusItem};
use rbs_ui::text::Message;
use slint::ComponentHandle;

use crate::ui::{Automation, Guests, Outputs};
use crate::{App, Ctx, automation_page, entry, guest_page};

thread_local! {
    /// The main window's bar, made on the first sync.
    static BAR: OnceCell<BarView> = const { OnceCell::new() };
}

/// Publishes what every feature shows in the bar now; the first call attaches the bar
/// to the main window and installs its callbacks.
pub(crate) fn sync(ctx: &Ctx, app: &App) {
    let bar = BAR.with(|b| b.get_or_init(|| install(ctx, app)).clone());
    for (id, item) in app.studio.bar_items() {
        bar.set(id, item);
    }
    bar.set(GUESTS, guests(&guest_page::chip_words()));
    let paused = app.bg.automation && automation_page::paused();
    bar.set(AUTOMATION, paused.then(automation));
    bar.set("vcam", app.vcam.bar_item());
    bar.flush();
}

const GUESTS: &str = "guests";
const AUTOMATION: &str = "automation";

/// The guest chip while a share runs; a click opens Settings › Guests.
fn guests(words: &str) -> Option<StatusItem> {
    (!words.is_empty()).then(|| {
        StatusItem::new(GUESTS, Class::Control, words)
            .named(text(&Message::status_guests_name()))
            .icon("link")
            .tip(text(&Message::status_guests_tip()))
            .spoken(text(&Message::status_guests_spoken(words)))
            .actionable(true)
    })
}

/// No rule runs (ADR-0200 phase 2); a click opens the Automation panel, where
/// Resume is.
fn automation() -> StatusItem {
    StatusItem::new(
        AUTOMATION,
        Class::Control,
        text(&Message::status_automation_paused()),
    )
    .named(text(&Message::status_automation_name()))
    .value(text(&Message::status_paused()))
    .icon("pause")
    .tip(text(&Message::status_automation_tip()))
    .spoken(text(&Message::status_automation_paused_spoken()))
    .actionable(true)
}

/// The bar of the main window and its callbacks.
fn install(ctx: &Ctx, app: &App) -> BarView {
    let bar = BarView::install(&app.main);
    let g = app.main.global::<Outputs>();
    // A click runs the item's own control, as its old chip did.
    let w = app.main.as_weak();
    g.on_bar_activate(move |id| {
        let Some(w) = w.upgrade() else { return };
        match id.as_str() {
            crate::studio_ui::status_notes::REC => w.global::<Outputs>().invoke_show_rec_file(),
            crate::studio_ui::status_notes::MARKERS => w.global::<Outputs>().invoke_add_marker(),
            crate::studio_ui::status_notes::OWED => w.global::<Outputs>().invoke_make_owed_layers(),
            GUESTS => w.global::<Guests>().invoke_open_guest_settings(),
            AUTOMATION => w.global::<Automation>().invoke_show_panel(),
            _ => {}
        }
    });
    let (c, b) = (ctx.clone(), bar.clone());
    g.on_bar_dismiss(move |id| {
        let b = b.clone();
        entry::guard(|| {
            c.update(move |app| {
                app.studio.bar_item_gone(&id);
                b.set(&id, None);
            });
        });
    });
    let (c, b) = (ctx.clone(), bar.clone());
    g.on_bar_tick(move |elapsed, expire| {
        let b = b.clone();
        c.update(move |app| {
            let gone = b.tick(elapsed.max(0) as u32, expire.max(0) as u32);
            for id in gone {
                app.studio.bar_item_gone(&id);
            }
        });
    });
    bar
}
