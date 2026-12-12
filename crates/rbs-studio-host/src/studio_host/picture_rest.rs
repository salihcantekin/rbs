//! The UI pictures rest while no window shows them (ADR-0223): the window says
//! whether the main window shows its program or preview-scene picture
//! ([`Command::SetPictures`]), and the host lets the studio's pictures rest
//! [`PICTURE_REST_AFTER`] after it stopped, on its injected clock, and wakes them at
//! once when it shows again. The main picture's endpoint goes to the window whenever
//! it changes ([`Update::Preview`]), as a rest drops it and a wake makes a new one.

use std::time::Duration;

use rbs_core::time::Timestamp;
use rbs_gpu::share::PreviewEndpoint;

use super::{Host, Update};

/// How long the pictures stay awake after the window stopped showing them: longer
/// than an Alt-Tab over RBS or a quick minimise, so cameras do not close and open for
/// them (ADR-0223 decision 9, the same reason as `AUDIO_REST_AFTER`).
pub const PICTURE_REST_AFTER: Duration = Duration::from_secs(2);

/// The host's side of the pictures' rest.
#[derive(Debug)]
pub(super) struct PictureRest {
    /// The window shows the main window's pictures (ADR-0223 decision 8).
    wanted: bool,
    /// When the pictures rest, while the grace runs.
    rest_at: Option<Timestamp>,
    /// The main picture's endpoint the window was last told, and whether it failed.
    sent: (Option<PreviewEndpoint>, bool),
}

impl Default for PictureRest {
    /// Awake until the window says otherwise (ADR-0223 decision 10).
    fn default() -> Self {
        Self {
            wanted: true,
            rest_at: None,
            sent: (None, false),
        }
    }
}

impl Host {
    /// The window shows the main window's pictures, or no longer does: a wake at once,
    /// a rest after the grace (ADR-0223 decisions 8 and 9).
    pub(super) fn set_main_pictures(&mut self, wanted: bool) {
        self.pictures.wanted = wanted;
        if wanted {
            self.pictures.rest_at = None;
            if !self.studio.picture_awake() {
                let failed = self.studio.set_picture_awake(true);
                rbs_core::debug!(rbs_core::log::Area::Studio, "the pictures woke");
                log_picture_failures("woke", &failed);
                self.waiting = self.studio.waiting();
            }
        } else if self.studio.picture_awake() && self.pictures.rest_at.is_none() {
            self.pictures.rest_at = Some(self.clock.now() + PICTURE_REST_AFTER);
        }
    }

    /// Lets the pictures rest once their grace ended; the time left otherwise.
    pub(super) fn drive_picture_rest(&mut self, now: Timestamp) -> Option<Duration> {
        let at = self.pictures.rest_at?;
        if now < at {
            return Some(at.saturating_since(now));
        }
        self.pictures.rest_at = None;
        let failed = self.studio.set_picture_awake(false);
        rbs_core::debug!(rbs_core::log::Area::Studio, "the pictures rest");
        log_picture_failures("rested", &failed);
        self.waiting = self.studio.waiting();
        None
    }

    /// After a restart: a pending grace moves to the new engine clock (ADR-0223
    /// decision 10); the window learns the new endpoint from [`Update::Canvas`].
    pub(super) fn restart_picture_rest(&mut self, old_now: Timestamp) {
        let now = self.clock.now();
        self.pictures.rest_at = self
            .pictures
            .rest_at
            .map(|at| now + at.saturating_since(old_now));
        self.preview_told();
    }

    /// Whether the pictures are awake for a studio about to start.
    pub(super) fn pictures_awake(&self) -> bool {
        self.pictures.wanted || self.pictures.rest_at.is_some()
    }

    /// The endpoint the window was told in [`Update::Started`] or [`Update::Canvas`].
    pub(super) fn preview_told(&mut self) {
        self.pictures.sent = self.main_picture();
    }

    fn main_picture(&self) -> (Option<PreviewEndpoint>, bool) {
        (
            self.studio.preview(),
            self.studio.main_picture_failure().is_some(),
        )
    }

    /// Tells the window the main picture's endpoint when it changed: `None` on a rest,
    /// a new one on a wake, a failure when it stopped (ADR-0223 decisions 4 and 5).
    pub(super) fn publish_preview(&mut self, notify: &dyn Fn(Update)) {
        let now = self.main_picture();
        if now != self.pictures.sent {
            self.pictures.sent = now.clone();
            let (endpoint, failed) = now;
            notify(Update::Preview { endpoint, failed });
        }
    }
}

fn log_picture_failures(what: &str, failed: &[rbs_record::StartFailure]) {
    if !failed.is_empty() {
        rbs_core::warn!(
            rbs_core::log::Area::Studio,
            "the pictures {what} with {} failures",
            failed.len()
        );
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)] // Tests fail by panicking.

    use std::sync::Arc;

    use rbs_core::time::{Clock, TestClock};

    use super::super::publish_cost;
    use super::*;

    #[test]
    fn the_pictures_rest_after_the_grace_and_a_quick_return_cancels_it() {
        let clock = Arc::new(TestClock::new());
        let Some(mut host) = publish_cost::host_with_clock(2, Arc::clone(&clock)) else {
            return;
        };
        assert!(host.studio.picture_awake(), "awake from the start");

        // Hidden, then shown again within the grace: never rests.
        host.set_main_pictures(false);
        assert_eq!(
            host.drive_picture_rest(clock.now()),
            Some(PICTURE_REST_AFTER)
        );
        clock.advance(PICTURE_REST_AFTER / 2);
        host.set_main_pictures(true);
        clock.advance(PICTURE_REST_AFTER);
        assert_eq!(host.drive_picture_rest(clock.now()), None);
        assert!(host.studio.picture_awake(), "a quick return keeps it awake");

        // Hidden for the whole grace: rests.
        host.set_main_pictures(false);
        clock.advance(PICTURE_REST_AFTER / 2);
        assert!(host.drive_picture_rest(clock.now()).is_some());
        assert!(host.studio.picture_awake(), "still within the grace");
        clock.advance(PICTURE_REST_AFTER);
        assert_eq!(host.drive_picture_rest(clock.now()), None);
        assert!(!host.studio.picture_awake(), "rests after the grace");

        // A restart keeps the rest; showing wakes it at once.
        host.restart().unwrap();
        assert!(!host.studio.picture_awake(), "kept across a restart");
        host.set_main_pictures(true);
        assert!(host.studio.picture_awake());
    }

    #[test]
    fn a_restart_during_the_grace_keeps_the_deadline() {
        let clock = Arc::new(TestClock::new());
        let Some(mut host) = publish_cost::host_with_clock(2, Arc::clone(&clock)) else {
            return;
        };
        host.set_main_pictures(false);
        clock.advance(PICTURE_REST_AFTER / 2);
        host.restart().unwrap();
        assert!(host.studio.picture_awake(), "awake during the grace");
        let left = host.drive_picture_rest(host.clock.now()).unwrap();
        assert!(left <= PICTURE_REST_AFTER / 2, "{left:?}");
        clock.advance(left);
        assert_eq!(host.drive_picture_rest(host.clock.now()), None);
        assert!(!host.studio.picture_awake());
    }
}
