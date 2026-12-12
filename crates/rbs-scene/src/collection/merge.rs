//! Deleting a source, and one source taking another's placements before the other
//! is deleted (an empty guest source replaced by a connected one,
//! `guest.source.use`, spec `guest-source.md`).

use super::{Op, SceneCollection, SceneError, Undo, issue};
use crate::model::{ItemContent, ItemId, SceneId, SourceId};

impl SceneCollection {
    /// Deletes a source and removes it from every scene (glossary: Delete source).
    ///
    /// The companions of the source ("Capture audio too", ADR-0096) go with it, in the
    /// same undo record.
    pub fn delete_source(&mut self, id: SourceId) -> Result<Undo, SceneError> {
        let mut ops = self.delete_ops(id)?;
        let op = if ops.len() == 1 {
            ops.remove(0)
        } else {
            Op::Batch(ops)
        };
        self.apply(op)
    }

    /// The ops of [`Self::delete_source`]: the stinger cleared, the companions, then
    /// the source.
    fn delete_ops(&self, id: SourceId) -> Result<Vec<Op>, SceneError> {
        let companions: Vec<SourceId> = self
            .sources
            .values()
            .filter(|s| s.companion_of() == Some(id))
            .map(|s| s.id)
            .collect();
        // Removing the stinger source clears the stinger in the same undo step
        // (ADR-0140 decision 1).
        let unsting = (self.transition.stinger.source == Some(id)).then(|| {
            let mut new = self.transition;
            new.stinger.source = None;
            Op::SetTransition {
                expected: self.transition,
                new,
            }
        });
        if companions.is_empty() && unsting.is_none() {
            return Ok(vec![Op::RemoveSource(id)]);
        }
        // The picture must exist; the companions are removed first so a failed
        // validation leaves the collection untouched (`apply_with` works on a copy).
        self.get_source(id)?;
        Ok(unsting
            .into_iter()
            .chain(companions.into_iter().chain([id]).map(Op::RemoveSource))
            .collect())
    }

    /// Every item of `from`, in every scene, becomes an item of `into` in the same
    /// place: layout, overrides, crop, style, visibility, order and group are kept,
    /// and each gets a new item id (an item keeps what it places). Then `from` is
    /// deleted as by [`Self::delete_source`], so its filters, levels and sends go with
    /// it. One undo step. Returns the new items with the scene of each, bottom first
    /// per scene.
    pub fn place_instead(
        &mut self,
        from: SourceId,
        into: SourceId,
    ) -> Result<(Vec<(SceneId, ItemId)>, Undo), SceneError> {
        if from == into {
            return Err(SceneError::SameSource(from));
        }
        self.get_source(from)?;
        self.get_source(into)?;
        let mut next = self.next.clone();
        let mut ops = Vec::new();
        let mut placed = Vec::new();
        for scene in self.scenes.values() {
            for (index, item) in scene.items.iter().enumerate() {
                if item.content != ItemContent::Source(from) {
                    continue;
                }
                let mut new = item.clone();
                new.id = ItemId(issue(&mut next.item)?);
                new.content = ItemContent::Source(into);
                placed.push((scene.id, new.id));
                ops.push(Op::RemoveItem(item.id));
                ops.push(Op::InsertItem {
                    scene: scene.id,
                    index,
                    item: new,
                });
            }
        }
        ops.extend(self.delete_ops(from)?);
        let undo = self.apply_with(Op::Batch(ops), next)?;
        Ok((placed, undo))
    }
}
