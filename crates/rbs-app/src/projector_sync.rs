//! Projector windows and the studio's pictures for them (ADR-0125 decisions 2 and 3),
//! the guest's Host view included (ADR-0206 decision 9): split from `main.rs`.

use std::cell::Cell;

use rbs_core::log::Area;
use slint::ComponentHandle;

use crate::ui::{ProjectorWindow, Theme, Tokens};
use crate::{App, Ctx, UiError, entry, install_context_menus, look, projector, studio_host};

thread_local! {
    /// The Host view's self-view tile is on (ADR-0233 decision 2): off by default
    /// (owner, 2026-12-11), kept for the app's run.
    static SELF_VIEW: Cell<bool> = const { Cell::new(false) };
    /// The studio was asked for the self-view picture.
    static TILE_ASKED: Cell<bool> = const { Cell::new(false) };
}

impl Ctx {
    /// Opens and closes projector windows to match the workspace and the canvases, and
    /// tells the host which pictures to make (ADR-0125 decisions 2 and 3).
    pub(crate) fn sync_projectors(&self, app: &mut App) {
        use rbs_api::types::OutputCanvas;
        use rbs_ui::projector::ProjectorCanvas;
        let wanted = app.wanted_projectors();
        let look = self.look.borrow();
        let make = |canvas: ProjectorCanvas, pw: &ProjectorWindow| {
            look::apply(&pw.global::<Theme>(), &pw.global::<Tokens>(), look.as_ref());
            install_context_menus(pw, self, None);
            if canvas == ProjectorCanvas::HostView {
                pw.set_window_title(crate::guest_page::host_view_title_now().into());
                pw.set_call_line(crate::guest_page::host_line_now().into());
                self.wire_call_strip(pw);
            }
        };
        projector::sync(&wanted, &make, app.main.window());
        drop(look);
        // The host makes a picture for every open window; told once it exists.
        if app.studio.host.is_none() {
            return;
        }
        let open = projector::open_canvases();
        let host_canvas = |c: ProjectorCanvas| match c {
            ProjectorCanvas::Main | ProjectorCanvas::HostView => OutputCanvas::Main,
            ProjectorCanvas::Vertical => OutputCanvas::Vertical,
        };
        // The Host view is the guest's window on the host's return picture: the
        // studio is asked through `guest.host_feed.set` (ADR-0206 decision 9).
        let host_view = |app: &App, open: bool| {
            app.studio.ask_quietly(rbs_api::Command::Guest(
                rbs_api::request::GuestCommand::HostFeedSet(rbs_api::request::GuestHostFeedSet {
                    window: Some(open),
                    ..Default::default()
                }),
            ));
        };
        for &c in app.host_projectors.iter().filter(|c| !open.contains(c)) {
            if c == ProjectorCanvas::HostView {
                host_view(app, false);
                continue;
            }
            app.studio
                .send(studio_host::Command::CloseProjector(projector::host_id(c)));
        }
        for &c in open.iter().filter(|c| !app.host_projectors.contains(c)) {
            rbs_core::debug!(Area::Ui, "projector: asking the host for {c:?}");
            if c == ProjectorCanvas::HostView {
                host_view(app, true);
                continue;
            }
            app.studio.send(studio_host::Command::OpenProjector {
                id: projector::host_id(c),
                canvas: host_canvas(c),
            });
        }
        // The self-view tile's picture: the guest's own program, while the Host view
        // is open, its tile is on and a share is live (zero cost otherwise, P13).
        let tile = open.contains(&ProjectorCanvas::HostView)
            && SELF_VIEW.get()
            && crate::guest_page::share_live();
        if TILE_ASKED.replace(tile) != tile {
            rbs_core::debug!(Area::Ui, "projector: self-view picture {tile}");
            app.studio.send(if tile {
                studio_host::Command::OpenProjector {
                    id: projector::SELF_VIEW_ID,
                    canvas: OutputCanvas::Main,
                }
            } else {
                studio_host::Command::CloseProjector(projector::SELF_VIEW_ID)
            });
        }
        app.host_projectors = open;
    }

    /// The Host view's control strip: self-view on or off, and Leave (asks first in
    /// the strip, then stops the share and closes the window).
    fn wire_call_strip(&self, pw: &ProjectorWindow) {
        pw.set_self_view(SELF_VIEW.get());
        let weak = pw.as_weak();
        let c = self.clone();
        pw.on_self_view_toggled(move || {
            entry::guard(|| {
                let on = !SELF_VIEW.get();
                SELF_VIEW.set(on);
                if let Some(w) = weak.upgrade() {
                    w.set_self_view(on);
                }
                projector::replace_host_view();
                // The update syncs the projectors, which asks for or drops the picture.
                c.update(|_| {});
            });
        });
        let c = self.clone();
        pw.on_leave(move || {
            entry::guard(|| {
                c.update(|app| {
                    crate::guest_page::stop_shares(app);
                    app.close_projector(rbs_ui::projector::ProjectorCanvas::HostView);
                });
            });
        });
    }
}

impl App {
    /// Esc or the OS closed a projector window: closes it, and for the Host view, which
    /// opened by itself, says where it comes back from.
    pub(crate) fn projector_closed(&mut self, canvas: rbs_ui::projector::ProjectorCanvas) {
        self.close_projector(canvas);
        if canvas == rbs_ui::projector::ProjectorCanvas::HostView {
            self.show_error(UiError::Notice(
                rbs_ui::text::show(
                    &rbs_ui::text::Message::app_w_host_view_closed_open_it_again_in(),
                )
                .into(),
            ));
        }
    }
}
