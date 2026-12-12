//! The undo records that replace one field of a scene or a source (ADR-0100, ADR-0103,
//! ADR-0104, ADR-0152, ADR-0195), kept apart so `perform` stays within its size budget.

use super::{DISPLAY_SOURCE_TYPE, Op, SceneCollection, SceneError};
use crate::activity::SourceActivity;
use crate::model::{
    DisplayChrome, RecordSeparately, SceneId, SceneTransition, SourceGlide, SourceId, SourceRegion,
};

impl SceneCollection {
    pub(super) fn perform_set_scene_transition(
        &mut self,
        scene: SceneId,
        expected: Option<SceneTransition>,
        new: Option<SceneTransition>,
    ) -> Result<Op, SceneError> {
        let slot = self
            .scenes
            .get_mut(&scene)
            .ok_or(SceneError::UnknownScene(scene))?;
        if slot.transition_in != expected {
            return Err(SceneError::UndoConflict);
        }
        slot.transition_in = new;
        Ok(Op::SetSceneTransition {
            scene,
            expected: new,
            new: expected,
        })
    }

    pub(super) fn perform_set_scene_active(
        &mut self,
        scene: SceneId,
        expected: bool,
        new: bool,
    ) -> Result<Op, SceneError> {
        let slot = self
            .scenes
            .get_mut(&scene)
            .ok_or(SceneError::UnknownScene(scene))?;
        if slot.active != expected {
            return Err(SceneError::UndoConflict);
        }
        slot.active = new;
        Ok(Op::SetSceneActive {
            scene,
            expected: new,
            new: expected,
        })
    }

    pub(super) fn perform_set_source_glide(
        &mut self,
        source: SourceId,
        expected: Option<SourceGlide>,
        new: Option<SourceGlide>,
    ) -> Result<Op, SceneError> {
        let slot = self
            .sources
            .get_mut(&source)
            .ok_or(SceneError::UnknownSource(source))?;
        if slot.glide != expected {
            return Err(SceneError::UndoConflict);
        }
        slot.glide = new;
        Ok(Op::SetSourceGlide {
            source,
            expected: new,
            new: expected,
        })
    }

    pub(super) fn perform_set_source_region(
        &mut self,
        source: SourceId,
        expected: Option<SourceRegion>,
        new: Option<SourceRegion>,
    ) -> Result<Op, SceneError> {
        let slot = self
            .sources
            .get_mut(&source)
            .ok_or(SceneError::UnknownSource(source))?;
        if slot.region != expected {
            return Err(SceneError::UndoConflict);
        }
        slot.region = new;
        Ok(Op::SetSourceRegion {
            source,
            expected: new,
            new: expected,
        })
    }

    pub(super) fn perform_set_source_activity(
        &mut self,
        source: SourceId,
        expected: SourceActivity,
        new: SourceActivity,
    ) -> Result<Op, SceneError> {
        let slot = self
            .sources
            .get_mut(&source)
            .ok_or(SceneError::UnknownSource(source))?;
        if slot.activity != expected {
            return Err(SceneError::UndoConflict);
        }
        slot.activity = new;
        Ok(Op::SetSourceActivity {
            source,
            expected: new,
            new: expected,
        })
    }

    pub(super) fn perform_set_source_record_separately(
        &mut self,
        source: SourceId,
        expected: RecordSeparately,
        new: RecordSeparately,
    ) -> Result<Op, SceneError> {
        let slot = self
            .sources
            .get_mut(&source)
            .ok_or(SceneError::UnknownSource(source))?;
        if slot.record_separately != expected {
            return Err(SceneError::UndoConflict);
        }
        slot.record_separately = new;
        Ok(Op::SetSourceRecordSeparately {
            source,
            expected: new,
            new: expected,
        })
    }

    pub(super) fn perform_set_source_chrome(
        &mut self,
        source: SourceId,
        (expected_chrome, expected_region): (Option<DisplayChrome>, Option<SourceRegion>),
        (new_chrome, new_region): (Option<DisplayChrome>, Option<SourceRegion>),
    ) -> Result<Op, SceneError> {
        let slot = self
            .sources
            .get_mut(&source)
            .ok_or(SceneError::UnknownSource(source))?;
        if slot.chrome != expected_chrome || slot.region != expected_region {
            return Err(SceneError::UndoConflict);
        }
        if slot.type_id.as_str() != DISPLAY_SOURCE_TYPE && new_chrome.is_some() {
            return Err(SceneError::ChromeNotDisplay);
        }
        slot.chrome = new_chrome;
        slot.region = new_region;
        Ok(Op::SetSourceChrome {
            source,
            expected_chrome: new_chrome,
            expected_region: new_region,
            new_chrome: expected_chrome,
            new_region: expected_region,
        })
    }
}
