//! `org.rbs.trigger.audio-level`: a heard source stays above or below a level for a
//! hold time (ADR-0200 decisions 4 and 8). The level is the loudest channel's RMS.
//! Separate on and off levels keep a level near the line from firing again and again:
//! the trigger fires once on entering its state and re-arms only after the level
//! passes the off level.

use std::time::Duration;

use rbs_core::time::Timestamp;
use rbs_params::doc::{DocField, DocKind, DocValues};

use crate::error::SettingsError;
use crate::registry::{Context, Needs, Refs, Signal, Trigger, TriggerType};

/// The audio-level trigger type.
#[derive(Debug, Clone, Copy)]
pub struct AudioLevel;

/// The lowest level a sample carries (silence on the wire).
const FLOOR_DB: f32 = -120.0;
/// Longest hold time: one hour.
const MAX_HOLD_MS: i64 = 3_600_000;

const WHEN: &[(&str, &str)] = &[("above", "Above a level"), ("below", "Below a level")];

const FIELDS: &[DocField] = &[
    DocField::new("source", "Source", DocKind::source())
        .with_help("A source with sound. Off air it keeps running while this rule is on."),
    DocField::new("when", "When", DocKind::choice(WHEN, "above")),
    DocField::new(
        "on_db",
        "Level",
        DocKind::number(FLOOR_DB, 0.0, -30.0, 1.0, "dBFS"),
    )
    .optional()
    .with_help("Fires when the sound passes this level. Left out: -30 dBFS above, -40 below."),
    DocField::new(
        "off_db",
        "Reset level",
        DocKind::number(FLOOR_DB, 0.0, -40.0, 1.0, "dBFS"),
    )
    .optional()
    .with_help("Fires again only after the sound passes this level the other way. Left out: -40 dBFS above, -30 below."),
    DocField::new("hold_ms", "Hold", DocKind::int(0, MAX_HOLD_MS, 1_000, "ms"))
        .optional()
        .with_help("How long the level must hold first. Left out: 1 s above, 10 s below."),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum When {
    Above,
    Below,
}

impl When {
    /// Defaults: talking is above −30 dBFS after 1 s and ends below −40; silence is
    /// below −40 dBFS for 10 s and ends above −30.
    fn defaults(self) -> (f32, f32, u32) {
        match self {
            When::Above => (-30.0, -40.0, 1_000),
            When::Below => (-40.0, -30.0, 10_000),
        }
    }
}

struct Compiled {
    source: u32,
    when: When,
    on_db: f32,
    off_db: f32,
    hold: Duration,
    active: bool,
    since: Option<Timestamp>,
}

impl TriggerType for AudioLevel {
    fn id(&self) -> &'static str {
        super::AUDIO_LEVEL
    }

    fn name(&self) -> &'static str {
        "Sound level"
    }

    fn fields(&self) -> &'static [DocField] {
        FIELDS
    }

    fn compile(&self, values: &DocValues) -> Result<Box<dyn Trigger>, SettingsError> {
        let source = values.id("source").ok_or(SettingsError::Missing {
            field: "source",
            ask: "choose a source",
        })?;
        let when = match values.text("when") {
            Some("below") => When::Below,
            _ => When::Above,
        };
        let (on, off, hold) = when.defaults();
        let on_db = values.number("on_db").unwrap_or(on);
        let off_db = values.number("off_db").unwrap_or(off);
        let hold_ms = values.int("hold_ms").unwrap_or(i64::from(hold));
        let ordered = match when {
            When::Above => off_db <= on_db,
            When::Below => off_db >= on_db,
        };
        if !ordered {
            return Err(SettingsError::Invalid {
                field: "off_db",
                why: match when {
                    When::Above => "the off level must not be above the on level",
                    When::Below => "the off level must not be below the on level",
                },
            });
        }
        Ok(Box::new(Compiled {
            source,
            when,
            on_db,
            off_db,
            hold: Duration::from_millis(u64::try_from(hold_ms).unwrap_or(0)),
            active: false,
            since: None,
        }))
    }
}

impl Compiled {
    fn level(&self, rows: &[rbs_api::types::SourceLevels]) -> f32 {
        rows.iter()
            .find(|r| r.source == self.source)
            .and_then(|r| r.rms_db.iter().copied().reduce(f32::max))
            .unwrap_or(FLOOR_DB)
    }

    fn entering(&self, db: f32) -> bool {
        match self.when {
            When::Above => db >= self.on_db,
            When::Below => db <= self.on_db,
        }
    }

    fn leaving(&self, db: f32) -> bool {
        match self.when {
            When::Above => db < self.off_db,
            When::Below => db > self.off_db,
        }
    }
}

impl Trigger for Compiled {
    fn needs(&self) -> Needs {
        Needs {
            levels: true,
            ..Needs::default()
        }
    }

    fn fire(&mut self, cx: &Context<'_>, signal: Signal<'_>) -> bool {
        let Signal::Levels(rows) = signal else {
            return false;
        };
        let db = self.level(rows);
        let now = cx.at.now;
        if self.active {
            if self.leaving(db) {
                self.active = false;
            }
            return false;
        }
        if !self.entering(db) {
            self.since = None;
            return false;
        }
        let since = *self.since.get_or_insert(now);
        if now.saturating_since(since) >= self.hold {
            self.active = true;
            self.since = None;
            return true;
        }
        false
    }

    fn deadline(&self, _cx: &Context<'_>) -> Option<Timestamp> {
        None
    }

    fn refs(&self) -> Refs {
        Refs {
            sources: vec![self.source],
            ..Refs::default()
        }
    }
}
