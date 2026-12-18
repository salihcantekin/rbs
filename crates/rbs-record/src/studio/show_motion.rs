//! Appear and Disappear motions on the studio (ADR-0252 decisions 3 to 6, 13 to 15).
//!
//! `Studio::motions` holds one run per moving item, next to the glide. Every layer
//! build applies them; an enter is dropped at the first rebuild after it ends, an exit
//! when its cue ends. The map is empty while nothing moves, so a layer build without a
//! motion does no lookup (P13).

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use rbs_core::time::Timestamp;
use rbs_gpu::node::{HOLD_LIMIT, LayerList};
use rbs_scene::binder::{BoundCompositor, BoundLayer};
use rbs_scene::model::{CanvasId, GroupId, ItemContent, ItemId, SceneId};
use rbs_scene::{SceneCollection, ShowStyle};
use rbs_sources::show_motion::{
    GroupBoxes, ShowMotionRun, freeze_show_motions, show_motion_layers,
};

use super::{Studio, program_scene};
use crate::timed_show::{CuePhase, ShowPress};

/// Running show motions by item.
pub(super) type ShowMotions = BTreeMap<ItemId, ShowMotionRun>;

/// How soon a Disappear whose list no compositor has taken yet is looked at again.
const EXIT_RECHECK: Duration = Duration::from_millis(20);

/// The layer list that starts a Disappear (ADR-0252 decision 7): for each program
/// compositor, the generation it was last sent before the exit, so the list carrying
/// the exit is a later one; and the latest instant the item may stay drawn for it.
#[derive(Debug, Clone)]
pub(super) struct ExitList {
    sent: Vec<(CanvasId, u64)>,
    latest: Timestamp,
}

/// Exits still waiting for their list, by item. Empty while nothing leaves.
pub(super) type ExitLists = BTreeMap<ItemId, ExitList>;

/// A canvas's picture size in pixels; zero when it is gone.
fn canvas_size(collection: &SceneCollection, canvas: CanvasId) -> [f32; 2] {
    collection
        .canvas(canvas)
        .map_or([0.0, 0.0], |c| [c.size.width as f32, c.size.height as f32])
}

/// Applies `motions` to a built layer list of `bound`, group runs moving by `groups`
/// (ADR-0272). Untouched when empty.
pub(super) fn with_show_motions(
    mut list: LayerList,
    bound: &BoundCompositor,
    (motions, groups): (&ShowMotions, &GroupBoxes),
    canvas: [f32; 2],
    now: Timestamp,
) -> LayerList {
    if motions.is_empty() {
        return list;
    }
    list.layers = show_motion_layers(
        std::mem::take(&mut list.layers),
        &bound.layers,
        motions,
        groups,
        canvas,
        now,
    );
    list
}

/// Items reachable from the scenes drawn on a canvas's program and preview, globals
/// included, with their eye.
fn shown_items(collection: &SceneCollection) -> BTreeMap<ItemId, bool> {
    let mut pending: Vec<SceneId> = Vec::new();
    for canvas in collection.canvases() {
        pending.extend(canvas.globals);
        pending.extend(canvas.program);
        pending.extend(canvas.preview);
    }
    let mut seen = BTreeSet::new();
    let mut items = BTreeMap::new();
    while let Some(scene) = pending.pop() {
        if !seen.insert(scene) {
            continue;
        }
        if let Some(scene) = collection.scene(scene) {
            for item in &scene.items {
                items.insert(item.id, item.visible);
                if let ItemContent::Scene(nested) = item.content {
                    pending.push(nested);
                }
            }
        }
    }
    items
}

impl Studio {
    /// The canvas size used for the motions of `canvas`.
    pub(super) fn motion_canvas(&self, canvas: CanvasId) -> [f32; 2] {
        canvas_size(&self.collection, canvas)
    }

    /// The motion boxes on `canvas` of the groups that running motions move by
    /// (ADR-0272 decision 3). Empty, and nothing computed, while no run has a group.
    pub(super) fn motion_group_boxes(&self, canvas: CanvasId) -> GroupBoxes {
        let mut out = GroupBoxes::new();
        for key in self.motions.values().filter_map(|run| run.group) {
            if out.contains_key(&key) {
                continue;
            }
            if let Some(b) = self
                .binder
                .group_box(&self.collection, key.0, key.1, canvas)
            {
                out.insert(key, b);
            }
        }
        out
    }

    /// A group run takes the hidden edge of a member of the same group that started
    /// at the same instant, so the members never split (ADR-0272 decision 4).
    fn shared_edge(&self, run: ShowMotionRun) -> ShowMotionRun {
        let Some(key) = run.group else {
            return run;
        };
        match self
            .motions
            .values()
            .find(|other| other.group == Some(key) && other.start == run.start)
        {
            Some(other) => ShowMotionRun {
                hidden_edge: other.hidden_edge,
                ..run
            },
            None => run,
        }
    }

    /// Starts `item`'s Appear at `now` from what it shows now, moving by `group`'s box
    /// when given. A cut drops any run.
    fn start_enter(
        &mut self,
        item: ItemId,
        style: Option<&ShowStyle>,
        group: Option<(SceneId, GroupId)>,
        now: Timestamp,
    ) {
        self.exit_lists.remove(&item);
        match style.map(|s| &s.enter).filter(|m| !m.is_cut()) {
            Some(motion) => {
                let run =
                    ShowMotionRun::enter(motion, now, self.motions.get(&item)).in_group(group);
                let run = self.shared_edge(run);
                self.motions.insert(item, run);
            }
            None => {
                self.motions.remove(&item);
            }
        }
    }

    /// Starts `item`'s Disappear at `at` from what it shows then, moving by `group`'s
    /// box when given. A cut drops any run.
    fn start_exit(
        &mut self,
        item: ItemId,
        style: Option<&ShowStyle>,
        group: Option<(SceneId, GroupId)>,
        at: Timestamp,
    ) {
        match style.map(|s| &s.exit).filter(|m| !m.is_cut()) {
            Some(motion) => {
                let run = ShowMotionRun::exit(motion, at, self.motions.get(&item)).in_group(group);
                let run = self.shared_edge(run);
                self.motions.insert(item, run);
                let latest = at + Duration::from_millis(u64::from(motion.duration_ms)) + HOLD_LIMIT;
                let sent = self.program_generations();
                self.exit_lists.insert(item, ExitList { sent, latest });
            }
            None => {
                self.motions.remove(&item);
                self.exit_lists.remove(&item);
            }
        }
    }

    /// A Show press with `item`'s style (ADR-0252 decisions 4 and 13): starts the cue
    /// and its Appear, or on a shown cue plays the Disappear now.
    pub(super) fn press_show(
        &mut self,
        item: ItemId,
        visible: bool,
        show_for_ms: Option<u32>,
        style: Option<&ShowStyle>,
        now: Timestamp,
    ) -> ShowPress {
        let exit_ms = style
            .map(|s| &s.exit)
            .filter(|m| !m.is_cut())
            .map_or(0, |m| m.duration_ms);
        let press = self.cues.press(item, visible, show_for_ms, exit_ms, now);
        let group = self.collection.show_group(item);
        match press {
            ShowPress::Started => self.start_enter(item, style, group, now),
            ShowPress::Leaving => self.start_exit(item, style, group, now),
            ShowPress::Ended => {
                self.motions.remove(&item);
                self.exit_lists.remove(&item);
            }
            ShowPress::Ignored => {}
        }
        press
    }

    /// Ends shown cues past their deadline into their Disappear, and drops cues whose
    /// Disappear ended. Returns whether any changed.
    pub(super) fn expire_show_cues(&mut self, now: Timestamp) -> bool {
        self.hold_unapplied_exits(now);
        let mut left = Vec::new();
        let changed = self.cues.expire_into(now, &mut left);
        for (item, at) in left {
            let style = self.collection.effective_show_style(item).cloned();
            let group = self.collection.show_group(item);
            if style.as_ref().is_some_and(|s| !s.exit.is_cut()) {
                self.start_exit(item, style.as_ref(), group, at);
            } else {
                // The style lost its exit since the press: hide at once.
                self.cues.drop_item(item);
                self.motions.remove(&item);
            }
        }
        changed
    }

    /// The generation last sent to each running program compositor.
    fn program_generations(&self) -> Vec<(CanvasId, u64)> {
        std::iter::once(self.settings.canvas)
            .chain(self.canvases.extras.iter().map(|e| e.canvas))
            .filter_map(|canvas| self.program_generation(canvas).map(|g| (canvas, g)))
            .collect()
    }

    /// True when every program compositor took a list sent after the exit began (a
    /// canvas that stopped running counts as taken).
    fn exit_applied(&self, exit: &ExitList) -> bool {
        exit.sent.iter().all(|(canvas, sent)| {
            self.program_taken(*canvas)
                .is_none_or(|(taken, _, _)| taken > *sent)
        })
    }

    /// ADR-0252 decision 7: a Disappear's end removes its layer only after the
    /// compositors took the list that started it. Until then, and at most until its
    /// end plus [`HOLD_LIMIT`], a due leaving cue is kept and looked at again soon;
    /// otherwise its list, waiting for another source to come up, would be replaced by
    /// one without the layer and the exit would never be seen. No work while nothing
    /// leaves.
    fn hold_unapplied_exits(&mut self, now: Timestamp) {
        if self.exit_lists.is_empty() {
            return;
        }
        let mut held = Vec::new();
        let mut applied = Vec::new();
        for (item, exit) in &self.exit_lists {
            if self.exit_applied(exit) {
                applied.push(*item);
                continue;
            }
            if let Some(CuePhase::Leaving { end, from_eye }) = self.cues.phase(*item) {
                if end <= now && now < exit.latest {
                    held.push((*item, (now + EXIT_RECHECK).min(exit.latest), from_eye));
                }
            }
        }
        for item in applied {
            self.exit_lists.remove(&item);
        }
        for (item, until, from_eye) in held {
            self.cues.leave_until(item, until, from_eye);
        }
    }

    /// The phase of `item`'s timed-show cue, `None` when it has none.
    pub fn cue_phase(&self, item: ItemId) -> Option<CuePhase> {
        self.cues.phase(item)
    }

    /// The eye hook (ADR-0252 decision 5): an item drawn by a shown scene before and
    /// after this update whose eye changed plays its Appear or Disappear. Called before
    /// the bind, while `self.collection` is still the old document; not for an update
    /// that shows the same picture under another id.
    pub(super) fn note_eye_changes(&mut self, new: &SceneCollection) {
        if self.same_picture {
            return;
        }
        if self.motions.is_empty() && !new.any_show_style() {
            return;
        }
        let before = shown_items(&self.collection);
        let now = self.engine.clock().now();
        for (item, visible) in shown_items(new) {
            if before.get(&item).is_none_or(|was| *was == visible) {
                continue;
            }
            let style = new.effective_show_style(item).cloned();
            let group = new.show_group(item);
            if visible {
                self.start_enter(item, style.as_ref(), group, now);
                continue;
            }
            match style.as_ref().map(|s| &s.exit).filter(|m| !m.is_cut()) {
                Some(exit) => {
                    self.cues.leave(item, exit.duration_ms, true, now);
                    self.start_exit(item, style.as_ref(), group, now);
                }
                None => {
                    self.motions.remove(&item);
                }
            }
        }
    }

    /// A program scene change, Take or push Swipe ends every show motion (ADR-0252
    /// decision 6): the outgoing layers take the value drawn now, so the glide or
    /// transition starts from there, and leaving cues end.
    pub(super) fn end_show_motions_on_scene_change(
        &mut self,
        collection: &SceneCollection,
        old_main: Option<SceneId>,
        old_extra: &BTreeMap<CanvasId, Option<SceneId>>,
        old_layers: &mut BTreeMap<CanvasId, Vec<BoundLayer>>,
    ) {
        if self.motions.is_empty() {
            return;
        }
        let main_changed = old_main != program_scene(collection, self.settings.canvas);
        let extra_changed = old_extra
            .iter()
            .any(|(canvas, old)| *old != program_scene(collection, *canvas));
        if !main_changed && !extra_changed {
            return;
        }
        let now = self.engine.clock().now();
        for (canvas, layers) in old_layers.iter_mut() {
            let size = self.motion_canvas(*canvas);
            let groups = self.motion_group_boxes(*canvas);
            freeze_show_motions(layers, &self.motions, &groups, size, now);
        }
        self.motions.clear();
        self.exit_lists.clear();
        self.cues.drop_leaving();
    }

    /// Drops enters that ended, before a layer build.
    pub(super) fn retire_show_motions(&mut self, now: Timestamp) {
        if self.motions.is_empty() {
            return;
        }
        self.motions
            .retain(|_, run| !(run.entering() && run.end() <= now));
    }

    /// After the cues were pruned for a bind: exits whose cue ended stop, and the
    /// eye-off exits are passed to the binder as drawn but not heard (decision 15).
    pub(super) fn sync_show_motions(&mut self) {
        if !self.motions.is_empty() {
            let cues = &self.cues;
            self.motions
                .retain(|item, run| run.entering() || cues.phase(*item).is_some());
        }
        if !self.exit_lists.is_empty() {
            let cues = &self.cues;
            self.exit_lists
                .retain(|item, _| matches!(cues.phase(*item), Some(CuePhase::Leaving { .. })));
        }
        self.binder.set_silent_cues(self.cues.silent_items());
    }
}
