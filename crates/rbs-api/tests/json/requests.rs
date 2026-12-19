//! Every request, built in parts so no function grows past the size ceiling.

use super::samples::browser_events;
use super::*;

fn engine() -> AddOnRef {
    AddOnRef {
        id: "org.rbs.browser-engine".into(),
    }
}
pub fn every_request() -> Vec<Request> {
    let c = Request::Command;
    let mut all = vec![
        Request::Hello(Hello {
            protocols: vec!["1.0".into()],
            client: ClientInfo::new("deck", "2.1"),
        }),
        Request::Authenticate(Authenticate {
            token: "rbs1_x".into(),
        }),
        Request::Describe(Default::default()),
        Request::Unsubscribe(Unsubscribe {
            topics: vec![Topic::AudioLevels],
        }),
        c(Command::StudioGet),
        c(Command::SourceList),
        c(Command::SourceTargets(TargetsParams {
            type_id: Default::default(),
            kind: Some(SourceKind::Window),
        })),
        c(Command::SourceSetText(SetText {
            source: 4,
            text: "Bye".into(),
        })),
        c(Command::TextFonts),
        c(Command::SourceSetCompanionAudio(SetCompanionAudio {
            source: 4,
            enabled: true,
        })),
        c(Command::SourceDelete(SourceRef { source: 4 })),
        c(Command::ItemSetStyle(SetItemStyle {
            gesture: 0,
            item: 7,
            style: style(),
            canvas: OutputCanvas::Main,
        })),
        c(Command::ItemSetScroll(SetItemScroll {
            gesture: 0,
            item: 7,
            scroll: Some(every_scroll_field()),
            canvas: OutputCanvas::Vertical,
        })),
        c(Command::ItemSetScroll(SetItemScroll {
            gesture: 0,
            item: 7,
            scroll: None,
            canvas: OutputCanvas::Main,
        })),
        c(Command::ItemScrollPause(ScrollItem {
            item: 7,
            canvas: OutputCanvas::Main,
        })),
        c(Command::ItemScrollResume(ScrollItem {
            item: 7,
            canvas: OutputCanvas::Vertical,
        })),
        c(Command::ItemScrollRestart(ScrollItem {
            item: 7,
            canvas: OutputCanvas::Main,
        })),
        c(Command::ItemScrollSpeed(SetScrollSpeed {
            item: 7,
            speed: 240.0,
            canvas: OutputCanvas::Main,
        })),
        c(Command::ItemSetCrop(SetItemCrop {
            gesture: 0,
            item: 7,
            crop: [760, 180, 760, 180],
            keep_scale: false,
            canvas: OutputCanvas::Vertical,
        })),
        c(Command::CanvasAutoLayout(CanvasAutoLayout {
            canvas: OutputCanvas::Vertical,
            mode: VerticalLayout::Stack,
            scene: Some(2),
        })),
        c(Command::CanvasSetVerticalSize(SetVerticalSize {
            width: 1440,
            height: 2560,
        })),
        c(Command::SceneList),
        c(Command::SceneAdd(AddScene { name: None })),
        c(Command::SceneRemove(SceneRef { scene: 2 })),
        c(Command::SceneRename(RenameScene {
            scene: 2,
            name: "Game".into(),
        })),
        c(Command::SceneSetActive(SetSceneActive {
            scene: 2,
            active: false,
        })),
        c(Command::SceneStep(StepScene { step: -1 })),
        c(Command::ScenePosition(ScenePosition { n: 3 })),
        c(Command::SceneDuplicate(DuplicateScene {
            scene: 2,
            sources: Default::default(),
        })),
        c(Command::SceneDuplicate(DuplicateScene {
            scene: 2,
            sources: DuplicateSources::Copied,
        })),
        c(Command::SourceDuplicate(SourceInScene {
            source: 3,
            item: Some(7),
            scene: Some(2),
            canvas: OutputCanvas::Main,
        })),
        c(Command::SourceReset(ResetSource {
            source: 3,
            item: Some(7),
            scene: None,
            canvas: OutputCanvas::Vertical,
            groups: Some(vec!["crop".into(), "sound".into()]),
        })),
        c(Command::SourceCopyAttributes(SourceInScene {
            source: 3,
            item: None,
            scene: None,
            canvas: OutputCanvas::Main,
        })),
        c(Command::SourceAttributesClipboard),
        c(Command::SourcePasteAttributes(PasteAttributes {
            items: vec![4, 5],
            groups: vec!["video_filters".into()],
            filters: FilterPasteMode::Append,
            canvas: OutputCanvas::Main,
        })),
        c(Command::SceneSwitch(SwitchScene {
            kind_id: None,
            scene: 0,
            kind: Some(TransitionKind::Fade),
            duration_ms: Some(1000),
        })),
        c(Command::CollectionSetTransition(SetCollectionTransition {
            kind: Some(TransitionKind::Cut),
            swipe: Some(SwipeTransition {
                duration_ms: 250,
                easing: GlideEasing::Linear,
                direction: SwipeDirection::Up,
            }),
            ..SetCollectionTransition::default()
        })),
        c(Command::CanvasTransitionProgress(
            rbs_api::request::TransitionProgress {
                canvas: None,
                t: 0.5,
            },
        )),
        c(Command::SceneSetTransition(
            rbs_api::request::SetSceneTransition {
                kind_id: None,
                scene: 2,
                transition: Some(rbs_api::types::SceneTransition {
                    kind: Some(TransitionKind::Swipe),
                    duration_ms: Some(400),
                }),
            },
        )),
        c(Command::SourceRename(RenameSource {
            source: 3,
            name: "Webcam".into(),
        })),
        c(Command::SourceSetVolume(SetSourceVolume {
            source: 3,
            volume: 0.25,
        })),
        c(Command::SourceSetMuted(SetSourceMuted {
            source: 3,
            muted: true,
        })),
        c(Command::SourceSetMixerHidden(SetSourceMixerHidden {
            source: 3,
            hidden: true,
        })),
        c(Command::CanvasSetMasterVolume(SetMasterVolume {
            volume: 0.5,
        })),
        c(Command::CanvasAddVertical(AddVerticalCanvas {
            width: Some(720),
            height: Some(1280),
            follow: Some(false),
            layout: Some(VerticalLayout::Stack),
        })),
    ];
    all.extend(requests_part_1());
    all.extend(requests_part_2());
    all.extend(requests_part_3());
    all.extend(edit_apply_requests());
    all.extend(show_style_requests());
    all.extend(super::transforms::requests());
    all.extend(super::media::requests());
    all
}

fn requests_part_1() -> Vec<Request> {
    let c = Request::Command;
    let all = vec![
        c(Command::CanvasRemoveVertical(Empty {})),
        c(Command::CanvasSetMasterMuted(SetMasterMuted {
            muted: true,
        })),
        c(Command::ItemAdd(AddItem {
            source: 3,
            scene: None,
        })),
        c(Command::SceneSources(SceneRef { scene: 2 })),
        c(Command::CanvasSetPreview(SetPreview { scene: Some(2) })),
        c(Command::CanvasTransition(TransitionOnce::default())),
        c(Command::SourceSetActive(SetSourceActive {
            source: 3,
            active: false,
        })),
        c(Command::LookList),
        c(Command::LookApply(ApplyLook {
            source: 3,
            look: "builtin:warm".into(),
            item: Some(7),
        })),
        c(Command::SourceAddSample(AddSample {
            sample: "aurora".into(),
        })),
        c(Command::ItemSetBox(SetItemBox {
            source: 3,
            item: Some(7),
            position: [10.0, 20.0],
            size: [640.0, 360.0],
            gesture: 5,
            seq: 2,
            canvas: OutputCanvas::Vertical,
            scene: Some(4),
        })),
        c(Command::GlobalList),
        c(Command::GlobalAdd(AddGlobal { source: 3 })),
        c(Command::GlobalRemove(RemoveGlobal {
            source: 3,
            keep: true,
        })),
        c(Command::ItemSetShowFor(SetItemShowFor {
            item: 7,
            show_for_ms: Some(5_000),
        })),
        c(Command::ItemShow(ShowItem { item: 7 })),
        c(Command::EditUndo),
        c(Command::EditRedo),
        c(Command::OutputProfiles),
        c(Command::RecordStart(RecordStart {
            profile: "default".into(),
            canvas: None,
            iso: Some(false),
            acknowledge_heavy: Some(true),
            on_hardware_limit: Some(HardwareLimitPolicy::Skip),
        })),
        c(Command::RecordStart(RecordStart {
            profile: "default".into(),
            canvas: Some(OutputTarget::Vertical),
            iso: None,
            acknowledge_heavy: None,
            on_hardware_limit: None,
        })),
        c(Command::RecordEstimate(RecordStart {
            profile: "default".into(),
            canvas: Some(OutputTarget::All),
            iso: None,
            acknowledge_heavy: None,
            on_hardware_limit: None,
        })),
        c(Command::RecordStartToFile(RecordStartToFile {
            profile: "default".into(),
            path: "/videos/a.mkv".into(),
            canvas: None,
        })),
        c(Command::RecordStop(OnCanvases::default())),
        c(Command::RecordStatus(OnCanvas::default())),
        c(Command::StreamStart(OnCanvases::default())),
        c(Command::StreamStop(OnCanvases {
            canvas: Some(OutputTarget::Vertical),
        })),
        c(Command::RecordStop(OnCanvases {
            canvas: Some(OutputTarget::All),
        })),
        c(Command::RecordPause(OnCanvases::default())),
        c(Command::RecordResume(OnCanvases {
            canvas: Some(OutputTarget::Vertical),
        })),
        c(Command::RecordPauseToggle(OnCanvases {
            canvas: Some(OutputTarget::All),
        })),
        c(Command::StreamHold(StreamHold {
            canvas: None,
            picture: Some(HoldPicture::Black),
            scene: None,
            sound: None,
        })),
        c(Command::StreamResume(OnCanvases {
            canvas: Some(OutputTarget::All),
        })),
        c(Command::StreamHoldToggle(StreamHold::default())),
        c(Command::StreamSafeCut(OnCanvases::default())),
        c(Command::StreamSafeReturn(OnCanvases::default())),
        c(Command::StreamRestoreDelay(OnCanvases::default())),
        c(Command::StreamEndNow(OnCanvases::default())),
        c(Command::OutputBreakToggle),
        c(Command::OutputSetWithVertical(SetWithVertical {
            kind: OutputKind::Stream,
            on: false,
        })),
        c(Command::StreamStatus(OnCanvas::default())),
        c(Command::StreamDestinations(DestinationsOf::default())),
        c(Command::StreamDestinations(DestinationsOf {
            canvas: Some(OutputCanvas::Vertical),
        })),
        c(Command::StreamDestinationStart(DestinationRef { id: 2 })),
        c(Command::StreamDestinationStop(DestinationRef { id: 0 })),
        c(Command::StreamDestinationSetEnabled(
            SetDestinationEnabled {
                id: 3,
                enabled: false,
            },
        )),
        c(Command::ReplayStatus),
        c(Command::ProtectionStatus),
        c(Command::SystemInfo),
        c(Command::PermissionsStatus),
        c(Command::SourceSetMonitor(SetSourceMonitor {
            source: 3,
            monitor: MonitorMode::Also,
        })),
        c(Command::MonitorStatus),
        c(Command::MonitorDevices),
        c(Command::MonitorSetDevice(SetMonitorDevice {
            device: Some("play:{0.0.0.00000000}.{1234}".into()),
        })),
        c(Command::MonitorSetDevice(SetMonitorDevice { device: None })),
        c(Command::MonitorSetVolume(SetMonitorVolume { volume: 0.5 })),
        c(Command::MonitorSetSolo(SetMonitorSolo {
            sources: vec![3, 4],
        })),
        c(Command::LoudnessStatus),
        c(Command::LoudnessSetEnabled(SetLoudnessEnabled { on: true })),
        c(Command::LoudnessReset),
        c(Command::ReplayArm),
        c(Command::CalibrationRun(CalibrationRun {
            profile: "default".into(),
            canvas: None,
        })),
        c(Command::CalibrationRun(CalibrationRun {
            profile: "default".into(),
            canvas: Some(OutputTarget::Vertical),
        })),
        c(Command::CalibrationCancel),
        c(Command::CalibrationStatus),
        c(Command::ReplayDisarm),
        c(Command::ReplaySave(ReplaySave { seconds: None })),
        c(Command::ScreenshotTake),
        c(Command::AreaGet(rbs_api::request::AreaGet {
            item: 3,
            canvas: Default::default(),
        })),
        c(Command::AreaSet(rbs_api::request::SetArea {
            item: 3,
            scope: Some(rbs_api::request::AreaScope::Scene),
            insets: Some(Some([1, 2, 3, 4])),
            ..Default::default()
        })),
        c(Command::VcamStatus),
        c(Command::VcamStart),
        c(Command::VcamStop),
        c(Command::SettingsGet),
        c(Command::ProfileList),
        c(Command::ProfileSwitch(EntryRef {
            id: "default".into(),
        })),
        c(Command::CollectionList),
        c(Command::CollectionSwitch(EntryRef {
            id: "talk-show".into(),
        })),
        c(Command::CollectionSetGlide(SetCollectionGlide {
            duration_ms: 400,
            easing: GlideEasing::EaseInOut,
        })),
        c(Command::SourceSetGlide(SetSourceGlide {
            source: 3,
            glide: Some(Glide {
                duration_ms: 200,
                easing: GlideEasing::Linear,
            }),
        })),
    ];
    all
}

fn requests_part_2() -> Vec<Request> {
    let c = Request::Command;
    let all = vec![
        c(Command::SourceSetActivity(SetSourceActivity {
            source: 3,
            run: Some(ActivityRun::OnAir),
            on_return: None,
            linger_s: Some(5),
        })),
        c(Command::SourceGetActivity(SourceRef { source: 3 })),
        c(Command::SourceSetRegion(SetSourceRegion {
            source: 3,
            region: Some([10, 20, 30, 40]),
        })),
        c(Command::SourceGetRegion(SourceRef { source: 3 })),
        c(Command::SourceSetRecordSeparately(SetRecordSeparately {
            source: 3,
            enabled: Some(true),
            ..SetRecordSeparately::default()
        })),
        c(Command::SourceSetRecordSeparately(SetRecordSeparately {
            source: 3,
            video: Some(true),
            audio: Some(false),
            video_as: Some(rbs_api::request::VideoAs::Image),
            ..SetRecordSeparately::default()
        })),
        c(Command::MarkerAdd(rbs_api::request::MarkerAdd {
            label: Some("Good".into()),
            color: Some(rbs_api::request::MarkerColor::Red),
            canvas: Some(rbs_api::types::OutputTarget::All),
        })),
        c(Command::MarkerRemove(rbs_api::request::MarkerRemove {
            canvas: rbs_api::types::OutputCanvas::Vertical,
            index: 2,
        })),
        c(Command::ProjectExport(rbs_api::request::ProjectExport {
            recording: "take".into(),
            format: rbs_api::types::ProjectFormat::Fcpxml,
        })),
        c(Command::RecordingRenderCursor(
            rbs_api::request::RenderCursor {
                recording: "take".into(),
                size: Some(200),
            },
        )),
        c(Command::SourceSetChrome(SetSourceChrome {
            source: 3,
            chrome: Some(ChromeSpec {
                top: 40,
                right: 0,
                bottom: 0,
                left: 0,
                fill: ChromeFill::Fit,
            }),
        })),
        c(Command::SourceGetChrome(SourceRef { source: 3 })),
        c(Command::SourceFitChrome(FitChrome {
            source: 3,
            item: Some(7),
        })),
        c(Command::SourceResetChrome(SourceRef { source: 3 })),
        c(Command::SceneAudioGet(SceneRef { scene: 2 })),
        c(Command::SceneAudioSet(SetSceneLevel {
            scene: 2,
            source: 3,
            volume: Some(0.25),
            muted: None,
        })),
        c(Command::SceneAudioOwn(SceneRef { scene: 2 })),
        c(Command::SceneAudioShared(SceneRef { scene: 2 })),
        c(Command::SceneAudioResetSource(SceneSourceRef {
            scene: 2,
            source: 3,
        })),
        c(Command::SettingsSet(SettingsPatch {
            profiles: Some(vec![profile()]),
            canvas: Some(canvas()),
            ..settings::patch_rest()
        })),
        c(Command::EventsSubscribe(Subscribe {
            topics: vec![Topic::RecordState, Topic::AudioLevels],
            rates: BTreeMap::from([(Topic::AudioLevels, 20)]),
        })),
        c(Command::TokensList),
        c(Command::TokensCreate(CreateToken {
            name: "Stream Deck".into(),
            scopes: ScopeSet::PANEL,
            irreversible: Some(false),
        })),
        c(Command::TokensRevoke(TokenRef {
            name: "Stream Deck".into(),
        })),
        c(Command::ImportObsScan),
        c(Command::TextTimer(TextTimer {
            source: 3,
            action: TimerAction::Pause,
        })),
        c(Command::ImportObsCheck(ObsImport {
            collection: "Evening show".into(),
            profile: None,
            choose: None,
        })),
        c(Command::ImportObsRun(ObsImport {
            collection: "Evening show".into(),
            profile: Some("Advanced".into()),
            choose: Some(ObsImportChoice {
                scenes: Some(vec!["Main".into()]),
                stream_key: Some(false),
                ..ObsImportChoice::default()
            }),
        })),
        c(Command::FilterTypes(FilterTypesParams::default())),
        c(Command::FilterAdd(AddFilter {
            source: Some(3),
            bus: None,
            type_id: "org.rbs.filter.blur".into(),
            settings: Some(BTreeMap::from([("radius".to_owned(), json!(4.0))])),
        })),
        c(Command::FilterRemove(FilterRef { filter: 2 })),
        c(Command::FilterMove(MoveFilter {
            filter: 2,
            index: 0,
        })),
        c(Command::FilterSetEnabled(SetFilterEnabled {
            filter: 2,
            enabled: false,
        })),
        c(Command::FilterSetSettings(SetFilterSettings {
            filter: 2,
            settings: BTreeMap::from([("key_color".to_owned(), json!("#0000ff"))]),
        })),
        c(Command::FilterFlipLive(FlipFilterLive {
            filter: 2,
            key: "follow".to_owned(),
            value: None,
        })),
        c(Command::FilterFlipLive(FlipFilterLive {
            filter: 2,
            key: "follow".to_owned(),
            value: Some(true),
        })),
        c(Command::SourceSetSyncOffset(SetSourceSyncOffset {
            source: 3,
            offset_ms: -40,
        })),
        c(Command::SyncMeasureStart(SyncMeasureStart {
            source: 3,
            reference: None,
        })),
        c(Command::SyncMeasureStart(SyncMeasureStart {
            source: 3,
            reference: Some(4),
        })),
        c(Command::SyncMeasureCancel(SyncMeasureCancel {
            measurement: "1".into(),
        })),
        c(Command::SyncDevices),
        c(Command::SyncForgetDevice(SyncForgetDevice {
            key: DeviceKey {
                type_id: "org.rbs.source.audio-input".into(),
                adapter: "org.rbs.audio.test".into(),
                target: "a\"b".into(),
            },
        })),
        c(Command::SyncApplyToDeviceSources(
            SyncApplyToDeviceSources { source: 3 },
        )),
        c(Command::SourceRetarget(RetargetSource {
            source: 3,
            adapter: "org.rbs.capture.test".to_owned(),
            target: "window:7".to_owned(),
        })),
        c(Command::SourceReload(ReloadSource { source: 3 })),
        c(Command::BrowserReload(BrowserReload {
            source: 3,
            bypass_cache: true,
        })),
        c(Command::BrowserRunScript(BrowserRunScript {
            source: 3,
            script: Some("document.title = 'x'".to_owned()),
        })),
        c(Command::BrowserRunScript(BrowserRunScript {
            source: 3,
            script: None,
        })),
    ];
    all
}

fn requests_part_3() -> Vec<Request> {
    let c = Request::Command;
    let all = vec![
        c(Command::BrowserForgetSignIn(BrowserForgetSignIn {
            source: 3,
            restart: true,
        })),
        c(Command::BrowserInput(BrowserInput {
            source: 3,
            events: browser_events(),
        })),
        c(Command::SourceGetSettings(GetSourceSettings { source: 3 })),
        c(Command::SourceSetSettings(SetSourceSettings {
            gesture: 0,
            source: 3,
            settings: [
                ("fps".to_owned(), serde_json::json!(60)),
                ("cursor".to_owned(), serde_json::Value::Null),
            ]
            .into_iter()
            .collect(),
        })),
        c(Command::SettingsRecentTargets(TargetsParams {
            type_id: Default::default(),
            kind: Some(SourceKind::Window),
        })),
        c(Command::SettingsClearRecentTargets(TargetsParams {
            type_id: Default::default(),
            kind: Some(SourceKind::Window),
        })),
        c(Command::AddonList),
        c(Command::AddonInstall(engine())),
        c(Command::AddonCancel(engine())),
        c(Command::AddonClean(engine())),
        c(Command::AddonRemove(engine())),
        c(Command::AddonCheck),
    ];
    all
}

/// `item.set_show_style` (protocol 1.151, ADR-0252).
fn show_style_requests() -> Vec<Request> {
    let c = Request::Command;
    vec![
        c(Command::ItemSetShowStyle(SetItemShowStyle {
            item: 7,
            show_style: Some(rbs_api::types::ShowStyle {
                enter: rbs_api::types::ShowMotion {
                    kind: "fade".into(),
                    duration_ms: 300,
                    easing: GlideEasing::EaseInOut,
                    direction: SwipeDirection::Left,
                },
                exit: rbs_api::types::ShowMotion {
                    kind: "slide".into(),
                    duration_ms: 500,
                    easing: GlideEasing::Linear,
                    direction: SwipeDirection::Down,
                },
            }),
        })),
        c(Command::ItemSetShowStyle(SetItemShowStyle {
            item: 7,
            show_style: None,
        })),
    ]
}

/// `edit.apply` (protocol 1.164): operations in wire form, a reference to an answer.
fn edit_apply_requests() -> Vec<Request> {
    let c = Request::Command;
    vec![c(Command::EditApply(EditApply {
        label: "Interview".into(),
        operations: vec![
            EditOperation {
                method: "scene.add".into(),
                params: serde_json::json!({"name": "Interview"})
                    .as_object()
                    .cloned(),
            },
            EditOperation {
                method: "source.add".into(),
                params: serde_json::json!({
                    "kind": "text",
                    "scene": {"$from": 0, "field": "scene"},
                })
                .as_object()
                .cloned(),
            },
            EditOperation {
                method: "item.set_visible".into(),
                params: None,
            },
        ],
    }))]
}
