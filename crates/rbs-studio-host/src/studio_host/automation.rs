//! Automation rules on the control thread (ADR-0200 decisions 3, 5, 6 and 11): the
//! control thread owns the rules of the collection in use, answers `automation.*`,
//! saves the document, publishes `automation.changed` and runs the actions the engine
//! asks for, each as its own caller with no more than the rule's author has.
//!
//! The engine runs on the `automation` thread while an enabled rule needs it
//! (a trigger other than `manual`, or an action that waits). With only manual rules
//! without waits it runs here, inside `automation.run`, and no thread exists.

use rbs_ui::text::Message;
use std::collections::VecDeque;

use rbs_api::control::{AutomationOrigin, Caller};
use rbs_api::request::{AutomationCommand, AutomationState, RuleSaved, RuleState, SetRule};
use rbs_api::{Event, ScopeSet, TopicSet};
use rbs_automation::engine::{ActionRequest, CompiledRule, Input, Output, RuleSet, Settings, Skip};
use rbs_automation::registry::AutomationRegistry;
use rbs_automation::{ActionFailed, Author, NotRunnable, Rule, RuleId, TokenProblem};
use rbs_user_data::AutomationRules;
use rbs_user_data::automation::MAX_RULES;
use serde_json::{Map, Value};

use super::*;

mod runner;
use runner::{Runner, moment};

/// The topics the engine's copy of the studio is rebuilt from.
const ENGINE_TOPICS: [Topic; 5] = [
    Topic::SceneChanged,
    Topic::StreamState,
    Topic::RecordState,
    Topic::TransitionState,
    Topic::MediaState,
];

/// The automation rules of the collection in use, and where the engine runs.
pub(super) struct Automation {
    registry: Arc<AutomationRegistry>,
    /// The document as stored; rules this build cannot read stay as they are.
    doc: AutomationRules,
    /// Each stored rule as read, in document order.
    rules: Vec<Result<Rule, NotRunnable>>,
    /// What happened to each rule since the collection was loaded.
    status: HashMap<RuleId, Status>,
    /// The action limit paused automation (until `automation.resume`).
    paused_by_limit: bool,
    driver: Driver,
    /// Counts the rule sets handed to the engine; a batch of outputs computed with
    /// an older set is not run (decision 3).
    epoch: u64,
    /// The tokens, while the control API is attached; kept here because the API is
    /// taken out of the host while it serves a request.
    pub(super) tokens: Option<crate::api_tokens::ApiTokens>,
    /// An enabled `audio-level` rule runs: the meters stay on and the audio branch
    /// awake while it does (decision 8, part of its Active cost).
    pub(super) wants_levels: bool,
    /// The sources enabled sound-level rules listen to (ADR-0231): the studio keeps
    /// them Active and measures them while they are off air. Empty unless such a rule
    /// is enabled.
    pub(super) listened: std::collections::BTreeSet<u32>,
    /// The platform's foreground watch, `None` where the root has none.
    foreground: Option<Arc<dyn rbs_input::ForegroundWatch>>,
    /// The running watch: only while the thread runs an enabled `app-focus` rule
    /// (decision 7).
    watch: Option<rbs_input::Watch>,
    /// "No foreground watch" was logged once.
    warned_no_watch: bool,
    /// Who sent the `automation.*` request being answered: set by
    /// `ApiTarget::handle_as`, `None` for the window.
    pub(super) author: Option<Author>,
}

/// What happened to one rule.
#[derive(Debug, Clone, Default, PartialEq)]
struct Status {
    last_run_ms: Option<u64>,
    last_error: Option<String>,
    last_skip: Option<&'static str>,
}

/// Where the engine runs.
enum Driver {
    /// No enabled rule, or automation is paused: nothing runs.
    Off,
    /// Only manual rules without waits: the engine runs on the control thread when
    /// `automation.run` asks.
    Inline(Box<rbs_automation::Engine>),
    /// The `automation` thread.
    Thread(Runner),
}

impl Automation {
    /// `automation.field_options` (protocol 1.132): the list a field's `suggest` names,
    /// read now. `running_apps` is the foreground watch's snapshot, empty where the
    /// root has none.
    fn field_options(
        &self,
        p: &rbs_api::request::AutomationFieldOptions,
    ) -> Result<Response, ApiError> {
        let r = &self.registry;
        let fields = r
            .trigger(&p.type_id)
            .map(|t| t.fields())
            .or_else(|| r.condition(&p.type_id).map(|c| c.fields()))
            .ok_or_else(|| {
                ApiError::new(
                    ErrorKind::InvalidParams,
                    "no such trigger or condition type",
                )
            })?;
        let list = fields
            .iter()
            .find(|f| f.key == p.key)
            .and_then(|f| f.suggest)
            .ok_or_else(|| {
                ApiError::new(
                    ErrorKind::InvalidParams,
                    "this setting has no suggested values",
                )
            })?;
        let options = match (list, &self.foreground) {
            ("running_apps", Some(watch)) => watch
                .running_apps()
                .map_err(|_| {
                    api_error_of(
                        ErrorKind::Failed,
                        &Message::automation_running_apps_listed(),
                    )
                })?
                .into_iter()
                .map(|a| rbs_api::request::SettingOption {
                    key: a.id,
                    label: a.name,
                })
                .collect(),
            _ => Vec::new(),
        };
        Ok(Response::FieldOptions(rbs_api::request::FieldOptionList {
            options,
        }))
    }

    pub(super) fn new(foreground: Option<Arc<dyn rbs_input::ForegroundWatch>>) -> Self {
        Self {
            registry: Arc::new(AutomationRegistry::with_builtins()),
            doc: AutomationRules::default(),
            rules: Vec::new(),
            status: HashMap::new(),
            paused_by_limit: false,
            driver: Driver::Off,
            epoch: 0,
            tokens: None,
            wants_levels: false,
            listened: std::collections::BTreeSet::new(),
            foreground,
            watch: None,
            warned_no_watch: false,
            author: None,
        }
    }

    fn paused(&self) -> bool {
        self.doc.paused || self.paused_by_limit
    }

    fn index_of(&self, id: RuleId) -> Option<usize> {
        self.doc
            .rules
            .iter()
            .position(|t| AutomationRules::rule_id(t) == Some(id))
    }

    fn reparse(&mut self) {
        self.rules = self.doc.rules.iter().map(read_rule).collect();
    }
}

/// The author of a request: the token's name, or this computer (ADR-0200 decision 5).
pub(super) fn author_of(caller: &Caller) -> Author {
    caller
        .token
        .clone()
        .map_or(Author::ThisComputer, Author::Token)
}

fn read_rule(table: &toml::Table) -> Result<Rule, NotRunnable> {
    toml::Value::Table(table.clone())
        .try_into::<Rule>()
        .map_err(|e| NotRunnable::Unreadable(e.message().to_owned()))
}

fn skip_name(skip: &Skip) -> &'static str {
    match skip {
        Skip::NotRunnable(_) => "not_runnable",
        Skip::Paused => "paused",
        Skip::Running => "running",
        Skip::Cooldown => "cooldown",
        Skip::Live => "live",
        Skip::ManualHold => "manual_hold",
        Skip::SafeScene => "safe_scene",
        Skip::Conditions => "conditions",
        Skip::Priority => "priority",
        Skip::Chain => "chain",
    }
}

fn invalid(why: impl std::fmt::Display) -> ApiError {
    ApiError::new(ErrorKind::InvalidParams, why.to_string())
}

fn no_rule(id: RuleId) -> ApiError {
    ApiError::new(
        ErrorKind::NotFound,
        format!("there is no rule with the id {id}"),
    )
}

fn epoch_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

impl Host {
    /// Loads the rules of the collection in use: at start and after a collection
    /// switch. Pending runs of the collection before are dropped.
    pub(super) fn automation_load(&mut self, notify: &dyn Fn(Update)) {
        let (doc, error) = match &self.autosave {
            Some(saver) => saver.automation(),
            None => (AutomationRules::default(), None),
        };
        if let Some(e) = error {
            rbs_core::warn!(
                rbs_core::log::Area::Automation,
                "the automation rules could not be read: {e}"
            );
        }
        let a = &mut self.automation;
        a.doc = doc;
        a.reparse();
        a.status.clear();
        a.paused_by_limit = false;
        self.automation_sync(notify);
        self.publish_automation(notify);
    }

    fn collection_key(&self) -> String {
        self.autosave
            .as_ref()
            .map(|a| a.id().to_owned())
            .unwrap_or_default()
    }

    /// Starts or stops the thread as the rules need it, and hands the engine the
    /// rules.
    fn automation_sync(&mut self, notify: &dyn Fn(Update)) {
        let before = self.automation.listened.clone();
        self.automation_sync_rules(notify);
        // The studio keeps the listened sources Active and tapped (ADR-0231).
        if before != self.automation.listened {
            self.apply(notify);
        }
    }

    fn automation_sync_rules(&mut self, notify: &dyn Fn(Update)) {
        let set = self.automation_rule_set();
        self.automation.epoch += 1;
        let epoch = self.automation.epoch;
        let paused = self.automation.paused();
        let want_thread = !paused && set.needs_thread();
        let want_inline = !paused && !want_thread && set.rules.iter().any(|r| r.enabled);
        let needs = |pick: fn(&rbs_automation::registry::Needs) -> bool| {
            want_thread
                && set.rules.iter().filter(|r| r.enabled).any(|r| {
                    CompiledRule::compile(&self.automation.registry, r)
                        .is_ok_and(|c| pick(&c.needs()))
                })
        };
        self.automation.wants_levels = needs(|n| n.levels);
        let listened: std::collections::BTreeSet<u32> = if self.automation.wants_levels {
            set.rules
                .iter()
                .filter(|r| r.enabled)
                .filter_map(|r| CompiledRule::compile(&self.automation.registry, r).ok())
                .flat_map(|c| c.listened())
                .collect()
        } else {
            std::collections::BTreeSet::new()
        };
        self.automation.listened = listened;
        let wants_foreground = needs(|n| n.foreground);
        let has_thread = matches!(self.automation.driver, Driver::Thread(_));
        if has_thread && !want_thread {
            self.stop_automation_thread();
        }
        if want_thread && !has_thread {
            self.start_automation_thread(set, notify);
            self.sync_foreground(wants_foreground);
            return;
        }
        self.sync_foreground(wants_foreground);
        match (&mut self.automation.driver, want_inline) {
            (Driver::Thread(r), _) => r.send_rules(epoch, set),
            (Driver::Inline(e), true) => {
                e.handle(Input::Rules(set), moment(self.clock.as_ref()));
            }
            (Driver::Inline(_), false) => self.automation.driver = Driver::Off,
            (Driver::Off, true) => {
                let mut engine = rbs_automation::Engine::new(Arc::clone(&self.automation.registry));
                engine.handle(Input::Rules(set), moment(self.clock.as_ref()));
                self.automation.driver = Driver::Inline(Box::new(engine));
            }
            (Driver::Off, false) => {}
        }
    }

    /// The rules the engine gets: those that can be read and built, and whose token
    /// can be checked and still exists (ADR-0200 decision 10). A scene or source that
    /// is gone is the engine's own check, since it can come back.
    fn automation_rule_set(&self) -> RuleSet {
        let tokens = self.automation_tokens();
        let a = &self.automation;
        let rules = a
            .rules
            .iter()
            .filter_map(|r| r.as_ref().ok())
            .filter(|r| {
                CompiledRule::compile(&a.registry, r).is_ok()
                    && token_problem(r, tokens.as_deref()).is_none()
            })
            .cloned()
            .collect();
        RuleSet {
            collection: self.collection_key(),
            rules,
            settings: Settings {
                manual_hold_ms: a.doc.manual_hold_ms,
            },
        }
    }

    fn start_automation_thread(&mut self, set: RuleSet, notify: &dyn Fn(Update)) {
        let snapshot = Input::Snapshot(self.automation_snapshot());
        let a = &mut self.automation;
        match Runner::start(
            Arc::clone(&a.registry),
            Arc::clone(&self.clock),
            self.inbox.clone(),
            Arc::clone(&self.levels),
            (a.epoch, set),
            snapshot,
        ) {
            Ok(runner) => {
                let tx = runner.sender();
                let sink: rbs_api::control::AutomationSink = Box::new(move |event, origin| {
                    let _ = tx.send((
                        None,
                        Input::Event {
                            event: event.clone(),
                            origin: origin.map(|o| o.depth),
                        },
                    ));
                });
                self.events
                    .set_automation(Some((TopicSet::of(ENGINE_TOPICS), sink)));
                self.automation.driver = Driver::Thread(runner);
            }
            Err(e) => {
                rbs_core::error!(
                    rbs_core::log::Area::Automation,
                    "the automation thread could not start: {e}"
                );
                notify(Update::Error(Message::automation_automation_start(&e)));
                self.automation.driver = Driver::Off;
            }
        }
    }

    /// Ends the automation thread when the control thread stops.
    pub(super) fn stop_automation(&mut self) {
        self.stop_automation_thread();
    }

    /// Starts or stops the foreground watch: it runs only while the thread does and
    /// an enabled `app-focus` rule needs it.
    fn sync_foreground(&mut self, wanted: bool) {
        let a = &mut self.automation;
        let Driver::Thread(runner) = &a.driver else {
            a.watch = None;
            return;
        };
        if !wanted {
            a.watch = None;
            return;
        }
        if a.watch.is_some() {
            return;
        }
        let Some(adapter) = &a.foreground else {
            if !a.warned_no_watch {
                a.warned_no_watch = true;
                rbs_core::warn!(
                    rbs_core::log::Area::Automation,
                    "app-focus rules cannot run here: no foreground watch on this platform"
                );
            }
            return;
        };
        let tx = runner.sender();
        let sink: rbs_input::ForegroundSink = Box::new(move |app| {
            let _ = tx.send((None, Input::Foreground(app.map(str::to_owned))));
        });
        match adapter.start(sink) {
            Ok(watch) => {
                rbs_core::debug!(
                    rbs_core::log::Area::Automation,
                    "foreground watch started ({})",
                    adapter.name()
                );
                a.watch = Some(watch);
            }
            Err(e) => rbs_core::warn!(
                rbs_core::log::Area::Automation,
                "the foreground watch could not start: {e}"
            ),
        }
    }

    fn stop_automation_thread(&mut self) {
        // The watch's and the event sink's senders go first, so the thread sees the
        // channel end.
        self.automation.watch = None;
        self.events.set_automation(None);
        if let Driver::Thread(r) = std::mem::replace(&mut self.automation.driver, Driver::Off) {
            r.stop();
        }
    }

    /// The engine's starting state: the scene list and the main canvas's outputs.
    fn automation_snapshot(&self) -> Vec<Event> {
        let event = |payload| Event {
            object: None,
            seq: 0,
            payload,
        };
        let main = &self.outs[slot(OutputCanvas::Main)];
        let mut events = Vec::with_capacity(3);
        if let Some(list) = &self.scenes_shown {
            events.push(event(EventPayload::SceneChanged(api_scenes(list))));
        }
        events.push(event(EventPayload::StreamState(main.stream_state.clone())));
        events.push(event(EventPayload::RecordState(main.record_state.clone())));
        events
    }

    /// The state `automation.list` answers and `automation.changed` carries.
    fn automation_state(&self) -> AutomationState {
        let a = &self.automation;
        let tokens = self.automation_tokens();
        let rules = a
            .doc
            .rules
            .iter()
            .zip(&a.rules)
            .map(|(table, rule)| {
                let not_runnable = self
                    .not_runnable(rule, tokens.as_deref())
                    .err()
                    .map(|e| e.to_string());
                let status = rule
                    .as_ref()
                    .ok()
                    .and_then(|r| a.status.get(&r.id))
                    .cloned()
                    .unwrap_or_default();
                RuleState {
                    rule: match serde_json::to_value(table) {
                        Ok(Value::Object(m)) => m,
                        _ => Map::new(),
                    },
                    runnable: not_runnable.is_none(),
                    not_runnable,
                    last_run_ms: status.last_run_ms,
                    last_error: status.last_error,
                    last_skip: status.last_skip.map(str::to_owned),
                }
            })
            .collect();
        AutomationState {
            paused: a.paused(),
            paused_by_limit: a.paused_by_limit,
            manual_hold_ms: a.doc.manual_hold_ms,
            rules,
        }
    }

    /// Tells the window and, while the topic is wanted, the control API.
    fn publish_automation(&mut self, notify: &dyn Fn(Update)) {
        let state = self.automation_state();
        if !self.events.wanted(Topic::AutomationChanged) {
            notify(Update::Automation(state));
            return;
        }
        notify(Update::Automation(state.clone()));
        self.events
            .changed(StateKey::topic(Topic::AutomationChanged), move || {
                EventPayload::AutomationChanged(state)
            });
    }

    /// The tokens as saved now, `None` while remote control is off.
    fn automation_tokens(&self) -> Option<Vec<rbs_api::request::TokenInfo>> {
        let tokens = self.automation.tokens.as_ref()?;
        match tokens.answer(&rbs_api::Command::TokensList)? {
            Ok((Response::Tokens(list), _)) => Some(list.tokens),
            _ => None,
        }
    }

    /// Why a rule cannot run: it cannot be read, a type is not registered, its
    /// settings or an action are refused, a scene or source it names is gone, or its
    /// token is gone.
    fn not_runnable(
        &self,
        rule: &Result<Rule, NotRunnable>,
        tokens: Option<&[rbs_api::request::TokenInfo]>,
    ) -> Result<(), NotRunnable> {
        let rule = rule.as_ref().map_err(Clone::clone)?;
        let compiled = CompiledRule::compile(&self.automation.registry, rule)?;
        self.check_refs(&compiled)?;
        token_problem(rule, tokens).map_or(Ok(()), |t| Err(t.into()))
    }

    fn check_refs(&self, compiled: &CompiledRule) -> Result<(), NotRunnable> {
        let refs = compiled.refs();
        if let Some(s) = refs
            .scenes
            .iter()
            .find(|&&s| self.collection.scene(SceneId::from_raw(s)).is_none())
        {
            return Err(NotRunnable::SceneGone(*s));
        }
        if let Some(s) = refs
            .sources
            .iter()
            .find(|&&s| self.collection.source(SourceId::from_raw(s)).is_none())
        {
            return Err(NotRunnable::SourceGone(*s));
        }
        Ok(())
    }

    /// The caller an action of `author`'s rule runs as: `read` and `control` at most,
    /// and a token's current scopes and irreversible flag (ADR-0200 decision 5).
    fn author_caller(
        &self,
        author: &Author,
        origin: AutomationOrigin,
    ) -> Result<Caller, TokenProblem> {
        let (token, scopes, irreversible) = match author {
            Author::ThisComputer => (None, ScopeSet::PANEL, true),
            Author::Token(name) => {
                let tokens = self.automation_tokens().ok_or(TokenProblem::Unchecked)?;
                let t = tokens
                    .iter()
                    .find(|t| &t.name == name)
                    .ok_or_else(|| TokenProblem::Gone(name.clone()))?;
                let scopes = ScopeSet::of(ScopeSet::PANEL.iter().filter(|s| t.scopes.contains(*s)));
                (Some(name.clone()), scopes, t.irreversible)
            }
        };
        Ok(Caller {
            token,
            irreversible,
            scopes,
            remote: false,
            automation: Some(origin),
        })
    }

    /// Answers an `automation.*` request.
    pub(super) fn answer_automation(
        &mut self,
        command: AutomationCommand,
        notify: &dyn Fn(Update),
    ) -> Result<Response, ApiError> {
        let author = self
            .automation
            .author
            .take()
            .unwrap_or(Author::ThisComputer);
        let done = Ok(Response::Done(Empty {}));
        match command {
            AutomationCommand::List => Ok(Response::Automation(api::Snapshot {
                seq: self.events.seq_map([Topic::AutomationChanged]),
                data: self.automation_state(),
            })),
            AutomationCommand::Types => Ok(Response::AutomationTypes(
                rbs_automation::describe::types(&self.automation.registry),
            )),
            AutomationCommand::FieldOptions(p) => self.automation.field_options(&p),
            AutomationCommand::Set(SetRule { rule }) => self.automation_set(rule, author, notify),
            AutomationCommand::Remove(r) => {
                let i = self
                    .automation
                    .index_of(r.id)
                    .ok_or_else(|| no_rule(r.id))?;
                self.automation.doc.rules.remove(i);
                self.automation.status.remove(&r.id);
                self.automation_commit(notify);
                done
            }
            AutomationCommand::SetEnabled(p) => {
                if p.enabled {
                    self.check_rights(&author, p.id)?;
                }
                let i = self
                    .automation
                    .index_of(p.id)
                    .ok_or_else(|| no_rule(p.id))?;
                self.automation.doc.rules[i]
                    .insert("enabled".into(), toml::Value::Boolean(p.enabled));
                self.automation_commit(notify);
                done
            }
            AutomationCommand::SetManualHold(p) => {
                if p.ms > rbs_user_data::automation::MAX_MANUAL_HOLD_MS {
                    return Err(ApiError::new(
                        ErrorKind::InvalidParams,
                        format!(
                            "ms must be at most {}",
                            rbs_user_data::automation::MAX_MANUAL_HOLD_MS
                        ),
                    ));
                }
                self.automation.doc.manual_hold_ms = p.ms;
                self.automation_commit(notify);
                done
            }
            AutomationCommand::Pause => {
                self.automation.doc.paused = true;
                self.automation_commit(notify);
                done
            }
            AutomationCommand::Resume => {
                self.automation.doc.paused = false;
                self.automation.paused_by_limit = false;
                self.automation_commit(notify);
                done
            }
            AutomationCommand::Run(r) => {
                self.check_rights(&author, r.id)?;
                self.automation_run(r.id, notify)
            }
        }
    }

    /// A token may run or turn on only the rules it saved, so it never borrows the
    /// rights of another author: this computer's (no irreversible limit, no
    /// `local_only` check) or another token's.
    fn check_rights(&self, caller: &Author, id: RuleId) -> Result<(), ApiError> {
        let Author::Token(name) = caller else {
            return Ok(());
        };
        let i = self.automation.index_of(id).ok_or_else(|| no_rule(id))?;
        let saved_by_caller = self.automation.rules[i]
            .as_ref()
            .is_ok_and(|r| matches!(&r.author, Author::Token(n) if n == name));
        if saved_by_caller {
            return Ok(());
        }
        Err(ApiError::new(
            ErrorKind::NotPermitted,
            "an access token may run or turn on only the rules it saved",
        ))
    }

    /// The tokens changed hands: the control API was attached or detached.
    pub(super) fn automation_tokens_changed(
        &mut self,
        tokens: Option<crate::api_tokens::ApiTokens>,
        notify: &dyn Fn(Update),
    ) {
        self.automation.tokens = tokens;
        self.automation_sync(notify);
        self.publish_automation(notify);
    }

    /// Saves the document, hands the engine the rules and publishes.
    fn automation_commit(&mut self, notify: &dyn Fn(Update)) {
        self.automation.reparse();
        if let Some(saver) = &self.autosave {
            saver.save_automation(self.automation.doc.clone());
        }
        self.automation_sync(notify);
        self.publish_automation(notify);
    }

    fn automation_set(
        &mut self,
        mut map: Map<String, Value>,
        author: Author,
        notify: &dyn Fn(Update),
    ) -> Result<Response, ApiError> {
        let given = match map.get("id") {
            None => None,
            Some(v) => match v.as_u64().and_then(|i| u32::try_from(i).ok()) {
                Some(0) => None,
                Some(id) => Some(id),
                None => return Err(invalid("id must be a whole number")),
            },
        };
        let index = match given {
            Some(id) => Some(self.automation.index_of(id).ok_or_else(|| no_rule(id))?),
            None => None,
        };
        if index.is_none() && self.automation.doc.rules.len() >= MAX_RULES {
            return Err(ApiError::new(
                ErrorKind::Conflict,
                format!("a scene collection holds at most {MAX_RULES} rules"),
            ));
        }
        let id = given.unwrap_or_else(|| self.automation.doc.next_id());
        map.insert("id".into(), Value::from(id));
        let author_value = serde_json::to_value(&author).map_err(|e| invalid(e.to_string()))?;
        map.insert("author".into(), author_value);
        let rule: Rule =
            serde_json::from_value(Value::Object(map)).map_err(|e| invalid(e.to_string()))?;
        let compiled = CompiledRule::compile(&self.automation.registry, &rule).map_err(invalid)?;
        self.check_refs(&compiled).map_err(invalid)?;
        // The author must be allowed every action now (it is checked again at run).
        let origin = AutomationOrigin { rule: id, depth: 0 };
        let caller = self.author_caller(&author, origin).map_err(invalid)?;
        for action in &rule.actions {
            let command = action.command().map_err(invalid)?;
            rbs_api::ui::authorize_engine(&caller, &command)?;
            self.check_local_only(caller.token.is_some(), &command)?;
        }
        let table = match toml::Value::try_from(&rule) {
            Ok(toml::Value::Table(t)) => t,
            _ => {
                return Err(invalid(
                    "a value of the rule is null or too large; leave it out",
                ));
            }
        };
        match index {
            Some(i) => self.automation.doc.rules[i] = table,
            None => self.automation.doc.rules.push(table),
        }
        self.automation.status.remove(&id);
        self.automation_commit(notify);
        Ok(Response::RuleSaved(RuleSaved { id }))
    }

    fn automation_run(
        &mut self,
        id: RuleId,
        notify: &dyn Fn(Update),
    ) -> Result<Response, ApiError> {
        let conflict = |m: String| Err(ApiError::new(ErrorKind::Conflict, m));
        let i = self.automation.index_of(id).ok_or_else(|| no_rule(id))?;
        if self.automation.paused() {
            return conflict("automation is paused; resume it first".to_owned());
        }
        let tokens = self.automation_tokens();
        if let Err(why) = self.not_runnable(&self.automation.rules[i], tokens.as_deref()) {
            return conflict(why.to_string());
        }
        if self.automation.rules[i].as_ref().is_ok_and(|r| !r.enabled) {
            return conflict("the rule is off; turn it on first".to_owned());
        }
        if matches!(self.automation.driver, Driver::Inline(_)) {
            // Its copy of the studio is taken now: it gets no events.
            self.automation_feed(Input::Snapshot(self.automation_snapshot()), notify);
        }
        self.automation_feed(Input::Run(id), notify);
        Ok(Response::Done(Empty {}))
    }

    /// Hands the engine one input; an engine on this thread answers at once.
    fn automation_feed(&mut self, input: Input, notify: &dyn Fn(Update)) {
        let at = moment(self.clock.as_ref());
        match &mut self.automation.driver {
            Driver::Off => {}
            Driver::Thread(r) => r.send(input),
            Driver::Inline(engine) => {
                let outputs = engine.handle(input, at);
                self.automation_outputs(outputs, notify);
            }
        }
    }

    /// A batch of outputs from the automation thread, computed with the rule set
    /// `epoch`.
    pub(super) fn automation_message(
        &mut self,
        epoch: u64,
        outputs: Vec<Output>,
        notify: &dyn Fn(Update),
    ) {
        let Driver::Thread(runner) = &self.automation.driver else {
            // A stopped thread's late batch: its runs were dropped with it.
            return;
        };
        if epoch == self.automation.epoch {
            self.automation_outputs(outputs, notify);
            return;
        }
        // Computed with rules that have changed since: nothing of it runs, and a run
        // still kept for an unchanged rule ends with this reason.
        for output in outputs {
            if let Output::Request(req) = output {
                runner.send(Input::Done {
                    run: req.run,
                    result: Err(ActionFailed::RulesChanged),
                    settling: false,
                });
            }
        }
    }

    /// Carries out what the engine wants done: requests run here one at a time and
    /// their answers go back to it.
    fn automation_outputs(&mut self, outputs: Vec<Output>, notify: &dyn Fn(Update)) {
        let mut queue: VecDeque<Output> = outputs.into();
        let mut changed = false;
        let mut limit = false;
        while let Some(output) = queue.pop_front() {
            let status = |a: &mut Automation, id: RuleId| a.status.entry(id).or_default().clone();
            match output {
                Output::Request(req) => {
                    let result = self.automation_request(&req, notify);
                    // A scene switch whose transition still runs holds the run's next
                    // action until the new scene is fully on air.
                    let settling = result.is_ok()
                        && rbs_automation::rule::SCENE_SWITCHING.contains(&req.command.method())
                        && self.studio.transition_running(self.canvas);
                    let done = Input::Done {
                        run: req.run,
                        result,
                        settling,
                    };
                    let at = moment(self.clock.as_ref());
                    match &mut self.automation.driver {
                        Driver::Thread(r) => r.send(done),
                        Driver::Inline(e) => queue.extend(e.handle(done, at)),
                        Driver::Off => {}
                    }
                }
                Output::Ran(id) => {
                    rbs_core::debug!(rbs_core::log::Area::Automation, "rule {id} ran");
                    let before = status(&mut self.automation, id);
                    let s = self.automation.status.entry(id).or_default();
                    s.last_run_ms = Some(epoch_ms());
                    s.last_error = None;
                    s.last_skip = None;
                    changed |= before != *s;
                }
                Output::Finished(_) => {}
                Output::Skipped(id, why) => {
                    let s = self.automation.status.entry(id).or_default();
                    let name = Some(skip_name(&why));
                    changed |= s.last_skip != name;
                    s.last_skip = name;
                }
                Output::Failed(id, why) => {
                    rbs_core::warn!(
                        rbs_core::log::Area::Automation,
                        "rule {id}: an action failed and the run stopped"
                    );
                    self.automation.status.entry(id).or_default().last_error =
                        Some(why.to_string());
                    changed = true;
                }
                Output::LimitPaused(rules) => {
                    rbs_core::warn!(
                        rbs_core::log::Area::Automation,
                        "paused: more than 20 actions in 10 s (rules {rules:?})"
                    );
                    self.automation.paused_by_limit = true;
                    limit = true;
                    changed = true;
                }
            }
        }
        if limit {
            notify(Update::Error(Message::automation_paused_too_many_actions()));
            self.automation_sync(notify);
        }
        if changed {
            self.publish_automation(notify);
        }
    }

    /// Runs one action as the rule's author: checked again (decision 5), with the
    /// events it causes carrying the run's chain depth (decision 6).
    fn automation_request(
        &mut self,
        req: &ActionRequest,
        notify: &dyn Fn(Update),
    ) -> Result<(), ActionFailed> {
        let method = req.command.method();
        let refused = |why: ActionFailed| {
            rbs_core::warn!(
                rbs_core::log::Area::Automation,
                "rule {}: {method} was refused",
                req.rule
            );
            why
        };
        rbs_automation::rule::check_method(method).map_err(|e| refused(e.into()))?;
        let origin = AutomationOrigin {
            rule: req.rule,
            depth: req.depth,
        };
        let caller = self
            .author_caller(&req.author, origin)
            .map_err(|e| refused(e.into()))?;
        rbs_api::ui::authorize_engine(&caller, &req.command).map_err(|e| refused(e.into()))?;
        // Changes of the round so far are not the request's: they go out first.
        self.publish(notify);
        let mut events = std::mem::take(&mut self.events);
        events.set_origin(Some(origin));
        let result = ApiTarget {
            host: self,
            notify,
            window: false,
        }
        .handle_as(&caller, req.command.clone(), &mut events);
        self.events = events;
        // What the request changed is published now, while it still carries the origin.
        self.publish(notify);
        self.events.set_origin(None);
        result.map(|_| ()).map_err(ActionFailed::Api)
    }
}

/// Why a token rule cannot run: its token cannot be checked or is gone.
fn token_problem(
    rule: &Rule,
    tokens: Option<&[rbs_api::request::TokenInfo]>,
) -> Option<TokenProblem> {
    let Author::Token(name) = &rule.author else {
        return None;
    };
    match tokens {
        None => Some(TokenProblem::Unchecked),
        Some(t) if !t.iter().any(|t| &t.name == name) => Some(TokenProblem::Gone(name.clone())),
        Some(_) => None,
    }
}
