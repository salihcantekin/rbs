//! Settings › Audio › Voice check (ADR-0236): the microphones it offers (every audio
//! input source of the collection, from `voice_check.status`), the goals
//! chosen, Start, Cancel and Apply sent as `voice_check.*` calls, and what the card shows
//! of the host's [`Update::VoiceCheck`], for the card and the Voice check window
//! (`crate::voice_window`). Rust keeps no timer: the host's updates move both, and
//! nothing runs while no check does (P13).

use rbs_api::Command;
use rbs_api::request::{
    self as req, Response, VoiceAdvice, VoiceCheckChanged, VoiceCheckCommand, VoiceCheckFailure,
    VoiceCheckGoals, VoiceCheckState, VoiceNoise, VoiceReason, VoiceSpeech,
};
use rbs_app::loudness_settings::PRESETS;
use rbs_app::studio_host::Update;
use rbs_ui::text::Message as Msg;
use slint::{ModelRc, SharedString, VecModel};

/// `message` in the window's words.
fn t(message: &Msg) -> String {
    rbs_app::host_text::text(message)
}

use super::super::{StudioUi, rec_state, st_state, strings};
use crate::ui::{Globals, VoiceCheckData, VoiceLine};

/// What the card keeps between updates.
#[derive(Default)]
pub struct VoiceUi {
    /// The microphones offered, by id and name.
    sources: Vec<(u32, String)>,
    /// The one chosen, by id (kept when the list is read again).
    source: Option<u32>,
    /// The loudness goal: 0 follows the Loudness card, then the presets.
    target: usize,
    /// Background noise: Auto, Off, Light, Strong.
    noise: usize,
    /// Speech: Natural, Even.
    speech: usize,
    /// The `voice_check.status` question while it is out.
    listing: Option<u64>,
    /// The host's last word on a check.
    last: Option<VoiceCheckChanged>,
    /// The Voice check window is open: leaving the Audio page does not cancel.
    window: bool,
    /// Apply was pressed for the last result (cleared by the host's next word).
    applied: bool,
}

impl VoiceUi {
    /// The check runs (recording or being worked out).
    fn busy(&self) -> bool {
        self.last.as_ref().is_some_and(|l| {
            matches!(
                l.state,
                VoiceCheckState::Waiting
                    | VoiceCheckState::Quiet { .. }
                    | VoiceCheckState::Speak { .. }
                    | VoiceCheckState::Analysing
            )
        })
    }

    fn goals(&self) -> VoiceCheckGoals {
        VoiceCheckGoals {
            target: self
                .target
                .checked_sub(1)
                .and_then(|i| PRESETS.get(i))
                .map(|p| p.lufs),
            noise: Some(match self.noise {
                1 => VoiceNoise::Off,
                2 => VoiceNoise::Light,
                3 => VoiceNoise::Strong,
                _ => VoiceNoise::Auto,
            }),
            speech: Some(match self.speech {
                1 => VoiceSpeech::Even,
                _ => VoiceSpeech::Natural,
            }),
            peak_limit: None,
        }
    }
}

/// `v` with a real minus sign and one decimal, then `unit`.
fn level(v: f32, unit: &str) -> String {
    let text = format!("{:.1}", v);
    let text = text
        .strip_prefix('-')
        .map_or(text.clone(), |t| format!("−{t}"));
    if text == "−0.0" {
        return format!("0.0 {unit}");
    }
    format!("{text} {unit}")
}

fn number(settings: &std::collections::BTreeMap<String, serde_json::Value>, key: &str) -> f32 {
    settings
        .get(key)
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(0.0) as f32
}

fn reason_text(r: VoiceReason) -> &'static str {
    match r {
        VoiceReason::NoiseAudible => "The background noise can be heard behind your voice.",
        VoiceReason::NoiseRequested => "You asked for noise removal.",
        VoiceReason::QuietRoom => "The room is quiet enough without it.",
        VoiceReason::NoiseOff => "You turned noise removal off.",
        VoiceReason::RateUnsupported => "It works only at 48 kHz.",
        VoiceReason::LowCut => "Cuts rumble below the voice.",
        VoiceReason::Rumble => "Low rumble was heard, so it cuts a little higher.",
        VoiceReason::ToTarget => "Brings your voice to the loudness goal.",
        VoiceReason::CompressNatural => "Evens out the loudest words, gently.",
        VoiceReason::CompressEven => "Keeps quiet and loud words close together.",
        VoiceReason::KeyCleared => "Its sidechain is cleared: it follows your voice.",
        VoiceReason::PeakLimit => "Keeps peaks under the true-peak limit.",
        _ => "",
    }
}

/// The filter's name and the values that matter, as the card lists them.
fn filter_line(f: &req::VoiceSuggestedFilter) -> VoiceLine {
    use rbs_audio_filters::{compressor, equaliser, gain, limiter, noise};
    let s = &f.settings;
    let value = match f.type_id.as_str() {
        noise::NOISE_SUPPRESSION => {
            let pauses = s.get("voice_gate").and_then(serde_json::Value::as_bool) == Some(true);
            let db = format!("{:.0}", number(s, "max_reduction"));
            t(&if pauses {
                Msg::app_vc_up_to_pauses(db)
            } else {
                Msg::app_vc_up_to(db)
            })
        }
        equaliser::EQUALISER => t(&Msg::app_vc_low_cut(format!(
            "{:.0}",
            number(s, "low_cut_freq")
        ))),
        gain::GAIN => {
            let g = number(s, "gain");
            if g > 0.0 {
                format!("+{}", level(g, "dB"))
            } else {
                level(g, "dB")
            }
        }
        compressor::COMPRESSOR => t(&Msg::app_vc_ratio(
            format!("{:.1}", number(s, "ratio")),
            level(number(s, "threshold"), "dB"),
        )),
        limiter::LIMITER => t(&Msg::app_vc_ceiling(level(number(s, "ceiling"), "dB"))),
        _ => String::new(),
    };
    // The first reason only: a row's help stays one short line (ADR-0094).
    let detail = f
        .reasons
        .iter()
        .map(|r| reason_text(*r))
        .find(|t| !t.is_empty())
        .unwrap_or_default();
    VoiceLine {
        label: filter_name(&f.type_id).into(),
        detail: detail.into(),
        value: value.into(),
    }
}

fn filter_name(type_id: &str) -> String {
    rbs_audio_filters::registry()
        .find(type_id)
        .map_or_else(|| type_id.to_owned(), |t| t.name().to_owned())
}

fn failure_text(f: VoiceCheckFailure) -> &'static str {
    match f {
        VoiceCheckFailure::NoSound => {
            "No sound came from the microphone. Check that it is plugged in and allowed."
        }
        VoiceCheckFailure::NoSpeech => {
            "No voice was heard above the room. Speak closer to the microphone and check again."
        }
        VoiceCheckFailure::SourceChanged => "The microphone changed during the check.",
        VoiceCheckFailure::StudioRestarted => "The studio restarted during the check.",
        VoiceCheckFailure::Cancelled => "",
        _ => "The check could not be finished.",
    }
}

/// Whole seconds left of a phase `length` seconds long, `progress` of the way through.
fn seconds_left(progress: f32, length: f32) -> i32 {
    ((1.0 - progress.clamp(0.0, 1.0)) * length).ceil() as i32
}

fn percent(progress: f32) -> u32 {
    (progress.clamp(0.0, 1.0) * 100.0).round() as u32
}

fn lines(v: Vec<VoiceLine>) -> ModelRc<VoiceLine> {
    ModelRc::new(VecModel::from(v))
}

impl StudioUi {
    /// Takes the host's voice check update and the answer to the microphone list.
    /// Returns true when it was one of them.
    pub(in super::super) fn voice_update(&mut self, u: &Update) -> bool {
        match u {
            Update::VoiceCheck(v) => {
                self.loudness.voice.last = Some(v.clone());
                self.loudness.voice.applied = false;
                true
            }
            Update::ApiAnswer { ticket, result }
                if self.loudness.voice.listing == Some(*ticket) =>
            {
                self.loudness.voice.listing = None;
                if let Ok(Response::VoiceCheckStatus(info)) = result {
                    self.take_voice_sources(&info.sources);
                    let voice = &mut self.loudness.voice;
                    if voice.last.is_none() {
                        voice.last.clone_from(&info.last);
                    }
                }
                true
            }
            _ => false,
        }
    }

    fn take_voice_sources(&mut self, sources: &[req::VoiceCheckSource]) {
        let voice = &mut self.loudness.voice;
        voice.sources = sources.iter().map(|s| (s.source, s.name.clone())).collect();
        let kept = voice
            .source
            .filter(|id| voice.sources.iter().any(|(s, _)| s == id));
        voice.source = kept.or_else(|| voice.sources.first().map(|(id, _)| *id));
    }

    /// The Audio page is shown (`true`) or left: it lists the microphones on entry, and
    /// a check still recording is cancelled when the page is left.
    pub fn voice_page_shown(&mut self, shown: bool) {
        if shown {
            if self.loudness.voice.listing.is_none() {
                let status = Command::VoiceCheck(VoiceCheckCommand::Status);
                self.loudness.voice.listing = Some(self.ask_quietly(status));
            }
        } else if self.loudness.voice.busy() && !self.loudness.voice.window {
            self.voice_cancel();
        }
    }

    /// The Voice check window opened (`true`) or closed; closing it cancels a check
    /// that still runs.
    pub fn voice_window_shown(&mut self, shown: bool) {
        self.loudness.voice.window = shown;
        if !shown && self.loudness.voice.busy() {
            self.voice_cancel();
        }
    }

    /// The microphone picked.
    pub fn voice_source(&mut self, index: i32) {
        self.voice_choose(VoiceChoice::Source, index);
    }

    /// The loudness goal picked.
    pub fn voice_target(&mut self, index: i32) {
        self.voice_choose(VoiceChoice::Target, index);
    }

    /// Background noise picked.
    pub fn voice_noise(&mut self, index: i32) {
        self.voice_choose(VoiceChoice::Noise, index);
    }

    /// Speech picked.
    pub fn voice_speech(&mut self, index: i32) {
        self.voice_choose(VoiceChoice::Speech, index);
    }

    /// A microphone, a goal or a speech choice was picked; a finished check works out
    /// its suggestion again for the new goals.
    fn voice_choose(&mut self, what: VoiceChoice, index: i32) {
        let index = usize::try_from(index).unwrap_or(0);
        let voice = &mut self.loudness.voice;
        match what {
            VoiceChoice::Source => {
                voice.source = voice.sources.get(index).map(|(id, _)| *id);
                return;
            }
            VoiceChoice::Target => voice.target = index.min(PRESETS.len()),
            VoiceChoice::Noise => voice.noise = index.min(3),
            VoiceChoice::Speech => voice.speech = index.min(1),
        }
        let done = voice
            .last
            .as_ref()
            .filter(|l| matches!(l.state, VoiceCheckState::Done { .. }));
        if let Some(l) = done {
            let call = VoiceCheckCommand::SetGoals(req::VoiceCheckSetGoals {
                check: l.check.clone(),
                goals: voice.goals(),
            });
            self.call(Command::VoiceCheck(call));
        }
    }

    /// Start check.
    pub fn voice_start(&mut self) {
        let voice = &self.loudness.voice;
        let Some(source) = voice.source else {
            return;
        };
        let call = VoiceCheckCommand::Start(req::VoiceCheckStart {
            source,
            goals: Some(voice.goals()),
        });
        self.call(Command::VoiceCheck(call));
    }

    /// Cancel: ends the running check.
    pub fn voice_cancel(&mut self) {
        if let Some(l) = &self.loudness.voice.last {
            let call = VoiceCheckCommand::Cancel(req::VoiceCheckRef {
                check: l.check.clone(),
            });
            self.call(Command::VoiceCheck(call));
        }
    }

    /// Apply: the suggestion as one undo step.
    pub fn voice_apply(&mut self) {
        self.loudness.voice.applied = true;
        if let Some(l) = &self.loudness.voice.last {
            let call = VoiceCheckCommand::Apply(req::VoiceCheckRef {
                check: l.check.clone(),
            });
            self.call(Command::VoiceCheck(call));
        }
    }

    /// Pushes the Voice check card into a window's `Mixer` global.
    pub(crate) fn push_voice(&self, g: &Globals<'_>) {
        let Some(m) = &g.mixer else {
            return;
        };
        m.set_voice(self.voice_data());
    }

    fn voice_data(&self) -> VoiceCheckData {
        let voice = &self.loudness.voice;
        let card_target = self
            .loudness
            .view
            .as_ref()
            .map_or(PRESETS[0].lufs, |v| v.target);
        let targets = std::iter::once(t(&Msg::app_vc_as_card(level(card_target, "LUFS"))))
            .chain(PRESETS.iter().map(|p| p.label.to_owned()));
        let live = self.rec_state == rec_state::RECORDING || self.st_state == st_state::LIVE;
        let mut data = VoiceCheckData {
            sources: strings(voice.sources.iter().map(|(_, n)| n.clone())),
            source: voice
                .source
                .and_then(|id| voice.sources.iter().position(|(s, _)| *s == id))
                .map_or(0, |i| i as i32),
            targets: strings(targets),
            target: voice.target as i32,
            noise: voice.noise as i32,
            speech: voice.speech as i32,
            live,
            can_start: voice.source.is_some(),
            ..VoiceCheckData::default()
        };
        let Some(last) = &voice.last else {
            return data;
        };
        let phases = rbs_voice_check::Phases::CHECK;
        let (phase, status, tone): (i32, String, i32) = match &last.state {
            VoiceCheckState::Waiting => (1, "Opening the microphone…".into(), 0),
            VoiceCheckState::Quiet { progress } => {
                data.seconds = seconds_left(*progress, phases.quiet);
                (1, t(&Msg::app_vc_stay_quiet(percent(*progress))), 0)
            }
            VoiceCheckState::Speak { progress } => {
                data.seconds = seconds_left(*progress, phases.speak);
                let text = t(&Msg::app_vc_read_aloud(percent(*progress)));
                (2, text, 0)
            }
            VoiceCheckState::Analysing => (3, "Working out the suggestion…".into(), 0),
            VoiceCheckState::Done { .. } => (4, String::new(), 1),
            VoiceCheckState::Failed { reason } => (5, failure_text(*reason).into(), 2),
            _ => (0, String::new(), 0),
        };
        data.phase = phase;
        data.status = status.into();
        data.tone = tone;
        if let VoiceCheckState::Done {
            measured,
            suggestion,
        } = &last.state
        {
            self.fill_voice_result(&mut data, measured, suggestion);
        }
        data
    }

    fn fill_voice_result(
        &self,
        data: &mut VoiceCheckData,
        m: &req::VoiceMeasured,
        s: &req::VoiceSuggestion,
    ) {
        // At the floor, the microphone sent nothing at all: a device or driver that
        // gates itself, not a quiet room.
        let silent = m.noise_dbfs <= rbs_voice_check::SILENT_DBFS + 0.05;
        let noise = match m.noise_lufs {
            Some(_) => "Heard behind your voice.",
            None if silent => "The microphone sent silence: it may gate itself.",
            None => "Too quiet to hear.",
        };
        let mut measured = vec![
            VoiceLine {
                label: "Your voice".into(),
                detail: "Its loudness while you read, before any filter.".into(),
                value: level(m.speech_lufs, "LUFS").into(),
            },
            VoiceLine {
                label: "Room noise".into(),
                detail: noise.into(),
                value: if silent {
                    "Silent".into()
                } else {
                    level(m.noise_dbfs, "dBFS").into()
                },
            },
            VoiceLine {
                label: "Loudest peak".into(),
                detail: SharedString::new(),
                value: level(m.true_peak, "dBTP").into(),
            },
        ];
        if m.clipped > 0 {
            measured.push(VoiceLine {
                label: "Clipped samples".into(),
                detail: "The microphone's input was too high at times.".into(),
                value: m.clipped.to_string().into(),
            });
        }
        let mut filters: Vec<VoiceLine> = s.filters.iter().map(filter_line).collect();
        filters.extend(s.off.iter().filter(|o| o.exists).map(|o| VoiceLine {
            label: filter_name(&o.type_id).into(),
            detail: reason_text(o.reason).into(),
            value: "Turned off".into(),
        }));
        let advice = s.advice.iter().filter_map(|a| match a {
            VoiceAdvice::RaiseInput => Some(
                "Your microphone is very quiet. Raise its input level in the system or on \
                 the interface, then check again."
                    .to_owned(),
            ),
            VoiceAdvice::LowerInput => Some(
                "Your microphone clipped. Lower its input level in the system or on the \
                 interface, then check again."
                    .to_owned(),
            ),
            VoiceAdvice::FaderNotZero => Some(
                "The microphone's fader is not at 0 dB, so the program will be quieter \
                 than predicted."
                    .to_owned(),
            ),
            _ => None,
        });
        data.measured = lines(measured);
        data.filters = lines(filters);
        data.advice = strings(advice);
        let applied = self.loudness.voice.applied;
        data.predicted = if applied {
            "Applied as one step. Undo brings the old filters back.".into()
        } else {
            t(&Msg::app_vc_predicted(
                level(s.predicted.speech_lufs, "LUFS"),
                level(s.predicted.true_peak, "dBTP"),
            ))
            .into()
        };
        data.can_apply = !applied;
    }
}

/// Which choice of the card was picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VoiceChoice {
    /// The microphone.
    Source,
    /// The loudness goal.
    Target,
    /// Background noise.
    Noise,
    /// Speech.
    Speech,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_read_with_a_real_minus_sign() {
        assert_eq!(level(-16.04, "LUFS"), "−16.0 LUFS");
        assert_eq!(level(3.0, "dB"), "3.0 dB");
        assert_eq!(level(-0.01, "dB"), "0.0 dB");
    }

    #[test]
    fn the_countdown_reads_whole_seconds_left() {
        assert_eq!(seconds_left(0.0, 3.0), 3);
        assert_eq!(seconds_left(0.01, 3.0), 3);
        assert_eq!(seconds_left(0.34, 3.0), 2);
        assert_eq!(seconds_left(0.95, 10.0), 1);
        assert_eq!(seconds_left(1.0, 10.0), 0);
    }

    #[test]
    fn the_first_goal_follows_the_loudness_card() {
        let mut v = VoiceUi::default();
        assert_eq!(v.goals().target, None);
        v.target = 2;
        assert_eq!(v.goals().target, Some(PRESETS[1].lufs));
        v.noise = 3;
        v.speech = 1;
        assert_eq!(v.goals().noise, Some(VoiceNoise::Strong));
        assert_eq!(v.goals().speech, Some(VoiceSpeech::Even));
    }
}
