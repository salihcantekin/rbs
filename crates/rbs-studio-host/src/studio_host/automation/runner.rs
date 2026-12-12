//! The `automation` thread (ADR-0200 decisions 1 and 2): it exists only while an
//! enabled rule needs it, runs the engine, sleeps on its input channel until the
//! engine's next deadline (or until the next input when there is none) and hands
//! what the engine wants done to the control thread's queue.

use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Weak};
use std::thread::JoinHandle;

use rbs_automation::engine::{Engine, Input, RuleSet};
use rbs_automation::registry::AutomationRegistry;
use rbs_automation::time::{LocalTime, Moment};
use rbs_core::time::{Clock, Timestamp};

use crate::levels::{LevelFeed, LevelReader};

/// How often an `audio-level` rule's levels are read.
const LEVEL_PERIOD: std::time::Duration = std::time::Duration::from_millis(100);

use super::super::Msg;
use super::super::control_out::ControlOut;

/// The running automation thread. Dropping it without [`Runner::stop`] leaves the
/// thread to end once every sender is gone.
pub(in crate::studio_host) struct Runner {
    tx: Sender<Tagged>,
    thread: Option<JoinHandle<()>>,
}

/// An input, and for a rule set the epoch the control thread gave it: the thread
/// tags every output batch with the epoch of the rules it was computed with.
type Tagged = (Option<u64>, Input);

impl Runner {
    /// Starts the thread with the rules of `epoch`, then the starting snapshot.
    pub(in crate::studio_host) fn start(
        registry: Arc<AutomationRegistry>,
        clock: Arc<dyn Clock>,
        inbox: Weak<ControlOut>,
        levels: Arc<LevelFeed>,
        (epoch, rules): (u64, RuleSet),
        snapshot: Input,
    ) -> std::io::Result<Self> {
        // Its first sample starts from now, not from the last time it ran.
        levels.reset(LevelReader::Automation);
        let (tx, rx) = mpsc::channel::<Tagged>();
        let _ = tx.send((Some(epoch), Input::Rules(rules)));
        let _ = tx.send((None, snapshot));
        let thread = std::thread::Builder::new()
            .name("rbs-automation".into())
            .spawn(move || {
                rbs_crash::report_panics_on_this_thread();
                let mut engine = Engine::new(registry);
                let mut epoch = 0;
                let mut next_levels: Option<Timestamp> = None;
                loop {
                    // Levels at 10 Hz while a rule reads them (decision 8).
                    next_levels = match (engine.needs().levels, next_levels) {
                        (false, _) => None,
                        (true, None) => Some(clock.now() + LEVEL_PERIOD),
                        (true, due) => due,
                    };
                    let deadline = match (engine.next_deadline(), next_levels) {
                        (Some(a), Some(b)) => Some(a.min(b)),
                        (a, b) => a.or(b),
                    };
                    let (tag, input) = match deadline {
                        None => match rx.recv() {
                            Ok(i) => i,
                            Err(_) => break,
                        },
                        Some(due) => match rx.recv_timeout(due.saturating_since(clock.now())) {
                            Ok(i) => i,
                            Err(RecvTimeoutError::Timeout) => {
                                let now = clock.now();
                                match next_levels {
                                    Some(due) if due <= now => {
                                        next_levels = Some(now + LEVEL_PERIOD);
                                        let rows = levels.read(LevelReader::Automation);
                                        (None, Input::Levels(rows.unwrap_or_default()))
                                    }
                                    _ => (None, Input::Tick),
                                }
                            }
                            Err(RecvTimeoutError::Disconnected) => break,
                        },
                    };
                    if let Some(e) = tag {
                        epoch = e;
                    }
                    let outputs = engine.handle(input, moment(clock.as_ref()));
                    if outputs.is_empty() {
                        continue;
                    }
                    let Some(out) = inbox.upgrade() else { break };
                    let _ = out.send(Msg::Automation { epoch, outputs });
                }
            })?;
        Ok(Self {
            tx,
            thread: Some(thread),
        })
    }

    /// Hands the engine one input. Never blocks.
    pub(in crate::studio_host) fn send(&self, input: Input) {
        let _ = self.tx.send((None, input));
    }

    /// Hands the engine the rule set of `epoch`.
    pub(in crate::studio_host) fn send_rules(&self, epoch: u64, rules: RuleSet) {
        let _ = self.tx.send((Some(epoch), Input::Rules(rules)));
    }

    /// A sender for the event sink, which must be removed before [`Runner::stop`].
    pub(in crate::studio_host) fn sender(&self) -> Sender<(Option<u64>, Input)> {
        self.tx.clone()
    }

    /// Ends the thread and waits for it. Every other sender must be gone first.
    pub(in crate::studio_host) fn stop(self) {
        let Self { tx, thread, .. } = self;
        drop(tx);
        if let Some(t) = thread {
            let _ = t.join();
        }
    }
}

/// The master clock and the local wall time, read together.
pub(in crate::studio_host) fn moment(clock: &dyn Clock) -> Moment {
    use chrono::{Datelike, Timelike};
    let local = chrono::Local::now().naive_local();
    // Days from 0001-01-01 to 1970-01-01.
    const UNIX_DAY_FROM_CE: i64 = 719_163;
    let day = i64::from(local.date().num_days_from_ce()) - UNIX_DAY_FROM_CE;
    let weekday = local.weekday().num_days_from_monday() as u8;
    Moment {
        now: clock.now(),
        local: LocalTime::new(day, weekday, local.num_seconds_from_midnight()),
    }
}
