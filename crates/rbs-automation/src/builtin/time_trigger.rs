//! `org.rbs.trigger.time` (ADR-0200 decisions 4 and 9): a time of day on chosen
//! weekdays, or the scene on air has been on air for a duration.
//!
//! A time of day is planned from the local wall time: the trigger asks to be woken at
//! the time, but never sleeps longer than [`WALL_REPLAN`], and re-plans on every wake,
//! so a sleep of the computer or a clock change is caught on the next wake. It runs
//! once per local day, and is skipped when the wake comes more than
//! [`MISSED_AFTER_S`] seconds late.

use std::time::Duration;

use rbs_core::time::Timestamp;
use rbs_params::doc::{ALL_WEEKDAYS, DocField, DocKind, DocValues};

use crate::error::SettingsError;
use crate::registry::{Context, Needs, Refs, Signal, Trigger, TriggerType};
use crate::time::{DAY_S, MISSED_AFTER_S, WALL_REPLAN};

/// The time trigger type.
#[derive(Debug, Clone, Copy)]
pub struct TimeTrigger;

const MODES: &[(&str, &str)] = &[
    ("time_of_day", "At a time of day"),
    ("on_air_for", "On air for"),
];

const FIELDS: &[DocField] = &[
    DocField::new("mode", "When", DocKind::choice(MODES, "time_of_day")),
    DocField::new("at", "Time", DocKind::time_of_day(0))
        .optional()
        .shown_when("mode", "time_of_day"),
    DocField::new("days", "Days", DocKind::weekdays(ALL_WEEKDAYS))
        .shown_when("mode", "time_of_day"),
    DocField::new("duration_s", "Duration", DocKind::int(1, 86_400, 60, "s"))
        .optional()
        .shown_when("mode", "on_air_for"),
    DocField::new("scene", "Scene", DocKind::scene())
        .optional()
        .shown_when("mode", "on_air_for")
        .with_help("Only this scene; any scene when left out."),
];

enum Compiled {
    TimeOfDay {
        at_s: u32,
        days: u8,
        last_day: Option<i64>,
    },
    OnAirFor {
        duration: Duration,
        scene: Option<u32>,
        fired_for: Option<Timestamp>,
    },
}

impl TriggerType for TimeTrigger {
    fn id(&self) -> &'static str {
        super::TIME
    }

    fn name(&self) -> &'static str {
        "Time"
    }

    fn fields(&self) -> &'static [DocField] {
        FIELDS
    }

    fn compile(&self, values: &DocValues) -> Result<Box<dyn Trigger>, SettingsError> {
        Ok(Box::new(if values.text("mode") == Some("on_air_for") {
            let duration_s = values.int("duration_s").ok_or(SettingsError::Missing {
                field: "duration_s",
                ask: "set the duration",
            })?;
            Compiled::OnAirFor {
                duration: Duration::from_secs(u64::try_from(duration_s).unwrap_or(1)),
                scene: values.id("scene"),
                fired_for: None,
            }
        } else {
            Compiled::TimeOfDay {
                at_s: values.time_of_day("at").ok_or(SettingsError::Missing {
                    field: "at",
                    ask: "set the time",
                })?,
                days: values.weekdays("days").unwrap_or(ALL_WEEKDAYS),
                last_day: None,
            }
        }))
    }
}

impl Trigger for Compiled {
    fn needs(&self) -> Needs {
        Needs {
            deadline: true,
            wall_time: matches!(self, Compiled::TimeOfDay { .. }),
            ..Needs::default()
        }
    }

    fn fire(&mut self, cx: &Context<'_>, signal: Signal<'_>) -> bool {
        if !matches!(signal, Signal::Tick) {
            return false;
        }
        match self {
            Compiled::TimeOfDay {
                at_s,
                days,
                last_day,
            } => {
                let local = cx.at.local;
                let late = local.second_of_day.checked_sub(*at_s);
                let due = late.is_some_and(|late| late <= MISSED_AFTER_S);
                if !due || *last_day == Some(local.day) {
                    return false;
                }
                // Today's time is used up on any weekday, so the next wake is tomorrow.
                *last_day = Some(local.day);
                *days & local.weekday_bit() != 0
            }
            Compiled::OnAirFor {
                duration,
                scene,
                fired_for,
            } => {
                let Some(since) = on_air_since(cx, *scene) else {
                    return false;
                };
                if *fired_for == Some(since) || cx.at.now.saturating_since(since) < *duration {
                    return false;
                }
                *fired_for = Some(since);
                true
            }
        }
    }

    fn deadline(&self, cx: &Context<'_>) -> Option<Timestamp> {
        match self {
            Compiled::TimeOfDay { at_s, last_day, .. } => {
                let local = cx.at.local;
                let missed = local.second_of_day > *at_s + MISSED_AFTER_S;
                let wait_s = if *last_day == Some(local.day) || missed {
                    DAY_S - local.second_of_day + at_s
                } else {
                    // Due now when the time passed less than a minute ago.
                    at_s.saturating_sub(local.second_of_day)
                };
                let wait = Duration::from_secs(u64::from(wait_s)).min(WALL_REPLAN);
                Some(cx.at.now + wait)
            }
            Compiled::OnAirFor {
                duration,
                scene,
                fired_for,
            } => {
                let since = on_air_since(cx, *scene)?;
                (*fired_for != Some(since)).then(|| since + *duration)
            }
        }
    }

    fn refs(&self) -> Refs {
        match self {
            Compiled::OnAirFor { scene, .. } => Refs {
                scenes: scene.iter().copied().collect(),
                ..Refs::default()
            },
            Compiled::TimeOfDay { .. } => Refs::default(),
        }
    }
}

/// When the scene on air went on air, if it is the one asked for.
fn on_air_since(cx: &Context<'_>, scene: Option<u32>) -> Option<Timestamp> {
    let program = cx.studio.program?;
    if scene.is_some_and(|s| s != program) {
        return None;
    }
    cx.studio.program_since
}
