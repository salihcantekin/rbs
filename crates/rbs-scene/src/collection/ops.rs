//! Individual undo/redo [`super::Op`] handlers for [`super::SceneCollection::perform`].

use std::collections::BTreeSet;

use crate::model::{
    Canvas, CanvasId, FilterId, ItemContent, ItemId, Scene, SceneAudio, SceneId, SceneItem,
    SceneLevel, SceneScope, Sends, Settings, Source, SourceAudio, SourceId,
};

use super::{Op, SceneCollection, SceneError, buses};

impl SceneCollection {
    pub(super) fn perform(&mut self, op: Op) -> Result<Op, SceneError> {
        match op {
            Op::InsertCanvas {
                canvas,
                overrides,
                group_scrolls,
                globals,
            } => self.perform_insert_canvas(canvas, overrides, group_scrolls, globals),
            Op::RemoveCanvas(id) => self.perform_remove_canvas(id),
            Op::SetCanvasMaster {
                canvas,
                expected,
                new,
            } => self.perform_master(canvas, expected, new),
            Op::ReplaceCanvas { expected, new } => self.perform_replace_canvas(expected, new),
            Op::InsertSource {
                source,
                placements,
                levels,
                sends,
            } => self.perform_insert_source(source, placements, levels, sends),
            Op::Bus(op) => self.perform_bus(op).map(Op::Bus),
            Op::Batch(ops) => self.perform_batch(ops),
            Op::RemoveSource(id) => self.perform_remove_source(id),
            Op::SetFilterLive {
                source,
                filter,
                expected,
                new,
            } => self.perform_set_filter_live(source, filter, expected, new),
            Op::SetSourceAudio {
                source,
                expected,
                new,
            } => self.perform_set_source_audio(source, expected, new),
            Op::SetGlide { expected, new } => {
                if self.glide != expected {
                    return Err(SceneError::UndoConflict);
                }
                self.glide = new;
                Ok(Op::SetGlide {
                    expected: new,
                    new: expected,
                })
            }
            Op::SetTransition { expected, new } => self.perform_set_transition(expected, new),
            Op::SetGroups {
                scene,
                expected,
                new,
            } => self.set_groups(scene, expected, new),
            Op::SetSceneTransition {
                scene,
                expected,
                new,
            } => self.perform_set_scene_transition(scene, expected, new),
            Op::SetMissingTransitions { expected, new } => {
                self.perform_set_missing_transitions(expected, new)
            }
            Op::SetSceneTransitionMissing {
                scene,
                expected,
                new,
            } => self.perform_set_scene_transition_missing(scene, expected, new),
            Op::SetSceneActive {
                scene,
                expected,
                new,
            } => self.perform_set_scene_active(scene, expected, new),
            Op::SetSourceGlide {
                source,
                expected,
                new,
            } => self.perform_set_source_glide(source, expected, new),
            Op::SetSourceRegion {
                source,
                expected,
                new,
            } => self.perform_set_source_region(source, expected, new),
            Op::SetSourceActivity {
                source,
                expected,
                new,
            } => self.perform_set_source_activity(source, expected, new),
            Op::SetSourceRecordSeparately {
                source,
                expected,
                new,
            } => self.perform_set_source_record_separately(source, expected, new),
            Op::SetSourceChrome {
                source,
                expected_chrome,
                expected_region,
                new_chrome,
                new_region,
            } => self.perform_set_source_chrome(
                source,
                (expected_chrome, expected_region),
                (new_chrome, new_region),
            ),
            Op::ReplaceSource { expected, new } => self.perform_replace_source(expected, new),
            Op::InsertScene {
                scene,
                placements,
                shown,
                globals,
            } => self.perform_insert_scene(scene, placements, shown, globals),
            Op::RemoveScene(id) => self.perform_remove_scene(id),
            Op::SetSceneAudio {
                scene,
                expected_own,
                new,
            } => self.perform_set_scene_audio(scene, expected_own, new),
            Op::SetSceneLevel {
                scene,
                source,
                expected,
                new,
            } => self.perform_set_scene_level(scene, source, expected, new),
            Op::ReplaceSceneHeader { id, expected, new } => {
                self.perform_replace_scene_header(id, expected, new)
            }
            Op::InsertItem { scene, index, item } => {
                let id = item.id;
                self.insert_item(scene, index, item)?;
                Ok(Op::RemoveItem(id))
            }
            Op::RemoveItem(id) => {
                let (scene, index, item) = self.take_item(id)?;
                Ok(Op::InsertItem { scene, index, item })
            }
            Op::ReplaceItem { expected, new } => self.perform_replace_item(expected, new),
            Op::ReplaceItems(pairs) => self.perform_replace_items(pairs),
            Op::SetSceneItems {
                scene,
                expected,
                new,
            } => self.perform_set_scene_items(scene, expected, new),
            Op::MoveItem { item, from, to } => self.perform_move_item(item, from, to),
        }
    }

    pub(super) fn perform_replace_canvas(
        &mut self,
        mut expected: Canvas,
        mut new: Canvas,
    ) -> Result<Op, SceneError> {
        let slot = self
            .canvases
            .get_mut(&new.id)
            .ok_or(SceneError::UnknownCanvas(new.id))?;
        // The master is a live control with a record of its own: replacing a canvas
        // keeps its current master, so a fader move never makes an earlier rename
        // conflict or come back.
        expected.master = slot.master;
        new.master = slot.master;
        buses::keep_live(slot, &mut expected, &mut new);
        if *slot != expected || expected.id != new.id {
            return Err(SceneError::UndoConflict);
        }
        *slot = new.clone();
        Ok(Op::ReplaceCanvas {
            expected: new,
            new: expected,
        })
    }

    pub(super) fn perform_insert_source(
        &mut self,
        source: Source,
        placements: Vec<(SceneId, usize, SceneItem)>,
        levels: Vec<(SceneId, SceneLevel)>,
        sends: Vec<(CanvasId, Sends)>,
    ) -> Result<Op, SceneError> {
        let id = source.id;
        Self::restorable(self.next.source, id.0, self.sources.contains_key(&id))?;
        for f in &source.filters {
            if f.id.0 >= self.next.filter {
                return Err(SceneError::UndoConflict);
            }
        }
        self.sources.insert(id, source);
        self.restore_items(placements)?;
        // A scene that went back to Shared levels since keeps them (ADR-0091).
        for (scene, level) in levels {
            if let Some(audio) = self.scenes.get_mut(&scene).and_then(|s| s.audio.as_mut()) {
                audio.levels.insert(id, level);
            }
        }
        self.restore_sends(id, sends);
        Ok(Op::RemoveSource(id))
    }

    pub(super) fn perform_remove_source(&mut self, id: SourceId) -> Result<Op, SceneError> {
        let source = self
            .sources
            .remove(&id)
            .ok_or(SceneError::UnknownSource(id))?;
        let placements = self.remove_items(ItemContent::Source(id));
        let mut levels = Vec::new();
        for scene in self.scenes.values_mut() {
            if let Some(level) = scene.audio.as_mut().and_then(|a| a.levels.remove(&id)) {
                levels.push((scene.id, level));
            }
        }
        let sends = self.take_sends(id);
        Ok(Op::InsertSource {
            source,
            placements,
            levels,
            sends,
        })
    }

    pub(super) fn perform_set_filter_live(
        &mut self,
        source: SourceId,
        filter: FilterId,
        expected: Settings,
        new: Settings,
    ) -> Result<Op, SceneError> {
        let slot = self
            .sources
            .get_mut(&source)
            .and_then(|s| s.filters.iter_mut().find(|f| f.id == filter))
            .ok_or(SceneError::UnknownFilter(filter))?;
        if slot.live != expected {
            return Err(SceneError::UndoConflict);
        }
        slot.live = new.clone();
        Ok(Op::SetFilterLive {
            source,
            filter,
            expected: new,
            new: expected,
        })
    }

    pub(super) fn perform_set_source_audio(
        &mut self,
        source: SourceId,
        expected: SourceAudio,
        new: SourceAudio,
    ) -> Result<Op, SceneError> {
        let slot = self
            .sources
            .get_mut(&source)
            .ok_or(SceneError::UnknownSource(source))?;
        if slot.audio != expected {
            return Err(SceneError::UndoConflict);
        }
        slot.audio = new;
        Ok(Op::SetSourceAudio {
            source,
            expected: new,
            new: expected,
        })
    }

    pub(super) fn perform_replace_source(
        &mut self,
        mut expected: Source,
        mut new: Source,
    ) -> Result<Op, SceneError> {
        let issued = self.next.filter;
        let slot = self
            .sources
            .get_mut(&new.id)
            .ok_or(SceneError::UnknownSource(new.id))?;
        // Volume and mute are live controls with records of their own
        // (`SetSourceAudio`): replacing a source keeps its current sound, so a fader
        // move never makes an earlier rename conflict or come back.
        expected.audio = slot.audio;
        new.audio = slot.audio;
        // Live toggles have records of their own (`SetFilterLive`): each filter keeps
        // its current live values, so no record ever sees them. A filter the slot no
        // longer has keeps what the record holds (an undone remove brings its stored
        // value back).
        for f in expected.filters.iter_mut().chain(new.filters.iter_mut()) {
            if let Some(now) = slot.filters.iter().find(|g| g.id == f.id) {
                f.live.clone_from(&now.live);
            }
        }
        if *slot != expected
            || expected.id != new.id
            || new.filters.iter().any(|f| f.id.0 >= issued)
        {
            return Err(SceneError::UndoConflict);
        }
        *slot = new.clone();
        Ok(Op::ReplaceSource {
            expected: new,
            new: expected,
        })
    }

    pub(super) fn perform_insert_scene(
        &mut self,
        scene: Scene,
        placements: Vec<(SceneId, usize, SceneItem)>,
        shown: Vec<(CanvasId, bool, bool)>,
        globals: Vec<CanvasId>,
    ) -> Result<Op, SceneError> {
        let id = scene.id;
        Self::restorable(self.next.scene, id.0, self.scenes.contains_key(&id))?;
        self.index_scene(&scene);
        self.scenes.insert(id, scene);
        self.restore_items(placements)?;
        for (canvas, program, preview) in shown {
            let c = self
                .canvases
                .get_mut(&canvas)
                .ok_or(SceneError::UndoConflict)?;
            if program {
                c.program = Some(id);
            }
            if preview {
                c.preview = Some(id);
            }
        }
        for canvas in globals {
            let c = self
                .canvases
                .get_mut(&canvas)
                .ok_or(SceneError::UndoConflict)?;
            // Never replace a global scene set since.
            if c.globals.is_some() {
                return Err(SceneError::UndoConflict);
            }
            c.globals = Some(id);
        }
        Ok(Op::RemoveScene(id))
    }

    pub(super) fn perform_remove_scene(&mut self, id: SceneId) -> Result<Op, SceneError> {
        let scene = self
            .scenes
            .remove(&id)
            .ok_or(SceneError::UnknownScene(id))?;
        self.unindex_scene(&scene);
        let placements = self.remove_items(ItemContent::Scene(id));
        let mut shown = Vec::new();
        let mut globals = Vec::new();
        for c in self.canvases.values_mut() {
            if c.globals == Some(id) {
                c.globals = None;
                globals.push(c.id);
            }
            let program = c.program == Some(id);
            let preview = c.preview == Some(id);
            if program {
                c.program = None;
            }
            if preview {
                c.preview = None;
            }
            if program || preview {
                shown.push((c.id, program, preview));
            }
        }
        Ok(Op::InsertScene {
            scene,
            placements,
            shown,
            globals,
        })
    }

    pub(super) fn perform_set_scene_audio(
        &mut self,
        scene: SceneId,
        expected_own: bool,
        new: Option<SceneAudio>,
    ) -> Result<Op, SceneError> {
        let s = self
            .scenes
            .get_mut(&scene)
            .ok_or(SceneError::UnknownScene(scene))?;
        if s.audio.is_some() != expected_own {
            return Err(SceneError::UndoConflict);
        }
        let own = new.is_some();
        let old = std::mem::replace(&mut s.audio, new);
        Ok(Op::SetSceneAudio {
            scene,
            expected_own: own,
            new: old,
        })
    }

    pub(super) fn perform_set_scene_level(
        &mut self,
        scene: SceneId,
        source: SourceId,
        expected: Option<SceneLevel>,
        new: Option<SceneLevel>,
    ) -> Result<Op, SceneError> {
        let s = self
            .scenes
            .get_mut(&scene)
            .ok_or(SceneError::UnknownScene(scene))?;
        let audio = s.audio.as_mut().ok_or(SceneError::UndoConflict)?;
        if audio.levels.get(&source).copied() != expected {
            return Err(SceneError::UndoConflict);
        }
        match new {
            Some(level) => audio.levels.insert(source, level),
            None => audio.levels.remove(&source),
        };
        Ok(Op::SetSceneLevel {
            scene,
            source,
            expected: new,
            new: expected,
        })
    }

    pub(super) fn perform_replace_scene_header(
        &mut self,
        id: SceneId,
        expected: (String, SceneScope),
        new: (String, SceneScope),
    ) -> Result<Op, SceneError> {
        let s = self
            .scenes
            .get_mut(&id)
            .ok_or(SceneError::UnknownScene(id))?;
        if s.name != expected.0 || s.scope != expected.1 {
            return Err(SceneError::UndoConflict);
        }
        s.name = new.0.clone();
        s.scope = new.1;
        Ok(Op::ReplaceSceneHeader {
            id,
            expected: new,
            new: expected,
        })
    }

    pub(super) fn perform_replace_item(
        &mut self,
        expected: SceneItem,
        new: SceneItem,
    ) -> Result<Op, SceneError> {
        let slot = self.item_mut(new.id)?;
        if *slot != expected || expected.id != new.id || expected.content != new.content {
            return Err(SceneError::UndoConflict);
        }
        *slot = new.clone();
        Ok(Op::ReplaceItem {
            expected: new,
            new: expected,
        })
    }

    pub(super) fn perform_replace_items(
        &mut self,
        pairs: Vec<(SceneItem, SceneItem)>,
    ) -> Result<Op, SceneError> {
        let mut inverse = Vec::with_capacity(pairs.len());
        for (expected, new) in pairs {
            let slot = self.item_mut(new.id)?;
            if *slot != expected || expected.id != new.id || expected.content != new.content {
                return Err(SceneError::UndoConflict);
            }
            *slot = new.clone();
            inverse.push((new, expected));
        }
        inverse.reverse();
        Ok(Op::ReplaceItems(inverse))
    }

    pub(super) fn perform_set_scene_items(
        &mut self,
        scene: SceneId,
        expected: Vec<SceneItem>,
        new: Vec<SceneItem>,
    ) -> Result<Op, SceneError> {
        if self.get_scene(scene)?.items != expected {
            return Err(SceneError::UndoConflict);
        }
        // An item that comes back keeps its id: one that was issued, is not used
        // elsewhere and is not given twice.
        let mut ids = BTreeSet::new();
        for item in &new {
            let was = expected.iter().find(|e| e.id == item.id);
            let kept = was.is_some();
            let elsewhere = !kept && self.item(item.id).is_some();
            // A kept item keeps what it places, as `ReplaceItem` requires.
            if !ids.insert(item.id) || was.is_some_and(|e| e.content != item.content) {
                return Err(SceneError::UndoConflict);
            }
            if !kept {
                Self::restorable(self.next.item, item.id.0, elsewhere)?;
            }
        }
        let old: Vec<ItemId> = self
            .get_scene(scene)?
            .items
            .iter()
            .map(|item| item.id)
            .collect();
        let kept: Vec<ItemId> = new.iter().map(|item| item.id).collect();
        let s = self
            .scenes
            .get_mut(&scene)
            .ok_or(SceneError::UnknownScene(scene))?;
        s.items = new.clone();
        for id in old {
            self.item_scene.remove(&id);
        }
        for id in kept {
            self.item_scene.insert(id, scene);
        }
        Ok(Op::SetSceneItems {
            scene,
            expected: new,
            new: expected,
        })
    }

    pub(super) fn perform_move_item(
        &mut self,
        item: ItemId,
        from: usize,
        to: usize,
    ) -> Result<Op, SceneError> {
        let index = to;
        let (scene, at, value) = self.take_item(item)?;
        if at != from {
            return Err(SceneError::UndoConflict);
        }
        let s = self
            .scenes
            .get_mut(&scene)
            .ok_or(SceneError::UnknownScene(scene))?;
        if index > s.items.len() {
            return Err(SceneError::IndexOutOfRange(index));
        }
        s.items.insert(index, value);
        self.item_scene.insert(item, scene);
        Ok(Op::MoveItem {
            item,
            from: to,
            to: from,
        })
    }
}
