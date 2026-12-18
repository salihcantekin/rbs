//! Keeping RBS running after the main window closes (ADR-0056).
//!
//! - [`AppSettings`]: what closing the main window does, in `app.toml`.
//! - [`on_request`]: what a Close or a Quit does now, a pure function of the setting,
//!   the live state and whether a way back to a hidden window exists.
//! - [`badge_text`] and [`tray_state`]: the live state without a window (U4), with a
//!   problem added to it, never in its place.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rbs_ui::text::Message as Msg;
use serde::{Deserialize, Serialize};

/// `message` in the window's words.
fn t(message: &Msg) -> String {
    crate::host_text::text(message)
}

use crate::diag_log::LogDetail;

const FORMAT: u32 = 1;

/// What closing the main window does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnClose {
    /// Closing the main window quits RBS.
    Quit,
    /// Closing the main window hides every RBS window; outputs and remote control go on.
    KeepRunning,
}

impl OnClose {
    /// The platform's default: the convention on macOS is to keep running; elsewhere
    /// closing quits, as before ADR-0056.
    pub const fn platform_default() -> Self {
        if cfg!(target_os = "macos") {
            Self::KeepRunning
        } else {
            Self::Quit
        }
    }

    /// Whether this platform can keep running without a window (Linux: not yet).
    pub const fn supported(self) -> bool {
        match self {
            Self::Quit => true,
            Self::KeepRunning => cfg!(any(target_os = "macos", windows)),
        }
    }
}

/// How much of the app's settings a user wants to see (ADR-0113 decision 2): which
/// section levels are drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Experience {
    /// Simple sections only.
    Simple,
    /// Simple and advanced sections.
    Standard,
    /// Every section, expert ones too.
    Pro,
}

impl Experience {
    /// Whether advanced and expert sections are drawn (ADR-0113 decision 3).
    pub const fn levels(self) -> (bool, bool) {
        match self {
            Self::Simple => (false, false),
            Self::Standard => (true, false),
            Self::Pro => (true, true),
        }
    }

    /// The settings' order: Simple 0, Standard 1, Pro 2.
    pub const fn index(self) -> i32 {
        match self {
            Self::Simple => 0,
            Self::Standard => 1,
            Self::Pro => 2,
        }
    }

    /// The level at `index`; Standard for any other value.
    pub const fn from_index(index: i32) -> Self {
        match index {
            0 => Self::Simple,
            2 => Self::Pro,
            _ => Self::Standard,
        }
    }

    /// The command and API value (`simple`, `standard`, `pro`).
    pub const fn id(self) -> &'static str {
        match self {
            Self::Simple => "simple",
            Self::Standard => "standard",
            Self::Pro => "pro",
        }
    }

    /// The level named `id`, if any.
    pub fn from_id(id: &str) -> Option<Self> {
        [Self::Simple, Self::Standard, Self::Pro]
            .into_iter()
            .find(|e| e.id() == id)
    }
}

/// The app's own settings, which belong to this computer and to no output profile.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppSettings {
    /// The file's format; 1.
    pub format_version: u32,
    /// What closing the main window does.
    pub on_close: OnClose,
    /// The first Close to the background said where RBS went (ADR-0056 decision 3).
    #[serde(default)]
    pub background_notice_shown: bool,
    /// A transition also puts the old program scene in preview (ADR-0098). Off by
    /// default: the preview keeps its scene. Read as false when absent, so the format
    /// stays 1.
    #[serde(default)]
    pub swap_after_transition: bool,
    /// The transition rail shows the T-bar (ADR-0135). Off by default: the rail keeps
    /// its room for the other controls. Read as false when absent, so the format
    /// stays 1.
    #[serde(default)]
    pub show_tbar: bool,
    /// Leave the RBS windows out of a screen capture (Windows
    /// `WDA_EXCLUDEFROMCAPTURE`, macOS `NSWindowSharingNone`). Off when the key is
    /// absent: RBS can be captured (screenshots of the window, an AI tool's view of
    /// it) unless the user turns this on. Linux ignores it.
    #[serde(default)]
    pub exclude_own_window: bool,
    /// Record and Go live ask first while no microphone of the program scene is heard
    /// (UI spec, "Silent output warning"). On when the key is absent.
    #[serde(default = "yes")]
    pub warn_silent: bool,
    /// The Program panel shows a strip while a recording or stream has a problem
    /// (ADR-0237 decision 9). On when the key is absent.
    #[serde(default = "yes")]
    pub show_problems: bool,
    /// The toolbar row shows the Settings button before the window buttons (owner,
    /// 2026-12-16). On when the key is absent.
    #[serde(default = "yes")]
    pub settings_button: bool,
    /// Automation rules are a feature the user turned on in Settings › Automation
    /// (owner, 2026-12-17). Off when the key is absent: its panel, commands and status
    /// note stay out of sight and no rule runs.
    #[serde(default)]
    pub automation: bool,
    /// Which section levels are drawn (ADR-0113 decision 2). Absent in files from
    /// older builds: [`AppSettings::settle`] fills it at the first start of this build.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub experience: Option<Experience>,
    /// The windows' language (ADR-0273 decision 6): `"en"` or a language tag. Absent:
    /// the system language ([`crate::languages::Choice`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// The first-run page was shown (ADR-0113 decision 5). Absent: filled like
    /// `experience`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_run_done: Option<bool>,
    /// Seconds a paused or cued media file keeps its decoder before it is released
    /// (ADR-0108 decision 10). Absent: 30. Read through [`AppSettings::pause_release`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pause_release_s: Option<u32>,
    /// Settings › Advanced › Log detail (ADR-0158 decision 7). Absent: Normal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_detail: Option<LogDetail>,
    /// Keep a Detailed or Everything level at the next start ("Back to Normal at next
    /// start" off). Absent: false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub log_keep: bool,
    /// Pro: a level per area, by area name (`stream = "everything"`). Absent: none.
    /// Last: a table after the values in TOML.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub log_areas: BTreeMap<String, LogDetail>,
}

/// The longest `pause_release_s` honoured: one hour.
const MAX_PAUSE_RELEASE_S: u32 = 3600;

impl AppSettings {
    /// The media pause release (`pause_release_s`, default 30 s), clamped to 1 s to
    /// one hour so a typo neither releases at once nor keeps decoders forever.
    pub fn pause_release(&self) -> std::time::Duration {
        self.pause_release_s
            .map_or(rbs_record::MEDIA_PAUSE_RELEASE, |s| {
                std::time::Duration::from_secs(u64::from(s.clamp(1, MAX_PAUSE_RELEASE_S)))
            })
    }

    /// Fills the fields an older file lacks (ADR-0113 decisions 2 and 5): an existing
    /// install reads as Pro with the first run done, a new one as Standard with the first
    /// run to show; a Detailed log level goes back to Normal ([`crate::diag_log::settle`]).
    /// Returns whether anything changed, so the caller saves at once and the
    /// next start does not take its own files for an older install's.
    pub fn settle(&mut self, existing_install: bool) -> bool {
        let mut changed = false;
        if self.experience.is_none() {
            self.experience = Some(if existing_install {
                Experience::Pro
            } else {
                Experience::Standard
            });
            changed = true;
        }
        if self.first_run_done.is_none() {
            self.first_run_done = Some(existing_install);
            changed = true;
        }
        // A Detailed log level lasts one run unless kept (ADR-0158 decision 7).
        crate::diag_log::settle(self) || changed
    }

    /// The level in use; Standard before [`AppSettings::settle`] ran.
    pub fn experience(&self) -> Experience {
        self.experience.unwrap_or(Experience::Standard)
    }
}

/// Whether the user data folder already holds a user file (ADR-0113 decision 2): a
/// workspace, an output profile, a scene collection, `appearance.toml` or `app.toml`.
/// Called before anything at this start writes one.
pub fn existing_install(config: &Path) -> bool {
    let has_file = |p: PathBuf| p.is_file();
    let has_entry = |p: PathBuf| {
        std::fs::read_dir(p)
            .map(|mut d| d.next().is_some())
            .unwrap_or(false)
    };
    has_file(file(config))
        || has_file(config.join(rbs_user_data::APPEARANCE_FILE))
        // The binary's `config::workspace_dir`.
        || has_entry(config.join("workspaces"))
        || has_entry(config.join(rbs_user_data::PROFILES_DIR))
        || has_entry(config.join(rbs_user_data::SCENE_COLLECTIONS_DIR))
}

fn yes() -> bool {
    true
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            format_version: FORMAT,
            on_close: OnClose::platform_default(),
            background_notice_shown: false,
            swap_after_transition: false,
            show_tbar: false,
            exclude_own_window: false,
            warn_silent: true,
            show_problems: true,
            settings_button: true,
            automation: false,
            experience: None,
            language: None,
            first_run_done: None,
            pause_release_s: None,
            log_detail: None,
            log_keep: false,
            log_areas: BTreeMap::new(),
        }
    }
}

fn file(config: &Path) -> PathBuf {
    config.join("app.toml")
}

/// The saved settings; the defaults when there are none. A file that cannot be read, a
/// newer format or a value this platform does not support gives the default for that
/// value (the file is left as it is until the user changes the setting).
pub fn load(config: &Path) -> (AppSettings, Option<String>) {
    let path = file(config);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return (AppSettings::default(), None);
        }
        Err(e) => {
            return (
                AppSettings::default(),
                Some(format!("{}: {e}", path.display())),
            );
        }
    };
    match toml::from_str::<AppSettings>(&text) {
        Ok(s) if s.format_version != FORMAT => (
            AppSettings::default(),
            Some(t(&Msg::app_bg_note_format(&path, s.format_version))),
        ),
        Ok(mut s) => {
            if !s.on_close.supported() {
                s.on_close = OnClose::platform_default();
            }
            (s, None)
        }
        Err(e) => (
            AppSettings::default(),
            Some(format!("{}: {e}", path.display())),
        ),
    }
}

/// Writes the settings (replacing the file in one step).
pub fn save(config: &Path, settings: &AppSettings) -> std::io::Result<()> {
    std::fs::create_dir_all(config)?;
    let text = toml::to_string(settings).map_err(std::io::Error::other)?;
    let path = file(config);
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, &path)
}

/// What the user asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    /// The main window's close button, Alt+F4, Cmd+W.
    Close,
    /// Cmd+Q, Dock > Quit, logout; the tray menu's Quit RBS.
    Quit,
}

/// What the app does for a [`Request`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Hide every RBS window and keep running.
    Hide {
        /// Say once where RBS went before hiding.
        notice: bool,
    },
    /// Show the main window and ask before quitting, naming what ends (ADR-0156
    /// decision 1).
    AskBeforeQuit(Ending),
    /// Save, stop the studio and end the process.
    Quit,
}

/// What a quit would end, so the question names it (ADR-0156 decision 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    /// A stream (main or vertical) and no recording.
    Stream,
    /// A recording (main or vertical) and no stream.
    Recording,
    /// A stream and a recording.
    Both,
}

impl Ending {
    /// What ends when RBS quits now; `None` when nothing does. `problem` is ignored.
    pub fn of(live: LiveState) -> Option<Self> {
        match (live.streaming, live.recording) {
            (true, false) => Some(Self::Stream),
            (false, true) => Some(Self::Recording),
            (true, true) => Some(Self::Both),
            (false, false) => None,
        }
    }

    /// `Shell.quit-ending`'s code: 1 stream, 2 recording, 3 both (0 is no question).
    pub fn code(self) -> i32 {
        match self {
            Self::Stream => 1,
            Self::Recording => 2,
            Self::Both => 3,
        }
    }
}

/// What a Close or a Quit does now (ADR-0056 decision 3, ADR-0156 decision 1).
/// `live`: what runs now; a stream or a recording makes Quit ask first. `way_back`: a
/// hidden window can be brought back (Dock reopen on macOS, the tray icon on Windows);
/// without one, Close is Quit (ADR-0056 decision 6).
pub fn on_request(
    settings: &AppSettings,
    request: Request,
    live: LiveState,
    way_back: bool,
) -> Action {
    let keep = request == Request::Close
        && settings.on_close == OnClose::KeepRunning
        && settings.on_close.supported()
        && way_back;
    if keep {
        Action::Hide {
            notice: !settings.background_notice_shown,
        }
    } else if let Some(ending) = Ending::of(live) {
        Action::AskBeforeQuit(ending)
    } else {
        Action::Quit
    }
}

pub use rbs_shell::tray::{
    LiveState, TRAY_ICON_SIZE, TrayGlyph, badge_text, tray_pixels, tray_state,
};

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rbs-app-bg-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn keep(shown: bool) -> AppSettings {
        AppSettings {
            on_close: OnClose::KeepRunning,
            background_notice_shown: shown,
            ..AppSettings::default()
        }
    }

    fn quit() -> AppSettings {
        AppSettings {
            on_close: OnClose::Quit,
            ..AppSettings::default()
        }
    }

    /// Every live state: nothing, stream, recording, both, each also with a problem.
    fn every_live_state() -> Vec<LiveState> {
        let mut all = Vec::new();
        for streaming in [false, true] {
            for recording in [false, true] {
                for problem in [false, true] {
                    all.push(LiveState {
                        streaming,
                        recording,
                        problem,
                        paused: false,
                        held: false,
                    });
                }
            }
        }
        all
    }

    /// What Quit does in `live`.
    fn quit_in(live: LiveState) -> Action {
        match Ending::of(live) {
            Some(e) => Action::AskBeforeQuit(e),
            None => Action::Quit,
        }
    }

    #[test]
    fn ending_names_what_runs() {
        let s = |streaming, recording| LiveState {
            streaming,
            recording,
            problem: true,
            paused: false,
            held: false,
        };
        assert_eq!(Ending::of(s(false, false)), None);
        assert_eq!(Ending::of(s(true, false)), Some(Ending::Stream));
        assert_eq!(Ending::of(s(false, true)), Some(Ending::Recording));
        assert_eq!(Ending::of(s(true, true)), Some(Ending::Both));
        let codes: Vec<i32> = [Ending::Stream, Ending::Recording, Ending::Both]
            .iter()
            .map(|e| e.code())
            .collect();
        assert_eq!(codes, [1, 2, 3]);
    }

    #[test]
    fn quit_setting_makes_close_quit() {
        for live in every_live_state() {
            for way_back in [false, true] {
                let want = quit_in(live);
                assert_eq!(on_request(&quit(), Request::Close, live, way_back), want);
                assert_eq!(on_request(&quit(), Request::Quit, live, way_back), want);
            }
        }
    }

    #[test]
    fn keep_running_hides_without_asking() {
        if !OnClose::KeepRunning.supported() {
            // Linux: Close always quits, asking first while something runs.
            for live in every_live_state() {
                assert_eq!(
                    on_request(&keep(true), Request::Close, live, true),
                    quit_in(live)
                );
            }
            return;
        }
        // Nothing ends, so nothing is asked, also while streaming or recording.
        for live in every_live_state() {
            assert_eq!(
                on_request(&keep(true), Request::Close, live, true),
                Action::Hide { notice: false }
            );
        }
        // The first time says where RBS went.
        assert_eq!(
            on_request(&keep(false), Request::Close, LiveState::default(), true),
            Action::Hide { notice: true }
        );
    }

    #[test]
    fn quit_asks_while_streaming_or_recording_whatever_the_setting() {
        for s in [keep(true), keep(false), quit()] {
            for live in every_live_state() {
                for way_back in [false, true] {
                    assert_eq!(on_request(&s, Request::Quit, live, way_back), quit_in(live));
                }
            }
        }
        let recording = LiveState {
            recording: true,
            ..LiveState::default()
        };
        assert_eq!(
            on_request(&quit(), Request::Quit, recording, true),
            Action::AskBeforeQuit(Ending::Recording)
        );
    }

    #[test]
    fn no_way_back_means_close_quits() {
        for live in every_live_state() {
            assert_eq!(
                on_request(&keep(true), Request::Close, live, false),
                quit_in(live)
            );
        }
    }

    #[test]
    fn badge_keeps_the_live_state_with_a_problem() {
        let s = |streaming, recording, problem| LiveState {
            streaming,
            recording,
            problem,
            paused: false,
            held: false,
        };
        assert_eq!(badge_text(s(false, false, false)), None);
        assert_eq!(badge_text(s(false, true, false)), Some("REC"));
        assert_eq!(badge_text(s(true, false, false)), Some("LIVE"));
        assert_eq!(badge_text(s(true, true, false)), Some("LIVE"));
        assert_eq!(badge_text(s(true, true, true)), Some("LIVE !"));
        assert_eq!(badge_text(s(false, true, true)), Some("REC !"));
        assert_eq!(badge_text(s(false, false, true)), Some("!"));
        assert_eq!(tray_state(s(true, true, true)), (TrayGlyph::Live, true));
        assert_eq!(
            tray_state(s(false, true, false)),
            (TrayGlyph::Recording, false)
        );
        assert_eq!(tray_state(s(false, false, true)), (TrayGlyph::Idle, true));
    }

    #[test]
    fn settings_round_trip_and_fallbacks() {
        let d = dir("round-trip");
        // Missing: the platform default, no note.
        assert_eq!(load(&d), (AppSettings::default(), None));
        let s = AppSettings {
            on_close: OnClose::Quit,
            background_notice_shown: true,
            swap_after_transition: true,
            ..AppSettings::default()
        };
        save(&d, &s).unwrap();
        assert_eq!(load(&d), (s, None));
        // A file without the swap key (older builds): off (ADR-0098).
        std::fs::write(file(&d), "format_version = 1\non_close = \"quit\"\n").unwrap();
        assert!(!load(&d).0.swap_after_transition);
        // Nor the T-bar key: hidden.
        assert!(!load(&d).0.show_tbar);
        // Nor the silent output warning: it stays on.
        assert!(load(&d).0.warn_silent);
        // Nor the Settings button: it shows (owner, 2026-12-16).
        assert!(load(&d).0.settings_button);
        let quiet = AppSettings {
            warn_silent: false,
            ..AppSettings::default()
        };
        save(&d, &quiet).unwrap();
        assert!(!load(&d).0.warn_silent);
        // Nor the problem strip (ADR-0237): it stays on, and off is kept.
        std::fs::write(file(&d), "format_version = 1\non_close = \"quit\"\n").unwrap();
        assert!(load(&d).0.show_problems);
        let plain = AppSettings {
            show_problems: false,
            ..AppSettings::default()
        };
        save(&d, &plain).unwrap();
        assert!(!load(&d).0.show_problems);
        // Invalid: the default and the reason.
        std::fs::write(file(&d), "format_version = 1\non_close = \"sometimes\"\n").unwrap();
        let (got, note) = load(&d);
        assert_eq!(got, AppSettings::default());
        assert!(note.is_some());
        // Newer format: the default and the reason.
        std::fs::write(file(&d), "format_version = 2\non_close = \"quit\"\n").unwrap();
        let (got, note) = load(&d);
        assert_eq!(got, AppSettings::default());
        assert!(note.is_some());
        // Unsupported here (Linux): the platform default, without a note.
        std::fs::write(
            file(&d),
            "format_version = 1\non_close = \"keep_running\"\n",
        )
        .unwrap();
        let (got, note) = load(&d);
        assert_eq!(note, None);
        let want = if OnClose::KeepRunning.supported() {
            OnClose::KeepRunning
        } else {
            OnClose::platform_default()
        };
        assert_eq!(got.on_close, want);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn experience_maps_to_the_drawn_levels() {
        assert_eq!(Experience::Simple.levels(), (false, false));
        assert_eq!(Experience::Standard.levels(), (true, false));
        assert_eq!(Experience::Pro.levels(), (true, true));
        for e in [Experience::Simple, Experience::Standard, Experience::Pro] {
            assert_eq!(Experience::from_index(e.index()), e);
            assert_eq!(Experience::from_id(e.id()), Some(e));
        }
        assert_eq!(Experience::from_index(7), Experience::Standard);
        assert_eq!(Experience::from_id("expert"), None);
    }

    #[test]
    fn absent_fields_settle_by_install() {
        let mut new = AppSettings::default();
        assert!(new.settle(false));
        assert_eq!(new.experience, Some(Experience::Standard));
        assert_eq!(new.first_run_done, Some(false));
        assert!(!new.settle(true), "settled fields stay");
        let mut old = AppSettings::default();
        assert!(old.settle(true));
        assert_eq!(old.experience, Some(Experience::Pro));
        assert_eq!(old.first_run_done, Some(true));
    }

    #[test]
    fn the_pause_release_defaults_to_30_s_and_is_clamped() {
        use std::time::Duration;
        let mut s = AppSettings::default();
        assert_eq!(s.pause_release(), Duration::from_secs(30));
        s.pause_release_s = Some(0);
        assert_eq!(s.pause_release(), Duration::from_secs(1));
        s.pause_release_s = Some(u32::MAX);
        assert_eq!(s.pause_release(), Duration::from_secs(3600));
        s.pause_release_s = Some(90);
        assert_eq!(s.pause_release(), Duration::from_secs(90));
        let text = toml::to_string(&AppSettings::default()).unwrap();
        assert!(!text.contains("pause_release_s"), "absent unless set");
    }

    #[test]
    fn experience_round_trips_and_is_optional() {
        let d = dir("experience");
        // A file from an older build: both fields absent.
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(file(&d), "format_version = 1\non_close = \"quit\"\n").unwrap();
        let (got, note) = load(&d);
        assert_eq!(note, None);
        assert_eq!((got.experience, got.first_run_done), (None, None));
        let s = AppSettings {
            experience: Some(Experience::Simple),
            first_run_done: Some(true),
            ..AppSettings::default()
        };
        save(&d, &s).unwrap();
        assert_eq!(load(&d), (s, None));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_language_round_trips_and_is_absent_for_the_system_language() {
        let d = dir("language");
        save(&d, &AppSettings::default()).unwrap();
        let text = std::fs::read_to_string(file(&d)).unwrap();
        assert!(!text.contains("language"), "absent: the system language");
        let s = AppSettings {
            language: Some("tr".into()),
            ..AppSettings::default()
        };
        save(&d, &s).unwrap();
        assert_eq!(load(&d), (s, None));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn log_levels_round_trip_and_a_detailed_one_lasts_one_run() {
        use crate::diag_log::LogDetail;
        let d = dir("log-levels");
        let mut s = AppSettings {
            experience: Some(Experience::Pro),
            first_run_done: Some(true),
            log_detail: Some(LogDetail::Everything),
            ..AppSettings::default()
        };
        s.log_areas.insert("stream".into(), LogDetail::Detailed);
        s.log_areas.insert("lib".into(), LogDetail::Errors);
        save(&d, &s).unwrap();
        let text = std::fs::read_to_string(file(&d)).unwrap();
        assert!(text.contains("log_detail = \"everything\""), "{text}");
        assert!(text.contains("[log_areas]"), "{text}");
        assert_eq!(load(&d), (s.clone(), None));
        // The next start: back to Normal, the quiet area level kept.
        assert!(s.settle(true));
        assert_eq!(s.log_detail, None);
        assert_eq!(s.log_areas.len(), 1);
        assert_eq!(s.log_areas.get("lib"), Some(&LogDetail::Errors));
        assert!(!s.settle(true));
        // Kept on purpose: nothing changes.
        s.log_detail = Some(LogDetail::Detailed);
        s.log_keep = true;
        assert!(!s.settle(true));
        assert_eq!(s.log_detail, Some(LogDetail::Detailed));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn an_install_is_known_by_any_user_file() {
        let d = dir("existing");
        assert!(!existing_install(&d), "no folder");
        std::fs::create_dir_all(d.join("crash-reports")).unwrap();
        assert!(!existing_install(&d), "crash reports are not user files");
        std::fs::create_dir_all(d.join(rbs_user_data::SCENE_COLLECTIONS_DIR)).unwrap();
        assert!(!existing_install(&d), "an empty folder is not a file");
        std::fs::write(
            d.join(rbs_user_data::SCENE_COLLECTIONS_DIR)
                .join("default.toml"),
            "",
        )
        .unwrap();
        assert!(existing_install(&d));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(rbs_user_data::APPEARANCE_FILE), "").unwrap();
        assert!(existing_install(&d));
        let _ = std::fs::remove_dir_all(&d);
    }
}
