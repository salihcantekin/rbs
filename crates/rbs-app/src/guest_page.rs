//! The guest window (ADR-0139 phase 1d): Share (this RBS sends its program) and Add
//! guest (this RBS receives one). The pages and the calls are in `rbs_app::guest_view`;
//! this file owns the window, sends the session's calls to the studio as control-API
//! commands (`guest.*`, protocol 1.116) and hands the answers back.
//!
//! A code is a secret: the one shown and the one pasted are registered with
//! `rbs_crash::add_secret` while they live, and no call is ever printed with its text.

mod host_view;
mod panel;
pub(crate) mod relay;
mod returns;

use host_view::{host_air, host_view_title};
pub(crate) use panel::answered as panel_answered;

use std::cell::{Cell, RefCell};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rbs_api::request::{
    GuestAcceptAnswer, GuestCommand, GuestShare, GuestShareRef, GuestSourceAdd, GuestSourcePair,
    GuestSourceRef, GuestSourceState, GuestState, SourceRef,
};
use rbs_api::{ApiError, Command as Api, Response};
use rbs_app::guest_settings::{self, GuestSettings};
use rbs_app::guest_view::{self, Call, CallError, Flow, Reply, Row, Session, State, Status, words};
use rbs_ui::text::Message as Msg;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

/// `message` in the window's words.
fn t(message: &Msg) -> String {
    rbs_app::host_text::text(message)
}

use crate::ui::{Globals, GuestWindow, Guests, SettingsWindow, Theme, Tokens};
use crate::{App, Ctx, entry, look, window_place};

thread_local! {
    /// Calls sent and not answered yet, by ticket.
    static PENDING: RefCell<Vec<(u64, Call)>> = const { RefCell::new(Vec::new()) };
    /// Answers that came back, for the next pump.
    static DONE: RefCell<Vec<(Call, Result<Response, ApiError>)>> = const { RefCell::new(Vec::new()) };
    /// The ticket of the Settings page's status question, while it is out.
    static SETTINGS_ASKED: Cell<Option<u64>> = const { Cell::new(None) };
    /// The shares the last status answer listed, for the Settings page.
    static SHARES: RefCell<Vec<Line>> = const { RefCell::new(Vec::new()) };
    /// The ticket of the Settings page's source list question, while it is out.
    static NAMES_ASKED: Cell<Option<u64>> = const { Cell::new(None) };
    /// The guest sources the last status answer listed, for the Settings page.
    static GUESTS: RefCell<Vec<GuestLine>> = const { RefCell::new(Vec::new()) };
    /// The ticket of the status bar chip's question, while it is out; and whether its
    /// poll is running (it runs only while a share is).
    static CHIP_ASKED: Cell<Option<u64>> = const { Cell::new(None) };
    static CHIP_POLLING: Cell<bool> = const { Cell::new(false) };
    /// Polls left before an empty chip stops the poll: a new share's first status may
    /// come after the first empty one.
    static CHIP_GRACE: Cell<u32> = const { Cell::new(0) };
    /// The chip's words from the last status answer; empty when no share runs.
    static CHIP: RefCell<String> = const { RefCell::new(String::new()) };
    /// A host sends its program back, from the last status answer, and as the chip's
    /// poll last saw it: the Host view opens when it starts (ADR-0206 decision 9).
    static HOST_PICTURE: Cell<bool> = const { Cell::new(false) };
    static HOST_PICTURE_SEEN: Cell<bool> = const { Cell::new(false) };
    /// What the host does with its program, from the last status: shown in the Host
    /// view's title bar.
    static HOST_AIR: Cell<Option<rbs_api::request::GuestHostOnAir>> = const { Cell::new(None) };
    /// The Host view strip's sending line (ADR-0244 decision 9).
    static HOST_LINE: RefCell<String> = const { RefCell::new(String::new()) };
    /// The shares still running and whether one is live, from the chip's last status:
    /// the Host view's Leave stops them, its self-view runs while one is live.
    static RUNNING: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
    static SHARE_LIVE: Cell<bool> = const { Cell::new(false) };
    /// The lines of the guest sources in the Sources list and Properties, by source id,
    /// from the last status answer; the ticket of the poll's question; whether the poll
    /// runs; whether a guest source asked for it; and whether the lines changed.
    static SOURCE_LINES: RefCell<Vec<(u32, String, bool, bool)>> = const { RefCell::new(Vec::new()) };
    static CHOICES: RefCell<Vec<(u32, String)>> = const { RefCell::new(Vec::new()) };
    static SOURCES_ASKED: Cell<Option<u64>> = const { Cell::new(None) };
    static SOURCES_POLLING: Cell<bool> = const { Cell::new(false) };
    static SOURCES_COUNT: Cell<usize> = const { Cell::new(0) };
    static SOURCES_CHANGED: Cell<bool> = const { Cell::new(false) };
    /// The sources' names, by id, from the last source list.
    static NAMES: RefCell<Vec<(u32, String)>> = const { RefCell::new(Vec::new()) };
}

/// One share of a status answer, as Settings › Guests shows it.
struct Line {
    share: u32,
    state: State,
    text: String,
    /// The host records or streams (protocol 1.139); `None` until it said.
    on_air: Option<rbs_api::request::GuestHostOnAir>,
    /// The host sends its program back (protocol 1.139).
    host_picture: bool,
}

/// The share is live and reports what it sends (ADR-0244 decision 9).
fn is_sending(r: &rbs_api::request::GuestShareRow) -> bool {
    r.state == GuestState::Live && (r.fps_num.is_some() || r.send_kbps.is_some())
}

/// A share's picture in words: while live what is sent (ADR-0244 decision 9), before
/// that the planned size and bitrate.
fn share_picture_text(r: &rbs_api::request::GuestShareRow) -> String {
    if is_sending(r) {
        rbs_app::guests_panel::sending_text(
            (r.width, r.height),
            rbs_app::guests_panel::Connection {
                fps: r.fps_num.zip(r.fps_den),
                kbps: r.send_kbps,
            },
            r.host_limit.map(|l| (l.width, l.height, l.fps)),
        )
    } else {
        format!(
            "{}×{} · {}",
            r.width,
            r.height,
            rbs_ui::text::show(&rbs_ui::text::Message::app_audio_kbps(r.bitrate_kbps))
        )
    }
}

/// The Host view strip's line: the first live share's sending line, empty while none
/// is live.
fn host_line(shares: &[rbs_api::request::GuestShareRow]) -> String {
    shares
        .iter()
        .find(|r| r.state == GuestState::Live)
        .filter(|r| is_sending(r))
        .map(share_picture_text)
        .unwrap_or_default()
}

/// The status bar chip for the shares of a status answer: empty while none runs.
fn chip_text(shares: &[rbs_api::request::GuestShareRow]) -> String {
    let live: Vec<_> = shares
        .iter()
        .filter(|s| matches!(state(s.state), State::Live))
        .collect();
    if let Some(first) = live.first() {
        let n = live.len();
        let who = if n == 1 {
            Msg::app_g_one_guest()
        } else {
            Msg::app_g_n_guests(n)
        };
        return t(&Msg::app_g_sharing_to(
            who,
            first.width,
            first.height,
            format!("{:.1}", f64::from(first.bitrate_kbps) / 1000.0),
        ));
    }
    let waiting = shares
        .iter()
        .any(|s| !matches!(state(s.state), State::Failed | State::Closed));
    if waiting {
        rbs_ui::text::show(&rbs_ui::text::Message::app_w_sharing_waiting_for_a_guest()).to_string()
    } else {
        String::new()
    }
}

/// Keeps the status bar chip current while a share runs: asks the status every second,
/// and stops asking once no share is left (zero cost when unused, P13).
pub(crate) fn watch_chip(ctx: &Ctx) {
    CHIP_GRACE.set(20);
    if CHIP_POLLING.replace(true) {
        return;
    }
    chip_tick(ctx);
}

/// The status bar's guest chip words while a share runs; empty when none.
pub(crate) fn chip_words() -> String {
    CHIP.with(|w| w.borrow().clone())
}

fn chip_tick(ctx: &Ctx) {
    let c = ctx.clone();
    entry::single_shot(CHIP_POLL, move || {
        let again = c.clone();
        c.update(move |app| {
            // The status bar reads the words on this update's window sync (ADR-0254).
            let words = chip_words();
            // The host started sending its program: its window opens once; closed by
            // hand, it stays closed until the host starts again.
            let picture = HOST_PICTURE.get();
            if picture && !HOST_PICTURE_SEEN.replace(picture) {
                app.open_projector(rbs_ui::projector::ProjectorCanvas::HostView);
            }
            HOST_PICTURE_SEEN.set(picture);
            if words.is_empty() && CHIP_ASKED.get().is_none() && !share_pending() {
                CHIP_POLLING.set(false);
                return;
            }
            if app.studio.host.is_some() && CHIP_ASKED.get().is_none() {
                let ticket = app.studio.ask_quietly(Api::Guest(GuestCommand::Status));
                CHIP_ASKED.set(Some(ticket));
            }
            chip_tick(&again);
        });
    });
}

/// How often the guest sources' lines are refreshed while a guest source exists.
const SOURCES_POLL: Duration = Duration::from_secs(2);

/// The line a guest source shows, once its state is known (it is not before the first
/// status answer).
pub(crate) fn source_line(id: u32) -> Option<(String, bool)> {
    SOURCE_LINES.with(|l| {
        l.borrow()
            .iter()
            .find(|(s, ..)| *s == id)
            .map(|(_, t, ok, _)| (t.clone(), *ok))
    })
}

/// Whether a guest source has no pairing and is not pairing now: it can be connected,
/// or replaced by another guest.
pub(crate) fn source_loose(id: u32) -> bool {
    SOURCE_LINES.with(|l| l.borrow().iter().any(|(s, _, _, loose)| *s == id && *loose))
}

/// The connected guest sources `(id, name)`, offered to an empty guest in Properties.
pub(crate) fn set_choices(choices: Vec<(u32, String)>) {
    CHOICES.with(|c| *c.borrow_mut() = choices);
}

/// Shows the choices in a window's Studio global.
pub(crate) fn push_choices(g: &Globals<'_>) {
    let Some(g) = &g.guests else {
        return;
    };
    let names: Vec<SharedString> = CHOICES.with(|c| {
        c.borrow()
            .iter()
            .map(|(_, n)| SharedString::from(n.as_str()))
            .collect()
    });
    g.set_guest_choices(ModelRc::new(VecModel::from(names)));
}

/// The Sources list holds `count` guest sources: their state is polled while there is
/// one (a studio with no guest source asks nothing, P13).
pub(crate) fn guest_source_count(count: usize) {
    SOURCES_COUNT.set(count);
}

/// Whether the lines changed since the last call, so the list is drawn again.
pub(crate) fn take_source_lines_changed() -> bool {
    SOURCES_CHANGED.take()
}

/// What the window's sync does for guests: opens the guest window when a menu asked,
/// and starts the poll of the guest sources' lines when the list holds a guest source.
pub(crate) fn sync(ctx: &Ctx, app: &mut App) {
    // Off (ADR-0209): no callbacks, no timers, no polling of the guest sources.
    if !rbs_app::guest_feature::enabled() {
        app.open_guest = None;
        return;
    }
    install_studio(ctx, app);
    start_source_lines(ctx);
    panel::sync(ctx, app);
    if let Some(sharing) = app.open_guest.take() {
        ctx.show_all(app);
        open(ctx, app, sharing);
    }
}

/// The Properties callbacks of an empty guest: Connect opens the pairing window for the
/// source, Use replaces it by a connected guest in every scene.
fn install_studio(ctx: &Ctx, app: &App) {
    thread_local! { static DONE_ONCE: Cell<bool> = const { Cell::new(false) }; }
    if DONE_ONCE.replace(true) {
        return;
    }
    let studio = app.main.global::<Guests>();
    let c = ctx.clone();
    studio.on_guest_connect(move |id| {
        entry::guard(|| {
            let ctx = c.clone();
            let id = u32::try_from(id).unwrap_or(0);
            c.update(move |app| open_pair(&ctx, app, id));
        });
    });
    let c = ctx.clone();
    studio.on_guest_use(move |id, choice| {
        entry::guard(|| {
            c.update(move |app| {
                let with = usize::try_from(choice)
                    .ok()
                    .and_then(|i| CHOICES.with(|c| c.borrow().get(i).map(|(id, _)| *id)));
                if let (Some(with), true) = (with, app.studio.host.is_some()) {
                    app.studio.call(Api::Guest(GuestCommand::SourceUse(
                        rbs_api::request::GuestSourceUse {
                            source: u32::try_from(id).unwrap_or(0),
                            with,
                        },
                    )));
                }
            });
        });
    });
}

/// Starts the poll of the guest sources' lines when the list holds a guest source.
fn start_source_lines(ctx: &Ctx) {
    if SOURCES_COUNT.get() > 0 && !SOURCES_POLLING.replace(true) {
        source_lines_tick(ctx);
    }
}

fn source_lines_tick(ctx: &Ctx) {
    let c = ctx.clone();
    entry::single_shot(SOURCES_POLL, move || {
        let again = c.clone();
        c.update(move |app| {
            if app.studio.host.is_some() && SOURCES_ASKED.get().is_none() {
                let ticket = app.studio.ask_quietly(Api::Guest(GuestCommand::Status));
                SOURCES_ASKED.set(Some(ticket));
            }
            // The list asks again while it holds a guest source.
            if SOURCES_COUNT.get() > 0 {
                source_lines_tick(&again);
            } else {
                SOURCES_POLLING.set(false);
            }
        });
    });
}

/// A share was asked for and the first status has not said it is gone: the poll
/// continues until the first answer.
fn share_pending() -> bool {
    CHIP_GRACE.get() > 0 && {
        CHIP_GRACE.set(CHIP_GRACE.get() - 1);
        true
    }
}

/// One guest source of a status answer, as Settings › Guests lists it.
struct GuestLine {
    source: u32,
    state: State,
    size: Option<(u32, u32)>,
    reason: Option<String>,
}

/// How often the status bar chip asks while a share runs.
const CHIP_POLL: Duration = Duration::from_secs(1);

/// How often the open window asks for the pairing's state while it is open.
const POLL: Duration = Duration::from_millis(250);

/// The open window and its session.
pub struct GuestPage {
    pub window: GuestWindow,
    session: Session,
    /// The code registered as a secret while it is shown.
    secret: String,
}

/// Opens the window for `sharing`, or brings it forward when one is open.
pub fn open(ctx: &Ctx, app: &mut App, sharing: bool) {
    let flow = if sharing { Flow::Share } else { Flow::Host };
    open_with(ctx, app, flow, None);
}

/// Opens the window to pair the guest source `source` again with a new invite.
pub(crate) fn open_pair(ctx: &Ctx, app: &mut App, source: u32) {
    open_with(ctx, app, Flow::Host, Some(source));
}

fn open_with(ctx: &Ctx, app: &mut App, flow: Flow, repair: Option<u32>) {
    if let Some(page) = &app.guest {
        if page.session.flow() == flow && page.session.repair() == repair {
            window_place::raise(page.window.window());
            return;
        }
        // The other flow was asked for: end the pairing that is still being made and
        // open the new page.
        close(app);
    }
    let Ok(w) = GuestWindow::new() else {
        app.show_error(crate::UiError::Other(rbs_ui::text::show(
            &rbs_ui::text::Message::app_w_the_guest_window_cannot_be_opened(),
        )));
        return;
    };
    rbs_app::window_events::install(&w);
    look::apply(
        &w.global::<Theme>(),
        &w.global::<Tokens>(),
        ctx.look.borrow().as_ref(),
    );
    let c = ctx.clone();
    entry::on_close_requested(w.window(), move || {
        c.update(close);
        slint::CloseRequestResponse::HideWindow
    });
    install(&w, ctx);
    PENDING.with(|p| p.borrow_mut().clear());
    DONE.with(|d| d.borrow_mut().clear());
    // A share on the same network shows a number instead of codes (ADR-0203).
    let same_network = flow == Flow::Share && !guest_settings::load(&app.config).0.internet;
    let mut session = repair.map_or_else(|| Session::new(flow), Session::pairing);
    if same_network {
        session = session.lan();
    }
    // With a vertical canvas the user picks which canvas to share first.
    if flow == Flow::Share && app.studio.vertical.is_some() {
        session = session.choosing();
    }
    let mut page = GuestPage {
        window: w,
        session,
        secret: String::new(),
    };
    page.session.start();
    app.guest = Some(page);
    pump(app);
    let Some(page) = app.guest.as_ref() else {
        return;
    };
    let size = slint::LogicalSize::new(
        page.window.global::<Tokens>().get_size_guest_w(),
        page.window.get_wanted_height(),
    );
    let _ = window_place::show_centred(&page.window, &app.main, size, app.hidden);
    let _ = crate::exclude_window_from_capture(page.window.window(), app.bg.exclude_own_window);
    app.capture_applied.1 = usize::MAX;
    app.capture_retry = None;
    schedule(ctx);
    if flow == Flow::Share {
        // The status bar chip opens Settings › Guests (section 14).
        let c = ctx.clone();
        app.main
            .global::<Guests>()
            .on_open_guest_settings(move || entry::guard(|| c.open_settings(14, None)));
        watch_chip(ctx);
    }
}

/// Hides the window and ends a pairing that has not gone live.
fn close(app: &mut App) {
    if let Some(mut page) = app.guest.take() {
        // A running share outlives the window; one still pairing does not.
        if page.session.status().state != State::Live {
            page.session.stop();
        }
        let flow = page.session.flow();
        for call in page.session.take_calls() {
            send(app, &call, flow);
        }
        forget(&mut page.secret);
        let _ = page.window.hide();
    }
}

/// Removes a registered secret.
fn forget(secret: &mut String) {
    if !secret.is_empty() {
        rbs_crash::remove_secret(secret);
        secret.clear();
    }
}

/// Asks the studio again after [`POLL`], for as long as the window is open: with no
/// pairing, or one that ended, nothing is asked.
fn schedule(ctx: &Ctx) {
    let c = ctx.clone();
    entry::single_shot(POLL, move || {
        let again = c.clone();
        c.update(move |app| {
            if app.guest.is_none() {
                return;
            }
            pump(app);
            schedule(&again);
        });
    });
}

/// The invite a window text stands for: empty when the text is a share number.
fn invite_of(text: &str) -> String {
    if guest_view::as_number(text).is_some() {
        String::new()
    } else {
        text.to_string()
    }
}

/// The control-API command of a call.
fn command(call: &Call, settings: &GuestSettings, flow: Flow) -> Api {
    let share = |share| GuestShareRef { share };
    let source = |source| GuestSourceRef { source };
    if flow == Flow::Host {
        // The host side: a guest source. Removing it is `source.delete`, which also
        // closes its pairing.
        return match call {
            Call::AddGuest(text) => Api::Guest(GuestCommand::SourceAdd(GuestSourceAdd {
                invite: invite_of(text),
                number: guest_view::as_number(text),
                check_phrase: Some(settings.check_phrase),
                local_only: Some(settings.local_only),
                ..GuestSourceAdd::default()
            })),
            Call::Pair(id, invite) => Api::Guest(GuestCommand::SourcePair(GuestSourcePair {
                source: *id,
                invite: invite_of(invite),
                number: guest_view::as_number(invite),
            })),
            Call::Code(id) => Api::Guest(GuestCommand::SourceAnswer(source(*id))),
            Call::Confirm(id) => Api::Guest(GuestCommand::SourceConfirm(source(*id))),
            Call::Stop(id) => Api::SourceDelete(SourceRef { source: *id }),
            _ => Api::Guest(GuestCommand::Status),
        };
    }
    Api::Guest(match call {
        Call::Share(vertical) => GuestCommand::Share(GuestShare {
            canvas: vertical.then_some(rbs_api::types::OutputCanvas::Vertical),
            mode: Some(if settings.internet {
                rbs_api::request::GuestShareMode::Internet
            } else {
                rbs_api::request::GuestShareMode::SameNetwork
            }),
            lifetime_s: Some(settings.lifetime_s()),
            check_phrase: Some(settings.check_phrase),
            local_only: Some(settings.local_only),
            max_short_side: settings.max_short_side,
            ..GuestShare::default()
        }),
        Call::Code(id) => GuestCommand::ShareCode(share(*id)),
        Call::Answer(id, text) => GuestCommand::AcceptAnswer(GuestAcceptAnswer {
            share: *id,
            answer: text.clone(),
        }),
        Call::Confirm(id) => GuestCommand::Confirm(share(*id)),
        Call::Stop(id) => GuestCommand::Stop(share(*id)),
        Call::Status | Call::AddGuest(_) | Call::Pair(..) => GuestCommand::Status,
    })
}

/// Sends a call to the studio and remembers its ticket; a call the studio cannot take
/// is answered at once.
fn send(app: &App, call: &Call, flow: Flow) {
    if let Call::Answer(_, text) | Call::AddGuest(text) | Call::Pair(_, text) = call {
        rbs_crash::add_secret(text);
    }
    let settings = guest_settings::load(&app.config).0;
    // What this RBS said about headphones goes with every share: the studio forgets
    // it on restart, and the host refuses a return until it knows (ADR-0206 d8). Not
    // said means speakers (owner, 2026-12-09): echo cancellation is safe either way.
    if matches!(call, Call::Share(_)) && app.studio.host.is_some() {
        returns::send_headphones(app, settings.headphones.unwrap_or(false));
    }
    let ticket = if app.studio.host.is_some() {
        app.studio.ask_quietly(command(call, &settings, flow))
    } else {
        {
            let why = rbs_ui::text::show(&rbs_ui::text::Message::app_w_the_studio_is_not_running());
            DONE.with(|d| {
                d.borrow_mut().push((
                    call.clone(),
                    Err(ApiError::new(rbs_api::ErrorKind::Conflict, why)),
                ))
            });
            return;
        }
    };
    PENDING.with(|p| p.borrow_mut().push((ticket, call.clone())));
}

/// The studio's answer to a question, called with every answer the window gets
/// (`Update::ApiAnswer`): one of this window's is kept for the next pump and `None`
/// comes back; any other is returned.
pub(crate) fn answered(
    ticket: u64,
    result: Result<Response, ApiError>,
) -> Option<Result<Response, ApiError>> {
    if returns::answered(ticket, &result) {
        return None;
    }
    if SETTINGS_ASKED.get() == Some(ticket) {
        SETTINGS_ASKED.set(None);
        if let Ok(Response::GuestStatus(s)) = &result {
            let lines = s
                .data
                .shares
                .iter()
                .map(|r| Line {
                    share: r.share,
                    state: state(r.state),
                    on_air: r.host_on_air,
                    host_picture: r.host_picture,
                    text: t(&Msg::app_g_share_line(
                        r.share,
                        if r.canvas == rbs_api::types::OutputCanvas::Vertical {
                            t(&Msg::app_g_vertical_canvas())
                        } else {
                            String::new()
                        },
                        share_picture_text(r),
                    )),
                })
                .collect();
            SHARES.with(|l| *l.borrow_mut() = lines);
            let guests = s
                .data
                .sources
                .iter()
                .map(|r| GuestLine {
                    source: r.source,
                    state: source_state(r.state),
                    size: r.width.zip(r.height),
                    reason: r.reason.clone(),
                })
                .collect();
            GUESTS.with(|l| *l.borrow_mut() = guests);
            relay::seen(s.data.relay.clone());
        }
        return None;
    }
    if SOURCES_ASKED.get() == Some(ticket) {
        SOURCES_ASKED.set(None);
        if let Ok(Response::GuestStatus(s)) = &result {
            let lines: Vec<(u32, String, bool, bool)> = s
                .data
                .sources
                .iter()
                .map(|r| {
                    let (text, ok) = guest_view::source_line(
                        source_state(r.state),
                        r.width.zip(r.height),
                        r.reason.as_deref(),
                    );
                    let loose = matches!(source_state(r.state), State::Failed | State::Closed);
                    (r.source, text, ok, loose)
                })
                .collect();
            SOURCE_LINES.with(|l| {
                let mut l = l.borrow_mut();
                if *l != lines {
                    *l = lines;
                    SOURCES_CHANGED.set(true);
                }
            });
        }
        return None;
    }
    if CHIP_ASKED.get() == Some(ticket) {
        CHIP_ASKED.set(None);
        let words = match &result {
            Ok(Response::GuestStatus(s)) => chip_text(&s.data.shares),
            _ => String::new(),
        };
        HOST_PICTURE.set(matches!(
            &result,
            Ok(Response::GuestStatus(s)) if s.data.shares.iter().any(|r| r.host_picture)
        ));
        let air = match &result {
            Ok(Response::GuestStatus(s)) => host_air(&s.data.shares),
            _ => None,
        };
        let shares = match &result {
            Ok(Response::GuestStatus(s)) => s.data.shares.as_slice(),
            _ => &[],
        };
        SHARE_LIVE.set(shares.iter().any(|r| r.state == GuestState::Live));
        RUNNING.with(|l| {
            *l.borrow_mut() = shares
                .iter()
                .filter(|r| !matches!(state(r.state), State::Failed | State::Closed))
                .map(|r| r.share)
                .collect();
        });
        let line = host_line(shares);
        if HOST_LINE.with(|l| l.replace(line.clone())) != line {
            crate::projector::set_call_line(rbs_ui::projector::ProjectorCanvas::HostView, &line);
        }
        if HOST_AIR.replace(air) != air {
            crate::projector::retitle(
                rbs_ui::projector::ProjectorCanvas::HostView,
                &host_view_title(air),
            );
        }
        CHIP.with(|c| *c.borrow_mut() = words);
        return None;
    }
    if NAMES_ASKED.get() == Some(ticket) {
        NAMES_ASKED.set(None);
        if let Ok(Response::Sources(s)) = &result {
            let names = s.data.iter().map(|i| (i.id, i.name.clone())).collect();
            NAMES.with(|n| *n.borrow_mut() = names);
            returns::take_sources(&s.data);
        }
        return None;
    }
    let call = PENDING.with(|p| {
        let mut p = p.borrow_mut();
        let at = p.iter().position(|(t, _)| *t == ticket)?;
        Some(p.remove(at).1)
    });
    match call {
        Some(call) => {
            DONE.with(|d| d.borrow_mut().push((call, result)));
            None
        }
        None => Some(result),
    }
}

fn state(s: GuestState) -> State {
    match s {
        GuestState::Gathering => State::Gathering,
        GuestState::WaitingForAnswer => State::WaitingForAnswer,
        GuestState::Pairing => State::Pairing,
        GuestState::Connecting => State::Connecting,
        GuestState::CheckPhrase => State::CheckPhrase,
        GuestState::Live => State::Live,
        GuestState::Failed => State::Failed,
        GuestState::Closed | GuestState::Other => State::Closed,
    }
}

/// A guest source's state as the window's pages know it: waiting for the guest and
/// connecting both show the answer code, so both are `Connecting`.
fn source_state(s: GuestSourceState) -> State {
    match s {
        GuestSourceState::Gathering => State::Gathering,
        GuestSourceState::Discovering | GuestSourceState::Pairing => State::Pairing,
        GuestSourceState::WaitingForGuest | GuestSourceState::Connecting => State::Connecting,
        GuestSourceState::CheckPhrase => State::CheckPhrase,
        GuestSourceState::Live => State::Live,
        GuestSourceState::Failed => State::Failed,
        GuestSourceState::Unpaired | GuestSourceState::Closed | GuestSourceState::Other => {
            State::Closed
        }
    }
}

/// An answer as the session reads it: the `guest_*` reason of a refusal when there is
/// one, else its text.
fn reply(result: Result<Response, ApiError>, flow: Flow) -> Result<Reply, CallError> {
    match result {
        Err(e) => Err(CallError(
            e.data
                .as_ref()
                .and_then(|d| d.get("reason"))
                .and_then(|r| r.as_str())
                .map_or_else(|| rbs_app::host_text::api_error_text(&e), str::to_string),
        )),
        Ok(Response::GuestShareStarted(s)) => Ok(Reply::Started(s.share, state(s.state))),
        Ok(Response::GuestCode(c)) => Ok(Reply::Code(match c.share_number {
            Some(n) => guest_view::grouped(&n),
            None => c.code,
        })),
        Ok(Response::GuestShareState(s)) => Ok(Reply::State(state(s.state))),
        Ok(Response::GuestSourceAdded(a)) => Ok(Reply::Started(a.source, State::Gathering)),
        Ok(Response::GuestAnswer(a)) => Ok(Reply::Code(a.answer)),
        Ok(Response::GuestSourceConfirmed(c)) => Ok(Reply::State(source_state(c.state))),
        Ok(Response::GuestStatus(s)) if flow == Flow::Host => Ok(Reply::Guests(
            s.data
                .sources
                .into_iter()
                .map(|r| Row {
                    share: r.source,
                    state: source_state(r.state),
                    phrase: r.phrase.as_deref().map(words).unwrap_or_default(),
                    reason: r.reason,
                    expires_at: r.expires_at,
                })
                .collect(),
        )),
        Ok(Response::GuestStatus(s)) => Ok(Reply::Rows(
            s.data
                .shares
                .into_iter()
                .map(|r| Row {
                    share: r.share,
                    state: state(r.state),
                    phrase: r.phrase.as_deref().map(words).unwrap_or_default(),
                    reason: r.reason,
                    expires_at: r.expires_at,
                })
                .collect(),
        )),
        Ok(_) => Ok(Reply::Done),
    }
}

/// Takes the answers that came back, asks what the session wants asked, and shows
/// the result.
fn pump(app: &mut App) {
    let Some(mut page) = app.guest.take() else {
        return;
    };
    let was_live = page.session.status().state == State::Live;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    for (call, result) in DONE.with(|d| std::mem::take(&mut *d.borrow_mut())) {
        if let Call::Answer(_, text) | Call::AddGuest(text) | Call::Pair(_, text) = &call {
            rbs_crash::remove_secret(text);
        }
        page.session
            .answer(&call, reply(result, page.session.flow()), now);
    }
    page.session.tick();
    let flow = page.session.flow();
    for call in page.session.take_calls() {
        send(app, &call, flow);
    }
    page.push();
    // A pairing that just went live needs the window no longer, on either side: the
    // guest's Host view opens by itself and the share keeps running (ADR-0233
    // decision 2); the host's guest shows in the Guests panel (owner, 2026-12-11).
    let went_live = !was_live && page.session.status().state == State::Live;
    app.guest = Some(page);
    if went_live {
        close(app);
    }
}

impl GuestPage {
    /// Pushes what the session shows into the window.
    fn push(&mut self) {
        // The code is a secret while it is shown (ADR-0139 decision 14).
        if self.session.code() != self.secret {
            forget(&mut self.secret);
            self.secret = self.session.code().to_string();
            if !self.secret.is_empty() {
                rbs_crash::add_secret(&self.secret);
            }
        }
        let w = &self.window;
        let v = self.session.view();
        let words = &self.session.status().phrase;
        let strings = |s: &[String]| {
            ModelRc::new(VecModel::from(
                s.iter()
                    .map(|x| SharedString::from(x.as_str()))
                    .collect::<Vec<_>>(),
            ))
        };
        w.set_sharing(self.session.flow() == Flow::Share);
        w.set_page(v.page.index());
        w.set_heading(v.title.as_str().into());
        w.set_hint(v.hint.as_str().into());
        let marks: Vec<i32> = v.steps.iter().map(|m| m.index()).collect();
        w.set_steps(ModelRc::new(VecModel::from(marks)));
        w.set_badge(v.badge.as_str().into());
        w.set_tone(v.tone);
        w.set_expires(v.expires.as_str().into());
        w.set_failure(v.failure.as_str().into());
        w.set_code(self.session.code().into());
        w.set_code_ready(v.code_ready && !self.session.code().is_empty());
        w.set_paste_enabled(v.paste_enabled);
        let split = words.len().min(3);
        w.set_words_top(strings(&words[..split]));
        w.set_words_bottom(strings(&words[split..]));
        w.set_problem(self.session.problem().into());
    }
}

fn install(w: &GuestWindow, ctx: &Ctx) {
    macro_rules! on {
        ($name:ident, |$page:ident $(, $arg:ident : $ty:ty)*| $body:block) => {{
            let ctx = ctx.clone();
            w.$name(move |$($arg: $ty),*| {
                ctx.update(move |app: &mut App| {
                    if let Some($page) = app.guest.as_mut() $body
                    pump(app);
                })
            });
        }};
    }
    on!(on_submit, |page, text: SharedString| {
        page.session.submit(text.as_str());
        page.window.set_pasted(SharedString::new());
    });
    on!(on_choose, |page, vertical: bool| {
        page.session.choose(vertical);
    });
    on!(on_confirm, |page| {
        page.session.confirm();
    });
    on!(on_mismatch, |page| {
        page.session.stop();
    });
    on!(on_stop, |page| {
        page.session.stop();
    });
    on!(on_again, |page| {
        page.session.again();
    });
    {
        let c = ctx.clone();
        w.on_dismiss(move || {
            entry::guard(|| c.update(close));
        });
    }
}

// ---- Settings › Guests --------------------------------------------------------

/// The Settings page's callbacks (the page is `ui/guests.slint`).
pub(crate) fn install_settings(w: &SettingsWindow, ctx: &Ctx) {
    relay::install(w, ctx);
    macro_rules! on {
        ($name:ident, |$app:ident| $body:block) => {{
            let ctx = ctx.clone();
            w.$name(move || {
                entry::guard(|| {
                    ctx.update(move |$app: &mut App| $body);
                });
            });
        }};
    }
    macro_rules! on_source {
        ($name:ident, |$app:ident, $id:ident| $body:block) => {{
            let ctx = ctx.clone();
            w.$name(move |id: i32| {
                entry::guard(|| {
                    ctx.update(move |$app: &mut App| {
                        let $id = u32::try_from(id).unwrap_or(0);
                        $body
                    });
                });
            });
        }};
    }
    on!(on_guest_shown, |app| {
        let (settings, note) = guest_settings::load(&app.config);
        if let Some(note) = note {
            app.show_error(crate::UiError::Other(note));
        }
        if let Some(w) = &app.settings {
            w.set_guest_check_phrase(settings.check_phrase);
            w.set_guest_lifetime(settings.lifetime_index() as i32);
            w.set_guest_internet(settings.internet);
            w.set_guest_headphones(if settings.headphones.unwrap_or(false) {
                0
            } else {
                1
            });
            let labels: Vec<SharedString> = guest_settings::lifetime_labels()
                .into_iter()
                .map(Into::into)
                .collect();
            w.set_guest_lifetimes(ModelRc::new(VecModel::from(labels)));
            w.set_guest_send_at_most(settings.send_at_most_index() as i32);
            let labels: Vec<SharedString> = guest_settings::send_at_most_labels()
                .into_iter()
                .map(Into::into)
                .collect();
            w.set_guest_send_at_mosts(ModelRc::new(VecModel::from(labels)));
        }
        relay::show(app);
        push_shares(app);
    });
    on!(on_guest_settings_changed, |app| {
        let Some(w) = &app.settings else { return };
        let settings = GuestSettings {
            check_phrase: w.get_guest_check_phrase(),
            lifetime_min: usize::try_from(w.get_guest_lifetime())
                .ok()
                .and_then(|i| guest_settings::LIFETIMES.get(i))
                .copied()
                .unwrap_or(GuestSettings::default().lifetime_min),
            internet: w.get_guest_internet(),
            headphones: guest_settings::load(&app.config).0.headphones,
            max_short_side: usize::try_from(w.get_guest_send_at_most())
                .ok()
                .and_then(GuestSettings::max_short_side_at),
            ..GuestSettings::default()
        };
        if let Err(e) = guest_settings::save(&app.config, &settings) {
            app.show_error(crate::UiError::Other(format!("guest.toml: {e}")));
        }
    });
    on!(on_guest_refresh, |app| {
        push_shares(app);
        returns::refresh(
            app,
            GUESTS.with(|g| g.borrow().iter().any(|l| l.state == State::Live)),
        );
        if app.studio.host.is_some() && SETTINGS_ASKED.get().is_none() {
            let ticket = app.studio.ask_quietly(Api::Guest(GuestCommand::Status));
            SETTINGS_ASKED.set(Some(ticket));
        }
        // The guests' names: a guest source is an ordinary source with a name of its own.
        if app.studio.host.is_some()
            && NAMES_ASKED.get().is_none()
            && !GUESTS.with(|g| g.borrow().is_empty())
        {
            let ticket = app.studio.ask_quietly(Api::SourceList);
            NAMES_ASKED.set(Some(ticket));
        }
    });
    on!(on_guest_feed_changed, |app| {
        returns::feed_changed(app);
    });
    {
        let ctx = ctx.clone();
        w.on_guest_return_changed(move |id, on, what| {
            entry::guard(|| {
                let id = u32::try_from(id).unwrap_or(0);
                ctx.update(move |app: &mut App| returns::return_changed(app, id, on, what));
            });
        });
    }
    {
        let ctx = ctx.clone();
        w.on_guest_return_source_changed(move |id, source, on| {
            entry::guard(|| {
                let id = u32::try_from(id).unwrap_or(0);
                let source = u32::try_from(source).unwrap_or(0);
                ctx.update(move |app: &mut App| {
                    returns::return_source_changed(app, id, source, on);
                });
            });
        });
    }
    {
        let ctx = ctx.clone();
        w.on_guest_return_picture_changed(move |id, on| {
            entry::guard(|| {
                let id = u32::try_from(id).unwrap_or(0);
                ctx.update(move |app: &mut App| returns::return_picture_changed(app, id, on));
            });
        });
    }
    on!(on_guest_add_empty, |app| {
        // A guest with nothing paired: it sits in the scene on air and is paired later.
        if app.studio.host.is_some() {
            app.studio.call(Api::Guest(GuestCommand::SourceAdd(
                rbs_api::request::GuestSourceAdd::default(),
            )));
        }
    });
    on_source!(on_guest_remove, |app, id| {
        if app.studio.host.is_some() {
            app.studio
                .ask_quietly(Api::SourceDelete(SourceRef { source: id }));
        }
        GUESTS.with(|g| g.borrow_mut().retain(|l| l.source != id));
        push_shares(app);
    });
    {
        let c = ctx.clone();
        w.on_guest_pair_again(move |id| {
            entry::guard(|| {
                let ctx = c.clone();
                let id = u32::try_from(id).unwrap_or(0);
                c.update(move |app| open_pair(&ctx, app, id));
            });
        });
    }
    {
        let c = ctx.clone();
        w.on_guest_open_share(move || {
            entry::guard(|| {
                let ctx = c.clone();
                c.update(move |app| open(&ctx, app, true));
            });
        });
    }
    {
        let c = ctx.clone();
        w.on_guest_open_add(move || {
            entry::guard(|| {
                let ctx = c.clone();
                c.update(move |app| open(&ctx, app, false));
            });
        });
    }
    on!(on_guest_open_host_view, |app| {
        app.open_projector(rbs_ui::projector::ProjectorCanvas::HostView);
    });
    on!(on_guest_stop_share, |app| {
        stop_shares(app);
    });
}

/// A share of this RBS is live (the Host view's self-view runs then).
pub(crate) fn share_live() -> bool {
    SHARE_LIVE.get()
}

/// Stops every running share: Stop sharing in Settings, and Leave in the Host view.
pub(crate) fn stop_shares(app: &App) {
    let mut ids: Vec<u32> = SHARES.with(|l| {
        l.borrow()
            .iter()
            .filter(|l| !matches!(l.state, State::Failed | State::Closed))
            .map(|l| l.share)
            .collect()
    });
    ids.extend(RUNNING.with(|l| std::mem::take(&mut *l.borrow_mut())));
    ids.sort_unstable();
    ids.dedup();
    for id in ids {
        send(app, &Call::Stop(id), Flow::Share);
    }
    // Gone at once; the next status answer says what is left.
    SHARES.with(|l| l.borrow_mut().clear());
    SHARE_LIVE.set(false);
    push_shares(app);
}

/// The Guests card's rows: one per guest source, in the order of the last status.
fn guest_rows() -> ModelRc<crate::ui::GuestRowData> {
    let rows: Vec<crate::ui::GuestRowData> = GUESTS.with(|g| {
        NAMES.with(|n| {
            let names = n.borrow();
            g.borrow()
                .iter()
                .map(|l| {
                    let name = names
                        .iter()
                        .find(|(id, _)| *id == l.source)
                        .map_or_else(|| t(&Msg::app_g_guest_n(l.source)), |(_, n)| n.clone());
                    let (state, tone, can_pair) = match l.state {
                        State::Live => (
                            rbs_ui::text::show(&rbs_ui::text::Message::app_w_live()),
                            1,
                            false,
                        ),
                        State::Failed => (
                            rbs_ui::text::show(&rbs_ui::text::Message::app_w_not_connected()),
                            2,
                            true,
                        ),
                        State::Closed => (
                            rbs_ui::text::show(&rbs_ui::text::Message::app_w_not_connected()),
                            0,
                            true,
                        ),
                        State::CheckPhrase => (
                            rbs_ui::text::show(&rbs_ui::text::Message::app_w_compare_the_phrase()),
                            3,
                            false,
                        ),
                        State::Gathering => (
                            rbs_ui::text::show(&rbs_ui::text::Message::app_w_preparing()),
                            0,
                            false,
                        ),
                        State::WaitingForAnswer | State::Connecting | State::Pairing => (
                            rbs_ui::text::show(&rbs_ui::text::Message::app_w_connecting()),
                            3,
                            false,
                        ),
                    };
                    let detail = match (&l.reason, l.size, l.state) {
                        (Some(r), _, State::Failed | State::Closed) => {
                            guest_view::reason_text(r).to_string()
                        }
                        (_, Some((w, h)), State::Live) => format!("{w}×{h}"),
                        _ => String::new(),
                    };
                    let live = l.state == State::Live;
                    let r = live.then(|| returns::row(l.source));
                    let return_sources: Vec<crate::ui::GuestReturnSourceData> = r
                        .as_ref()
                        .map(|r| {
                            r.sources
                                .iter()
                                .map(|(id, name, on)| crate::ui::GuestReturnSourceData {
                                    source: i32::try_from(*id).unwrap_or(0),
                                    name: name.as_str().into(),
                                    on: *on,
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    crate::ui::GuestRowData {
                        can_return: live,
                        return_on: r.as_ref().is_some_and(|r| r.on),
                        return_what: r.as_ref().map_or(0, |r| r.what),
                        return_help: r.as_ref().map(|r| r.help.as_str()).unwrap_or("").into(),
                        return_picture: r.as_ref().is_some_and(|r| r.picture),
                        return_sources: ModelRc::new(VecModel::from(return_sources)),
                        source: i32::try_from(l.source).unwrap_or(0),
                        name: name.into(),
                        detail: detail.into(),
                        state: state.into(),
                        tone,
                        can_pair,
                    }
                })
                .collect()
        })
    });
    ModelRc::new(VecModel::from(rows))
}

/// The live guests' rows, for Send my sound.
fn return_rows() -> ModelRc<crate::ui::GuestRowData> {
    let all = guest_rows();
    let live: Vec<crate::ui::GuestRowData> =
        slint::Model::iter(&all).filter(|r| r.can_return).collect();
    ModelRc::new(VecModel::from(live))
}

/// The share card's line for what the host does with the program; empty while it
/// neither records nor streams, or has not said.
fn host_air_text(on_air: Option<rbs_api::request::GuestHostOnAir>) -> String {
    use rbs_api::request::GuestHostOnAir as A;
    match on_air {
        Some(A::Recording) => {
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_the_host_is_recording())
        }
        Some(A::Live) => rbs_ui::text::show(&rbs_ui::text::Message::app_w_the_host_is_live()),
        Some(A::None) | None => String::new(),
    }
}

/// The Host view's title now, from the last status the window got.
pub(crate) fn host_view_title_now() -> String {
    host_view_title(HOST_AIR.get())
}

/// The Host view strip's sending line now (ADR-0244 decision 9).
pub(crate) fn host_line_now() -> String {
    HOST_LINE.with(|l| l.borrow().clone())
}

/// Shows the running share, if any, on the Settings page.
fn push_shares(app: &App) {
    let Some(w) = &app.settings else { return };
    // Adding a guest needs the studio (it adds a source and opens a connection).
    let running = app.studio.host.is_some();
    w.set_guests(guest_rows());
    w.set_guest_return_guests(return_rows());
    returns::push(w);
    w.set_guest_can_add(running);
    w.set_guest_add_text(if running {
        "".into()
    } else {
        rbs_ui::text::show(&rbs_ui::text::Message::app_w_the_studio_is_not_running()).into()
    });
    SHARES.with(|l| {
        let l = l.borrow();
        let active = l
            .iter()
            .find(|l| !matches!(l.state, State::Failed | State::Closed));
        w.set_guest_sharing(active.is_some());
        if let Some(line) = active {
            let v = guest_view::view(
                Flow::Share,
                &Status {
                    state: line.state,
                    phrase: Vec::new(),
                    reason: None,
                    expires_in_s: None,
                },
            );
            w.set_guest_share_text(line.text.as_str().into());
            w.set_guest_host_air(host_air_text(line.on_air).into());
            w.set_guest_host_picture(line.host_picture);
            w.set_guest_share_state(v.badge.as_str().into());
            w.set_guest_share_tone(match v.tone {
                1 => 1,
                2 => 2,
                _ => 0,
            });
        }
    });
}
