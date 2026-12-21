//! What a source picks: source kinds, capture targets and how a reopened window is found again.

use super::*;
use rbs_api::types::TargetPresence;

/// A kind of source the user can add. The UI names them with glossary terms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SourceKind {
    /// A whole display.
    Screen,
    /// One window.
    Window,
    /// The windows of one application on one display, with its menus (ADR-0212).
    /// Listed only where an adapter captures applications (macOS).
    Application,
    /// A camera or capture card.
    Camera,
    /// A microphone or line input.
    AudioInput,
    /// What the computer plays.
    SystemAudio,
    /// What one application plays.
    ApplicationAudio,
    /// A picture: a file or a built-in sample (ADR-0074). Not in [`SourceKind::ALL`]:
    /// it has no target to list; the Library adds it.
    Image,
    /// A solid colour or a gradient (ADR-0074). Not in [`SourceKind::ALL`].
    Color,
    /// A local video or animated picture (ADR-0108). Not in [`SourceKind::ALL`]:
    /// added with a path like [`SourceKind::Image`].
    Media,
    /// A local sound file (ADR-0277). Not in [`SourceKind::ALL`]: added with a path
    /// like [`SourceKind::Media`]. It has no control API short name (`type_id` only).
    AudioFile,
    /// A web page from the browser helper (ADR-0109). Not in [`SourceKind::ALL`].
    Browser,
    /// A text, drawn by the registered text renderer (ADR-0129). Not in
    /// [`SourceKind::ALL`]: it has no target; Add source adds "Text" at once.
    Text,
    /// The pictures of one folder, one after another (ADR-0171). Not in
    /// [`SourceKind::ALL`]: added with a folder path.
    Slideshow,
    /// Another RBS's guest share (ADR-0139). Not in [`SourceKind::ALL`]: added with
    /// `guest.source.add` and an invite code.
    Guest,
    /// An NDI sender on the local network (ADR-0229). Listed only when the user's NDI
    /// runtime is present on this computer.
    Ndi,
    /// A live picture and sound from an SRT sender (ADR-0275). Not in
    /// [`SourceKind::ALL`]: it has no target; Add source asks for its settings.
    /// It has no control API short name (`type_id` only).
    Srt,
}

impl SourceKind {
    /// Every kind, in the order the add-source picker lists them.
    pub const ALL: [SourceKind; 8] = [
        SourceKind::Screen,
        SourceKind::Window,
        SourceKind::Application,
        SourceKind::Camera,
        SourceKind::AudioInput,
        SourceKind::SystemAudio,
        SourceKind::ApplicationAudio,
        SourceKind::Ndi,
    ];

    /// The source type of this kind (a table, so a new kind adds a row, not an arm).
    pub fn type_id(self) -> NodeTypeId {
        const TYPES: [(SourceKind, &str); 17] = [
            (SourceKind::Screen, types::DISPLAY_SOURCE),
            (SourceKind::Window, types::WINDOW_SOURCE),
            (SourceKind::Application, types::APPLICATION_SOURCE),
            (SourceKind::Camera, types::CAMERA_SOURCE),
            (SourceKind::AudioInput, types::AUDIO_INPUT_SOURCE),
            (SourceKind::SystemAudio, types::AUDIO_OUTPUT_SOURCE),
            (
                SourceKind::ApplicationAudio,
                types::APPLICATION_AUDIO_SOURCE,
            ),
            (SourceKind::Image, types::IMAGE_SOURCE),
            (SourceKind::Color, types::COLOR_SOURCE),
            (SourceKind::Media, types::MEDIA_SOURCE),
            (SourceKind::AudioFile, types::AUDIO_FILE_SOURCE),
            (SourceKind::Browser, types::BROWSER_SOURCE),
            (SourceKind::Text, types::TEXT_SOURCE),
            (SourceKind::Slideshow, types::SLIDESHOW_SOURCE),
            (SourceKind::Guest, types::GUEST_SOURCE),
            (SourceKind::Ndi, types::NDI_SOURCE),
            (SourceKind::Srt, types::SRT_SOURCE),
        ];
        NodeTypeId::new_static(
            TYPES
                .iter()
                .find_map(|(k, id)| (*k == self).then_some(*id))
                .unwrap_or_default(),
        )
    }

    /// Every kind: the capture kinds of [`Self::ALL`], then the others.
    pub fn every() -> impl Iterator<Item = SourceKind> {
        SourceKind::ALL.into_iter().chain([
            SourceKind::Image,
            SourceKind::Color,
            SourceKind::Media,
            SourceKind::AudioFile,
            SourceKind::Browser,
            SourceKind::Text,
            SourceKind::Slideshow,
            SourceKind::Guest,
            SourceKind::Srt,
        ])
    }

    /// The kind of a source type.
    pub fn of(type_id: &NodeTypeId) -> Option<SourceKind> {
        SourceKind::every().find(|k| k.type_id() == *type_id)
    }

    /// The source type's name in the UI (glossary: "Capture" only in type names),
    /// read from `SourceTypeRegistry` (ADR-0221).
    pub fn label(self) -> &'static str {
        rbs_sources::source_type(&self.type_id()).map_or("", |t| t.name.as_ref())
    }

    /// [`Self::label`] in the language the window shows (ADR-0273 decision 7): the
    /// registry's `param.<type id>` label.
    pub fn shown_label(self) -> String {
        rbs_ui::text::param_name(self.type_id().as_str(), self.label())
    }

    /// The `kind` parameter of `source.add` / the control API.
    pub fn api_id(self) -> &'static str {
        const IDS: [(SourceKind, &str); 15] = [
            (SourceKind::Screen, "screen"),
            (SourceKind::Window, "window"),
            (SourceKind::Application, "application"),
            (SourceKind::Camera, "camera"),
            (SourceKind::AudioInput, "audio_input"),
            (SourceKind::SystemAudio, "system_audio"),
            (SourceKind::ApplicationAudio, "application_audio"),
            (SourceKind::Image, "image"),
            (SourceKind::Color, "color"),
            (SourceKind::Media, "media"),
            (SourceKind::Browser, "browser"),
            (SourceKind::Text, "text"),
            (SourceKind::Slideshow, "slideshow"),
            (SourceKind::Guest, "guest"),
            (SourceKind::Ndi, "ndi"),
        ];
        IDS.iter()
            .find_map(|(k, id)| (*k == self).then_some(*id))
            .unwrap_or("")
    }

    /// True for kinds that only make sound (read from `SourceTypeRegistry`).
    pub fn is_audio(self) -> bool {
        rbs_sources::source_type(&self.type_id())
            .is_some_and(|t| t.tracks == rbs_sources::Tracks::SOUND)
    }

    /// True when pointer filters fit this kind (a display, window or application
    /// capture); read from the source type's record, not a list of kinds.
    pub fn takes_pointer_filters(self) -> bool {
        rbs_sources::source_type(&self.type_id()).is_some_and(|t| t.pointer_filters)
    }

    /// True when Add source opens a file or URL dialog instead of a device list.
    pub fn picks_path(self) -> bool {
        matches!(
            self,
            SourceKind::Media | SourceKind::AudioFile | SourceKind::Image
        )
    }
}

/// The one listed window a window source's hints name: none while its stored target
/// is still listed, none when no window has the same application (case-insensitive)
/// and title (exact). Of several, the one shown now wins when it is the only shown
/// one (windows on other desktops are listed too, ADR-0212 decision 5); otherwise
/// nothing is guessed.
pub(super) fn match_by_hints(
    listed: Vec<Target>,
    adapter: &str,
    stored: &str,
    app: &str,
    title: &str,
) -> Option<Target> {
    if listed
        .iter()
        .any(|t| t.adapter == adapter && t.target == stored)
    {
        return None;
    }
    let app = app.to_lowercase();
    let same: Vec<Target> = listed
        .into_iter()
        .filter(|t| {
            t.adapter == adapter
                && t.name == title
                && t.app.as_deref().is_some_and(|a| a.to_lowercase() == app)
        })
        .collect();
    if let [only] = same.as_slice() {
        return Some(only.clone());
    }
    let mut shown = same
        .into_iter()
        .filter(|t| t.presence == Some(TargetPresence::Shown));
    let found = shown.next()?;
    shown.next().is_none().then_some(found)
}

/// What a reload did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Reload {
    /// The source was re-pointed at the window its hints name: the collection changed.
    Retargeted,
    /// The source node was restarted; `true` when it was running to restart.
    Restarted(bool),
}

/// Whether two application names are the same program: equal ignoring ASCII case and
/// an optional `.exe` suffix (older sources saved `chrome.exe`, window capture says `chrome`).
pub(super) fn same_app(a: &str, b: &str) -> bool {
    fn stem(n: &str) -> &str {
        match n.len().checked_sub(4) {
            Some(i) if n.is_char_boundary(i) && n[i..].eq_ignore_ascii_case(".exe") => &n[..i],
            _ => n,
        }
    }
    stem(a).eq_ignore_ascii_case(stem(b))
}

#[cfg(test)]
mod same_app_tests {
    use super::same_app;

    #[test]
    fn ignores_case_and_exe_suffix() {
        assert!(same_app("chrome", "chrome.exe"));
        assert!(same_app("Chrome.EXE", "chrome"));
        assert!(same_app("Google Chrome", "google chrome"));
        assert!(!same_app("chrome", "chromium.exe"));
    }

    #[test]
    fn every_kind_has_a_registered_type_and_is_found_by_it() {
        use super::SourceKind as K;
        for k in K::ALL.into_iter().chain([
            K::Image,
            K::Color,
            K::Media,
            K::AudioFile,
            K::Browser,
            K::Text,
            K::Slideshow,
            K::Guest,
            K::Srt,
        ]) {
            let id = k.type_id();
            assert!(rbs_sources::source_type(&id).is_some(), "{k:?}");
            assert_eq!(K::of(&id), Some(k));
        }
        assert_eq!(K::Srt.api_id(), "", "no short name");
        assert_eq!(super::super::api_kind(K::Srt), None);
        assert_eq!(
            K::AudioFile.api_id(),
            "",
            "no short name (ADR-0277 decision 2)"
        );
        assert_eq!(super::super::api_kind(K::AudioFile), None);
        assert!(K::AudioFile.is_audio() && K::AudioFile.picks_path());
    }
}

/// The hint keys of a source (ADR-0077): the application and the title its target had.
pub(super) const HINT_APP: &str = "target_app";
pub(super) const HINT_TITLE: &str = "target_title";

/// The hints a source gets for `target`: its title always, its application when known.
pub(super) fn hints_of(target: &Target) -> BTreeMap<String, String> {
    let mut hints = BTreeMap::new();
    if !target.name.is_empty() {
        hints.insert(HINT_TITLE.to_owned(), target.name.clone());
    }
    if let Some(app) = target.app.as_ref().filter(|a| !a.is_empty()) {
        hints.insert(HINT_APP.to_owned(), app.clone());
    }
    hints
}

/// Something a source of a kind can capture: a display, window, camera or endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// Name from the OS.
    pub name: String,
    /// The adapter that listed it.
    pub adapter: String,
    /// Its id for that adapter.
    pub target: String,
    /// The OS default of its kind (audio endpoints).
    pub is_default: bool,
    /// Native size in pixels when known (displays and windows).
    pub size: Option<(u32, u32)>,
    /// The application that owns a window, when the OS tells it.
    pub app: Option<String>,
    /// Where the user picked it recently for this source type: 0 is the newest
    /// ([`crate::recent_targets`]); `None` when it is not among the recent targets.
    pub recent: Option<usize>,
    /// Not a target yet: adding it shows the OS picker of `adapter` (systems that
    /// list no screens or windows, such as the Linux screen-cast portal), and the
    /// target the user chooses is added.
    pub picker: bool,
    /// Name of the camera's own microphone, when the audio system has it and it is not
    /// a source yet (ADR-0096 E); `None` otherwise and for everything but cameras.
    pub mic: Option<String>,
    /// The sound that goes with a display or window can be added too (the system can
    /// leave RBS's own sound out of a display's sound); false when it cannot.
    pub sound: bool,
    /// Where a window or application is now, when the adapter can tell (ADR-0212).
    pub presence: Option<TargetPresence>,
    /// The name of the display an application's picture is from (ADR-0212).
    pub display: Option<String>,
}

impl Target {
    /// A `source.targets` row as the window lists it (protocol 1.101 carries every
    /// field, ADR-0168).
    pub fn from_api(t: rbs_api::types::CaptureTarget) -> Self {
        Self {
            name: t.name,
            adapter: t.adapter,
            target: t.target,
            is_default: t.is_default,
            size: t.size.map(|d| (d.width, d.height)),
            app: t.app,
            recent: t.recent.map(|r| r as usize),
            picker: t.picker,
            mic: t.mic,
            sound: t.sound,
            presence: t.presence,
            display: t.display,
        }
    }
}

/// The control API's presence of an adapter's.
pub(super) fn presence_of(p: rbs_capture::Presence) -> Option<TargetPresence> {
    Some(match p {
        rbs_capture::Presence::Shown => TargetPresence::Shown,
        rbs_capture::Presence::FullScreenElsewhere => TargetPresence::FullScreen,
        rbs_capture::Presence::NotShown => TargetPresence::NotShown,
        _ => return None,
    })
}

/// How a source is doing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceStatus {
    /// It runs.
    Running,
    /// It is not shown or played, so it is not opened (P13): for example a video source
    /// where no preview runs.
    Idle,
    /// It is not running, and why.
    Failed(String),
    /// It cannot deliver because its target is gone, refused or busy (ADR-0077); `detail`
    /// is the adapter's own text. The UI words the cause by `fault` and the source's kind.
    Unavailable {
        /// The typed cause.
        fault: rbs_core::fault::SourceFault,
        /// The adapter's text, for tooltips and logs.
        detail: String,
    },
}

/// A listed target as the UI shows it.
pub(super) fn target_of(t: SourceTarget) -> Target {
    Target {
        name: t.name,
        adapter: t.adapter.as_str().to_owned(),
        target: t.target,
        is_default: t.is_default,
        size: t.size,
        app: t.app,
        recent: None,
        picker: false,
        mic: None,
        sound: true,
        presence: t.presence.and_then(presence_of),
        // The display's target id; `Host::targets` puts its name here.
        display: t.display,
    }
}

/// Where `target` is in the recent list (0 is the newest); pickers are never recent.
pub(super) fn recent_rank(recent: &[Recent], target: &Target) -> Option<usize> {
    if target.picker {
        return None;
    }
    recent
        .iter()
        .position(|r| r.adapter == target.adapter && r.target == target.target)
}

/// The entry that opens the OS picker for `kind` (glossary: screen, window).
pub(super) fn picker_name(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::Window => "Choose a window…",
        SourceKind::Application => "Choose an application…",
        _ => "Choose a screen…",
    }
}

pub(super) fn kind_noun(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::Window => "window",
        SourceKind::Application => "application",
        _ => "screen",
    }
}
