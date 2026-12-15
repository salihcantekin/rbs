//! Why the studio host refused a command or a step: the kind the control API answers
//! with and the words the UI shows (quality plan WP-25, studio host spec "Errors").

use rbs_scene::SceneError;
use rbs_ui::text::Message;

use super::{CropRefusal, edit_error};

/// Why a scene, item or source edit was refused (ADR-0059): words for the UI, and the
/// control API's error kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The object does not exist (any more).
    NotFound(Message),
    /// The request is not valid (an empty name, a volume out of range).
    Invalid(Message),
    /// It conflicts with the state (a taken name, the last scene).
    Conflict(Message),
    /// Something else went wrong.
    Failed(Message),
}

impl Refusal {
    /// The message the UI renders (ADR-0215).
    pub fn message(&self) -> &Message {
        match self {
            Self::NotFound(m) | Self::Invalid(m) | Self::Conflict(m) | Self::Failed(m) => m,
        }
    }

    /// The message, for the UI edge (`Update::Error`).
    pub fn into_message(self) -> Message {
        match self {
            Self::NotFound(m) | Self::Invalid(m) | Self::Conflict(m) | Self::Failed(m) => m,
        }
    }

    /// In English words, for carriers not yet holding a [`Message`] (ADR-0215 step b).
    pub fn into_text(self) -> String {
        self.into_message().english()
    }

    /// In English words: the control API's `error.message` and the log.
    pub fn text(&self) -> String {
        self.message().english()
    }

    pub(super) fn of(e: &SceneError) -> Self {
        match e {
            SceneError::UnknownSource(_)
            | SceneError::UnknownScene(_)
            | SceneError::UnknownItem(_)
            | SceneError::UnknownFilter(_)
            | SceneError::UnknownGroup(_) => Self::NotFound(edit_error(e)),
            SceneError::DuplicateName(_)
            | SceneError::StingerPlaced(_)
            | SceneError::ItemAlreadyGrouped(_)
            | SceneError::AmbiguousCompanion
            | SceneError::CompanionExists(_) => Self::Conflict(edit_error(e)),
            SceneError::EmptyName
            | SceneError::InvalidVolume
            | SceneError::InvalidSyncOffset
            | SceneError::InvalidShowFor
            | SceneError::InvalidShowStyle
            | SceneError::InvalidActivity
            | SceneError::InvalidTransition
            | SceneError::ChromeNotDisplay
            | SceneError::GroupTooSmall(_)
            | SceneError::GroupScope
            | SceneError::PictureNotPlaced(_)
            | SceneError::GroupNotContiguous(_)
            | SceneError::NestingUnsupported
            | SceneError::IndexOutOfRange(_) => Self::Invalid(edit_error(e)),
            _ => Self::Failed(edit_error(e)),
        }
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text())
    }
}

impl std::error::Error for Refusal {}

impl From<CropRefusal> for Refusal {
    fn from(e: CropRefusal) -> Self {
        let text = e.text();
        match e {
            CropRefusal::NotFound(_) => Refusal::NotFound(text),
            CropRefusal::Invalid(_) => Refusal::Invalid(text),
            CropRefusal::NoPicture | CropRefusal::Conflict(_) => Refusal::Conflict(text),
            CropRefusal::Failed(_) => Refusal::Failed(text),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbs_scene::model::ItemId;

    #[test]
    fn grouping_conflicts_are_reported_as_conflicts() {
        for error in [
            SceneError::ItemAlreadyGrouped(ItemId::from_raw(1)),
            SceneError::AmbiguousCompanion,
        ] {
            assert!(matches!(Refusal::of(&error), Refusal::Conflict(_)));
            // The window's words come from the catalogue (ADR-0215 decision 3), not
            // from the error's log text.
            assert_eq!(
                Refusal::of(&error).text(),
                crate::error_text::scene_error(&error).english()
            );
        }
    }

    #[test]
    fn a_scene_placement_is_invalid_params_in_plain_words() {
        let error = SceneError::NestingUnsupported;
        let refusal = Refusal::of(&error);
        assert!(matches!(refusal, Refusal::Invalid(_)));
        assert_eq!(
            refusal.text(),
            "Scenes cannot be placed inside other scenes."
        );
    }
}
