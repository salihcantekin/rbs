//! What a refused action would have done, for the idle check.

use rbs_ui::text::Message as Msg;

/// What a refused action would have done, for `StudioUi::idle_for`.
#[derive(Clone, Copy)]
pub(super) enum Doing {
    SwitchCollections,
    SwitchProfiles,
    DeleteProfile,
}

impl Doing {
    pub(super) fn message(self) -> Msg {
        match self {
            Self::SwitchCollections => Msg::app_doing_switch_collections(),
            Self::SwitchProfiles => Msg::app_doing_switch_profiles(),
            Self::DeleteProfile => Msg::app_doing_delete_profile(),
        }
    }
}
