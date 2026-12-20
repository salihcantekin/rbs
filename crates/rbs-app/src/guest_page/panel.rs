//! The Guests panel's window side (ADR-0208 rules 3a to 3c): polls the guests and the
//! scenes they stand in while the panel is open, draws `rbs_app::guests_panel`'s model,
//! and sends the panel's controls to the studio as control-API commands.
//!
//! Zero cost when unused (P13): nothing here runs while the guest feature is off or the
//! panel is not open; the poll stops when the panel closes.

use std::cell::{Cell, RefCell};
use std::time::Duration;

use rbs_api::request::{
    GuestCommand, GuestReturnPicture, GuestReturnRow, GuestReturnSet, GuestSourceRef,
    GuestSourceState, GuestSourceUse, SceneRef, SetPreview, SetSourceMuted, SourceRef,
};
use rbs_api::{ApiError, Command as Api, Response};
use rbs_app::guests_panel::{self as model, Connection, Guest, Link, Preview};
use rbs_ui::panel::PanelId;
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::studio_ui::StudioUi;
use crate::studio_ui::source_look::guest_facts::GuestFacts;
use crate::ui::{GuestPanelChoice, GuestPanelRow, Guests};
use crate::{App, Ctx, entry};

/// How often the panel asks while it is open.
const POLL: Duration = Duration::from_secs(2);

/// A guest source of `guest.status`: id, state, picture size and the rest of its
/// connection line (ADR-0244 decision 9).
type StatusRow = (u32, GuestSourceState, Option<(u32, u32)>, Connection);
/// A scene's guest items: `(source, muted)`.
type SceneGuests = Vec<(u32, bool)>;

/// What a choice under a row decides.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Choosing {
    None,
    /// Which slot the guest takes.
    Slot(u32),
    /// Which scene goes to Preview for the guest.
    Scene(u32),
}

thread_local! {
    static POLLING: Cell<bool> = const { Cell::new(false) };
    static INSTALLED: Cell<bool> = const { Cell::new(false) };
    static STATUS_ASKED: Cell<Option<u64>> = const { Cell::new(None) };
    /// Scene questions out `(ticket, scene)` and the answers so far.
    static SCENES_ASKED: RefCell<Vec<(u64, u32)>> = const { RefCell::new(Vec::new()) };
    static STATUS: RefCell<Vec<StatusRow>> =
        const { RefCell::new(Vec::new()) };
    /// Per scene: its guest items `(source, muted)`.
    static IN_SCENES: RefCell<Vec<(u32, SceneGuests)>> = const { RefCell::new(Vec::new()) };
    static GUESTS: RefCell<Vec<Guest>> = const { RefCell::new(Vec::new()) };
    static CHOOSING: Cell<Choosing> = const { Cell::new(Choosing::None) };
    /// The choices offered: `(id, name)`.
    static CHOICES: RefCell<Vec<(u32, String)>> = const { RefCell::new(Vec::new()) };
    /// A guest waiting for a yes before it replaces `slot` on air: `(guest, slot)`.
    static CONFIRM: Cell<Option<(u32, u32)>> = const { Cell::new(None) };
    static FACTS: RefCell<GuestFacts> = RefCell::new(GuestFacts::default());
    /// Guests the host chose to disconnect, waiting out the Undo time (ADR-0233
    /// decision 4): `(source, muted before)`.
    static LEAVING: RefCell<Vec<(u32, bool)>> = const { RefCell::new(Vec::new()) };
    static RETURNS_ASKED: Cell<Option<u64>> = const { Cell::new(None) };
    /// The running returns that carry the program picture (ADR-0233 decision 1).
    static SENDING: RefCell<Vec<GuestReturnRow>> = const { RefCell::new(Vec::new()) };
}

/// The panel's line about the program going out as return pictures; empty for none.
fn sending_text(count: usize) -> String {
    match count {
        0 => String::new(),
        n => rbs_app::host_text::text(&rbs_ui::text::Message::app_g_sending_program(n)),
    }
}

fn leaving(source: u32) -> bool {
    LEAVING.with(|l| l.borrow().iter().any(|(s, _)| *s == source))
}

/// Takes `source` off the waiting list; its mute before, if it was there.
fn stop_leaving(source: u32) -> Option<bool> {
    LEAVING.with(|l| {
        let mut l = l.borrow_mut();
        let at = l.iter().position(|(s, _)| *s == source)?;
        Some(l.remove(at).1)
    })
}

fn set_muted(app: &App, source: u32, muted: bool) {
    if app.studio.host.is_some() {
        app.studio
            .call(Api::SourceSetMuted(SetSourceMuted { source, muted }));
    }
}

fn link_of(state: GuestSourceState) -> Link {
    match state {
        GuestSourceState::Live => Link::Live,
        GuestSourceState::Unpaired => Link::Empty,
        GuestSourceState::Failed | GuestSourceState::Closed | GuestSourceState::Other => {
            Link::Disconnected
        }
        _ => Link::Connecting,
    }
}

/// Takes the answers to this panel's questions; true when `ticket` was one of them.
/// The status answer starts the scene questions, the last scene answer builds the rows.
pub(crate) fn answered(ui: &StudioUi, ticket: u64, result: &Result<Response, ApiError>) -> bool {
    if RETURNS_ASKED.get() == Some(ticket) {
        RETURNS_ASKED.set(None);
        if let Ok(Response::GuestReturnStatus(s)) = result {
            let rows = s
                .returns
                .iter()
                .filter(|r| !r.picture.is_off())
                .cloned()
                .collect();
            SENDING.with(|l| *l.borrow_mut() = rows);
        }
        return true;
    }
    if STATUS_ASKED.get() == Some(ticket) {
        STATUS_ASKED.set(None);
        if let Ok(Response::GuestStatus(s)) = result {
            let rows = s
                .data
                .sources
                .iter()
                .map(|r| {
                    let size = r
                        .picture
                        .map(|p| (p.width, p.height))
                        .or(r.width.zip(r.height));
                    let connection = Connection {
                        fps: r.picture.map(|p| (p.fps_num, p.fps_den)),
                        kbps: r.receive_kbps,
                    };
                    (r.source, r.state, size, connection)
                })
                .collect();
            STATUS.with(|l| *l.borrow_mut() = rows);
            let facts = ui.guest_facts();
            let asked: Vec<(u64, u32)> = facts
                .scenes
                .iter()
                .map(|(id, _)| {
                    (
                        ui.ask_quietly(Api::SceneSources(SceneRef { scene: *id })),
                        *id,
                    )
                })
                .collect();
            IN_SCENES.with(|l| l.borrow_mut().clear());
            let none = asked.is_empty();
            SCENES_ASKED.with(|a| *a.borrow_mut() = asked);
            FACTS.with(|f| *f.borrow_mut() = facts);
            if none {
                rebuild();
            }
        }
        return true;
    }
    let scene = SCENES_ASKED.with(|a| {
        let mut a = a.borrow_mut();
        let i = a.iter().position(|(t, _)| *t == ticket)?;
        Some((a.remove(i).1, a.is_empty()))
    });
    let Some((scene, last)) = scene else {
        return false;
    };
    if let Ok(Response::SceneSources(list)) = result {
        let guests = list
            .sources
            .iter()
            .filter(|s| s.kind == Some(rbs_api::types::SourceKind::Guest))
            .map(|s| (s.id, s.muted))
            .collect();
        IN_SCENES.with(|l| l.borrow_mut().push((scene, guests)));
    }
    if last {
        rebuild();
    }
    true
}

/// Builds the guests from the last status and scene answers.
fn rebuild() {
    let facts = FACTS.with(|f| f.borrow().clone());
    let in_scenes = IN_SCENES.with(|l| l.borrow().clone());
    let guests: Vec<Guest> = STATUS.with(|s| {
        s.borrow()
            .iter()
            .map(|(source, state, size, connection)| {
                let scenes: Vec<u32> = facts
                    .scenes
                    .iter()
                    .map(|(id, _)| *id)
                    .filter(|id| {
                        in_scenes
                            .iter()
                            .any(|(s, g)| s == id && g.iter().any(|(src, _)| src == source))
                    })
                    .collect();
                let muted = in_scenes
                    .iter()
                    .flat_map(|(_, g)| g.iter())
                    .find(|(src, _)| src == source)
                    .is_some_and(|(_, m)| *m);
                let name = facts
                    .guests
                    .iter()
                    .find(|(id, _)| id == source)
                    .map_or_else(
                        || rbs_app::host_text::text(&rbs_ui::text::Message::app_g_guest_n(*source)),
                        |(_, n)| n.clone(),
                    );
                Guest {
                    source: *source,
                    name,
                    link: link_of(*state),
                    size: *size,
                    connection: *connection,
                    muted,
                    scenes,
                }
            })
            .collect()
    });
    GUESTS.with(|g| *g.borrow_mut() = guests);
}

/// Called every window sync: starts the poll while the panel is open, installs the
/// panel's callbacks once.
pub(crate) fn sync(ctx: &Ctx, app: &mut App) {
    if !shown(app) {
        return;
    }
    install(ctx, app);
    if !POLLING.replace(true) {
        tick(ctx);
    }
}

fn shown(app: &App) -> bool {
    !app.hidden && PanelId::parse("rbs.guests").is_ok_and(|id| app.session.workspace().is_open(&id))
}

fn tick(ctx: &Ctx) {
    let c = ctx.clone();
    entry::single_shot(POLL, move || {
        let again = c.clone();
        c.update(move |app| {
            if !shown(app) {
                POLLING.set(false);
                return;
            }
            push(app);
            if app.studio.host.is_some() && STATUS_ASKED.get().is_none() {
                STATUS_ASKED.set(Some(
                    app.studio.ask_quietly(Api::Guest(GuestCommand::Status)),
                ));
            }
            let live = GUESTS.with(|g| g.borrow().iter().any(|g| g.link == Link::Live));
            if !live {
                SENDING.with(|l| l.borrow_mut().clear());
            } else if app.studio.host.is_some() && RETURNS_ASKED.get().is_none() {
                RETURNS_ASKED.set(Some(
                    app.studio
                        .ask_quietly(Api::Guest(GuestCommand::ReturnStatus)),
                ));
            }
            tick(&again);
        });
    });
}

/// Shows the model in the window.
fn push(app: &App) {
    let guests = GUESTS.with(|g| g.borrow().clone());
    let m = model::build(&guests, app.studio.studio_mode);
    let g = app.main.global::<Guests>();
    let rows: Vec<GuestPanelRow> = m
        .rows
        .iter()
        .map(|r| GuestPanelRow {
            source: i32::try_from(r.source).unwrap_or(0),
            name: r.name.as_str().into(),
            detail: if leaving(r.source) {
                rbs_ui::text::show(&rbs_ui::text::Message::app_w_disconnecting()).into()
            } else {
                r.detail.as_str().into()
            },
            kind: match r.kind {
                model::Kind::Guest => 0,
                model::Kind::Gone => 1,
                model::Kind::Slot => 2,
            },
            live: r.live,
            muted: r.muted,
            can_preview: r.can_preview,
            can_assign: r.can_assign,
            leaving: leaving(r.source),
        })
        .collect();
    g.set_guests_rows(ModelRc::new(VecModel::from(rows)));
    g.set_guests_sending(sending_text(SENDING.with(|l| l.borrow().len())).into());
    g.set_guests_count(
        rbs_app::host_text::text(&rbs_ui::text::Message::app_g_count(
            m.count,
            model::MAX_GUESTS,
        ))
        .into(),
    );
    g.set_guests_can_add(model::can_add(m.count) && app.studio.host.is_some());
    g.set_guests_need_studio_mode(m.needs_studio_mode);
    let (mode, source) = match CHOOSING.get() {
        Choosing::None => (0, 0),
        Choosing::Slot(s) => (1, s),
        Choosing::Scene(s) => (2, s),
    };
    let confirm = CONFIRM.get();
    g.set_guests_choosing(if confirm.is_some() { 0 } else { mode });
    g.set_guests_choosing_source(
        i32::try_from(confirm.map_or(source, |(guest, _)| guest)).unwrap_or(0),
    );
    let choices: Vec<GuestPanelChoice> = CHOICES.with(|c| {
        c.borrow()
            .iter()
            .map(|(id, n)| GuestPanelChoice {
                id: i32::try_from(*id).unwrap_or(0),
                name: n.as_str().into(),
            })
            .collect()
    });
    g.set_guests_choices(ModelRc::new(VecModel::from(choices)));
    g.set_guests_confirm(match confirm {
        Some((_, slot)) => {
            let name = guests.iter().find(|g| g.source == slot).map_or_else(
                || rbs_ui::text::show(&rbs_ui::text::Message::app_w_this_slot()),
                |g| g.name.clone(),
            );
            rbs_ui::text::show(&rbs_ui::text::Message::app_g_replace_on_air(name)).into()
        }
        None => "".into(),
    });
}

fn guest(source: u32) -> Option<Guest> {
    GUESTS.with(|g| g.borrow().iter().find(|g| g.source == source).cloned())
}

fn refresh_soon(app: &App) {
    // Ask again now, so a change shows without waiting for the next tick.
    if app.studio.host.is_some() && STATUS_ASKED.get().is_none() {
        STATUS_ASKED.set(Some(
            app.studio.ask_quietly(Api::Guest(GuestCommand::Status)),
        ));
    }
}

fn offer(mode: Choosing, choices: Vec<(u32, String)>) {
    CHOOSING.set(mode);
    CHOICES.with(|c| *c.borrow_mut() = choices);
}

fn clear_choice() {
    offer(Choosing::None, Vec::new());
    CONFIRM.set(None);
}

/// Hands every placement of `slot` to `guest`, asking first when the slot is on air.
fn assign(app: &App, guest_id: u32, slot: u32) {
    let program = FACTS.with(|f| f.borrow().program);
    let on_air =
        model::confirm_assign_scenes(&guest(slot).map(|g| g.scenes).unwrap_or_default(), program);
    if on_air {
        CONFIRM.set(Some((guest_id, slot)));
    } else {
        send_use(app, guest_id, slot);
    }
}

fn send_use(app: &App, guest_id: u32, slot: u32) {
    clear_choice();
    if app.studio.host.is_some() {
        app.studio
            .call(Api::Guest(GuestCommand::SourceUse(GuestSourceUse {
                source: slot,
                with: guest_id,
            })));
    }
}

fn install(ctx: &Ctx, app: &App) {
    if INSTALLED.replace(true) {
        return;
    }
    let g = app.main.global::<Guests>();
    macro_rules! on {
        ($method:ident, |$app:ident $(, $arg:ident)*| $body:block) => {{
            let c = ctx.clone();
            g.$method(move |$($arg),*| {
                entry::guard(|| {
                    c.update(move |$app| {
                        $body
                        push($app);
                    });
                });
            });
        }};
    }
    on!(on_guests_mute, |app, source, muted| {
        let source = u32::try_from(source).unwrap_or(0);
        if app.studio.host.is_some() {
            app.studio
                .call(Api::SourceSetMuted(SetSourceMuted { source, muted }));
        }
        GUESTS.with(|g| {
            if let Some(x) = g.borrow_mut().iter_mut().find(|x| x.source == source) {
                x.muted = muted;
            }
        });
    });
    on!(on_guests_preview, |app, source| {
        let source = u32::try_from(source).unwrap_or(0);
        let Some(guest) = guest(source) else { return };
        match model::preview(&guest.scenes) {
            Preview::Nothing => {}
            Preview::Scene(scene) => {
                clear_choice();
                preview(app, scene);
            }
            Preview::Choose(ids) => {
                let names = FACTS.with(|f| f.borrow().scenes.clone());
                let choices = ids
                    .iter()
                    .map(|id| {
                        let n = names.iter().find(|(s, _)| s == id).map_or_else(
                            || rbs_ui::text::show(&rbs_ui::text::Message::app_w_scene_number(id)),
                            |(_, n)| n.clone(),
                        );
                        (*id, n)
                    })
                    .collect();
                offer(Choosing::Scene(source), choices);
            }
        }
    });
    on!(on_guests_assign, |app, source| {
        let source = u32::try_from(source).unwrap_or(0);
        let all = GUESTS.with(|g| g.borrow().clone());
        let slots = model::slots(&all);
        match model::only_slot(&slots) {
            Some(slot) => assign(app, source, slot),
            None => offer(Choosing::Slot(source), slots),
        }
    });
    on!(on_guests_choose, |app, id| {
        let id = u32::try_from(id).unwrap_or(0);
        match CHOOSING.get() {
            Choosing::Slot(guest_id) => {
                offer(Choosing::None, Vec::new());
                assign(app, guest_id, id);
            }
            Choosing::Scene(_) => {
                clear_choice();
                preview(app, id);
            }
            Choosing::None => {}
        }
    });
    on!(on_guests_choice_cancel, |app| {
        let _ = app;
        clear_choice();
    });
    on!(on_guests_confirmed, |app, yes| {
        if let (Some((guest_id, slot)), true) = (CONFIRM.get(), yes) {
            send_use(app, guest_id, slot);
            refresh_soon(app);
        }
        clear_choice();
    });
    {
        let c = ctx.clone();
        g.on_guests_pair(move |source| {
            entry::guard(|| {
                let ctx = c.clone();
                let source = u32::try_from(source).unwrap_or(0);
                c.update(move |app| crate::guest_page::open_pair(&ctx, app, source));
            });
        });
    }
    {
        // The row waits out the undo notice's time with Undo; then the pairing ends
        // and the source stays (`guest.source.disconnect`, protocol 1.140).
        let c = ctx.clone();
        g.on_guests_disconnect(move |source| {
            entry::guard(|| {
                let source = u32::try_from(source).unwrap_or(0);
                let after = c.clone();
                c.update(move |app| {
                    if leaving(source) {
                        return;
                    }
                    // The guest is silenced on the host while the row waits.
                    let muted = guest(source).is_some_and(|g| g.muted);
                    LEAVING.with(|l| l.borrow_mut().push((source, muted)));
                    if !muted {
                        set_muted(app, source, true);
                    }
                    let ms = app
                        .main
                        .global::<crate::ui::Tokens>()
                        .get_delay_toast_undo();
                    push(app);
                    let wait = Duration::from_millis(u64::try_from(ms).unwrap_or(0));
                    entry::single_shot(wait, move || {
                        after.update(move |app| disconnect_now(app, source));
                    });
                });
            });
        });
    }
    on!(on_guests_keep, |app, source| {
        let source = u32::try_from(source).unwrap_or(0);
        if stop_leaving(source) == Some(false) {
            set_muted(app, source, false);
        }
        refresh_soon(app);
    });
    on!(on_guests_stop_sending, |app| {
        // The picture goes off for every guest that gets it; the sound stays.
        let rows = SENDING.with(|l| std::mem::take(&mut *l.borrow_mut()));
        if app.studio.host.is_some() {
            for r in rows {
                app.studio
                    .ask_quietly(Api::Guest(GuestCommand::ReturnSet(GuestReturnSet {
                        source: r.source,
                        sound: r.sound,
                        sources: r.sources,
                        picture: Some(GuestReturnPicture::Off),
                    })));
            }
        }
    });
    on!(on_guests_remove, |app, source| {
        let source = u32::try_from(source).unwrap_or(0);
        if app.studio.host.is_some() {
            app.studio
                .ask_quietly(Api::SourceDelete(SourceRef { source }));
        }
        GUESTS.with(|g| g.borrow_mut().retain(|x| x.source != source));
        refresh_soon(app);
    });
    {
        // The pairing stays in Settings > Output > Guests (section 14).
        let c = ctx.clone();
        g.on_guests_add(move || entry::guard(|| c.open_settings(14, None)));
    }
    on!(on_guests_turn_on_studio_mode, |app| {
        app.studio.set_studio_mode(true);
    });
}

/// Ends the pairing of `source` unless Undo took it back meanwhile.
fn disconnect_now(app: &App, source: u32) {
    if stop_leaving(source).is_none() {
        return;
    }
    if app.studio.host.is_some() {
        app.studio
            .ask_quietly(Api::Guest(GuestCommand::SourceDisconnect(GuestSourceRef {
                source,
            })));
    }
    refresh_soon(app);
    push(app);
}

fn preview(app: &App, scene: u32) {
    if app.studio.host.is_some() {
        app.studio
            .call(Api::CanvasSetPreview(SetPreview { scene: Some(scene) }));
    }
}

#[cfg(test)]
mod tests {
    use super::sending_text;

    #[test]
    fn the_sending_line_counts_guests_and_is_empty_for_none() {
        assert_eq!(sending_text(0), "");
        assert_eq!(sending_text(1), "Sending your program to 1 guest");
        assert_eq!(sending_text(3), "Sending your program to 3 guests");
    }
}
