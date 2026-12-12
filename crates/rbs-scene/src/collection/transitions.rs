//! The collection's transition, a scene's transition override and the ids of
//! transition kinds that are not installed (ADR-0128, ADR-0135, ADR-0221), kept apart
//! from the main edit code so that file stays within its size budget.

use super::{Op, SceneCollection, SceneError, Undo};
use crate::model::{CollectionTransition, MissingTransitions, SceneId, SceneTransition};

impl SceneCollection {
    /// The stored ids of the collection's transition kinds that are not installed
    /// (ADR-0221 decision 9); each such slot holds the Cut stand-in.
    pub fn missing_transitions(&self) -> &MissingTransitions {
        &self.missing
    }

    /// The loaded collection with the ids of its missing transition kinds, as a
    /// document stores them (ADR-0221 decision 9). An id for a slot whose kind is not
    /// the Cut stand-in is `InvalidTransition`.
    pub fn with_missing_transitions(
        mut self,
        missing: MissingTransitions,
    ) -> Result<Self, SceneError> {
        if missing.kept_for(&self.transition) != missing {
            return Err(SceneError::InvalidTransition);
        }
        self.missing = missing;
        Ok(self)
    }

    /// Replaces the collection transition (ADR-0128; `InvalidTransition` when a duration
    /// is out of range). One undo step. A slot with a missing kind keeps its id while
    /// its kind stays the Cut stand-in (ADR-0221 decision 10).
    pub fn set_transition(&mut self, transition: CollectionTransition) -> Result<Undo, SceneError> {
        let missing = self.missing.kept_for(&transition);
        self.set_transition_with(transition, missing)
    }

    /// [`set_transition`](Self::set_transition) with the missing-kind ids to keep:
    /// `missing` may only drop ids (a request that names a real Cut drops its slot's,
    /// ADR-0221 decision 10); an id for a slot that is not Cut is dropped. The ids
    /// change in the same undo step.
    pub fn set_transition_with(
        &mut self,
        transition: CollectionTransition,
        missing: MissingTransitions,
    ) -> Result<Undo, SceneError> {
        if !transition.is_valid() {
            return Err(SceneError::InvalidTransition);
        }
        // Only the collection's own ids can be kept; a client never makes one.
        let own =
            |new: Option<String>, old: &Option<String>| new.filter(|n| Some(n) == old.as_ref());
        let missing = MissingTransitions {
            kind: own(missing.kind, &self.missing.kind),
            direct: own(missing.direct, &self.missing.direct),
        }
        .kept_for(&transition);
        let set = Op::SetTransition {
            expected: self.transition,
            new: transition,
        };
        if missing == self.missing {
            return self.apply(set);
        }
        self.apply(Op::Batch(vec![
            set,
            Op::SetMissingTransitions {
                expected: self.missing.clone(),
                new: missing,
            },
        ]))
    }

    /// Sets or clears the transition into a scene (ADR-0135 decision 8; one undo step;
    /// `InvalidTransition` when the duration is out of range). An override of nothing
    /// is stored as `None`.
    pub fn set_scene_transition(
        &mut self,
        id: SceneId,
        transition: Option<SceneTransition>,
    ) -> Result<Undo, SceneError> {
        if transition.is_some_and(|t| !t.is_valid()) {
            return Err(SceneError::InvalidTransition);
        }
        let keep = self.get_scene(id)?.transition_in_missing.clone();
        self.set_scene_transition_with(id, transition, keep)
    }

    /// [`set_scene_transition`](Self::set_scene_transition) with the scene's
    /// missing-kind id to keep (ADR-0221 decision 10): `None` drops it; the id stays
    /// only when it is the scene's own and the new kind is the Cut stand-in. One undo
    /// step.
    pub fn set_scene_transition_with(
        &mut self,
        id: SceneId,
        transition: Option<SceneTransition>,
        missing: Option<String>,
    ) -> Result<Undo, SceneError> {
        if transition.is_some_and(|t| !t.is_valid()) {
            return Err(SceneError::InvalidTransition);
        }
        let new = transition.filter(|t| !t.is_empty());
        let scene = self.get_scene(id)?;
        let expected = scene.transition_in;
        let old_missing = scene.transition_in_missing.clone();
        let missing = missing.filter(|m| {
            Some(m) == old_missing.as_ref()
                && new.and_then(|t| t.kind) == Some(crate::model::TransitionKind::Cut)
        });
        let set = Op::SetSceneTransition {
            scene: id,
            expected,
            new,
        };
        if missing == old_missing {
            return self.apply(set);
        }
        self.apply(Op::Batch(vec![
            set,
            Op::SetSceneTransitionMissing {
                scene: id,
                expected: old_missing,
                new: missing,
            },
        ]))
    }

    pub(super) fn perform_set_transition(
        &mut self,
        expected: CollectionTransition,
        new: CollectionTransition,
    ) -> Result<Op, SceneError> {
        if self.transition != expected {
            return Err(SceneError::UndoConflict);
        }
        self.transition = new;
        Ok(Op::SetTransition {
            expected: new,
            new: expected,
        })
    }

    pub(super) fn perform_set_missing_transitions(
        &mut self,
        expected: MissingTransitions,
        new: MissingTransitions,
    ) -> Result<Op, SceneError> {
        if self.missing != expected {
            return Err(SceneError::UndoConflict);
        }
        self.missing = new.clone();
        Ok(Op::SetMissingTransitions {
            expected: new,
            new: expected,
        })
    }

    pub(super) fn perform_set_scene_transition_missing(
        &mut self,
        scene: SceneId,
        expected: Option<String>,
        new: Option<String>,
    ) -> Result<Op, SceneError> {
        let slot = self
            .scenes
            .get_mut(&scene)
            .ok_or(SceneError::UnknownScene(scene))?;
        if slot.transition_in_missing != expected {
            return Err(SceneError::UndoConflict);
        }
        slot.transition_in_missing = new.clone();
        Ok(Op::SetSceneTransitionMissing {
            scene,
            expected: new,
            new: expected,
        })
    }
}
