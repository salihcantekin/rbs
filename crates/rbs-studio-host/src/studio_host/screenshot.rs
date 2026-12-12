//! `screenshot.take`: one picture of the main canvas's Program, as a PNG in the
//! recording folder (protocol 1.120).
//!
//! Nothing exists until a screenshot is asked for (P13). Asking adds a one-frame grab
//! behind the Program compositor ([`rbs_record::Studio::add_program_grab`]); the one
//! GPU readback happens when its frame is ready, the grab is removed again, and a
//! worker thread encodes and writes the file so the control thread never waits on the
//! PNG encoder. At most one screenshot is in flight at a time. The answer to the call
//! carries the file's path; the app's notice (and the log) tell when it is written or
//! why it was not.

use rbs_ui::text::Message;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use rbs_api::request::ScreenshotTaken;
use rbs_api::{ApiError, ErrorKind};
use rbs_core::time::Timestamp;
use rbs_record::{GrabSlot, PictureId};

use super::{Host, Msg, Update};

/// How long a grab may wait for the Program's first picture before the screenshot is
/// given up.
const GRAB_WAIT: Duration = Duration::from_secs(5);

/// How often the control thread looks again while a grab waits. The grab node also
/// wakes it when the frame is there.
const GRAB_POLL: Duration = Duration::from_millis(100);

/// The screenshot in flight.
struct Pending {
    picture: PictureId,
    slot: Arc<GrabSlot>,
    path: PathBuf,
    until: Timestamp,
}

/// The host's screenshot state: empty while none is taken.
#[derive(Default)]
pub(super) struct ScreenshotHost {
    pending: Option<Pending>,
    /// A picture left in the studio that could not be removed yet (the collection was
    /// not ready); removed on a later round.
    leftover: Option<PictureId>,
    /// The studio restarted under a pending screenshot: its grab is gone.
    restarted: bool,
}

/// The file name of a screenshot taken at `stamp` (`2026-11-28 20-21-39`), the `n`th
/// of that second: `RBS <stamp>.png`, then `RBS <stamp> (2).png`, ...
fn file_name(stamp: &str, n: u32) -> String {
    if n <= 1 {
        format!("RBS {stamp}.png")
    } else {
        format!("RBS {stamp} ({n}).png")
    }
}

impl Host {
    /// Asks for a screenshot of the Program picture: picks the file, adds the grab and
    /// answers with the path. `conflict` when one is already being taken or the
    /// picture does not run.
    pub(super) fn take_screenshot(&mut self) -> Result<ScreenshotTaken, ApiError> {
        if self.screenshot.pending.is_some() {
            return Err(ApiError::new(
                ErrorKind::Conflict,
                "a screenshot is already being taken",
            ));
        }
        let folder = self.recording.profile.folder.clone();
        std::fs::create_dir_all(&folder).map_err(|e| {
            ApiError::new(
                ErrorKind::Conflict,
                format!("Cannot make the folder {}: {e}", folder.display()),
            )
        })?;
        let stamp = chrono::Local::now()
            .naive_local()
            .format("%Y-%m-%d %H-%M-%S")
            .to_string();
        let mut n = 1;
        let mut path = folder.join(file_name(&stamp, n));
        while path.exists() {
            n += 1;
            path = folder.join(file_name(&stamp, n));
        }
        let col = self.auxiliary_run_collection().map_err(|e| {
            ApiError::new(
                ErrorKind::Conflict,
                format!("The picture is not ready for a screenshot: {e}"),
            )
        })?;
        let running = col.as_ref().unwrap_or(&self.collection);
        let added = self
            .studio
            .add_program_grab(running, &self.adapters.sources);
        self.waiting = self.studio.waiting();
        let (picture, slot) = added.map_err(|e| {
            ApiError::new(
                ErrorKind::Conflict,
                format!("The picture does not run, no screenshot: {e}"),
            )
        })?;
        self.screenshot.restarted = false;
        self.screenshot.pending = Some(Pending {
            picture,
            slot,
            path: path.clone(),
            until: self.clock.now() + GRAB_WAIT,
        });
        Ok(ScreenshotTaken {
            path: path.display().to_string(),
        })
    }

    /// After a studio restart: the grab belonged to the old studio and is gone.
    pub(super) fn restart_screenshot(&mut self) {
        if self.screenshot.pending.take().is_some() {
            self.screenshot.restarted = true;
        }
        self.screenshot.leftover = None;
    }

    /// Removes a finished grab from the studio; keeps it for a later round when the
    /// collection is not ready.
    fn remove_screenshot_grab(&mut self, picture: PictureId) {
        let Ok(col) = self.auxiliary_run_collection() else {
            self.screenshot.leftover = Some(picture);
            return;
        };
        let running = col.as_ref().unwrap_or(&self.collection);
        let _ = self
            .studio
            .remove_picture(running, &self.adapters.sources, picture);
        self.waiting = self.studio.waiting();
    }

    /// One look at the screenshot in flight: sends its frame to a writer, or gives up.
    /// Returns when to look again; `None` while there is nothing to do (no timer,
    /// ADR-0013).
    pub(super) fn drive_screenshot(&mut self, notify: &dyn Fn(Update)) -> Option<Duration> {
        if self.screenshot.restarted {
            self.screenshot.restarted = false;
            self.screenshot_failed(
                &Message::screenshot_studio_restarted_screenshot().english(),
                notify,
            );
        }
        if let Some(picture) = self.screenshot.leftover.take() {
            self.remove_screenshot_grab(picture);
        }
        let pending = self.screenshot.pending.as_ref()?;
        let (picture, until) = (pending.picture, pending.until);
        if let Some(frame) = pending.slot.take() {
            let done = self.screenshot.pending.take()?;
            self.remove_screenshot_grab(picture);
            self.write_screenshot(frame, done.path, notify);
        } else {
            let gone = pending.slot.failed()
                || self.studio.picture_failure(picture).is_some()
                || !self.studio.pictures().contains(&picture);
            if !gone && self.clock.now() < until {
                return Some(GRAB_POLL);
            }
            self.screenshot.pending = None;
            self.remove_screenshot_grab(picture);
            self.screenshot_failed(
                &Message::screenshot_picture_read_screenshot().english(),
                notify,
            );
        }
        self.screenshot.leftover.map(|_| GRAB_POLL)
    }

    /// Starts the worker that encodes `frame` into `path`; the answer comes back as a
    /// message to the host.
    fn write_screenshot(
        &mut self,
        frame: rbs_core::media::VideoFrame,
        path: PathBuf,
        notify: &dyn Fn(Update),
    ) {
        let inbox = std::sync::Weak::clone(&self.inbox);
        let spawned = std::thread::Builder::new()
            .name("rbs-screenshot".into())
            .spawn(move || {
                let answer = rbs_record::write_png_file(&frame, &path)
                    .map(|()| path)
                    .map_err(|e| format!("The screenshot could not be written: {e}"));
                if let Some(tx) = inbox.upgrade() {
                    let _ = tx.send(Msg::ScreenshotWritten(answer));
                }
            });
        if let Err(e) = spawned {
            self.screenshot_failed(
                &format!("The screenshot writer could not start: {e}"),
                notify,
            );
        }
    }

    /// A writer thread finished.
    pub(super) fn screenshot_written(
        &mut self,
        result: Result<PathBuf, String>,
        notify: &dyn Fn(Update),
    ) {
        match &result {
            Ok(_) => rbs_core::info!(rbs_core::log::Area::Record, "screenshot saved"),
            Err(why) => rbs_core::warn!(rbs_core::log::Area::Record, "screenshot failed: {why}"),
        }
        notify(Update::ScreenshotSaved(result));
    }

    fn screenshot_failed(&mut self, why: &str, notify: &dyn Fn(Update)) {
        self.screenshot_written(Err(why.to_owned()), notify);
    }
}

#[cfg(test)]
mod tests {
    use super::file_name;

    #[test]
    fn the_file_name_has_the_time_and_a_number_from_the_second_one() {
        assert_eq!(
            file_name("2026-11-28 20-21-39", 1),
            "RBS 2026-11-28 20-21-39.png"
        );
        assert_eq!(
            file_name("2026-11-28 20-21-39", 2),
            "RBS 2026-11-28 20-21-39 (2).png"
        );
    }
}
