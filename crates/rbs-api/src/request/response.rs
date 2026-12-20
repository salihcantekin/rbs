//! Response payloads and the untagged `Response` envelope for protocol version 1.

use serde::{Deserialize, Serialize};

use super::*;

/// `session.hello`'s answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct HelloResult {
    /// The protocol version the session speaks.
    pub protocol: String,
    /// A random id of this server run; `seq` counters restart with it.
    pub instance: String,
    /// On IPC, a verified same-user peer is authenticated by `session.hello` and gets
    /// its scopes here; otherwise `null`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "Option<Vec<crate::Scope>>"))]
    pub scopes: Option<ScopeSet>,
}

/// `session.authenticate`'s answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AuthResult {
    /// What the session may do (the token's scopes, limited by the channel).
    #[cfg_attr(feature = "schema", schemars(with = "Vec<crate::Scope>"))]
    pub scopes: ScopeSet,
    /// Whether the token holds "Allow actions that cannot be undone" (protocol
    /// 1.76). Absent from an older server: a client treats it as `false`.
    #[serde(default)]
    pub irreversible: bool,
    /// The server.
    pub server: ClientInfo,
}

/// How much of the catalogue `api.describe` sends (protocol 1.110, ADR-0196).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum DescribeDetail {
    /// Name, scope and effect only.
    #[default]
    Index,
    /// Also the input and output schema of each selected method.
    Schemas,
}

/// `api.describe` parameters (protocol 1.110, ADR-0196). Both lists select what the
/// answer covers; when both are empty it covers every method.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct DescribeParams {
    /// Whether schemas are included. Default `index`.
    #[serde(default)]
    pub detail: DescribeDetail,
    /// Only the methods of these namespaces (`source`, `scene`, ...).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub namespaces: Vec<String>,
    /// Only these methods (`source.add`, ...).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub methods: Vec<String>,
}

/// `api.describe`'s answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Description {
    /// The protocol version the session speaks.
    pub protocol: String,
    /// Every method and its scope.
    pub methods: Vec<MethodInfoOwned>,
    /// Every event topic.
    pub topics: Vec<Topic>,
}

/// `source.targets`' answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TargetList {
    /// The kind.
    pub kind: SourceKind,
    /// Its type id (protocol 1.137, ADR-0221); `""` from an older server.
    #[serde(default)]
    pub type_id: String,
    /// Its capture targets, in OS order.
    pub targets: Vec<CaptureTarget>,
}

/// `scene.sources`' answer (protocol 1.9).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SceneSourceList {
    /// The scene.
    pub scene: u32,
    /// One row per source item of the scene, top first, as in `source.list`.
    pub sources: Vec<SourceInfo>,
}

/// `item.remove`'s answer, and `global.remove`'s without `keep` (protocol 1.10).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ItemRemoved {
    /// The source was deleted too: it was its last placement.
    pub source_deleted: bool,
    /// Every item removed in any scene, the named one first: a picture's companion
    /// items in the same scene go with it (protocol 1.88, ADR-0142). Absent before.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed_items: Vec<u32>,
    /// Every source deleted: the source at its last placement and companions left
    /// placed nowhere (protocol 1.88, ADR-0142). Absent when none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deleted_sources: Vec<u32>,
}

/// `scene.remove`'s answer (protocol 1.153, ADR-0260 decision 7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SceneRemoved {
    /// Every source deleted with the scene, because the scene left it placed nowhere,
    /// companions included, in ascending id order; empty when none.
    pub deleted_sources: Vec<u32>,
}

/// `global.list`'s answer (protocol 1.10): the global sources of the studio's canvas,
/// top first, as `source.list` rows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct GlobalSourceList {
    /// One row per global source.
    pub sources: Vec<SourceInfo>,
}

/// `filter.add`'s answer (protocol 1.8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FilterAdded {
    /// The new filter's id.
    pub filter: u32,
}

/// `output.profiles`' answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ProfileList {
    /// The recording profiles.
    pub profiles: Vec<OutputProfile>,
}

/// `record.start`'s answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RecordStarted {
    /// The video encoder's name.
    pub video_encoder: String,
    /// The audio encoder's name, when audio is recorded.
    pub audio_encoder: Option<String>,
    /// The estimate of the plan the start decided to open (protocol 1.53, ADR-0087).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimate: Option<EstimateSummary>,
    /// Marked sources left without a file, as `record.status` lists them (protocol
    /// 1.53).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<SkippedTrack>,
}

/// `stream.start`'s answer: the stream runs and connects in the background
/// (`stream.state` says when it reaches the server).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct StreamStarted {
    /// The video encoder's name.
    pub video_encoder: String,
    /// The audio encoder's name, when audio is sent.
    pub audio_encoder: Option<String>,
}

/// `events.subscribe`'s answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Subscribed {
    /// The current `seq` per state key of the subscribed state topics.
    pub seq: SeqMap,
}

/// A successful answer. Serialized as the JSON-RPC `result`; a client knows its type
/// from the method it called, so each result type deserializes on its own.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Response {
    /// The targeted UI client's registry, separate from `api.describe`.
    UiCommands(Vec<crate::ui::UiCommandInfo>),
    /// `session.hello`.
    Hello(HelloResult),
    /// `session.authenticate`.
    Authenticated(AuthResult),
    /// `api.describe`.
    Describe(Description),
    /// `studio.get`.
    Studio(Snapshot<StudioInfo>),
    /// `source.list`.
    Sources(Snapshot<Vec<SourceInfo>>),
    /// `source.targets`.
    Targets(TargetList),
    /// `source.add`.
    SourceAdded(SourceAdded),
    /// `scene.list` (protocol 1.6).
    Scenes(Snapshot<SceneList>),
    /// `scene.add` (protocol 1.6).
    SceneAdded(SceneAdded),
    /// `group.create` (protocol 1.104).
    GroupCreated(GroupCreated),
    /// `group.list` (protocol 1.104).
    Groups(GroupList),
    /// `bus.list` (protocol 1.115).
    Buses(BusList),
    /// `guest.share` (protocol 1.116).
    GuestShareStarted(GuestShareStarted),
    /// `guest.share.code` (protocol 1.116). A secret.
    GuestCode(GuestCode),
    /// `guest.return.status` (protocol 1.127).
    GuestReturnStatus(GuestReturnStatus),
    /// `guest.host_feed.set` (protocol 1.127).
    GuestHostFeedState(GuestHostFeedState),
    /// `guest.share.accept_answer`, `guest.share.confirm` (protocol 1.116).
    GuestShareState(GuestShareState),
    /// `guest.status` (protocol 1.116; guest sources since 1.117).
    GuestStatus(Snapshot<GuestStatus>),
    /// `guest.source.add` (protocol 1.117).
    GuestSourceAdded(GuestSourceAdded),
    /// `guest.source.pair` (protocol 1.117).
    GuestSourcePaired(GuestSourcePaired),
    /// `guest.source.answer` (protocol 1.117). A secret.
    GuestAnswer(GuestAnswer),
    /// `guest.source.confirm` (protocol 1.117).
    GuestSourceConfirmed(GuestSourceConfirmed),
    /// `group.get` (protocol 1.111).
    Group(GroupState),
    /// `item.add` (protocol 1.6).
    ItemAdded(ItemAdded),
    /// `filter.types` (protocol 1.8).
    FilterTypes(FilterTypeList),
    /// `filter.add` (protocol 1.8).
    FilterAdded(FilterAdded),
    /// `scene.sources` (protocol 1.9).
    SceneSources(SceneSourceList),
    /// `global.list` (protocol 1.10).
    GlobalSources(GlobalSourceList),
    /// `source.get_settings` (protocol 1.17).
    SourceSettings(SourceSettingsInfo),
    /// `source.get_region` (protocol 1.41).
    SourceRegion(SourceRegionInfo),
    /// `scene.audio.get` (protocol 1.48).
    SceneLevels(SceneLevels),
    /// `scene.audio.set` (protocol 1.48).
    SceneLevelSet(SceneLevelSet),
    /// `source.get_chrome` (protocol 1.41).
    SourceChrome(SourceChromeInfo),
    /// `source.get_activity` (protocol 1.95, ADR-0152).
    SourceActivity(SourceActivityInfo),
    /// `look.list` (protocol 1.34).
    Looks(LookList),
    /// `scene.duplicate` (protocol 1.43; `sources` from 1.68).
    SceneDuplicated(crate::types::SceneDuplicated),
    /// `source.duplicate` (protocol 1.68).
    SourceDuplicated(crate::types::SourceDuplicated),
    /// `source.reset`, `source.paste_attributes` (protocol 1.68).
    AttributesApplied(crate::types::AttributesApplied),
    /// `source.copy_attributes`, `source.attributes_clipboard` (protocol 1.68); `null`
    /// while the clipboard is empty.
    AttributesClipboard(Option<crate::types::AttributesClipboard>),
    /// `text.fonts` (protocol 1.75).
    TextFonts(crate::types::TextFonts),
    /// `text.timer` (protocol 1.84).
    TextTimerState(crate::types::TextTimerState),
    /// `addon.list` (protocol 1.90).
    AddOnList(crate::types::AddOnList),
    /// `item.set_box` (protocol 1.34).
    BoxPlaced(BoxPlaced),
    /// `edit.apply` (protocol 1.164).
    EditApplied(super::EditApplied),
    /// `canvas.auto_layout` (protocol 1.44).
    AutoLayoutDone(AutoLayoutDone),
    /// `collection.set_transition` (protocol 1.89): empty, or a stinger warning.
    TransitionSet(TransitionSet),
    /// `marker.add` (protocol 1.50).
    MarkersAdded(MarkersAdded),
    /// `screenshot.take` (protocol 1.120).
    ScreenshotTaken(ScreenshotTaken),
    /// `area.get` (protocol 1.126).
    Area(AreaInfo),
    /// `automation.list` (protocol 1.129).
    Automation(crate::types::Snapshot<AutomationState>),
    /// `automation.set` (protocol 1.129).
    RuleSaved(RuleSaved),
    /// `automation.types` (protocol 1.129).
    AutomationTypes(AutomationTypes),
    /// `voice_check.start` (protocol 1.142).
    VoiceCheckStarted(VoiceCheckStarted),
    /// `voice_check.apply` (protocol 1.142).
    VoiceCheckApplied(VoiceCheckApplied),
    /// `voice_check.status` (protocol 1.142).
    VoiceCheckStatus(VoiceCheckStatusInfo),
    /// `device_send.list` (protocol 1.149).
    DeviceSends(DeviceSendList),
    /// `browser_panel.list` (protocol 1.174).
    BrowserPanels(BrowserPanelList),
    /// `browser_panel.add` (protocol 1.174).
    BrowserPanelAdded(BrowserPanelAdded),
    /// `source.types` (protocol 1.130).
    SourceTypes(SourceTypeList),
    /// `source.field_options` (protocol 1.130).
    FieldOptions(FieldOptionList),
    /// `project.export` (protocol 1.58).
    ProjectExported(ProjectExported),
    /// `recording.render_cursor` (protocol 1.168).
    CursorRenderQueued(CursorRenderQueued),
    /// `item.remove`, `global.remove` (protocol 1.10).
    ItemRemoved(ItemRemoved),
    /// `scene.remove` (protocol 1.153).
    SceneRemoved(SceneRemoved),
    /// `output.profiles`.
    Profiles(ProfileList),
    /// `record.start`, `record.start_to_file`.
    RecordStarted(RecordStarted),
    /// `record.start`, `record.stop`, `stream.start` and `stream.stop` with
    /// `canvas: "all"` (protocol 1.42); `record.pause`, `record.resume` and
    /// `record.pause_toggle` with `canvas: "all"` (protocol 1.61).
    Outputs(OutputsResult),
    /// `record.status` for a canvas other than the main one (protocol 1.29).
    RecordCanvasStatus(Snapshot<CanvasRecordState>),
    /// `record.status`.
    RecordStatus(Snapshot<RecordState>),
    /// `record.estimate` (protocol 1.53).
    RecordEstimate(EstimateAnswer),
    /// `stream.start`.
    StreamStarted(StreamStarted),
    /// `stream.status` for a canvas other than the main one (protocol 1.29).
    StreamCanvasStatus(Snapshot<CanvasStreamState>),
    /// `stream.status`.
    StreamStatus(Snapshot<StreamState>),
    /// `stream.destinations` (protocol 1.74).
    StreamDestinations(crate::types::StreamDestinations),
    /// `vcam.status` (protocol 1.12).
    VcamStatus(Snapshot<VcamStatus>),
    /// `replay.status` (protocol 1.27).
    ReplayStatus(Snapshot<ReplayStatus>),
    /// `protection.status` (protocol 1.49).
    ProtectionStatus(Snapshot<ProtectionStatus>),
    /// `system.info` (protocol 1.154, ADR-0262).
    SystemInfo(crate::types::SystemInfo),
    /// `permissions.status` (protocol 1.158, ADR-0141 decision 13).
    PermissionsStatus(crate::types::PermissionsStatus),
    /// `calibration.status` (protocol 1.55).
    CalibrationStatus(Snapshot<CalibrationState>),
    /// `sync.measure_start` (protocol 1.66).
    SyncMeasureStarted(SyncMeasureStarted),
    /// `sync.devices` (protocol 1.66).
    SyncDevices(SyncDeviceList),
    /// Every `media.*` method (protocol 1.83).
    MediaState(MediaStateInfo),
    /// `sync.apply_to_device_sources` (protocol 1.66).
    SyncAppliedToDeviceSources(SyncAppliedToDeviceSources),
    /// `monitor.status` (protocol 1.30).
    MonitorStatus(Snapshot<MonitorStatus>),
    /// `monitor.devices` (protocol 1.30).
    MonitorDevices(MonitorDeviceList),
    /// `loudness.status` (protocol 1.47).
    LoudnessStatus(LoudnessStatus),
    /// `settings.get`, `settings.set`.
    Settings(Snapshot<Settings>),
    /// `profile.list`, `collection.list` (protocol 1.4).
    Library(Library),
    /// `import.obs.scan` (protocol 1.82).
    ObsScan(crate::types::ObsScan),
    /// `import.obs.check` (protocol 1.82).
    ObsCheck(crate::types::ObsCheck),
    /// `import.obs.run` (protocol 1.82).
    ObsRun(crate::types::ObsRun),
    /// `events.subscribe`.
    Subscribed(Subscribed),
    /// `tokens.list`.
    Tokens(TokenList),
    /// `tokens.create`.
    TokenCreated(TokenCreated),
    /// Methods with nothing to return: `source.delete`, `edit.undo`, `edit.redo`,
    /// `record.stop`, `record.pause`, `record.resume`, `record.pause_toggle` (one canvas), `stream.stop`, `vcam.start`, `vcam.stop`, `replay.arm`, `replay.disarm`, `replay.save`, the `monitor.set_*` methods, `source.set_monitor`, `marker.remove`, `events.unsubscribe`, `tokens.revoke`,
    /// `profile.switch`, `collection.switch`, and the protocol 1.6 edits other than
    /// `scene.add` and `item.add`.
    Done(Empty),
}
