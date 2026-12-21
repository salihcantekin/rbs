//! Which `answer_*` method answers a command (ADR-0163). Every [`Command`] is named
//! here, so a new one fails to compile until it is routed.

use rbs_api::Command as C;

/// The answering family of a command that has no sub-enum of its own.
#[derive(Clone, Copy)]
pub(super) enum Family {
    Studio,
    Scene,
    Source,
    Canvas,
    Source2,
    Item3,
    Item,
    Item2,
    Record,
    Vcam,
    Settings,
    Add,
    Collection,
    Source3,
    Group,
    /// `Command::Bus` and `Command::Guest`: their sub-enums route themselves.
    Nested,
}

/// The family that answers `command`.
pub(super) fn family(command: &C) -> Family {
    match command {
        C::StudioGet
        | C::SourceList
        | C::SourceTargets(..)
        | C::SourceAdd(..)
        | C::SourceSetCompanionAudio(..)
        | C::SourceDelete(..)
        | C::SceneList
        | C::SceneAdd(..) => Family::Studio,
        C::SceneRemove(..)
        | C::SceneRename(..)
        | C::SceneSetActive(..)
        | C::SceneStep(..)
        | C::ScenePosition(..)
        | C::SceneDuplicate(..)
        | C::SourceDuplicate(..)
        | C::SourceReset(..)
        | C::SourceCopyAttributes(..)
        | C::SourceAttributesClipboard
        | C::SourcePasteAttributes(..)
        | C::SceneAudioGet(..)
        | C::SceneAudioSet(..)
        | C::SceneAudioOwn(..)
        | C::SceneAudioShared(..)
        | C::SceneAudioResetSource(..)
        | C::SceneSources(..)
        | C::CanvasSetPreview(..)
        | C::CanvasTransitionProgress(..)
        | C::CanvasTransition(..)
        | C::SceneSwitch(..) => Family::Scene,
        C::SourceRename(..)
        | C::SourceSetVolume(..)
        | C::SourceSetMuted(..)
        | C::SourceSetMonitor(..)
        | C::MonitorStatus
        | C::MonitorDevices
        | C::MonitorSetDevice(..)
        | C::MonitorSetVolume(..)
        | C::MonitorSetSolo(..)
        | C::LoudnessStatus
        | C::LoudnessSetEnabled(..)
        | C::LoudnessReset
        | C::SourceSetMixerHidden(..)
        | C::CanvasAddVertical(..)
        | C::CanvasAutoLayout(..)
        | C::CanvasSetVerticalSize(..)
        | C::CanvasRemoveVertical(..) => Family::Source,
        C::CanvasSetMasterVolume(..)
        | C::CanvasSetMasterMuted(..)
        | C::FilterTypes(..)
        | C::FilterAdd(..)
        | C::FilterRemove(..)
        | C::FilterMove(..)
        | C::FilterSetEnabled(..)
        | C::FilterSetSettings(..)
        | C::FilterFlipLive(..)
        | C::SourceSetSyncOffset(..)
        | C::SyncMeasureStart(..)
        | C::SyncMeasureCancel(..)
        | C::SyncDevices
        | C::SyncForgetDevice(..)
        | C::SyncApplyToDeviceSources(..)
        | C::SourceRetarget(..)
        | C::SettingsRecentTargets(..)
        | C::SettingsClearRecentTargets(..) => Family::Canvas,
        C::SourceGetSettings(..)
        | C::SourceSetSettings(..)
        | C::SourceSetText(..)
        | C::TextTimer(..)
        | C::TextFonts
        | C::MediaPlay(..)
        | C::MediaPause(..)
        | C::MediaSeek(..)
        | C::MediaRestart(..)
        | C::MediaState(..)
        | C::MediaNext(..)
        | C::MediaPrevious(..)
        | C::BrowserReload(..)
        | C::BrowserRunScript(..)
        | C::BrowserForgetSignIn(..)
        | C::BrowserInput(..)
        | C::SourceReload(..)
        | C::ItemRemove(..)
        | C::SourceSetActive(..)
        | C::LookList
        | C::LookApply(..)
        | C::SourceAddSample(..) => Family::Source2,
        C::ItemMove(..)
        | C::SceneMove(..)
        | C::ItemFitTextBox(..)
        | C::ItemSetFilled(..)
        | C::ItemSetShownRegion(..)
        | C::AreaGet(..)
        | C::AreaSet(..) => Family::Item3,
        C::ItemSetBox(..)
        | C::GlobalList
        | C::GlobalAdd(..)
        | C::GlobalRemove(..)
        | C::ItemAdd(..)
        | C::ItemSetVisible(..)
        | C::ItemSetLocked(..)
        | C::ItemSetShowFor(..)
        | C::ItemFlip(..)
        | C::ItemRotate(..)
        | C::ItemFit(..)
        | C::ItemAlign(..)
        | C::ItemResetTransform(..)
        | C::ItemSetRotation(..)
        | C::ItemAlignItems(..)
        | C::ItemDistribute(..)
        | C::ItemSetCrop(..) => Family::Item,
        C::ItemSetShowStyle(..) | C::ItemShow(..) => Family::Item,
        C::ItemSetStyle(..)
        | C::ItemSetOpacity(..)
        | C::ItemSetScroll(..)
        | C::ItemScrollPause(..)
        | C::ItemScrollResume(..)
        | C::ItemScrollRestart(..)
        | C::ItemScrollSpeed(..)
        | C::EditUndo
        | C::EditRedo
        | C::OutputSetWithVertical(..)
        | C::OutputProfiles
        | C::RecordStart(..)
        | C::RecordEstimate(..)
        | C::RecordStartToFile(..) => Family::Item2,
        C::RecordStop(..)
        | C::RecordPause(..)
        | C::RecordResume(..)
        | C::RecordPauseToggle(..)
        | C::StreamHold(..)
        | C::StreamResume(..)
        | C::StreamHoldToggle(..)
        | C::OutputBreakToggle
        | C::MarkerAdd(..)
        | C::MarkerRemove(..)
        | C::ProjectExport(..)
        | C::RecordingRenderCursor(..)
        | C::RecordStatus(..)
        | C::StreamStart(..)
        | C::StreamStop(..)
        | C::StreamDestinations(..)
        | C::StreamDestinationStart(..)
        | C::StreamDestinationStop(..)
        | C::StreamDestinationSetEnabled(..)
        | C::StreamStatus(..)
        | C::VcamStatus => Family::Record,
        C::VcamStart
        | C::VcamStop
        | C::CalibrationRun(..)
        | C::CalibrationCancel
        | C::CalibrationStatus
        | C::ProtectionStatus
        | C::ReplayStatus
        | C::ReplayArm
        | C::ReplayDisarm
        | C::ReplaySave(..)
        | C::ScreenshotTake
        | C::SettingsGet => Family::Vcam,
        C::SettingsSet(..)
        | C::ProfileList
        | C::CollectionList
        | C::ProfileSwitch(..)
        | C::CollectionSwitch(..)
        | C::ImportObsScan
        | C::ImportObsCheck(..)
        | C::ImportObsRun(..)
        | C::AddonList
        | C::AddonInstall(..)
        | C::AddonCancel(..)
        | C::AddonClean(..)
        | C::AddonRemove(..)
        | C::AddonCheck
        | C::CollectionSetGlide(..)
        | C::SceneSetTransition(..) => Family::Settings,
        C::FilterAddVoiceChain(..) | C::CollectionSetStingerFile(..) => Family::Add,
        C::EditUndoDelete | C::CanvasRehearse(..) | C::AddonUpdate(..) => Family::Add,
        C::CollectionSetTransition(..)
        | C::SourceSetGlide(..)
        | C::SourceSetRegion(..)
        | C::SourceSetRecordSeparately(..)
        | C::SourceGetRegion(..)
        | C::SourceSetChrome(..)
        | C::SourceSetActivity(..)
        | C::SourceGetActivity(..)
        | C::SourceGetChrome(..)
        | C::SourceFitChrome(..) => Family::Collection,
        C::SourceResetChrome(..) | C::EventsSubscribe(..) => Family::Source3,
        C::SystemInfo | C::PermissionsStatus => Family::Source3,
        C::TokensList | C::TokensCreate(..) | C::TokensRevoke(..) => Family::Source3,
        C::GroupCreate(..) | C::GroupRemove(..) | C::GroupRename(..) => Family::Group,
        C::GroupList(..) | C::GroupGet(..) | C::GroupApply(..) => Family::Group,
        C::Bus(..) | C::Guest(..) | C::Automation(..) => Family::Nested,
        C::SourceSchema(..) | C::VoiceCheck(..) | C::DeviceSend(..) => Family::Nested,
        C::BrowserPanel(..) | C::EditApply(..) => Family::Nested,
        C::StreamSafeCut(..) | C::StreamSafeReturn(..) => Family::Record,
        C::StreamRestoreDelay(..) | C::StreamEndNow(..) => Family::Record,
    }
}
