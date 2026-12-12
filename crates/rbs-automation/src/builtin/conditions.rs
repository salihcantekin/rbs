//! The built-in condition types (ADR-0200 decision 4): the scene on air is or is not
//! one of a list, the stream or the recording runs or not, and a time window.

use rbs_params::doc::{ALL_WEEKDAYS, DocField, DocKind, DocValues};

use crate::error::SettingsError;
use crate::registry::{Condition, ConditionType, Context, Needs, Refs};

/// `org.rbs.condition.program-scene`.
#[derive(Debug, Clone, Copy)]
pub struct ProgramScene;

/// `org.rbs.condition.output`.
#[derive(Debug, Clone, Copy)]
pub struct OutputRunning;

/// `org.rbs.condition.time-window`.
#[derive(Debug, Clone, Copy)]
pub struct TimeWindow;

const SCENE_FIELDS: &[DocField] = &[
    DocField::new("scenes", "Scenes", DocKind::scenes(64)),
    DocField::new("is", "Is one of them", DocKind::toggle(true))
        .with_help("Off: the scene on air is none of them."),
];

struct Scenes {
    scenes: Vec<u32>,
    is: bool,
}

impl ConditionType for ProgramScene {
    fn id(&self) -> &'static str {
        super::PROGRAM_SCENE
    }

    fn name(&self) -> &'static str {
        "Scene on air"
    }

    fn fields(&self) -> &'static [DocField] {
        SCENE_FIELDS
    }

    fn compile(&self, values: &DocValues) -> Result<Box<dyn Condition>, SettingsError> {
        let scenes = values.ids("scenes").unwrap_or_default().to_vec();
        if scenes.is_empty() {
            return Err(SettingsError::Missing {
                field: "scenes",
                ask: "choose at least one scene",
            });
        }
        Ok(Box::new(Scenes {
            scenes,
            is: values.toggle("is").unwrap_or(true),
        }))
    }
}

impl Condition for Scenes {
    fn holds(&self, cx: &Context<'_>) -> bool {
        let on = cx.studio.program.is_some_and(|p| self.scenes.contains(&p));
        on == self.is
    }

    fn refs(&self) -> Refs {
        Refs {
            scenes: self.scenes.clone(),
            ..Refs::default()
        }
    }
}

const OUTPUTS: &[(&str, &str)] = &[("stream", "Stream"), ("recording", "Recording")];

const OUTPUT_FIELDS: &[DocField] = &[
    DocField::new("output", "Output", DocKind::choice(OUTPUTS, "stream")),
    DocField::new("running", "Running", DocKind::toggle(true)),
];

#[derive(Clone, Copy)]
enum Output {
    Stream,
    Recording,
}

struct Running {
    output: Output,
    running: bool,
}

impl ConditionType for OutputRunning {
    fn id(&self) -> &'static str {
        super::OUTPUT
    }

    fn name(&self) -> &'static str {
        "Stream or recording"
    }

    fn fields(&self) -> &'static [DocField] {
        OUTPUT_FIELDS
    }

    fn compile(&self, values: &DocValues) -> Result<Box<dyn Condition>, SettingsError> {
        let output = match values.text("output") {
            Some("recording") => Output::Recording,
            _ => Output::Stream,
        };
        Ok(Box::new(Running {
            output,
            running: values.toggle("running").unwrap_or(true),
        }))
    }
}

impl Condition for Running {
    fn holds(&self, cx: &Context<'_>) -> bool {
        let on = match self.output {
            Output::Stream => cx.studio.streaming,
            Output::Recording => cx.studio.recording,
        };
        on == self.running
    }
}

const WINDOW_FIELDS: &[DocField] = &[
    DocField::new("from", "From", DocKind::time_of_day(0)).required(),
    DocField::new("to", "Until", DocKind::time_of_day(0))
        .required()
        .with_help("Earlier than From runs past midnight."),
    DocField::new("days", "Days", DocKind::weekdays(ALL_WEEKDAYS)),
];

struct Window {
    from_s: u32,
    to_s: u32,
    days: u8,
}

impl ConditionType for TimeWindow {
    fn id(&self) -> &'static str {
        super::TIME_WINDOW
    }

    fn name(&self) -> &'static str {
        "Time window"
    }

    fn fields(&self) -> &'static [DocField] {
        WINDOW_FIELDS
    }

    fn compile(&self, values: &DocValues) -> Result<Box<dyn Condition>, SettingsError> {
        let from_s = values.time_of_day("from").unwrap_or(0);
        let to_s = values.time_of_day("to").unwrap_or(0);
        if from_s == to_s {
            return Err(SettingsError::Invalid {
                field: "to",
                why: "the window needs different start and end times",
            });
        }
        Ok(Box::new(Window {
            from_s,
            to_s,
            days: values.weekdays("days").unwrap_or(ALL_WEEKDAYS),
        }))
    }
}

impl Condition for Window {
    fn needs(&self) -> Needs {
        Needs {
            wall_time: true,
            ..Needs::default()
        }
    }

    /// From `from` up to, not including, `to`; a window whose end is before its start
    /// runs past midnight, and its weekday is the day it started.
    fn holds(&self, cx: &Context<'_>) -> bool {
        let local = cx.at.local;
        let t = local.second_of_day;
        if self.from_s < self.to_s {
            return self.days & local.weekday_bit() != 0 && (self.from_s..self.to_s).contains(&t);
        }
        if t >= self.from_s {
            return self.days & local.weekday_bit() != 0;
        }
        let yesterday = (local.weekday + 6) % 7;
        t < self.to_s && self.days & (1 << yesterday) != 0
    }
}
