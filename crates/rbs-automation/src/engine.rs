//! The automation engine (ADR-0200 decisions 1, 4 and 6): a pure state machine.
//! [`Engine::handle`] takes one input and the time, and returns what to do;
//! [`Engine::next_deadline`] says when it next needs to be woken. It has no thread,
//! clock or I/O of its own, so tests drive it with any time they like.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use rbs_api::types::SourceLevels;
use rbs_api::{Command, Event};
use rbs_core::time::Timestamp;

use crate::error::{ActionFailed, NotRunnable, RuleError};
use crate::registry::{
    AutomationRegistry, Condition, Context, Needs, Refs, Signal, Trigger, values,
};
use crate::rule::{Action, Author, Rule, RuleId};
use crate::state::{Change, StudioCopy};
use crate::time::{LocalTime, Moment, WALL_REPLAN};

/// A rule fired by an automation-origin event at this depth is skipped (decision 6).
pub const MAX_CHAIN: u8 = 3;

/// More than this many actions in [`LIMIT_WINDOW`] pauses automation (decision 6).
pub const MAX_ACTIONS_IN_WINDOW: usize = 20;

/// The window of the action limit.
pub const LIMIT_WINDOW: Duration = Duration::from_secs(10);

/// The longest an action waits for the transition the action before it started: a
/// transition whose end never arrives does not hold the run.
pub const SETTLE_CAP: Duration = Duration::from_secs(10);

/// How long a scene change after a scene-switching action counts as that action's.
const EXPECT_PROGRAM_FOR: Duration = Duration::from_secs(30);

/// The id of one run of a rule's actions.
pub type RunId = u64;

/// Settings of the whole automation document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    /// After a scene change not made by automation, scene-switching rules wait this
    /// long; 0 turns the hold off (decision 4).
    pub manual_hold_ms: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            manual_hold_ms: 10_000,
        }
    }
}

/// The rules of one scene collection.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RuleSet {
    /// The collection they belong to; another collection drops every pending run.
    pub collection: String,
    /// The rules, in list order (ties of priority go to the earlier rule).
    pub rules: Vec<Rule>,
    /// The document's settings.
    pub settings: Settings,
}

impl RuleSet {
    /// Whether the automation thread must exist (decision 2): an enabled rule with a
    /// trigger other than `manual`, or with an action that waits.
    pub fn needs_thread(&self) -> bool {
        self.rules
            .iter()
            .any(|r| r.enabled && (r.trigger.type_id != crate::builtin::MANUAL || r.waits()))
    }
}

/// One input to the engine.
#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    /// A new rule set from the control thread (decision 3).
    Rules(RuleSet),
    /// The starting state: applied without firing anything.
    Snapshot(Vec<Event>),
    /// A control API state event. `origin` is the chain depth of the automation run
    /// whose request caused it synchronously, `None` when it did not come from one.
    Event {
        /// The event.
        event: Event,
        /// Its automation origin.
        origin: Option<u8>,
    },
    /// A level sample of the heard sources.
    Levels(Vec<SourceLevels>),
    /// The foreground application changed (`None`: unknown).
    Foreground(Option<String>),
    /// The deadline passed, or the thread woke to re-plan.
    Tick,
    /// `automation.run`: run a rule's actions now.
    Run(RuleId),
    /// The control thread's answer to an action.
    Done {
        /// The run the action belongs to.
        run: RunId,
        /// `Err` when the action failed; the run stops.
        result: Result<(), ActionFailed>,
        /// The action started a transition on the main canvas that has not ended:
        /// the run's next action waits for its end (at most [`SETTLE_CAP`]).
        settling: bool,
    },
    /// `automation.pause`: drops pending runs.
    Pause,
    /// `automation.resume`.
    Resume,
}

/// A request for the control thread's automation queue.
#[derive(Debug, Clone, PartialEq)]
pub struct ActionRequest {
    /// The run; its answer comes back as [`Input::Done`].
    pub run: RunId,
    /// The rule.
    pub rule: RuleId,
    /// Who saved the rule; the request runs with no more than they have.
    pub author: Author,
    /// The request.
    pub command: Command,
    /// The run's chain depth, carried by the events this request causes.
    pub depth: u8,
}

/// Why a rule that fired did not run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Skip {
    /// It cannot run.
    NotRunnable(NotRunnable),
    /// Automation is paused.
    Paused,
    /// Its previous run is still going.
    Running,
    /// Its cooldown has not passed.
    Cooldown,
    /// A stream or recording runs and the rule does not run while live.
    Live,
    /// A scene was changed by hand a moment ago.
    ManualHold,
    /// The stream was cut to its live safe scene (ADR-0250 decision 8): scene switches
    /// wait for Restore delay or a scene switch by the user.
    SafeScene,
    /// A condition does not hold.
    Conditions,
    /// Another rule that fired on the same input has a higher priority.
    Priority,
    /// It was fired by a chain of automation runs [`MAX_CHAIN`] deep.
    Chain,
}

/// What the engine wants done.
#[derive(Debug, Clone, PartialEq)]
pub enum Output {
    /// Send this request (boxed: a command carries a whole item style).
    Request(Box<ActionRequest>),
    /// A run of the rule started.
    Ran(RuleId),
    /// Every action of the run succeeded.
    Finished(RuleId),
    /// The rule fired but did not run.
    Skipped(RuleId, Skip),
    /// An action failed and its run stopped.
    Failed(RuleId, ActionFailed),
    /// More than [`MAX_ACTIONS_IN_WINDOW`] actions ran in [`LIMIT_WINDOW`]:
    /// automation paused. Lists the rules that ran in that window.
    LimitPaused(Vec<RuleId>),
}

/// A rule's trigger and conditions, built from its settings by the registry.
pub struct CompiledRule {
    trigger: Box<dyn Trigger>,
    conditions: Vec<Box<dyn Condition>>,
    /// The scenes and sources its actions name (`scene`, `source` parameters).
    actions: Refs,
}

impl std::fmt::Debug for CompiledRule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompiledRule")
            .field("conditions", &self.conditions.len())
            .finish_non_exhaustive()
    }
}

impl CompiledRule {
    /// Checks the rule and builds its parts, or says why it cannot run: an
    /// unregistered type, refused settings or a refused action.
    pub fn compile(registry: &AutomationRegistry, rule: &Rule) -> Result<Self, RuleError> {
        rule.check_shape()?;
        let id = &rule.trigger.type_id;
        let kind = registry
            .trigger(id)
            .ok_or_else(|| RuleError::UnknownTrigger(id.clone()))?;
        let trigger = kind.compile(&values(kind.fields(), &rule.trigger.params)?)?;
        let mut conditions = Vec::with_capacity(rule.conditions.len());
        for c in &rule.conditions {
            let kind = registry
                .condition(&c.type_id)
                .ok_or_else(|| RuleError::UnknownCondition(c.type_id.clone()))?;
            conditions.push(kind.compile(&values(kind.fields(), &c.params)?)?);
        }
        let mut actions = Refs::default();
        let id_of = |a: &crate::Action, key: &str| {
            a.params
                .get(key)
                .and_then(serde_json::Value::as_u64)
                .and_then(|v| u32::try_from(v).ok())
        };
        for a in &rule.actions {
            actions.scenes.extend(id_of(a, "scene"));
            actions.sources.extend(id_of(a, "source"));
        }
        Ok(Self {
            trigger,
            conditions,
            actions,
        })
    }

    /// The scenes and sources it names, its actions' included (ADR-0200 decision
    /// 10: a rule naming a scene or source that is gone never runs).
    pub fn refs(&self) -> Refs {
        let mut refs = self.trigger.refs();
        refs.scenes.extend(&self.actions.scenes);
        refs.sources.extend(&self.actions.sources);
        for c in &self.conditions {
            let r = c.refs();
            refs.scenes.extend(r.scenes);
            refs.sources.extend(r.sources);
        }
        refs
    }

    /// The sources whose sound level it reads (ADR-0231): what its trigger and
    /// conditions name, for the parts that need levels. Its actions' sources are not
    /// listened to.
    pub fn listened(&self) -> Vec<u32> {
        let mut out = Vec::new();
        if self.trigger.needs().levels {
            out.extend(self.trigger.refs().sources);
        }
        for c in &self.conditions {
            if c.needs().levels {
                out.extend(c.refs().sources);
            }
        }
        out
    }

    /// The inputs it needs.
    pub fn needs(&self) -> Needs {
        self.conditions
            .iter()
            .fold(self.trigger.needs(), |n, c| n.union(c.needs()))
    }
}

/// Why a rule cannot run with this studio state: a missing scene or source.
pub fn missing_ref(refs: &Refs, studio: &StudioCopy) -> Option<NotRunnable> {
    if let Some(s) = refs.scenes.iter().find(|s| !studio.has_scene(**s)) {
        return Some(NotRunnable::SceneGone(*s));
    }
    refs.sources
        .iter()
        .find(|s| !studio.has_source(**s))
        .map(|s| NotRunnable::SourceGone(*s))
}

struct Slot {
    rule: Rule,
    compiled: Result<CompiledRule, RuleError>,
    last_run: Option<Timestamp>,
}

struct Run {
    id: RunId,
    rule: RuleId,
    author: Author,
    actions: Vec<Action>,
    next: usize,
    due: Option<Timestamp>,
    /// Waiting for the main canvas's transition to end, at the latest until then.
    settle: Option<Timestamp>,
    depth: u8,
}

/// The automation engine.
pub struct Engine {
    registry: Arc<AutomationRegistry>,
    collection: String,
    slots: Vec<Slot>,
    settings: Settings,
    studio: StudioCopy,
    paused: bool,
    hold_until: Option<Timestamp>,
    /// Scene-switch rules wait: the stream runs undelayed on its safe scene, and the
    /// user has not switched scenes since (ADR-0250 decision 8).
    safe_hold: bool,
    /// A scene-switching action ran: the scene it asked for (`None`: any) and until
    /// when a scene change counts as its effect.
    expected: Option<(Option<u32>, Timestamp)>,
    runs: Vec<Run>,
    next_run: RunId,
    recent: VecDeque<(Timestamp, RuleId)>,
    at: Moment,
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Engine")
            .field("rules", &self.slots.len())
            .field("paused", &self.paused)
            .field("runs", &self.runs.len())
            .finish_non_exhaustive()
    }
}

impl Engine {
    /// An engine with no rules.
    pub fn new(registry: Arc<AutomationRegistry>) -> Self {
        Self {
            registry,
            collection: String::new(),
            slots: Vec::new(),
            settings: Settings::default(),
            studio: StudioCopy::default(),
            paused: false,
            hold_until: None,
            safe_hold: false,
            expected: None,
            runs: Vec::new(),
            next_run: 1,
            recent: VecDeque::new(),
            at: Moment {
                now: Timestamp::ZERO,
                local: LocalTime::new(0, 0, 0),
            },
        }
    }

    /// The engine's copy of the studio.
    pub fn studio(&self) -> &StudioCopy {
        &self.studio
    }

    /// Whether automation is paused.
    pub fn paused(&self) -> bool {
        self.paused
    }

    /// The inputs its enabled, compiled rules need; nothing while paused.
    pub fn needs(&self) -> Needs {
        if self.paused {
            return Needs::default();
        }
        self.active()
            .filter_map(|s| s.compiled.as_ref().ok())
            .fold(Needs::default(), |n, c| n.union(c.needs()))
    }

    /// Carries out one input at `at`.
    pub fn handle(&mut self, input: Input, at: Moment) -> Vec<Output> {
        self.at = at;
        let mut out = Vec::new();
        match input {
            Input::Rules(set) => self.set_rules(set),
            Input::Snapshot(events) => {
                self.studio = StudioCopy::default();
                let mut scratch = Vec::new();
                for e in &events {
                    self.studio.apply(e, at.now, &mut scratch);
                }
            }
            Input::Event { event, origin } => self.on_event(&event, origin, &mut out),
            Input::Levels(rows) => self.evaluate(Signal::Levels(&rows), 0, &mut out),
            Input::Foreground(app) => {
                self.evaluate(Signal::Foreground(app.as_deref()), 0, &mut out)
            }
            Input::Tick => {
                self.advance_runs(&mut out);
                self.evaluate(Signal::Tick, 0, &mut out);
            }
            Input::Run(id) => self.run_now(id, &mut out),
            Input::Done {
                run,
                result,
                settling,
            } => self.on_done(run, result, settling, &mut out),
            Input::Pause => {
                self.paused = true;
                self.runs.clear();
            }
            Input::Resume => {
                self.paused = false;
                self.recent.clear();
            }
        }
        out
    }

    /// When the engine next needs [`Input::Tick`]; `None` to sleep until another
    /// input. At most [`WALL_REPLAN`] ahead while a rule needs the wall time.
    pub fn next_deadline(&self) -> Option<Timestamp> {
        if self.paused {
            return None;
        }
        let cx = Context {
            at: self.at,
            studio: &self.studio,
        };
        let runs = self.runs.iter().filter_map(|r| r.due.or(r.settle));
        let triggers = self
            .active()
            .filter_map(|s| s.compiled.as_ref().ok())
            .filter_map(|c| c.trigger.deadline(&cx));
        let mut next = runs.chain(triggers).min();
        if self.needs().wall_time {
            let replan = self.at.now + WALL_REPLAN;
            next = Some(next.map_or(replan, |n| n.min(replan)));
        }
        next
    }

    fn active(&self) -> impl Iterator<Item = &Slot> {
        self.slots.iter().filter(|s| s.rule.enabled)
    }

    fn set_rules(&mut self, set: RuleSet) {
        if set.collection != self.collection {
            self.runs.clear();
            self.slots.clear();
            self.hold_until = None;
            self.expected = None;
        }
        let mut old = std::mem::take(&mut self.slots);
        for rule in set.rules {
            let kept = old.iter().position(|s| s.rule == rule);
            let slot = match kept {
                Some(i) => old.swap_remove(i),
                None => Slot {
                    compiled: CompiledRule::compile(&self.registry, &rule),
                    rule,
                    last_run: None,
                },
            };
            self.slots.push(slot);
        }
        // A changed, removed or disabled rule drops its pending actions (decision 3).
        let slots = &self.slots;
        self.runs.retain(|r| {
            slots
                .iter()
                .any(|s| s.rule.id == r.rule && s.rule.enabled && s.rule.actions == r.actions)
        });
        self.collection = set.collection;
        self.settings = set.settings;
    }

    fn on_event(&mut self, event: &Event, origin: Option<u8>, out: &mut Vec<Output>) {
        let mut changes = Vec::new();
        let undelayed = self.studio.undelayed;
        self.studio.apply(event, self.at.now, &mut changes);
        // A cut to the live safe scene holds scene switches until Restore delay (the
        // stream is delayed again) or the user's own switch (ADR-0250 decision 8).
        if self.studio.undelayed != undelayed {
            self.safe_hold = self.studio.undelayed;
        }
        if changes
            .iter()
            .any(|c| matches!(c, Change::TransitionFinished { .. }))
        {
            let waiting: Vec<RunId> = self
                .runs
                .iter()
                .filter(|r| r.settle.is_some())
                .map(|r| r.id)
                .collect();
            for id in waiting {
                self.settled(id, out);
            }
        }
        for change in &changes {
            if let Change::ProgramChanged { to, .. } = *change {
                if origin.is_none() {
                    self.safe_hold = false;
                }
                self.note_program_change(to, origin);
            }
        }
        if changes.is_empty() {
            return;
        }
        let depth = origin.map_or(0, |d| d.saturating_add(1));
        self.evaluate(Signal::Changes(&changes), depth, out);
    }

    /// A scene change not caused by automation starts the manual hold (decision 4).
    fn note_program_change(&mut self, to: u32, origin: Option<u8>) {
        if origin.is_some() {
            self.expected = None;
            return;
        }
        if let Some((scene, until)) = self.expected.take()
            && self.at.now <= until
            && scene.is_none_or(|s| s == to)
        {
            return;
        }
        if self.settings.manual_hold_ms > 0 {
            let hold = Duration::from_millis(u64::from(self.settings.manual_hold_ms));
            self.hold_until = Some(self.at.now + hold);
        }
    }

    fn evaluate(&mut self, signal: Signal<'_>, depth: u8, out: &mut Vec<Output>) {
        if self.paused {
            return;
        }
        let cx = Context {
            at: self.at,
            studio: &self.studio,
        };
        // Every trigger sees the input, so hold timers and edges stay right even for
        // a rule its guards will skip.
        let mut fired = Vec::new();
        for (i, slot) in self.slots.iter_mut().enumerate() {
            if !slot.rule.enabled {
                continue;
            }
            if let Ok(c) = slot.compiled.as_mut()
                && c.trigger.fire(&cx, signal)
            {
                fired.push(i);
            }
        }
        // A rule whose scene is on air already would change nothing (owner,
        // 2026-12-12): it is not run, so it starts no cooldown and no retry. The
        // trigger stays fired, so a sound level rule waits for its reset level.
        let program = self.studio.program;
        fired.retain(|&i| {
            let on_air = self.slots[i].rule.only_switches_to(program);
            if on_air {
                rbs_core::debug!(
                    rbs_core::log::Area::Automation,
                    "rule {} fired but its scene is on air already",
                    self.slots[i].rule.id
                );
            }
            !on_air
        });
        let mut ready = Vec::new();
        for i in fired {
            match self.guard(i, depth) {
                Ok(()) => ready.push(i),
                Err(why) => {
                    rbs_core::debug!(
                        rbs_core::log::Area::Automation,
                        "rule {} fired but was skipped: {:?}",
                        self.slots[i].rule.id,
                        why
                    );
                    if matches!(
                        why,
                        Skip::Cooldown | Skip::ManualHold | Skip::SafeScene | Skip::Running
                    ) && let Ok(c) = self.slots[i].compiled.as_mut()
                    {
                        c.trigger.skipped(&cx);
                    }
                    out.push(Output::Skipped(self.slots[i].rule.id, why));
                }
            }
        }
        let Some(&winner) = ready
            .iter()
            .max_by_key(|&&i| (self.slots[i].rule.priority, std::cmp::Reverse(i)))
        else {
            return;
        };
        for &i in &ready {
            if i != winner {
                out.push(Output::Skipped(self.slots[i].rule.id, Skip::Priority));
            }
        }
        rbs_core::debug!(
            rbs_core::log::Area::Automation,
            "rule {} fired",
            self.slots[winner].rule.id
        );
        self.start(winner, depth, out);
    }

    fn guard(&self, i: usize, depth: u8) -> Result<(), Skip> {
        let slot = &self.slots[i];
        let compiled = slot
            .compiled
            .as_ref()
            .map_err(|e| Skip::NotRunnable(e.clone().into()))?;
        if let Some(why) = missing_ref(&compiled.refs(), &self.studio) {
            return Err(Skip::NotRunnable(why));
        }
        if depth >= MAX_CHAIN {
            return Err(Skip::Chain);
        }
        if self.runs.iter().any(|r| r.rule == slot.rule.id) {
            return Err(Skip::Running);
        }
        let now = self.at.now;
        let cooldown = Duration::from_millis(u64::from(slot.rule.cooldown_ms));
        if slot
            .last_run
            .is_some_and(|t| now.saturating_since(t) < cooldown)
        {
            return Err(Skip::Cooldown);
        }
        if slot.rule.not_while_live && self.studio.live() {
            return Err(Skip::Live);
        }
        if slot.rule.switches_scene() && self.hold_until.is_some_and(|t| now < t) {
            return Err(Skip::ManualHold);
        }
        if slot.rule.switches_scene() && self.safe_hold {
            return Err(Skip::SafeScene);
        }
        let cx = Context {
            at: self.at,
            studio: &self.studio,
        };
        if !compiled.conditions.iter().all(|c| c.holds(&cx)) {
            return Err(Skip::Conditions);
        }
        Ok(())
    }

    fn run_now(&mut self, id: RuleId, out: &mut Vec<Output>) {
        let Some(i) = self.slots.iter().position(|s| s.rule.id == id) else {
            out.push(Output::Skipped(
                id,
                Skip::NotRunnable(NotRunnable::NoSuchRule),
            ));
            return;
        };
        if self.paused {
            out.push(Output::Skipped(id, Skip::Paused));
            return;
        }
        let slot = &self.slots[i];
        let ready = match &slot.compiled {
            Err(e) => Err(Skip::NotRunnable(e.clone().into())),
            Ok(_) if self.runs.iter().any(|r| r.rule == id) => Err(Skip::Running),
            Ok(c) => {
                missing_ref(&c.refs(), &self.studio).map_or(Ok(()), |w| Err(Skip::NotRunnable(w)))
            }
        };
        match ready {
            Ok(()) => self.start(i, 0, out),
            Err(why) => out.push(Output::Skipped(id, why)),
        }
    }

    fn start(&mut self, i: usize, depth: u8, out: &mut Vec<Output>) {
        let slot = &mut self.slots[i];
        slot.last_run = Some(self.at.now);
        let id = self.next_run;
        self.next_run += 1;
        out.push(Output::Ran(slot.rule.id));
        let first_delay = slot.rule.actions.first().map_or(0, |a| a.delay_ms);
        self.runs.push(Run {
            id,
            rule: slot.rule.id,
            author: slot.rule.author.clone(),
            actions: slot.rule.actions.clone(),
            next: 0,
            due: Some(self.at.now + Duration::from_millis(u64::from(first_delay))),
            settle: None,
            depth,
        });
        if first_delay == 0 {
            self.send(id, out);
        }
    }

    fn advance_runs(&mut self, out: &mut Vec<Output>) {
        let now = self.at.now;
        // A transition that never reported its end does not hold a run forever.
        let late: Vec<RunId> = self
            .runs
            .iter()
            .filter(|r| r.settle.is_some_and(|t| t <= now))
            .map(|r| r.id)
            .collect();
        for id in late {
            self.settled(id, out);
        }
        let due: Vec<RunId> = self
            .runs
            .iter()
            .filter(|r| r.due.is_some_and(|t| t <= now))
            .map(|r| r.id)
            .collect();
        for id in due {
            self.send(id, out);
        }
    }

    /// Sends the run's next action, unless the action limit pauses automation.
    fn send(&mut self, run: RunId, out: &mut Vec<Output>) {
        let now = self.at.now;
        while self
            .recent
            .front()
            .is_some_and(|(t, _)| now.saturating_since(*t) >= LIMIT_WINDOW)
        {
            self.recent.pop_front();
        }
        let Some(r) = self.runs.iter_mut().find(|r| r.id == run) else {
            return;
        };
        if self.recent.len() >= MAX_ACTIONS_IN_WINDOW {
            let mut rules: Vec<RuleId> = self.recent.iter().map(|(_, id)| *id).collect();
            rules.push(r.rule);
            rules.sort_unstable();
            rules.dedup();
            self.paused = true;
            self.runs.clear();
            out.push(Output::LimitPaused(rules));
            return;
        }
        r.due = None;
        let action = &r.actions[r.next];
        self.recent.push_back((now, r.rule));
        if action.switches_scene() {
            let scene = action.params.get("scene").and_then(|v| v.as_u64());
            let scene = scene.and_then(|s| u32::try_from(s).ok());
            self.expected = Some((scene, now + EXPECT_PROGRAM_FOR));
        }
        match action.command() {
            Ok(command) => out.push(Output::Request(Box::new(ActionRequest {
                run,
                rule: r.rule,
                author: r.author.clone(),
                command,
                depth: r.depth,
            }))),
            Err(e) => {
                let rule = r.rule;
                self.runs.retain(|r| r.id != run);
                out.push(Output::Failed(rule, e.into()));
            }
        }
    }

    fn on_done(
        &mut self,
        run: RunId,
        result: Result<(), ActionFailed>,
        settling: bool,
        out: &mut Vec<Output>,
    ) {
        let Some(pos) = self
            .runs
            .iter()
            .position(|r| r.id == run && r.due.is_none() && r.settle.is_none())
        else {
            return;
        };
        if let Err(e) = result {
            let r = self.runs.remove(pos);
            out.push(Output::Failed(r.rule, e));
            return;
        }
        let r = &mut self.runs[pos];
        r.next += 1;
        if r.next >= r.actions.len() {
            let r = self.runs.remove(pos);
            out.push(Output::Finished(r.rule));
            return;
        }
        if settling {
            // The next action waits until the new scene is fully on air, so a
            // recording started next begins on it.
            r.settle = Some(self.at.now + SETTLE_CAP);
            return;
        }
        self.settled(run, out);
    }

    /// The run's next action is due after its own wait.
    fn settled(&mut self, run: RunId, out: &mut Vec<Output>) {
        let Some(r) = self.runs.iter_mut().find(|r| r.id == run) else {
            return;
        };
        r.settle = None;
        let Some(action) = r.actions.get(r.next) else {
            return;
        };
        let delay = action.delay_ms;
        r.due = Some(self.at.now + Duration::from_millis(u64::from(delay)));
        if delay == 0 {
            self.send(run, out);
        }
    }
}
