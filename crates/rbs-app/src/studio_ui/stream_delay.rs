//! What viewers see when something goes wrong: the While on hold choices (ADR-0124)
//! and the stream delay (ADR-0250): the Stream delay card of Settings › Stream, the
//! safe button beside Go live, the status bar's delay and countdowns, and the Output
//! menu's Stream delay commands.

use std::time::Instant;

use rbs_api::request::OnCanvases;
use rbs_api::types::{DelayState, OutputTarget};
use rbs_app::record_profile::RateMode;
use rbs_app::stream_profile::{
    DEFAULT_STREAM_DELAY_S, MAX_STREAM_DELAY_S, STREAM_DELAY_MEMORY_LIMIT, SafeCutTarget,
};
use rbs_app::studio_host::StreamDelayView;

use super::*;

/// What the safe button and the status bar show, as `Outputs.st-delay` and
/// `Shell.st-delay` read it.
pub mod delay_code {
    /// No delayed stream runs.
    pub const NONE: i32 = 0;
    /// Viewers see nothing yet: the queue fills.
    pub const FILLING: i32 = 1;
    /// The program goes out one full delay late.
    pub const FULL: i32 = 2;
    /// Cut to safe with the still picture.
    pub const SAFE: i32 = 3;
    /// Cut to the live safe scene: no delay until Restore delay.
    pub const UNDELAYED: i32 = 4;
    /// Back to program: the delay is rebuilt.
    pub const REBUILDING: i32 = 5;
    /// End stream: the queue drains to viewers.
    pub const ENDING: i32 = 6;
}

/// The window code of a delay state.
pub(super) fn code_of(state: DelayState) -> i32 {
    match state {
        DelayState::Filling => delay_code::FILLING,
        DelayState::Full => delay_code::FULL,
        DelayState::Safe => delay_code::SAFE,
        DelayState::Undelayed => delay_code::UNDELAYED,
        DelayState::Rebuilding => delay_code::REBUILDING,
        DelayState::Ending => delay_code::ENDING,
    }
}

/// One of the delay's commands: the safe button runs the first three as the state
/// offers them, the Output menu's Stream delay submenu each by name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DelayStep {
    /// Cut to safe (`stream.safe_cut`).
    Cut,
    /// Back to program (`stream.safe_return`).
    Return,
    /// Restore delay (`stream.restore_delay`).
    Restore,
    /// End stream now (`stream.end_now`).
    EndNow,
}

/// The safe button's step for a delay code; `None` hides it.
pub fn safe_action(code: i32) -> Option<DelayStep> {
    match code {
        delay_code::FILLING | delay_code::FULL | delay_code::REBUILDING => Some(DelayStep::Cut),
        delay_code::SAFE => Some(DelayStep::Return),
        delay_code::UNDELAYED => Some(DelayStep::Restore),
        _ => None,
    }
}

/// About how many megabytes the queue holds for `secs` seconds at the stream's
/// bitrates, capped at the queue's memory limit (decision 4).
pub fn delay_megabytes(video_kbps: u32, audio_kbps: u32, secs: u16) -> u32 {
    let bytes = (u64::from(video_kbps) + u64::from(audio_kbps)) * 1000 / 8 * u64::from(secs);
    let capped = bytes.min(STREAM_DELAY_MEMORY_LIMIT as u64);
    u32::try_from(capped.div_ceil(1_000_000)).unwrap_or(u32::MAX)
}

/// A pause's or hold's length as the live time shows it: "0:01:05".
fn clock_text(secs: u64) -> String {
    format!("{}:{:02}:{:02}", secs / 3600, (secs / 60) % 60, secs % 60)
}

/// `m:ss` for a countdown.
fn countdown(ms: u64) -> String {
    let secs = ms.div_ceil(1000);
    format!("{}:{:02}", secs / 60, secs % 60)
}

impl StudioUi {
    /// [`Update::StreamDelay`]: each canvas's delay, and when it arrived (the
    /// countdowns run on from there).
    pub(super) fn stream_delay(&mut self, views: [Option<StreamDelayView>; 2]) {
        let now = Instant::now();
        for (slot, view) in self.st_delay.iter_mut().zip(views) {
            *slot = view.map(|v| (v, now));
        }
    }

    /// The main stream's delay code ([`delay_code`]).
    pub fn delay_code(&self) -> i32 {
        self.st_delay[0]
            .as_ref()
            .filter(|_| self.st_state != st_state::OFF)
            .map_or(delay_code::NONE, |(v, _)| code_of(v.state))
    }

    /// The main stream's delay in whole seconds; 0 without one.
    pub fn delay_secs(&self) -> i32 {
        self.st_delay[0].as_ref().map_or(0, |(v, _)| {
            i32::try_from(v.delay_ms / 1000).unwrap_or(i32::MAX)
        })
    }

    /// The countdown the status bar shows: while filling, until viewers see the
    /// program; while ending, until the stream ends; "" otherwise.
    pub fn delay_left(&self) -> String {
        let Some((v, at)) = self.st_delay[0].as_ref() else {
            return String::new();
        };
        let gone = u64::try_from(at.elapsed().as_millis()).unwrap_or(u64::MAX);
        let left = match v.state {
            DelayState::Filling => v.delay_ms.saturating_sub(v.held_ms + gone),
            DelayState::Ending => v.held_ms.saturating_sub(gone),
            _ => return String::new(),
        };
        countdown(left)
    }

    /// How long the main recording's pause has lasted ("0:01:05"), "" while none.
    pub fn paused_for_text(&self) -> SharedString {
        self.paused_for()
            .map(|d| clock_text(d.as_secs()))
            .unwrap_or_default()
            .into()
    }

    /// How long the main stream's hold has lasted ("0:00:42"), "" while none.
    pub fn held_for_text(&self) -> SharedString {
        self.held_for()
            .map(|d| clock_text(d.as_secs()))
            .unwrap_or_default()
            .into()
    }

    /// The live indicator's and status bar's delay, ticking with the live time.
    pub fn push_delay_shell(&self, g: &crate::ui::Shell<'_>) {
        g.set_st_delay(self.delay_code());
        g.set_st_delay_secs(self.delay_secs());
        g.set_st_delay_left(self.delay_left().into());
    }

    /// Why the last Cut to safe used the still picture instead of the safe scene.
    fn delay_reason(&self) -> &str {
        self.st_delay[0]
            .as_ref()
            .and_then(|(v, _)| v.reason.as_deref())
            .unwrap_or("")
    }

    /// The safe button: Cut to safe, Back to program or Restore delay, as the main
    /// stream's state offers now.
    pub fn safe_step(&mut self) {
        if let Some(step) = safe_action(self.delay_code()) {
            self.delay_step(step);
        }
    }

    /// One of the delay's control API commands, on every canvas (as Hold does).
    pub fn delay_step(&self, step: DelayStep) {
        let command = match step {
            DelayStep::Cut => rbs_api::Command::StreamSafeCut,
            DelayStep::Return => rbs_api::Command::StreamSafeReturn,
            DelayStep::Restore => rbs_api::Command::StreamRestoreDelay,
            DelayStep::EndNow => rbs_api::Command::StreamEndNow,
        };
        self.call(command(OnCanvases {
            canvas: Some(OutputTarget::All),
        }));
    }

    /// "Stream delay" on or off; on offers the default length (decision 2).
    pub fn set_stream_delay(&mut self, on: bool) {
        self.stream_form_mut().stream_delay = on.then_some(DEFAULT_STREAM_DELAY_S);
        self.save_stream_form();
    }

    /// The delay's length in seconds, held to 1-120.
    pub fn set_stream_delay_secs(&mut self, secs: f32) {
        let secs = secs.round().clamp(1.0, f32::from(MAX_STREAM_DELAY_S)) as u16;
        if self.stream_form().stream_delay.is_none() {
            return;
        }
        self.stream_form_mut().stream_delay = Some(secs);
        self.save_stream_form();
    }

    /// "Cut to safe goes to": 0 A scene, 1 A still picture.
    pub fn set_safe_target(&mut self, i: i32) {
        self.stream_form_mut().safe_cut_target = if i == 1 {
            SafeCutTarget::Still
        } else {
            SafeCutTarget::Scene
        };
        self.save_stream_form();
    }

    /// "Safe scene": the `i`th scene the settings' canvas may show.
    pub fn set_safe_scene(&mut self, i: i32) {
        let c = slot_of(self.settings_canvas);
        let Some((id, _)) = usize::try_from(i)
            .ok()
            .and_then(|i| self.hold_scenes[c].get(i))
        else {
            return;
        };
        let id = id.get();
        self.stream_form_mut().safe_scene = Some(id);
        self.save_stream_form();
    }

    /// "While on hold": 0 Last frame, 1 Black, 2 A scene. It changes the next hold,
    /// so it is never disabled while live.
    pub fn set_hold_picture(&mut self, i: i32) {
        self.stream_form_mut().hold_picture = match i {
            1 => HoldPicture::Black,
            2 => HoldPicture::Scene,
            _ => HoldPicture::Freeze,
        };
        self.save_stream_form();
    }

    /// "Hold scene": the `i`th scene the settings' canvas may show (ADR-0124 phase
    /// 2b).
    pub fn set_hold_scene(&mut self, i: i32) {
        let c = slot_of(self.settings_canvas);
        let Some((id, _)) = usize::try_from(i)
            .ok()
            .and_then(|i| self.hold_scenes[c].get(i))
        else {
            return;
        };
        let id = id.get();
        self.stream_form_mut().hold_scene = Some(id);
        self.save_stream_form();
    }

    /// "Sound while on hold": 0 Silence, 1 The scene's sound.
    pub fn set_hold_sound(&mut self, i: i32) {
        self.stream_form_mut().hold_sound = if i == 1 {
            HoldSound::Scene
        } else {
            HoldSound::Silence
        };
        self.save_stream_form();
    }

    /// About how many MB the settings' delay holds at most: CBR at its rate, VBR at
    /// its peak, so "at most" holds on busy pictures too; 0 for constant quality.
    pub(super) fn delay_estimate_mb(&self) -> i32 {
        let st = self.stream_form();
        let secs = st.stream_delay.unwrap_or(DEFAULT_STREAM_DELAY_S);
        let video = match st.encoding.rate_control {
            RateMode::ConstantQuality => return 0,
            RateMode::Vbr => st.encoding.peak_kbps(),
            RateMode::Cbr => st.encoding.video_kbps,
        };
        i32::try_from(delay_megabytes(video, st.encoding.audio_kbps, secs)).unwrap_or(i32::MAX)
    }

    /// "Lower bitrate when the network is slow" (ADR-0090 decision 5): saved with the
    /// stream settings; the next Go live uses it.
    pub fn set_adaptive_bitrate(&mut self, on: bool) {
        self.stream_form_mut().adaptive_bitrate = on;
        self.save_stream_form();
    }

    /// The Stream delay card's values and the safe button's state.
    pub(super) fn push_stream_delay(&self, g: &Outputs<'_>) {
        let st = self.stream_form();
        // The While live card's adaptive bitrate switch is pushed with the delay.
        g.set_st_adaptive_bitrate(st.adaptive_bitrate);
        let secs = st.stream_delay.unwrap_or(DEFAULT_STREAM_DELAY_S);
        g.set_st_delay_on(st.stream_delay.is_some());
        g.set_st_delay_secs(i32::from(secs));
        let quality = st.encoding.rate_control == RateMode::ConstantQuality;
        g.set_st_delay_quality(quality);
        g.set_st_delay_mb(self.delay_estimate_mb());
        g.set_st_safe_target(i32::from(st.safe_cut_target == SafeCutTarget::Still));
        let scenes = &self.hold_scenes[slot_of(self.settings_canvas)];
        g.set_st_safe_scene(
            st.safe_scene
                .and_then(|id| scenes.iter().position(|(s, _)| s.get() == id))
                .map_or(-1, |i| i as i32),
        );
        g.set_st_delay(self.delay_code());
        // The host's reason starts in lower case, as API texts do; a line of its own
        // here starts with a capital.
        let reason = self.delay_reason();
        let mut chars = reason.chars();
        let line: String = chars
            .next()
            .map(|c| c.to_uppercase().chain(chars).collect())
            .unwrap_or_default();
        g.set_st_delay_reason(line.into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_safe_button_follows_the_delay_state() {
        assert_eq!(safe_action(delay_code::NONE), None);
        assert_eq!(safe_action(delay_code::FILLING), Some(DelayStep::Cut));
        assert_eq!(safe_action(delay_code::FULL), Some(DelayStep::Cut));
        assert_eq!(safe_action(delay_code::REBUILDING), Some(DelayStep::Cut));
        assert_eq!(safe_action(delay_code::SAFE), Some(DelayStep::Return));
        assert_eq!(safe_action(delay_code::UNDELAYED), Some(DelayStep::Restore));
        assert_eq!(safe_action(delay_code::ENDING), None);
    }

    #[test]
    fn the_memory_estimate_follows_the_bitrates_and_stops_at_the_limit() {
        // 6000 + 160 kbps for 10 s: 7.7 MB, shown rounded up.
        assert_eq!(delay_megabytes(6000, 160, 10), 8);
        assert_eq!(delay_megabytes(50_000, 320, 120), 537);
        assert_eq!(delay_megabytes(0, 0, 10), 0);
    }

    #[test]
    fn the_stream_delay_card_saves_its_settings() {
        let (mut ui, d) = super::super::tests::ui("delay-card");
        ui.set_stream_delay_secs(30.0);
        assert_eq!(ui.stream.stream_delay, None, "no length while off");
        ui.set_stream_delay(true);
        assert_eq!(ui.stream.stream_delay, Some(DEFAULT_STREAM_DELAY_S));
        ui.set_stream_delay_secs(500.0);
        assert_eq!(ui.stream.stream_delay, Some(MAX_STREAM_DELAY_S));
        ui.set_stream_delay_secs(0.0);
        assert_eq!(ui.stream.stream_delay, Some(1));
        ui.set_safe_target(1);
        assert_eq!(ui.stream.safe_cut_target, SafeCutTarget::Still);
        ui.set_safe_target(0);
        assert_eq!(ui.stream.safe_cut_target, SafeCutTarget::Scene);
        let saved: StreamProfile = ui
            .user
            .section(rbs_app::user_session::STREAM)
            .unwrap()
            .unwrap();
        assert_eq!(saved, ui.stream);
        // The estimate: CBR at its rate, VBR at its peak (1.5 times the target here).
        ui.stream.stream_delay = Some(10);
        ui.stream.encoding.rate_control = RateMode::Cbr;
        ui.stream.encoding.video_kbps = 6000;
        ui.stream.encoding.max_video_kbps = None;
        ui.stream.encoding.audio_kbps = 160;
        assert_eq!(ui.delay_estimate_mb(), 8);
        ui.stream.encoding.rate_control = RateMode::Vbr;
        assert_eq!(ui.delay_estimate_mb(), 12);
        ui.set_stream_delay(false);
        assert_eq!(ui.stream.stream_delay, None);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn the_delay_state_drives_the_safe_button_and_the_countdowns() {
        let (mut ui, d) = super::super::tests::ui("delay-state");
        let view = |state, held_ms| {
            Some(StreamDelayView {
                delay_ms: 10_000,
                state,
                held_ms,
                reason: None,
            })
        };
        ui.apply(Update::StreamDelay([
            view(DelayState::Filling, 2_000),
            None,
        ]));
        assert_eq!(ui.delay_code(), delay_code::NONE, "nothing streams yet");
        ui.apply(Update::Stream(StreamUpdate::Started {
            url: "rtmp://example.com/app".into(),
            video_encoder: "x".into(),
            audio_encoder: None,
        }));
        assert_eq!(ui.delay_code(), delay_code::FILLING);
        assert_eq!(ui.delay_secs(), 10);
        // 8 s left, counted from when the state arrived (a test is far below 1 s).
        assert_eq!(ui.delay_left(), "0:08");
        assert_eq!(safe_action(ui.delay_code()), Some(DelayStep::Cut));
        ui.apply(Update::StreamDelay([view(DelayState::Undelayed, 0), None]));
        assert_eq!(safe_action(ui.delay_code()), Some(DelayStep::Restore));
        assert_eq!(ui.delay_left(), "");
        ui.apply(Update::StreamDelay([view(DelayState::Ending, 7_000), None]));
        assert_eq!(ui.delay_left(), "0:07");
        assert_eq!(safe_action(ui.delay_code()), None);
        ui.apply(Update::StreamDelay([None, None]));
        assert_eq!(ui.delay_code(), delay_code::NONE);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn countdowns_read_as_minutes_and_seconds() {
        assert_eq!(countdown(8_000), "0:08");
        assert_eq!(countdown(7_001), "0:08");
        assert_eq!(countdown(65_000), "1:05");
        assert_eq!(countdown(0), "0:00");
    }
}
