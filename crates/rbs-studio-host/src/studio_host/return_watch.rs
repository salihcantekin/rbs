//! A capture source comes back by itself when its target returns: an application
//! that starts again (ADR-0212 decision 9) or a camera plugged in again (ADR-0264
//! decision 5).
//!
//! The host holds a [`rbs_capture::ReturnWatch`] only for a source the studio runs
//! (scheduled, P13) whose type's port is `SourcePort::Capture(kind)`, whose adapter
//! declares `kind` in `capture.target.return_event`, and that waits for its target:
//! failed with the `TargetGone` fault (an application source also with no typed
//! cause) and not retrying, so a device that is present but fails to open stays
//! inside the ADR-0024 back-off. No closed list of types: a plugin adapter gets this
//! by declaring the kind (rule 19).
//!
//! The watch is kept while the source and its adapter and target stay, also while it
//! reopens, and dropped on another typed fault, when the source stops being scheduled
//! or is deleted, or once it delivered a frame after the reload. The adapter's wake
//! only posts [`Msg::TargetReturned`]; this thread then runs the same Reload as the
//! Sources list for the source and its audio companions (ADR-0096), only while the
//! source still fails. Its companions are reloaded once more when it delivers its
//! first frame (a camera's microphone may come after its picture, and audio has no
//! watch). After a wake-driven reload no new watch is taken for the same source,
//! adapter, target and node until it delivered a frame or the user acted on it, so a
//! device that comes back but still fails gives one reload per return, never a loop.
//!
//! Watches are synced when the Sources rows or the studio's source health change
//! (`publish_rows`), so a source only on air in studio mode is covered too.
//! The control loop looks for a reopening source's first frame
//! (`drive_target_returns`) only while one reopens (P13).

use super::*;

use rbs_capture::TargetKind;
use rbs_sources::type_registry::SourcePort;

/// How often the control loop looks for the first frame of a source that reopens
/// while a watch or a return waits for it; only while one does (P13).
pub(super) const RETURN_FRAME_POLL: Duration = Duration::from_millis(100);

/// How many looks a reopened source gets to deliver its first frame (10 s). After that
/// the loop stops looking for it: a source that opens but delivers nothing (a device
/// with no picture) must not keep the control loop awake for as long as it runs (P13).
const RETURN_FRAME_LOOKS: u32 = 100;

/// The return watches held now, and the wake-driven returns still waiting for a
/// frame, by source.
#[derive(Default)]
pub(super) struct ReturnWatches {
    held: HashMap<SourceId, Held>,
    returned: HashMap<SourceId, Returned>,
    /// Looks spent on each source that reopened and has no frame yet.
    looks: HashMap<SourceId, u32>,
}

struct Held {
    adapter: String,
    target: String,
    /// Frames of the source's capture node when the watch was taken: more means it
    /// delivered since.
    frames: u64,
    _watch: rbs_capture::ReturnWatch,
}

/// A wake-driven reload (the re-registration guard and the companions' second reload).
struct Returned {
    adapter: String,
    target: String,
    node: rbs_graph::description::NodeId,
    /// Frames of the source's capture node at the wake.
    frames: u64,
}

impl ReturnWatches {
    /// Counts one look for each source in `waiting` (reopened, no frame yet) and
    /// forgets the count of every other source. A source out of looks loses its watch
    /// and its return entry. Returns the poll interval while any source is still
    /// worth looking at.
    fn count_looks(&mut self, waiting: &[SourceId]) -> Option<Duration> {
        self.looks.retain(|id, _| waiting.contains(id));
        let mut again = false;
        for id in waiting {
            let looks = self.looks.entry(*id).or_insert(0);
            *looks += 1;
            if *looks > RETURN_FRAME_LOOKS {
                self.looks.remove(id);
                self.held.remove(id);
                self.returned.remove(id);
            } else {
                again = true;
            }
        }
        again.then_some(RETURN_FRAME_POLL)
    }

    /// The user acted on `source` (Reload): a return may take a watch again.
    pub(super) fn forget_return(&mut self, source: SourceId) {
        self.returned.remove(&source);
    }
}

/// Whether a failed or running source waits for its target to come back ("Take",
/// ADR-0264 decision 5): failed, not retrying, and gone; an application source also
/// with no typed cause, as ADR-0212 had it.
fn takes(kind: TargetKind, failed: bool, fault: Option<SourceFault>, retrying: bool) -> bool {
    failed
        && !retrying
        && match fault {
            Some(SourceFault::TargetGone) => true,
            None => kind == TargetKind::Application,
            Some(_) => false,
        }
}

/// Whether a held watch of a source still scheduled on the same adapter and target
/// stays ("Keep" and "Drop", ADR-0264 decision 5): not after another typed fault and
/// not once it delivered a frame since the watch was taken.
fn keeps(fault: Option<SourceFault>, delivered: bool) -> bool {
    !delivered && matches!(fault, None | Some(SourceFault::TargetGone))
}

/// A source to take a watch for: source, its type, adapter and target, and its frames.
type Wanted = (SourceId, NodeTypeId, String, String, u64);

impl Host {
    /// The target kind whose return the adapter of `source` tells: its type's capture
    /// kind, when `adapter` declares it in `capture.target.return_event`.
    fn return_kind(&self, source: SourceId, adapter: &str) -> Option<TargetKind> {
        let s = self.collection.source(source)?;
        let SourcePort::Capture(kind) = rbs_sources::type_registry::source_type(&s.type_id)?.port
        else {
            return None;
        };
        self.adapters
            .sources
            .capture_option(
                &rbs_core::registry::AdapterId::new(adapter),
                &rbs_capture::caps::RETURN_EVENT,
                kind,
            )
            .then_some(kind)
    }

    /// Frames the capture node of `source` put out; 0 when it has none.
    fn frames_of(&self, source: SourceId) -> u64 {
        self.studio.source_frames(source).unwrap_or(0)
    }

    /// Takes, keeps and drops the watches by the rule above. Runs when the Sources
    /// rows or the source health change, and after a reopened source's first frame.
    pub(super) fn sync_return_watches(&mut self) {
        let returns = &self.pickers.returns;
        // Nothing held and nothing fails: nothing to do, and nothing allocated (P13).
        if returns.held.is_empty()
            && returns.returned.is_empty()
            && self.studio.source_health().all(|h| h.failed.is_none())
        {
            return;
        }
        let states = self.studio.sources();
        // A return is forgotten when its source left, or its node, adapter or target
        // changed (a settings change, retarget, off and on: the user acted).
        let forgotten: Vec<SourceId> = returns
            .returned
            .iter()
            .filter(|(id, r)| {
                !states.iter().any(|st| {
                    st.source == **id
                        && st.node == r.node
                        && st.adapter.as_str() == r.adapter
                        && st.target == r.target
                })
            })
            .map(|(id, _)| *id)
            .collect();
        let dropped: Vec<SourceId> = returns
            .held
            .iter()
            .filter(|(id, held)| {
                !states.iter().any(|st| {
                    st.source == **id
                        && st.adapter.as_str() == held.adapter
                        && st.target == held.target
                        && keeps(st.fault, self.frames_of(**id) > held.frames)
                })
            })
            .map(|(id, _)| *id)
            .collect();
        let wanted: Vec<Wanted> = states
            .iter()
            .filter(|st| !returns.held.contains_key(&st.source) || dropped.contains(&st.source))
            // The re-registration guard: not again after a wake until a frame came.
            .filter(|st| {
                !returns.returned.get(&st.source).is_some_and(|r| {
                    r.node == st.node
                        && r.adapter == st.adapter.as_str()
                        && r.target == st.target
                        && self.frames_of(st.source) <= r.frames
                })
            })
            .filter(|st| {
                self.return_kind(st.source, st.adapter.as_str())
                    .is_some_and(|k| takes(k, st.failed.is_some(), st.fault, st.retrying))
            })
            .filter_map(|st| {
                let type_id = self.collection.source(st.source)?.type_id.clone();
                Some((
                    st.source,
                    type_id,
                    st.adapter.as_str().to_owned(),
                    st.target.clone(),
                    self.frames_of(st.source),
                ))
            })
            .collect();
        let returns = &mut self.pickers.returns;
        for id in forgotten {
            returns.returned.remove(&id);
        }
        for id in dropped {
            returns.held.remove(&id);
        }
        for (id, type_id, adapter, target, frames) in wanted {
            self.take_watch(id, &type_id, adapter, target, frames);
        }
    }

    /// Registers the watch of `id` with the adapter of its own type.
    fn take_watch(
        &mut self,
        id: SourceId,
        type_id: &NodeTypeId,
        adapter: String,
        target: String,
        frames: u64,
    ) {
        let Some(factory) = self.adapters.sources.capture_factory(
            type_id,
            &rbs_core::registry::AdapterId::new(adapter.clone()),
        ) else {
            return;
        };
        let inbox = Weak::clone(&self.inbox);
        let wake: rbs_capture::ReturnWake = Arc::new(move || {
            if let Some(tx) = inbox.upgrade() {
                let _ = tx.send(Msg::TargetReturned(id));
            }
        });
        // An adapter that refuses leaves the source to manual Reload.
        if let Ok(watch) = factory.watch_return(&rbs_capture::TargetId::new(target.clone()), wake) {
            self.pickers.returns.held.insert(
                id,
                Held {
                    adapter,
                    target,
                    frames,
                    _watch: watch,
                },
            );
        }
    }

    /// The target of source `id` is back: reloads the source and its audio companions
    /// while it still fails and its watch is held. A late or duplicate wake does
    /// nothing.
    pub(super) fn target_returned(&mut self, id: SourceId, notify: &dyn Fn(Update)) {
        if !self.pickers.returns.held.contains_key(&id) {
            return;
        }
        let Some(st) = self
            .studio
            .sources()
            .into_iter()
            .find(|st| st.source == id && st.failed.is_some())
        else {
            return;
        };
        let frames = self.frames_of(id);
        rbs_core::info!(
            rbs_core::log::Area::Capture,
            "a missing capture target returned ({}): reloading its source",
            st.adapter.as_str()
        );
        let _ = self.reload_source(id);
        self.reload_companions(id);
        // After the reload: the user's Reload forgets a return.
        self.pickers.returns.returned.insert(
            id,
            Returned {
                adapter: st.adapter.as_str().to_owned(),
                target: st.target,
                node: st.node,
                frames,
            },
        );
        self.apply(notify);
    }

    /// Reloads the audio companions of `picture` (ADR-0096); whether one restarts.
    fn reload_companions(&mut self, picture: SourceId) -> bool {
        let companions: Vec<SourceId> = self
            .collection
            .sources()
            .filter(|s| s.companion_of() == Some(picture))
            .map(|s| s.id)
            .collect();
        let mut restarted = false;
        for companion in companions {
            restarted |= matches!(
                self.reload_source(companion),
                Ok(Reload::Restarted(true) | Reload::Retargeted)
            );
        }
        restarted
    }

    /// Looks for the first frame of a watched or returned source that reopens: then
    /// its watch goes, and after a wake its companions are reloaded once more. Runs
    /// each control round only while a watch or a return exists (P13); asks to look
    /// again while one reopens.
    pub(super) fn drive_target_returns(&mut self, notify: &dyn Fn(Update)) -> Option<Duration> {
        let returns = &self.pickers.returns;
        if returns.held.is_empty() && returns.returned.is_empty() {
            return None;
        }
        let mut waiting: Vec<SourceId> = Vec::new();
        let mut arrived: Vec<SourceId> = Vec::new();
        for health in self.studio.source_health() {
            let id = health.source;
            let since = match (returns.returned.get(&id), returns.held.get(&id)) {
                (Some(r), _) => r.frames,
                (None, Some(h)) => h.frames,
                (None, None) => continue,
            };
            if health.failed.is_some() {
                continue;
            }
            if self.studio.source_frames(id).is_some_and(|f| f > since) {
                arrived.push(id);
            } else {
                waiting.push(id);
            }
        }
        let wait = self.pickers.returns.count_looks(&waiting);
        if arrived.is_empty() {
            return wait;
        }
        let mut restarted = false;
        for id in arrived {
            // Once per return: the entry goes with this frame.
            if self.pickers.returns.returned.remove(&id).is_some() {
                restarted |= self.reload_companions(id);
            }
        }
        self.sync_return_watches();
        if restarted {
            self.apply(notify);
        }
        wait
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_source_that_never_delivers_is_not_looked_for_forever() {
        let id = SourceId::from_raw(7);
        let mut watches = ReturnWatches::default();
        for _ in 0..RETURN_FRAME_LOOKS {
            assert_eq!(watches.count_looks(&[id]), Some(RETURN_FRAME_POLL));
        }
        assert_eq!(watches.count_looks(&[id]), None, "out of looks");
        assert!(watches.looks.is_empty());
        // A source that delivered is no longer waiting: its count goes.
        assert_eq!(watches.count_looks(&[id]), Some(RETURN_FRAME_POLL));
        assert_eq!(watches.count_looks(&[]), None);
        assert!(watches.looks.is_empty());
    }

    #[test]
    fn a_gone_target_is_watched_once_the_back_off_gave_up() {
        let gone = Some(SourceFault::TargetGone);
        assert!(takes(TargetKind::Camera, true, gone, false));
        assert!(
            !takes(TargetKind::Camera, true, gone, true),
            "retrying: the back-off opens it again"
        );
        assert!(!takes(TargetKind::Camera, false, None, false), "it runs");
        assert!(!takes(TargetKind::Camera, true, None, false));
        assert!(!takes(
            TargetKind::Camera,
            true,
            Some(SourceFault::Busy),
            false
        ));
        // An application keeps its case of no typed cause (ADR-0212).
        assert!(takes(TargetKind::Application, true, None, false));
        assert!(!takes(TargetKind::Application, true, None, true));
    }

    #[test]
    fn a_watch_stays_while_it_reopens_and_goes_with_a_frame_or_another_fault() {
        assert!(keeps(Some(SourceFault::TargetGone), false));
        assert!(keeps(None, false), "reopening");
        assert!(!keeps(None, true), "it delivered");
        assert!(!keeps(Some(SourceFault::PermissionDenied), false));
    }
}
