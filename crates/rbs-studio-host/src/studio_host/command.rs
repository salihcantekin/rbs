//! What the window asks the control thread: Command and the requests it carries (ADR-0159 decision 8).

use super::*;

/// What the UI asks the studio to do.
#[derive(Debug, Clone)]
pub enum Command {
    /// A source's volume, a linear factor from 0 to 1 (ADR-0059). A live control: not
    /// on the undo stack, and it reaches the mixer without rebinding the scene. The
    /// window's fader: while the program scene keeps its own levels and places the
    /// source, that scene's level changes instead (ADR-0091 decision 5).
    SetSourceVolume {
        /// The source.
        id: SourceId,
        /// From 0 to 1.
        volume: f32,
    },
    /// Mute or unmute a source's sound (ADR-0059). A live control: not on the undo
    /// stack. In Own levels, as [`Command::SetSourceVolume`], the scene's mute.
    SetSourceMuted {
        /// The source.
        id: SourceId,
        /// Muted.
        muted: bool,
    },
    /// The Mixer panel is shown (`true`) or hidden. Meters stay on while a control
    /// client subscribes to `audio.levels` (ADR-0143 R2).
    SetMetersUi(bool),
    /// Probe video and audio encoders once and publish the list. Sent before output
    /// settings are shown.
    EnsureEncoders,
    /// Turns a scene's Own levels on (`own` true, copying what is heard) or puts it
    /// back in Shared levels (ADR-0091, `scene.audio.own` / `scene.audio.shared`). One
    /// undo step; a refusal comes back as [`Update::Error`].
    SetSceneOwnLevels {
        /// The scene.
        scene: SceneId,
        /// Own levels on.
        own: bool,
    },
    /// Removes a scene's own level for one source (`scene.audio.reset_source`).
    ResetSceneLevel {
        /// The scene.
        scene: SceneId,
        /// The source.
        source: SourceId,
    },
    /// Arranges the scene the vertical canvas shows (`canvas.auto_layout`, protocol
    /// 1.44). One undo step; a refusal comes back as [`Update::Error`].
    AutoLayoutVertical(rbs_api::request::VerticalLayout),
    /// The vertical canvas's size (`canvas.set_vertical_size`, protocol 1.44): its
    /// compositor restarts, [`Update::Vertical`] answers.
    SetVerticalSize(Size),
    /// The canvas's master volume, a linear factor from 0 to 1 (ADR-0081). A live
    /// control like a source's volume: not on the undo stack, no rebind.
    SetMasterVolume {
        /// From 0 to 1.
        volume: f32,
    },
    /// Mute or unmute the canvas's master (ADR-0081). A live control.
    SetMasterMuted {
        /// Muted.
        muted: bool,
    },
    /// Show loudness on or off (`loudness.set_enabled`, ADR-0092), saved.
    SetLoudnessShown(bool),
    /// The loudness target (LUFS) and true-peak limit (dBTP), saved (`settings.set`
    /// `loudness`, protocol 1.59).
    SetLoudnessSettings {
        /// LUFS.
        target: f32,
        /// dBTP.
        true_peak_limit: f32,
    },
    /// Hide a source from the Mixer or show it again (ADR-0080). A live view choice like
    /// the mute: not on the undo stack; the sound is untouched.
    SetSourceMixerHidden {
        /// The source.
        id: SourceId,
        /// Hidden from the Mixer.
        hidden: bool,
    },
    /// Apply a built-in look to a source's item and filters (ADR-0075; one undo step).
    ApplyLook {
        /// The source.
        source: SourceId,
        /// Its selected placement, whose style the look sets (ADR-0189); `None` for
        /// the source's first item in the edited scene.
        item: Option<ItemId>,
        /// The look's id (`builtin:...`).
        look: String,
    },
    /// Add a built-in sample picture to the scene being edited: a background below
    /// everything, a frame above it (ADR-0074, ADR-0075; one undo step).
    AddSample {
        /// The sample's id (`rbs_sources::still::SAMPLES`).
        sample: String,
    },
    /// Show values on the running filter without changing the collection (a slider
    /// drag, ADR-0062 decision 3).
    PreviewFilter {
        /// The filter.
        filter: FilterId,
        /// Every field's value.
        values: rbs_filters::Values,
    },
    /// Put the collection's values back on the running filter (a cancelled drag).
    RestoreFilter(FilterId),
    /// Open the Measure sync offset window for a source (ADR-0126); answered with
    /// [`Update::SyncMeasure`].
    OpenSyncMeasure(SourceId),
    /// The Measure window closed: a measurement it started is cancelled.
    CloseSyncMeasure,
    /// Grab small pictures of the listed targets of `kind`, two at a time off the control
    /// thread, one [`Update::Thumbnail`] each (ADR-0077). A newer request or
    /// [`Command::StopThumbnails`] makes older work stop at its next item.
    GrabThumbnails {
        /// The source kind whose adapters are asked.
        kind: SourceKind,
        /// (adapter, target) of each row, in the order wanted.
        rows: Vec<(String, String)>,
        /// The largest picture wanted, in pixels.
        max: (u32, u32),
    },
    /// The target list closed: stop grabbing and forget the pictures.
    StopThumbnails,
    /// Ask for what the Source settings window shows ([`Update::SourceSettings`]) and
    /// its region preview. `true`: the user asked to show a window or application the
    /// OS does not draw now for the picture (`region_grab_shown`, ADR-0212); only the
    /// preview is grabbed again.
    OpenSourceSettings(SourceId, bool),
    /// The Source settings window closed: drop a late region preview.
    CloseSourceSettings,
    /// Ask for the windows on the display a source captures, to crop it to one of
    /// them (ADR-0210); answered by [`Update::WindowAreas`].
    ListWindowAreas(SourceId),
    /// A message to a browser source's running page: reload it, or run a script
    /// (ADR-0132 decision 5, ADR-0149 decision 3). A reload of a page that does not
    /// run is the `source.reload` call.
    BrowserControl {
        /// The browser source.
        id: SourceId,
        /// What to send.
        message: rbs_browser_ipc::control::Control,
    },
    /// Ask for what the Reset source (`paste` false) or Paste attributes dialog shows
    /// ([`Update::Attributes`]).
    OpenAttributes {
        /// The source right-clicked.
        source: SourceId,
        /// Its selected placement (ADR-0189); `None` for its first item.
        item: Option<ItemId>,
        /// Paste attributes.
        paste: bool,
    },
    /// Put a scene on air (a cut); in studio mode, make it the preview scene instead
    /// (ADR-0061). A live action: not on the undo stack (ADR-0021).
    SwitchScene(SceneId),
    /// Enter (`true`) or leave studio mode (ADR-0061): the preview scene starts as the
    /// program scene. A live action.
    SetStudioMode(bool),
    /// Whether a transition also puts the old program scene in preview (ADR-0098; the
    /// app setting `swap_after_transition`, off by default).
    SetSwapAfterTransition(bool),
    /// The vertical canvas's recording settings as saved (`None`: it uses the main
    /// ones). Sent at start and after each change.
    SetVerticalProfile(Option<RecordProfile>),
    /// The vertical canvas's stream settings as saved (`None`: none saved). Sent at
    /// start and after each change.
    SetVerticalStreamProfile(Option<StreamProfile>),
    /// The output profile's stream destinations (ADR-0127 decision 1): the next Go
    /// live of each canvas sends to every enabled, configured one. `true`: the section
    /// did not load, so streaming counts as available (ADR-0148 decision 1).
    SetStreamDestinations(Destinations, bool),
    /// The output profile's Separate files settings: whether Record and
    /// `record.start` without `iso` write the separate files (ADR-0086 decision 4),
    /// and the hardware limit policy (ADR-0087 decision 5). Sent at start and after
    /// each change.
    SetSeparateFiles(SeparateFiles),
    /// Which pictures the window shows. `main`: the main window shows its program or
    /// preview-scene picture (not minimised, not covered, not hidden, a panel open);
    /// without it the pictures rest after a grace (ADR-0223). `vertical`: the vertical
    /// canvas's panel shows (ADR-0093 decision 7); its picture runs only while it shows,
    /// so a closed panel costs nothing. Kept while there is no vertical canvas, for the
    /// next one.
    SetPictures {
        /// The main window shows its pictures.
        main: bool,
        /// The vertical canvas's panel shows.
        vertical: bool,
        /// A Scenes panel shows its Grid view (ADR-0251 decision 6): its remembered
        /// pictures are taken. Never counts toward `main` or `vertical`.
        grid: bool,
    },
    /// Open projector `id` (chosen by the UI) of a canvas (ADR-0125 decision 2): a
    /// picture of that canvas at its full size, only while it is open. Answered with
    /// [`Update::Projector`]. An `id` already open is moved to `canvas`.
    OpenProjector {
        /// The UI's id for it.
        id: u32,
        /// Whose program it shows.
        canvas: OutputCanvas,
    },
    /// Close projector `id`: its picture goes. Unknown ids change nothing.
    CloseProjector(u32),
    /// Open the Interact window of a browser source (ADR-0132 decision 6): its page is
    /// held at Shown and the UI gets an [`Update::Interact`].
    OpenInteract(SourceId),
    /// Close the Interact window of a browser source.
    CloseInteract(SourceId),
    /// The recording settings as saved: what `record.start` uses for control API
    /// clients and `settings.get` shows. Sent at start and after each change.
    SetProfile(RecordProfile),
    /// The virtual camera as Settings › Virtual camera knows it: what `vcam.start` and
    /// `vcam.status` use for control API clients. Sent at start and after each change.
    SetVirtualCamera(CameraSetup),
    /// The replay buffer's settings as saved (ADR-0088): used when it arms. Sent at
    /// start and after each change; a buffer that runs keeps the settings it started
    /// with until it is armed again.
    SetReplay(crate::replay_settings::ReplaySetup),
    /// A manual marker in every running recording (`marker.add`, ADR-0089 decision
    /// 1); answered with [`Update::Markers`], or [`Update::Error`] when refused.
    AddMarker,
    /// Remove these markers, each a recording's canvas and the marker's index (the
    /// marker notice's Undo); answered with [`Update::Markers`].
    RemoveMarkers(Vec<(OutputCanvas, u32)>),
    /// Pause every running recording, or resume them all when none runs unpaused
    /// (`record.pause_toggle`, ADR-0124); answered with [`Update::RecordPause`], or
    /// [`Update::Error`] when refused.
    PauseRecording,
    /// Hold every live stream, or resume them all when every one is held
    /// (`stream.hold_toggle`, ADR-0124); answered with [`Update::StreamHold`], or
    /// [`Update::Error`] when refused.
    HoldStream,
    /// Break (`output.break_toggle`, ADR-0124 decision 15): hold every live stream and
    /// pause every recording, or resume them all.
    Break,
    /// The stream settings as saved: what `stream.start` uses for control API clients.
    /// Sent at start and after each change.
    SetStreamProfile(StreamProfile),
    /// Save the stream key in the key store (`None` removes it); answered with
    /// [`Update::StreamKey`].
    SaveStreamKey(Option<Secret>),
    /// The key store account of the output profile in use ([`stream_key::account`]):
    /// where Go live, `stream.start` and [`Command::SaveStreamKey`] read and write the
    /// key from now on. Sent when the user switches output profiles.
    SetKeyAccount(String),
    /// Save the vertical stream's key (`None` removes it) under the vertical account
    /// ([`stream_key::vertical_account`]); answered with [`Update::VerticalStreamKey`].
    SaveVerticalStreamKey(Option<Secret>),
    /// Save the key of stream destination `id` (`None` removes it) under its account
    /// ([`crate::stream_destinations::key_account`], ADR-0127 decision 1); answered
    /// with [`Update::DestinationKey`].
    SaveDestinationKey(u32, Option<Secret>),
    /// Start destination `.0` again while its canvas streams, from the live chip's
    /// list (ADR-0127 decision 17): `stream.destination.start`.
    StartDestination(u32),
    /// Stop destination `.0` while the others go on: `stream.destination.stop`.
    StopDestination(u32),
    /// Remove the key saved for a deleted output profile's account (ADR-0051 decision
    /// 5). A failure is reported with [`Update::Error`].
    RemoveStreamKey(String),
    /// Save an imported stream key under a new output profile's account (ADR-0131
    /// decision 5). A failure is reported with [`Update::Error`].
    SaveImportedKey(String, Secret),
    /// Run another scene collection (Scene collection menu): the studio restarts with
    /// it, as for a canvas change, and its first canvas's program scene is shown.
    /// Refused while recording or streaming. Changes are saved through `autosave` from
    /// now on. Always answered with [`Update::Canvas`] and then
    /// [`Update::CollectionSwitched`] carrying `seq`; on a refusal or failure the
    /// collection that ran keeps running.
    SwitchCollection {
        /// The caller's number for this request.
        seq: u64,
        /// The collection.
        collection: Box<SceneCollection>,
        /// Saves it after every change; `None`: changes are not saved.
        autosave: Option<CollectionSaver>,
    },
    /// The output profiles and scene collections with the ones in use, for
    /// `profile.list` and `collection.list`. Sent at start and after every change of
    /// the libraries or of the ones in use; after an [`Update::SwitchRequested`] once
    /// the switch is done or refused (for an output profile after its settings and
    /// key account were sent, for a scene collection after the studio answered).
    SetLibrary {
        /// The output profiles.
        profiles: api::Library,
        /// The scene collections.
        collections: api::Library,
        /// The `seq` of the [`Update::SwitchRequested`] this answers, if any.
        answered: Option<u64>,
    },
    /// Read the OS permission statuses ([`Update::Permissions`], ADR-0141). Fast, never
    /// prompts.
    ReadPermissions,
    /// Add source's picker entry (`source.targets` row with `picker`): asks the OS
    /// permission first when needed, then runs the OS picker of `adapter` on a
    /// thread and adds what the user chooses (ADR-0168 decision 1). The picker needs
    /// the person at this computer, so a client cannot ask for it.
    PickSource {
        /// The kind (a display or a window).
        kind: SourceKind,
        /// The adapter whose picker runs.
        adapter: String,
    },
    /// Show the OS prompt for a permission kind on a worker thread (ADR-0141 decision
    /// 4); [`Update::Permissions`] follows when it is answered. Ignored while a prompt
    /// for the kind is showing.
    RequestPermission(PermissionKind),
    /// A control API command from the window (ADR-0163 decision 1): run as a remote
    /// call is, with the same checks, handler, events and logging, but without the
    /// caller checks, because the window is the person at this computer (decision 3).
    Api {
        /// The command.
        call: Box<rbs_api::Command>,
        /// How the window wants the answer.
        reply: ApiReply,
    },
}

/// How [`Command::Api`] answers the window (ADR-0163 decision 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApiReply {
    /// A refusal shows as [`Update::Error`]; state comes back through the usual
    /// updates.
    Shown,
    /// A refusal is logged and not shown: high-rate live input, and refusals the
    /// window ignores (Undo with nothing to undo).
    Quiet,
    /// As [`ApiReply::Shown`], except a refusal of this kind, which is logged and
    /// not shown: Undo with nothing to undo is `conflict`, a refused step is shown.
    QuietIf(rbs_api::ErrorKind),
    /// As [`ApiReply::Shown`], and [`Update::ApiAnswer`] with this ticket carries the
    /// result, a refusal or a caught panic included.
    Ticket(u64),
    /// As [`ApiReply::Ticket`], but a refusal is not shown: the window handles the
    /// answer itself (the font list while it is being read).
    QuietTicket(u64),
}

/// A video encoder the user can pick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncoderInfo {
    /// Its adapter id.
    pub id: String,
    /// Its name in the UI.
    pub name: String,
    /// What its quality settings can be, from its capabilities.
    pub options: EncoderOptions,
}

/// The quality settings a video encoder takes, from its probed capabilities
/// (`docs/specs/output-ports.md`), so the settings offer only what it can do.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EncoderOptions {
    /// `codec.video.rate_control` values: `cbr`, `cbr_padded`, `vbr`,
    /// `constant_quality`.
    pub rate_controls: Vec<String>,
    /// H.264 profile names (`high`, `main`, `baseline`) from `codec.video.profiles`.
    pub h264_profiles: Vec<String>,
    /// `codec.video.b_frames.max`: a bound every listed codec honours.
    pub b_frames_max: u32,
    /// Each listed codec's own bound (ADR-0219 decision 3: its
    /// `codec.video.b_frames.max.<codec>`, else `b_frames_max`), by codec name.
    pub b_frames_by_codec: Vec<(String, u32)>,
    /// `cbr_padded` is listed: CBR can be padded with filler data.
    pub cbr_padding: bool,
    /// `codec.video.encode` values (`h264`, `hevc`). Empty when the probe said nothing.
    pub codecs: Vec<String>,
}

impl EncoderOptions {
    /// Reads them from a capability set.
    pub fn from_caps(caps: &CapabilitySet) -> Self {
        let set = |key| match caps.get(key) {
            Some(CapabilityValue::Set(v)) => v.to_vec(),
            _ => Vec::new(),
        };
        Self {
            rate_controls: set(&codec_caps::VIDEO_RATE_CONTROL),
            h264_profiles: set(&codec_caps::VIDEO_PROFILES)
                .iter()
                .filter_map(|p| p.strip_prefix("h264.").map(str::to_owned))
                .collect(),
            b_frames_max: match caps.get(&codec_caps::VIDEO_B_FRAMES_MAX) {
                Some(CapabilityValue::Int(n)) => u32::try_from(*n).unwrap_or(0),
                _ => 0,
            },
            b_frames_by_codec: set(&codec_caps::VIDEO_ENCODE)
                .into_iter()
                .map(|c| {
                    let n = codec_caps::b_frames_max(caps, &c);
                    (c, n)
                })
                .collect(),
            cbr_padding: set(&codec_caps::VIDEO_RATE_CONTROL)
                .iter()
                .any(|r| r == "cbr_padded"),
            codecs: set(&codec_caps::VIDEO_ENCODE),
        }
    }

    /// The most B-frames a session of `codec` (a `codec.video.encode` name) uses:
    /// its own bound, else [`Self::b_frames_max`] (ADR-0219).
    pub fn b_frames_for(&self, codec: &str) -> u32 {
        self.b_frames_by_codec
            .iter()
            .find(|(c, _)| c == codec)
            .map_or(self.b_frames_max, |(_, n)| *n)
    }

    /// What any of `all` can do: the choice when the encoder is picked automatically.
    pub fn union<'a>(all: impl IntoIterator<Item = &'a EncoderOptions>) -> Self {
        let mut u = EncoderOptions::default();
        for o in all {
            for r in &o.rate_controls {
                if !u.rate_controls.contains(r) {
                    u.rate_controls.push(r.clone());
                }
            }
            for p in &o.h264_profiles {
                if !u.h264_profiles.contains(p) {
                    u.h264_profiles.push(p.clone());
                }
            }
            u.b_frames_max = u.b_frames_max.max(o.b_frames_max);
            // Resolved per encoder first (in `from_caps`), then the largest per codec.
            for (codec, n) in &o.b_frames_by_codec {
                match u.b_frames_by_codec.iter_mut().find(|(c, _)| c == codec) {
                    Some((_, most)) => *most = (*most).max(*n),
                    None => u.b_frames_by_codec.push((codec.clone(), *n)),
                }
            }
            u.cbr_padding |= o.cbr_padding;
            for c in &o.codecs {
                if !u.codecs.contains(c) {
                    u.codecs.push(c.clone());
                }
            }
        }
        u
    }
}

/// Where and how to record.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordRequest {
    /// The file, absolute. Its folder is created; an existing file is not replaced.
    pub path: PathBuf,
    /// The container.
    pub container: ContainerId,
    /// The video encoder's adapter id: only this one is used. `None`: the best one.
    pub encoder: Option<String>,
    /// Video encoding: rate control, keyframes, profile, preset, B-frames, padding.
    /// `None`: audio only, no picture encoder.
    pub video: Option<VideoSettings>,
    /// Audio bitrate in bit/s. Zero for PCM and FLAC.
    pub audio_bitrate_bps: u64,
    /// Sample width when `video` is `None`: PCM 16, 24 or 32 (float), FLAC 16 or 24.
    /// `None` is 16-bit.
    pub bit_depth: Option<u16>,
    /// Encoded picture size (ADR-0102). `None`: this output's canvas.
    pub size: Option<(u32, u32)>,
    /// Write the separate files of the sources marked to record separately
    /// (ADR-0086). Only the main canvas's recording has them.
    pub iso: bool,
    /// Write an editor project when it stops (ADR-0089 decision 10). Also what makes
    /// the master keep its timing for the manifest; `None` adds no work (P13).
    pub editor_project: Option<crate::record_profile::EditorProject>,
    /// The reaction-time offset and the automatic markers (ADR-0089 decision 3).
    pub markers: crate::record_profile::MarkerSettings,
    /// The bus of track 1, by name (ADR-0170 decision 3).
    pub audio_bus: String,
    /// The buses of tracks 2 and later, in order; empty for one track.
    pub more_tracks: Vec<String>,
    /// RBS named the file: a take that writes files beside its master goes into a
    /// folder of its own (ADR-0255 decision 6). False for an exact path the caller
    /// gave (`record.start_to_file`), which is kept as given.
    pub take_folder: bool,
}

/// Marks every non-zero undo gesture the window sends (ADR-0164 decision 2); the
/// host clears it from every other caller's gestures, so the two never join a step.
pub const WINDOW_GESTURE: u64 = 1 << 63;

/// A change to a source's separate-file marks (`source.set_record_separately`): an
/// absent field keeps the source's value.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RecordPatch {
    /// The main feed: the picture of a picture source, the sound otherwise.
    pub enabled: Option<bool>,
    /// The picture.
    pub video: Option<bool>,
    /// The sound.
    pub audio: Option<bool>,
    /// The picture's form; `Image` only for a still source.
    pub video_as: Option<VideoAs>,
}

impl RecordPatch {
    /// The main feed on or off (the Properties switch, protocol 1.46).
    pub fn enabled(on: bool) -> Self {
        Self {
            enabled: Some(on),
            ..Self::default()
        }
    }

    /// The `source.set_record_separately` call for `source` (the window sends it
    /// through `Command::Api`, ADR-0163).
    pub fn call(self, source: SourceId) -> rbs_api::Command {
        rbs_api::Command::SourceSetRecordSeparately(rbs_api::request::SetRecordSeparately {
            source: source.get(),
            enabled: self.enabled,
            video: self.video,
            audio: self.audio,
            video_as: self.video_as.map(|form| match form {
                VideoAs::Video => rbs_api::request::VideoAs::Video,
                VideoAs::Image => rbs_api::request::VideoAs::Image,
                _ => rbs_api::request::VideoAs::Auto,
            }),
        })
    }

    pub(super) fn from_api(p: &rbs_api::request::SetRecordSeparately) -> Self {
        Self {
            enabled: p.enabled,
            video: p.video,
            audio: p.audio,
            video_as: p.video_as.map(|form| match form {
                rbs_api::request::VideoAs::Auto => VideoAs::Auto,
                rbs_api::request::VideoAs::Video => VideoAs::Video,
                rbs_api::request::VideoAs::Image => VideoAs::Image,
            }),
        }
    }
}
