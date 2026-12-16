//! Remembered pictures for the Scenes grid (ADR-0251 decision 6): one picture of the
//! program each time a scene is shown, and again once a burst of edits settles, sent
//! raw to the window, which shrinks and keeps it (the host keeps nothing).
//!
//! Nothing happens while no Grid view is open (the window's `grid` on
//! [`Command::SetPictures`](super::Command::SetPictures)), and a grab is never the only
//! reader of the program picture: while the pictures rest (ADR-0223) no grab is added,
//! and a pending one is dropped, so a hidden window never wakes a compositor or a
//! source for a thumbnail. The grab is the screenshot's (`add_program_grab`): added
//! only once the transition and the glide of the program change (ADR-0100) have ended,
//! and once every capture source of the scene has delivered a frame (that wait bounded
//! by [`SHOW_GRAB_WAIT`] on the host's injected clock); removed when its frame is
//! taken, and dropped when the program moves to another scene before it was.
//!
//! In studio mode the scene followed is the preview scene, grabbed from its own
//! picture (`add_preview_grab`): every scene passes through Preview before it goes on
//! air, and a held program (ADR-0063) no longer blocks the pictures. A scene that
//! reaches the program there is grabbed once more from the program, so its tile is
//! the picture on air (owner, 2026-12-16).

use std::sync::Arc;
use std::time::Duration;

use rbs_core::time::Timestamp;
use rbs_record::{GrabSlot, PictureId};
use rbs_scene::model::{ItemContent, SceneId, SourceId};

use super::{Host, Update};

/// How long a shown scene's grab waits for its capture sources' first frames before it
/// takes what is there.
pub const SHOW_GRAB_WAIT: Duration = Duration::from_secs(3);

/// How long after the last edit of the shown scene its picture is taken again, so a box
/// drag gives one grab (re-armed by each edit, as `PICTURE_REST_AFTER` is).
pub const EDIT_GRAB_SETTLE: Duration = Duration::from_millis(600);

/// How often the control thread looks again while a grab waits; the grab node also
/// wakes it when its frame is there.
const GRAB_POLL: Duration = Duration::from_millis(100);

/// The grab in flight.
struct Pending {
    scene: SceneId,
    /// Grabbed from the preview scene's picture (studio mode), else the program's.
    preview: bool,
    picture: PictureId,
    slot: Arc<GrabSlot>,
    until: Timestamp,
}

/// A scene whose picture is wanted: from `from` on, given up at `until`; `shown` for
/// the first picture after it was shown (an edit then does not move it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Want {
    scene: SceneId,
    from: Timestamp,
    until: Timestamp,
    shown: bool,
}

/// The host's side of the remembered pictures: empty while no Grid view is open.
#[derive(Default)]
pub(super) struct SceneGrabs {
    /// A Grid view is open in a window that shows it.
    grid: bool,
    /// The program scene and the collection generation the last round saw; `None`
    /// after the Grid opened, so the scene on air gets its picture at once.
    seen: Option<(SceneId, u64)>,
    want: Option<Want>,
    /// The program scene the last round saw, and in studio mode the program picture
    /// wanted for a scene that just reached it.
    on_air: Option<SceneId>,
    aired: Option<Want>,
    pending: Option<Pending>,
    /// A grab left in the studio that could not be removed yet; removed on a later round.
    leftover: Option<PictureId>,
}

impl Host {
    /// The window's Grid view opened or closed (ADR-0251 decision 6). Never counts
    /// toward the main or vertical pictures.
    pub(super) fn set_scene_grid(&mut self, open: bool) {
        if open == self.scene_grabs.grid {
            return;
        }
        self.scene_grabs.grid = open;
        self.scene_grabs.seen = None;
        self.scene_grabs.want = None;
        self.scene_grabs.on_air = None;
        self.scene_grabs.aired = None;
        if !open {
            self.drop_scene_grab();
        }
    }

    /// After a studio restart: the grab belonged to the old studio and is gone; the
    /// window drops its pictures (they may be of another canvas size).
    pub(super) fn restart_scene_grabs(&mut self) {
        self.scene_grabs.pending = None;
        self.scene_grabs.leftover = None;
        self.scene_grabs.want = None;
        self.scene_grabs.seen = None;
        self.scene_grabs.on_air = None;
        self.scene_grabs.aired = None;
    }

    /// One look at the remembered pictures: notices a shown or edited scene, adds the
    /// grab when the scene is ready, and sends a taken frame to the window. Returns when
    /// to look again; `None` while there is nothing to do (no timer, ADR-0013).
    pub(super) fn drive_scene_grabs(
        &mut self,
        now: Timestamp,
        notify: &dyn Fn(Update),
    ) -> Option<Duration> {
        if let Some(picture) = self.scene_grabs.leftover.take() {
            self.remove_scene_grab(picture);
        }
        // Never the only reader: no Grid or a resting picture takes nothing.
        if !self.scene_grabs.grid || !self.studio.picture_awake() {
            self.drop_scene_grab();
            self.scene_grabs.want = None;
            self.scene_grabs.seen = None;
            self.scene_grabs.on_air = None;
            self.scene_grabs.aired = None;
            return self.scene_grabs.leftover.map(|_| GRAB_POLL);
        }
        // The scene shown: the preview scene in studio mode, else the program.
        let canvas = self.collection.canvas(self.canvas)?;
        let studio = canvas.preview.is_some();
        let on_air = canvas.program?;
        let shown = canvas.preview.unwrap_or(on_air);
        // In studio mode a scene that reaches the program is grabbed there once more.
        let last_air = self.scene_grabs.on_air.replace(on_air);
        self.scene_grabs.aired = match self.scene_grabs.aired {
            _ if !studio => None,
            _ if last_air.is_some_and(|s| s != on_air) => Some(Want {
                scene: on_air,
                from: now,
                until: now + SHOW_GRAB_WAIT,
                shown: true,
            }),
            aired => aired.filter(|a| a.scene == on_air),
        };
        let generation = self.collection.generation();
        self.scene_grabs.want = next_want(
            self.scene_grabs.seen,
            self.scene_grabs.want,
            (shown, generation),
            now,
        );
        self.scene_grabs.seen = Some((shown, generation));
        // A grab still in flight for a scene that left its picture would bring that
        // other scene's picture (or the glide between them) under the old name.
        if self
            .scene_grabs
            .pending
            .as_ref()
            .is_some_and(|p| p.scene != if p.preview { shown } else { on_air })
        {
            self.drop_scene_grab();
        }
        if let Some(left) = self.take_scene_grab(notify) {
            return Some(left);
        }
        // The program's picture of a scene that just went on air comes first.
        let (want, preview) = match self.scene_grabs.aired {
            Some(a) => (a, false),
            None => {
                let want = self.scene_grabs.want?;
                if want.scene != shown {
                    self.scene_grabs.want = None;
                    return None;
                }
                (want, studio)
            }
        };
        if now < want.from {
            return Some(want.from.saturating_since(now));
        }
        // Never a picture of the way there: a transition or a glide still running
        // draws both scenes, or the boxes on their way (ADR-0100).
        if !settled(
            self.studio.transition_running(self.canvas),
            self.studio.glide_end(),
            now,
        ) {
            return Some(GRAB_POLL);
        }
        let delivered = self
            .studio
            .sources_delivered(&self.scene_sources(want.scene));
        if !delivered && now < want.until {
            return Some(GRAB_POLL);
        }
        if self.scene_grabs.aired.is_some() {
            self.scene_grabs.aired = None;
        } else {
            self.scene_grabs.want = None;
        }
        self.add_scene_grab(want.scene, preview, now);
        self.scene_grabs.pending.as_ref().map(|_| GRAB_POLL)
    }

    /// The pending grab's frame to the window when it is there; gives up a failed or
    /// late one. `Some` while it still waits.
    fn take_scene_grab(&mut self, notify: &dyn Fn(Update)) -> Option<Duration> {
        let pending = self.scene_grabs.pending.as_ref()?;
        let (scene, picture, until) = (pending.scene, pending.picture, pending.until);
        if let Some(frame) = pending.slot.take() {
            self.scene_grabs.pending = None;
            self.remove_scene_grab(picture);
            notify(Update::ScenePicture {
                scene,
                frame: Arc::new(frame),
            });
            return None;
        }
        let gone = pending.slot.failed()
            || self.studio.picture_failure(picture).is_some()
            || !self.studio.pictures().contains(&picture);
        if !gone && self.clock.now() < until {
            return Some(GRAB_POLL);
        }
        self.scene_grabs.pending = None;
        self.remove_scene_grab(picture);
        rbs_core::debug!(rbs_core::log::Area::Studio, "a scene picture was not taken");
        None
    }

    fn add_scene_grab(&mut self, scene: SceneId, preview: bool, now: Timestamp) {
        let Ok(col) = self.auxiliary_run_collection() else {
            return;
        };
        let running = col.as_ref().unwrap_or(&self.collection);
        let added = if preview {
            self.studio
                .add_preview_grab(running, &self.adapters.sources)
        } else {
            self.studio
                .add_program_grab(running, &self.adapters.sources)
        };
        self.waiting = self.studio.waiting();
        match added {
            Ok((picture, slot)) => {
                self.scene_grabs.pending = Some(Pending {
                    scene,
                    preview,
                    picture,
                    slot,
                    until: now + SHOW_GRAB_WAIT,
                });
            }
            Err(e) => {
                rbs_core::debug!(rbs_core::log::Area::Studio, "no scene picture: {e}");
            }
        }
    }

    /// Drops the grab in flight (the Grid closed or the pictures rest).
    fn drop_scene_grab(&mut self) {
        if let Some(p) = self.scene_grabs.pending.take() {
            self.remove_scene_grab(p.picture);
        }
    }

    /// Removes a grab from the studio; keeps it for a later round when the collection is
    /// not ready.
    fn remove_scene_grab(&mut self, picture: PictureId) {
        let Ok(col) = self.auxiliary_run_collection() else {
            self.scene_grabs.leftover = Some(picture);
            return;
        };
        let running = col.as_ref().unwrap_or(&self.collection);
        let _ = self
            .studio
            .remove_picture(running, &self.adapters.sources, picture);
        self.waiting = self.studio.waiting();
    }

    /// The sources a scene places, for the first-frame wait.
    fn scene_sources(&self, scene: SceneId) -> Vec<SourceId> {
        self.collection
            .scene(scene)
            .map(|s| {
                s.items
                    .iter()
                    .filter(|i| i.visible)
                    .filter_map(|i| match i.content {
                        ItemContent::Source(id) => Some(id),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// Whether the program shows only its own scene at its final layout: no transition
/// runs and the glide of the latest program change (`glide_end`) is over at `now`.
fn settled(transition_running: bool, glide_end: Option<Timestamp>, now: Timestamp) -> bool {
    !transition_running && glide_end.is_none_or(|end| now >= end)
}

/// What is wanted after a round that sees `now_seen` (program scene, generation): a
/// newly shown scene at once, an edit of the shown one [`EDIT_GRAB_SETTLE`] after the
/// last edit (re-armed by each), else what was wanted.
fn next_want(
    seen: Option<(SceneId, u64)>,
    want: Option<Want>,
    now_seen: (SceneId, u64),
    now: Timestamp,
) -> Option<Want> {
    let (scene, generation) = now_seen;
    let shown = Want {
        scene,
        from: now,
        until: now + SHOW_GRAB_WAIT,
        shown: true,
    };
    match seen {
        None => Some(shown),
        Some((s, _)) if s != scene => Some(shown),
        // An edit while the shown scene still waits for its first picture keeps that
        // wait; otherwise the settle starts again.
        Some((_, g)) if g != generation => match want {
            Some(w) if w.shown && w.scene == scene => Some(w),
            _ => {
                let from = now + EDIT_GRAB_SETTLE;
                Some(Want {
                    scene,
                    from,
                    until: from + SHOW_GRAB_WAIT,
                    shown: false,
                })
            }
        },
        Some(_) => want,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ms: u64) -> Timestamp {
        Timestamp::from_nanos(ms * 1_000_000)
    }

    fn scene(n: u32) -> SceneId {
        SceneId::from_raw(n)
    }

    #[test]
    fn no_picture_is_taken_while_a_transition_or_glide_runs() {
        // The bug Salih saw: the camera mid-slide between two scenes' boxes.
        assert!(!settled(false, Some(at(1400)), at(1100)));
        assert!(!settled(true, None, at(1100)));
        assert!(!settled(true, Some(at(1000)), at(1100)));
        // Once the glide is over (or none ran) the picture is the scene's own.
        assert!(settled(false, Some(at(1400)), at(1400)));
        assert!(settled(false, Some(at(1000)), at(1100)));
        assert!(settled(false, None, at(1100)));
    }

    #[test]
    fn a_newly_shown_scene_is_wanted_at_once() {
        let w = next_want(Some((scene(1), 5)), None, (scene(2), 6), at(1000)).unwrap();
        assert_eq!(w.scene, scene(2));
        assert_eq!(w.from, at(1000));
        assert_eq!(w.until, at(1000) + SHOW_GRAB_WAIT);
        // The first round after the Grid opened: the scene on air.
        let first = next_want(None, None, (scene(1), 5), at(10)).unwrap();
        assert_eq!(first.from, at(10));
    }

    #[test]
    fn edits_rearm_one_grab_after_the_last_edit() {
        let w1 = next_want(Some((scene(1), 5)), None, (scene(1), 6), at(1000)).unwrap();
        assert_eq!(w1.from, at(1000) + EDIT_GRAB_SETTLE);
        // A second edit 100 ms later moves the grab, so a drag gives one.
        let w2 = next_want(Some((scene(1), 6)), Some(w1), (scene(1), 7), at(1100)).unwrap();
        assert_eq!(w2.from, at(1100) + EDIT_GRAB_SETTLE);
        // No edit: what was wanted stays.
        let w3 = next_want(Some((scene(1), 7)), Some(w2), (scene(1), 7), at(1200));
        assert_eq!(w3, Some(w2));
        // Nothing wanted and nothing changed: nothing.
        assert_eq!(
            next_want(Some((scene(1), 7)), None, (scene(1), 7), at(1300)),
            None
        );
    }

    #[test]
    fn an_edit_during_the_first_wait_keeps_the_show_grab() {
        let shown = next_want(Some((scene(1), 5)), None, (scene(2), 6), at(1000)).unwrap();
        let after = next_want(Some((scene(2), 6)), Some(shown), (scene(2), 7), at(1050)).unwrap();
        assert_eq!(after, shown);
    }
}
