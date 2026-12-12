//! `org.rbs.trigger.app-focus`: the foreground application becomes, or stops being, a
//! named app (ADR-0200 decisions 4 and 7). The app is the executable name on Windows
//! (`game.exe`) and the bundle id on macOS (`com.example.game`), compared without
//! case. RBS itself never reaches the engine as a foreground app.

use rbs_core::time::Timestamp;
use rbs_params::doc::{DocField, DocKind, DocValues, TextHint};

use crate::error::SettingsError;
use crate::registry::{Context, Needs, Signal, Trigger, TriggerType};

/// The list of the apps that could come to the front now (`automation.field_options`).
pub const RUNNING_APPS: &str = "running_apps";

/// The app-focus trigger type.
#[derive(Debug, Clone, Copy)]
pub struct AppFocus;

const WHEN: &[(&str, &str)] = &[
    ("gains", "Comes to the front"),
    ("loses", "Leaves the front"),
];

const FIELDS: &[DocField] = &[
    DocField::new("app", "App", DocKind::text(256, TextHint::SingleLine, ""))
        .required()
        .with_help("The program file on Windows (game.exe), the bundle id on macOS.")
        .suggest(RUNNING_APPS),
    DocField::new("when", "When", DocKind::choice(WHEN, "gains")),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum When {
    Gains,
    Loses,
}

struct Compiled {
    app: String,
    when: When,
    focused: bool,
}

impl TriggerType for AppFocus {
    fn id(&self) -> &'static str {
        super::APP_FOCUS
    }

    fn name(&self) -> &'static str {
        "App in front"
    }

    fn fields(&self) -> &'static [DocField] {
        FIELDS
    }

    fn compile(&self, values: &DocValues) -> Result<Box<dyn Trigger>, SettingsError> {
        let app = values.text("app").unwrap_or_default().trim().to_owned();
        if app.is_empty() {
            return Err(SettingsError::Missing {
                field: "app",
                ask: "name the app",
            });
        }
        let when = match values.text("when") {
            Some("loses") => When::Loses,
            _ => When::Gains,
        };
        Ok(Box::new(Compiled {
            app,
            when,
            focused: false,
        }))
    }
}

impl Trigger for Compiled {
    fn needs(&self) -> Needs {
        Needs {
            foreground: true,
            ..Needs::default()
        }
    }

    fn fire(&mut self, _cx: &Context<'_>, signal: Signal<'_>) -> bool {
        let Signal::Foreground(app) = signal else {
            return false;
        };
        let now = app.is_some_and(|a| a.eq_ignore_ascii_case(&self.app));
        let was = std::mem::replace(&mut self.focused, now);
        match self.when {
            When::Gains => now && !was,
            When::Loses => was && !now,
        }
    }

    fn deadline(&self, _cx: &Context<'_>) -> Option<Timestamp> {
        None
    }
}
