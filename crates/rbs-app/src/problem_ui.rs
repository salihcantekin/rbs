//! The problem strip's button on the picture panels (ADR-0237 decision 7): Settings at
//! the setting that helps, the Stats panel, or the failed source's settings.

use rbs_app::studio_host::OutputCanvas;
use rbs_app::studio_host::problems::{LossCause, ProblemKind};

use crate::menu_bar::{SettingsTarget, settings_section};
use crate::studio_ui::top_problem;
use crate::{App, Ctx, entry};

/// The codes of `Studio.problem-action-code` (ADR-0237 decision 7); 0 is no button.
pub mod problem_action {
    /// Settings at the output's encoding card.
    pub const ENCODER: i32 = 1;
    /// Settings at the stream's encoding card (its bitrate).
    pub const STREAM: i32 = 2;
    /// Settings at the stream's connection card.
    pub const CONNECTION: i32 = 3;
    /// The Stats panel.
    pub const STATS: i32 = 4;
    /// Settings at the recording folder.
    pub const FOLDER: i32 = 5;
    /// The source's settings.
    pub const SOURCE: i32 = 6;
}

/// The button of a problem: its `Studio.problem-action-code`.
pub fn problem_action_of(kind: &rbs_app::studio_host::problems::ProblemKind) -> i32 {
    use rbs_app::studio_host::problems::{LossCause, ProblemKind as K};
    match kind {
        K::Lag {
            cause: LossCause::Encoder,
            ..
        } => problem_action::ENCODER,
        K::Lag {
            cause: LossCause::Network,
            ..
        } => problem_action::STREAM,
        K::Connection | K::DestinationFailed => problem_action::CONNECTION,
        K::Lag {
            cause: LossCause::Gpu,
            ..
        }
        | K::Render
        | K::Audio
        | K::Memory => problem_action::STATS,
        K::Disk => problem_action::FOLDER,
        K::Source(_) => problem_action::SOURCE,
    }
}

/// What the button of a problem does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Help {
    /// Settings at a section's settings-index key.
    Settings(&'static str, &'static str),
    /// The Stats panel.
    Stats,
    /// The source's settings window.
    Source(i32),
}

/// The help for `kind`.
pub(crate) fn help_of(kind: &ProblemKind) -> Help {
    match kind {
        ProblemKind::Lag {
            stream: false,
            cause: LossCause::Encoder,
        } => Help::Settings("recording", "settings.recording.encoding"),
        ProblemKind::Lag {
            stream: true,
            cause: LossCause::Encoder | LossCause::Network,
        } => Help::Settings("stream", "settings.stream.encoding"),
        ProblemKind::Connection | ProblemKind::DestinationFailed => {
            Help::Settings("stream", "settings.stream.connection")
        }
        ProblemKind::Disk => Help::Settings("recording", "recording.folder"),
        ProblemKind::Source(id) => Help::Source(id.get() as i32),
        ProblemKind::Lag { .. }
        | ProblemKind::Render
        | ProblemKind::Audio
        | ProblemKind::Memory => Help::Stats,
    }
}

impl App {
    /// Settings › General's "Show problems on the Program panel" (ADR-0237 decision 9),
    /// saved in `app.toml`.
    pub(crate) fn set_show_problems(&mut self, on: bool) {
        if self.bg.show_problems == on {
            return;
        }
        self.bg.show_problems = on;
        self.studio.problems.shown = on;
        if let Err(e) = rbs_app::background::save(&self.config, &self.bg) {
            self.show_error(crate::UiError::Other(format!(
                "The setting was not saved: {e}"
            )));
        }
    }
}

/// Wires `Studio.problem-action`.
pub(crate) fn install(g: &crate::Globals<'_>, ctx: &Ctx) {
    let ctx = ctx.clone();
    g.on_problem_action(move |vertical| {
        let canvas = if vertical {
            OutputCanvas::Vertical
        } else {
            OutputCanvas::Main
        };
        let c = ctx.clone();
        entry::guard(|| {
            ctx.update(move |app: &mut App| {
                let Some(p) = top_problem(&app.studio.problems.list, canvas) else {
                    return;
                };
                match help_of(&p.kind) {
                    Help::Settings(section, key) => {
                        if let Some(section) = settings_section(section) {
                            c.open_settings(section, Some(SettingsTarget::Setting(key.to_owned())));
                        }
                    }
                    Help::Stats => crate::automation_page::show_panel_by_id(app, "rbs.stats"),
                    Help::Source(id) => crate::tool_windows::open_source_settings(&c, app, id),
                }
            });
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_help_key_is_a_settings_index_key_of_its_section() {
        let kinds = [
            ProblemKind::Lag {
                stream: false,
                cause: LossCause::Encoder,
            },
            ProblemKind::Lag {
                stream: true,
                cause: LossCause::Network,
            },
            ProblemKind::Connection,
            ProblemKind::Disk,
            ProblemKind::DestinationFailed,
        ];
        for k in kinds {
            let Help::Settings(section, key) = help_of(&k) else {
                panic!("{k:?} opens Settings");
            };
            assert!(settings_section(section).is_some(), "{section}");
            assert!(
                rbs_ui::settings_index::place(key, Some(section)).is_some(),
                "{key} in {section}"
            );
        }
    }

    #[test]
    fn the_strip_button_words_match_what_it_does() {
        use rbs_scene::model::SourceId;
        let enc = |stream| ProblemKind::Lag {
            stream,
            cause: LossCause::Encoder,
        };
        let kinds = [
            enc(false),
            enc(true),
            ProblemKind::Lag {
                stream: true,
                cause: LossCause::Gpu,
            },
            ProblemKind::Lag {
                stream: true,
                cause: LossCause::Network,
            },
            ProblemKind::Render,
            ProblemKind::Audio,
            ProblemKind::Memory,
            ProblemKind::Disk,
            ProblemKind::Connection,
            ProblemKind::DestinationFailed,
            ProblemKind::Source(SourceId::from_raw(3)),
        ];
        for k in kinds {
            let want = match help_of(&k) {
                _ if k == enc(true) => problem_action::ENCODER,
                Help::Settings(_, "settings.recording.encoding") => problem_action::ENCODER,
                Help::Settings(_, "settings.stream.encoding") => problem_action::STREAM,
                Help::Settings(_, "settings.stream.connection") => problem_action::CONNECTION,
                Help::Settings(_, "recording.folder") => problem_action::FOLDER,
                Help::Settings(_, other) => panic!("{other}"),
                Help::Stats => problem_action::STATS,
                Help::Source(_) => problem_action::SOURCE,
            };
            assert_eq!(problem_action_of(&k), want, "{k:?}");
        }
    }

    #[test]
    fn slow_pictures_and_late_workers_show_the_stats() {
        for k in [
            ProblemKind::Lag {
                stream: true,
                cause: LossCause::Gpu,
            },
            ProblemKind::Render,
            ProblemKind::Audio,
            ProblemKind::Memory,
        ] {
            assert_eq!(help_of(&k), Help::Stats);
        }
    }
}
