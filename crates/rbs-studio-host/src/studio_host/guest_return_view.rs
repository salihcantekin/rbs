//! The guest's Host view (ADR-0206 decision 9): the host's return picture in a
//! projector-style window. While the window is wanted (`guest.host_feed.set`
//! `window: true`) and a share's return plays, a guest picture node (the guest source's
//! own, in no scene) decodes the return's picture frames from the playback thread's
//! [`PictureTee`](super::guest_return_tee::PictureTee) on the GPU, and the studio shows
//! it as a picture of a free node ([`rbs_record::Studio::add_node_picture`]). The UI
//! hears of it as projector [`HOST_VIEW_PROJECTOR`] (`Update::Projector`): Open with
//! its picture, Suspended while no return picture plays, Closed when it failed.
//! Nothing of it exists while the window is closed (P13).

use super::*;
use rbs_ui::text::Message;

/// The Host view's size until the host's picture size is known: the return picture's
/// default (ADR-0233 decision 1).
const FIRST_SIZE: (u32, u32) = (960, 540);
/// The longest side a Host view picture gets (ADR-0206 decision 7 maximum).
const LONGEST: u32 = 1920;

/// The projector id the UI knows the Host view by (after the main canvas's 0 and the
/// vertical canvas's 1).
pub const HOST_VIEW_PROJECTOR: u32 = 2;

/// A running Host view.
struct Run {
    /// The share whose return it shows.
    share: u32,
    control: Arc<rbs_sources::guest::GuestControl>,
    stats: Arc<rbs_sources::guest::GuestSourceStats>,
    picture: PictureId,
    size: (u32, u32),
}

/// The Host view's state on the guest.
#[derive(Default)]
pub(super) struct HostView {
    /// The window is open (`guest.host_feed.set` `window`).
    pub(super) wanted: bool,
    run: Option<Run>,
    /// Shares whose view did not start: not tried again while they play.
    failed: Option<u32>,
    sent: Option<(Option<PreviewEndpoint>, ProjectorState)>,
    /// The size the host's picture last had: a view started again for a new size
    /// starts at it. A new node knows no size yet, so without it the view started at
    /// [`FIRST_SIZE`], saw the real size, and started again every second.
    known: Option<(u32, u32)>,
}

/// The size a new view starts at: its node's picture size once known, else the size
/// the host's picture last had, else [`FIRST_SIZE`].
fn start_size(decoded: Option<(u32, u32)>, known: Option<(u32, u32)>) -> (u32, u32) {
    decoded
        .or(known)
        .map_or(FIRST_SIZE, |(w, h)| view_size(w, h))
}

/// The size of the Host view picture for a decoded picture of `w`×`h`: the same
/// aspect, the longest side at most [`LONGEST`], even sides.
pub(super) fn view_size(w: u32, h: u32) -> (u32, u32) {
    if w == 0 || h == 0 {
        return FIRST_SIZE;
    }
    let long = w.max(h);
    let (w, h) = if long > LONGEST {
        (
            (u64::from(w) * u64::from(LONGEST) / u64::from(long)) as u32,
            (u64::from(h) * u64::from(LONGEST) / u64::from(long)) as u32,
        )
    } else {
        (w, h)
    };
    ((w & !1).max(2), (h & !1).max(2))
}

impl Host {
    /// Keeps the Host view in step with the window and the playing returns, and tells
    /// the UI when its picture or state changed. Does nothing while the window was
    /// never opened (P13).
    pub(super) fn sync_host_view(&mut self, notify: &dyn Fn(Update)) {
        let view = &self.guests.feed.view;
        if !view.wanted && view.run.is_none() && view.sent.is_none() {
            return;
        }
        // A share whose return plays and carries a picture; the view stops when the
        // host turns its picture off, and starts again when it comes back.
        let playing = if view.wanted {
            self.guests
                .feed
                .playing_pictures()
                .filter(|(share, _)| self.host_sends_picture(*share))
        } else {
            None
        };
        let run_share = view.run.as_ref().map(|r| r.share);
        if run_share.is_some() && run_share != playing.as_ref().map(|p| p.0) {
            self.stop_host_view();
        }
        if self.guests.feed.view.failed.is_some()
            && self.guests.feed.view.failed != playing.as_ref().map(|p| p.0)
        {
            self.guests.feed.view.failed = None;
        }
        // The host's picture turned out another size: the view follows it.
        if let Some(run) = &self.guests.feed.view.run
            && let Some((w, h)) = run.stats.picture_size()
        {
            self.guests.feed.view.known = Some((w, h));
            if view_size(w, h) != run.size {
                self.stop_host_view();
            }
        }
        let mut failure = None;
        if self.guests.feed.view.run.is_none()
            && let Some((share, tee)) = playing
            && self.guests.feed.view.failed != Some(share)
            && let Err(why) = self.start_host_view(share, &tee)
        {
            self.guests.feed.view.failed = Some(share);
            failure = Some(why);
        }
        let view = &self.guests.feed.view;
        if !view.wanted {
            // Closed by the UI: it needs no answer.
            self.guests.feed.view.sent = None;
            return;
        }
        let now = match (&view.run, failure) {
            (_, Some(why)) => (None, ProjectorState::Closed(why)),
            (Some(run), None) => (self.studio.picture(run.picture), ProjectorState::Open),
            (None, None) => (None, ProjectorState::Suspended),
        };
        if view.sent.as_ref() != Some(&now) {
            notify(Update::Projector {
                id: HOST_VIEW_PROJECTOR,
                picture: now.0.clone(),
                state: now.1.clone(),
            });
            let closed = matches!(now.1, ProjectorState::Closed(_));
            if closed {
                self.guests.feed.view.wanted = false;
            }
            self.guests.feed.view.sent = (!closed).then_some(now);
        }
    }

    /// Starts the view of `share`'s return: the picture first (its node learns where
    /// decoded pictures live when it is prepared), then the decoding worker.
    fn start_host_view(
        &mut self,
        share: u32,
        tee: &Arc<super::guest_return_tee::PictureTee>,
    ) -> Result<(), Message> {
        let guest = self
            .adapters
            .sources
            .guest_picture(Arc::clone(&self.clock))
            .map_err(|e| Message::projector_not_started(crate::error_text::source_error(&e)))?;
        let control = Arc::clone(&guest.control);
        let stats = Arc::clone(&guest.stats);
        let size = start_size(stats.picture_size(), self.guests.feed.view.known);
        let desc = PreviewDesc {
            width: size.0,
            height: size.1,
            surfaces: preview_surfaces(FrameRate::FPS_30),
        };
        let run = self
            .auxiliary_run_collection()
            .map_err(|e| Message::projector_not_started(crate::error_text::record_error(&e)))?;
        let running = run.as_ref().unwrap_or(&self.collection);
        let added = self.studio.add_node_picture(
            running,
            &self.adapters.sources,
            Box::new(guest.node),
            desc,
        );
        self.waiting = self.studio.waiting();
        let (picture, _) = added
            .map_err(|e| Message::projector_not_started(crate::error_text::record_error(&e)))?;
        control.set_shown(true);
        if let Err(e) = control.connect(Box::new(tee.reader())) {
            self.remove_host_view_picture(picture);
            return Err(Message::projector_stopped(e.to_string()));
        }
        self.guests.feed.view.run = Some(Run {
            share,
            control,
            stats,
            picture,
            size,
        });
        Ok(())
    }

    /// Stops the running view: its worker, then its picture.
    pub(super) fn stop_host_view(&mut self) {
        let Some(run) = self.guests.feed.view.run.take() else {
            return;
        };
        run.control.stop();
        self.remove_host_view_picture(run.picture);
    }

    fn remove_host_view_picture(&mut self, picture: PictureId) {
        let Ok(run) = self.auxiliary_run_collection() else {
            return;
        };
        let running = run.as_ref().unwrap_or(&self.collection);
        let _ = self
            .studio
            .remove_picture(running, &self.adapters.sources, picture);
        self.waiting = self.studio.waiting();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_view_keeps_the_hosts_aspect_and_stays_within_1080p() {
        assert_eq!(view_size(1280, 720), (1280, 720));
        assert_eq!(view_size(720, 1280), (720, 1280));
        assert_eq!(view_size(3840, 2160), (1920, 1080));
        assert_eq!(view_size(1081, 607), (1080, 606));
        assert_eq!(view_size(0, 0), FIRST_SIZE);
    }

    #[test]
    fn a_view_started_again_for_a_new_size_starts_at_that_size() {
        // A new node knows no size yet: the size seen before wins over the default, so
        // the view does not start again and again (device test 2026-12-09).
        assert_eq!(start_size(None, None), FIRST_SIZE);
        assert_eq!(start_size(None, Some((1280, 720))), (1280, 720));
        assert_eq!(start_size(Some((960, 540)), Some((1280, 720))), (960, 540));
        assert_eq!(start_size(None, Some((3840, 2160))), (1920, 1080));
    }
}
