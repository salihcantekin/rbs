//! The Rule window's window side (ADR-0200 phase 2): opens the window for a new or a
//! stored rule, asks the host for the trigger and condition types (`automation.types`)
//! and the scene items Show and Hide source choose from, draws
//! `rbs_app::automation_draft`'s draft with the shared settings fields, and saves it
//! with `automation.set`. A refusal stays in the window under its buttons.
//!
//! Zero cost when unused (P13): nothing here exists until the window opens; closing it
//! drops the window and every question still out.

use std::cell::{Cell, RefCell};

use rbs_api::request::{
    AutomationCommand, AutomationFieldOptions, AutomationType, AutomationTypes, SceneRef, SetRule,
    SettingField,
};
use rbs_api::{ApiError, Command as Api, Response};
use rbs_app::automation_draft::{self as draft, ActionDraft, CURATED, Draft, Part};
use rbs_app::setting_fields::{self as fields, Edit, Lists};
use serde_json::{Map, Value};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::studio_ui::StudioUi;
use crate::studio_ui::source_look::automation_names::AutomationNames;
use crate::ui::{Rule, RuleActionData, RulePartData, RuleWindow, SettingFieldData, Theme, Tokens};
use crate::{App, Ctx, UiError, entry, look, window_place};

/// `(value, label)` options a server offers for a field.
type Options = Vec<(String, String)>;

thread_local! {
    static WINDOW: RefCell<Option<RuleWindow>> = const { RefCell::new(None) };
    static DRAFT: RefCell<Draft> = RefCell::new(Draft::new());
    static TYPES: RefCell<Option<AutomationTypes>> = const { RefCell::new(None) };
    static NAMES: RefCell<AutomationNames> = RefCell::new(AutomationNames::default());
    /// Scene items `(item, "Scene: Source")` for Show and Hide source.
    static ITEMS: RefCell<Vec<(u64, String)>> = const { RefCell::new(Vec::new()) };
    static ADVANCED: Cell<bool> = const { Cell::new(false) };
    static ASKED_TYPES: Cell<Option<u64>> = const { Cell::new(None) };
    /// `scene.sources` questions out: `(ticket, scene name)`.
    static ASKED_ITEMS: RefCell<Vec<(u64, String)>> = const { RefCell::new(Vec::new()) };
    static SAVING: Cell<Option<u64>> = const { Cell::new(None) };
    /// To ask `automation.field_options` from a redraw.
    static CTX: RefCell<Option<Ctx>> = const { RefCell::new(None) };
    /// The `suggest` lists asked since the window opened, and their answers
    /// (`automation.field_options`): asked again at each opening, apps come and go.
    static SUGGESTED: RefCell<Vec<(String, Options)>> = const { RefCell::new(Vec::new()) };
    /// `automation.field_options` questions out: `(ticket, list)`.
    static ASKED_SUGGEST: RefCell<Vec<(u64, String)>> = const { RefCell::new(Vec::new()) };
    /// Whether Loop is on, by source, for a media-ended trigger's note (asked with
    /// `source.get_settings` each opening: the setting changes elsewhere).
    static LOOPS: RefCell<Vec<(u32, bool)>> = const { RefCell::new(Vec::new()) };
    /// `source.get_settings` and `source.set_settings` questions out: `(ticket, source)`.
    static ASKED_LOOP: RefCell<Vec<(u64, u32)>> = const { RefCell::new(Vec::new()) };
}

/// Calls `f` with the window while it is open (theme and capture settings).
pub fn each_window(f: impl Fn(&RuleWindow)) {
    WINDOW.with(|w| {
        if let Some(w) = w.borrow().as_ref() {
            f(w);
        }
    });
}

/// Whether the window is open.
pub fn count() -> usize {
    WINDOW.with(|w| usize::from(w.borrow().is_some()))
}

/// Opens the window for `rule` (a stored rule), or for a new one; one window at a
/// time, so opening another rule replaces what is written.
pub fn open(ctx: &Ctx, app: &mut App, rule: Option<Map<String, Value>>) {
    if app.studio.host.is_none() {
        return;
    }
    let d = rule.as_ref().map(Draft::read).unwrap_or_default();
    let advanced = d
        .actions
        .iter()
        .any(|a| a.curated.is_none() || a.delay_ms > 0)
        || d.cooldown_ms != 2000
        || d.priority != 0
        || d.not_while_live;
    ADVANCED.set(advanced);
    DRAFT.with(|x| *x.borrow_mut() = d);
    CTX.with(|c| *c.borrow_mut() = Some(ctx.clone()));
    SUGGESTED.with(|s| s.borrow_mut().clear());
    LOOPS.with(|l| l.borrow_mut().clear());
    NAMES.with(|n| *n.borrow_mut() = app.studio.automation_names());
    let asked = WINDOW.with(|w| w.borrow().is_some());
    if !asked {
        let Ok(w) = RuleWindow::new() else {
            app.show_error(UiError::Other(rbs_ui::text::show(
                &rbs_ui::text::Message::app_w_the_rule_window_cannot_be_opened(),
            )));
            return;
        };
        rbs_app::window_events::install(&w);
        look::apply(
            &w.global::<Theme>(),
            &w.global::<Tokens>(),
            ctx.look.borrow().as_ref(),
        );
        install(ctx, &w);
        entry::on_close_requested(w.window(), || {
            entry::guard(forget);
            slint::CloseRequestResponse::HideWindow
        });
        let t = w.global::<Tokens>();
        let size = slint::LogicalSize::new(t.get_size_rule_w(), t.get_size_floating_max_h());
        let _ = window_place::show_centred(&w, &app.main, size, app.hidden);
        let _ = crate::exclude_window_from_capture(w.window(), app.bg.exclude_own_window);
        app.capture_applied.1 = usize::MAX;
        app.capture_retry = None;
        WINDOW.with(|x| *x.borrow_mut() = Some(w));
    }
    each_window(|w| {
        let g = w.global::<Rule>();
        g.set_title(
            if rule.as_ref().is_some_and(|r| r.contains_key("id")) {
                rbs_ui::text::show(&rbs_ui::text::Message::app_w_edit_rule())
            } else {
                rbs_ui::text::show(&rbs_ui::text::Message::app_w_new_rule())
            }
            .into(),
        );
        g.set_error(SharedString::new());
        let name = DRAFT.with(|d| d.borrow().name.clone());
        g.set_name(name.into());
        g.set_name_serial(g.get_name_serial().wrapping_add(1));
        window_place::raise(w.window());
    });
    ask(&app.studio);
    push();
}

/// Asks the types (once) and the scene items (each opening: scenes change).
fn ask(studio: &StudioUi) {
    if TYPES.with(|t| t.borrow().is_none()) && ASKED_TYPES.get().is_none() {
        ASKED_TYPES.set(Some(
            studio.ask_quietly(Api::Automation(AutomationCommand::Types)),
        ));
    }
    ITEMS.with(|i| i.borrow_mut().clear());
    let scenes = NAMES.with(|n| n.borrow().scenes.clone());
    let asked = scenes
        .into_iter()
        .map(|(id, name)| {
            (
                studio.ask_quietly(Api::SceneSources(SceneRef { scene: id })),
                name,
            )
        })
        .collect();
    ASKED_ITEMS.with(|a| *a.borrow_mut() = asked);
}

/// Drops the window and the questions still out.
fn forget() {
    let w = WINDOW.with(|w| w.borrow_mut().take());
    if let Some(w) = w {
        let _ = w.hide();
    }
    ASKED_ITEMS.with(|a| a.borrow_mut().clear());
    ASKED_SUGGEST.with(|a| a.borrow_mut().clear());
    SUGGESTED.with(|s| s.borrow_mut().clear());
    ASKED_LOOP.with(|a| a.borrow_mut().clear());
    LOOPS.with(|l| l.borrow_mut().clear());
    CTX.with(|c| c.borrow_mut().take());
    SAVING.set(None);
}

/// Asks `automation.field_options` for each `suggest` list a shown trigger or
/// condition field has and this opening has not asked yet (once a list).
fn ask_suggestions(d: &Draft, types: &AutomationTypes) {
    let parts = std::iter::once((&types.triggers, &d.trigger))
        .chain(d.conditions.iter().map(|c| (&types.conditions, c)));
    let mut asks = Vec::new();
    for (list, part) in parts {
        for f in schema(list, &part.type_id) {
            let Some(name) = f.suggest.clone() else {
                continue;
            };
            let known = SUGGESTED.with(|s| s.borrow().iter().any(|(l, _)| *l == name));
            if known
                || asks
                    .iter()
                    .any(|(_, l): &(AutomationFieldOptions, String)| *l == name)
            {
                continue;
            }
            let call = AutomationFieldOptions {
                type_id: part.type_id.clone(),
                key: f.key.clone(),
            };
            asks.push((call, name));
        }
    }
    if asks.is_empty() {
        return;
    }
    // Marked as asked now, so a redraw before the call goes out asks nothing more.
    SUGGESTED.with(|s| {
        s.borrow_mut()
            .extend(asks.iter().map(|(_, l)| (l.clone(), Vec::new())));
    });
    let Some(ctx) = CTX.with(|c| c.borrow().clone()) else {
        return;
    };
    ctx.update(move |app| {
        if app.studio.host.is_none() || count() == 0 {
            return;
        }
        for (call, list) in asks {
            let ticket = app
                .studio
                .ask_quietly(Api::Automation(AutomationCommand::FieldOptions(call)));
            ASKED_SUGGEST.with(|a| a.borrow_mut().push((ticket, list)));
        }
    });
}

/// Takes the answers to the window's questions; true when `ticket` was one of them.
pub(crate) fn answered(ticket: u64, result: &Result<Response, ApiError>) -> bool {
    if ASKED_TYPES.get() == Some(ticket) {
        ASKED_TYPES.set(None);
        if let Ok(Response::AutomationTypes(t)) = result {
            TYPES.with(|x| *x.borrow_mut() = Some(shown_types(t)));
            push();
        }
        return true;
    }
    if SAVING.get() == Some(ticket) {
        SAVING.set(None);
        match result {
            Ok(_) => forget(),
            Err(e) => each_window(|w| {
                w.global::<Rule>()
                    .set_error(rbs_app::host_text::api_error_text(e).as_str().into())
            }),
        }
        return true;
    }
    let list = ASKED_SUGGEST.with(|a| {
        let mut a = a.borrow_mut();
        let i = a.iter().position(|(t, _)| *t == ticket)?;
        Some(a.remove(i).1)
    });
    if let Some(list) = list {
        if let Ok(Response::FieldOptions(found)) = result {
            let options: Vec<(String, String)> = found
                .options
                .iter()
                .map(|o| (o.key.clone(), o.label.clone()))
                .collect();
            SUGGESTED.with(|s| {
                if let Some(slot) = s.borrow_mut().iter_mut().find(|(l, _)| *l == list) {
                    slot.1 = options;
                }
            });
            push();
        }
        return true;
    }
    let looped = ASKED_LOOP.with(|a| {
        let mut a = a.borrow_mut();
        let i = a.iter().position(|(t, _)| *t == ticket)?;
        Some(a.remove(i).1)
    });
    if let Some(source) = looped {
        LOOPS.with(|l| {
            let mut l = l.borrow_mut();
            l.retain(|(id, _)| *id != source);
            // A settings answer says the loop; any other (Turn off Loop's) is asked again.
            if let Ok(Response::SourceSettings(info)) = result {
                l.push((source, loop_on(source, &info.settings)));
            }
        });
        push();
        return true;
    }
    let scene = ASKED_ITEMS.with(|a| {
        let mut a = a.borrow_mut();
        let i = a.iter().position(|(t, _)| *t == ticket)?;
        Some((a.remove(i).1, a.is_empty()))
    });
    let Some((scene, last)) = scene else {
        return false;
    };
    if let Ok(Response::SceneSources(list)) = result {
        ITEMS.with(|i| {
            i.borrow_mut().extend(
                list.sources
                    .iter()
                    .filter_map(|s| Some((u64::from(s.item?), format!("{scene}: {}", s.name)))),
            );
        });
    }
    if last {
        push();
    }
    true
}

/// The lists the fields choose from.
struct Choices;

impl Lists for Choices {
    fn scenes(&self) -> Vec<(u64, String)> {
        NAMES.with(|n| {
            n.borrow()
                .scenes
                .iter()
                .map(|(id, s)| (u64::from(*id), s.clone()))
                .collect()
        })
    }

    fn sources(&self) -> Vec<(u64, String)> {
        NAMES.with(|n| {
            n.borrow()
                .sources
                .iter()
                .map(|(id, s)| (u64::from(*id), s.clone()))
                .collect()
        })
    }

    fn host(&self, list: &str) -> Vec<(String, String)> {
        if list != "scene_items" {
            return Vec::new();
        }
        ITEMS.with(|i| {
            i.borrow()
                .iter()
                .map(|(id, n)| (id.to_string(), n.clone()))
                .collect()
        })
    }

    fn suggested(&self, list: &str) -> Vec<(String, String)> {
        SUGGESTED.with(|s| {
            s.borrow()
                .iter()
                .find(|(l, _)| l == list)
                .map(|(_, o)| o.clone())
                .unwrap_or_default()
        })
    }
}

/// Which sources a trigger's source field may name. Every built-in trigger with a
/// source field has one, so its list never offers a source that cannot work (a guard
/// test checks each type of the registry).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SourceFilter {
    /// Sources with sound: a rule that listens to a level.
    Sound,
    /// Sources that play to an end: a media-ended rule.
    PlaysToEnd,
}

/// The source filter of the trigger of type `type_id`; `None` for one with no
/// source field.
fn source_filter(type_id: &str) -> Option<SourceFilter> {
    match type_id {
        rbs_automation::builtin::AUDIO_LEVEL => Some(SourceFilter::Sound),
        rbs_automation::builtin::MEDIA_ENDED => Some(SourceFilter::PlaysToEnd),
        _ => None,
    }
}

/// The lists the fields of the trigger of type `type_id` choose from.
fn trigger_lists(type_id: &str) -> &'static dyn Lists {
    match source_filter(type_id) {
        Some(SourceFilter::Sound) => &SoundChoices,
        Some(SourceFilter::PlaysToEnd) => &EndChoices,
        None => &Choices,
    }
}

/// The lists a trigger (`part` 0) or condition or action chooses from.
fn lists_for(part: i32, d: &Draft) -> &'static dyn Lists {
    if part == 0 {
        trigger_lists(&d.trigger.type_id)
    } else {
        &Choices
    }
}

/// The lists of a trigger that listens to a source's level: only sources with sound.
struct SoundChoices;

impl Lists for SoundChoices {
    fn scenes(&self) -> Vec<(u64, String)> {
        Choices.scenes()
    }

    fn sources(&self) -> Vec<(u64, String)> {
        NAMES.with(|n| ids(n.borrow().sound_sources()))
    }

    fn host(&self, list: &str) -> Vec<(String, String)> {
        Choices.host(list)
    }

    fn suggested(&self, list: &str) -> Vec<(String, String)> {
        Choices.suggested(list)
    }
}

/// The lists of a media-ended trigger: only media files and slide shows.
struct EndChoices;

impl Lists for EndChoices {
    fn scenes(&self) -> Vec<(u64, String)> {
        Choices.scenes()
    }

    fn sources(&self) -> Vec<(u64, String)> {
        NAMES.with(|n| ids(n.borrow().ending_sources()))
    }

    fn host(&self, list: &str) -> Vec<(String, String)> {
        Choices.host(list)
    }

    fn suggested(&self, list: &str) -> Vec<(String, String)> {
        Choices.suggested(list)
    }
}

/// The types with their names and settings in the language shown (ADR-0273 decision
/// 7): the registry's labels under `param.<type id>`.
fn shown_types(t: &AutomationTypes) -> AutomationTypes {
    let shown = |list: &[AutomationType]| -> Vec<AutomationType> {
        list.iter()
            .map(|ty| AutomationType {
                id: ty.id.clone(),
                name: rbs_ui::text::param_name(&ty.id, &ty.name),
                fields: ty
                    .fields
                    .iter()
                    .map(|f| fields::translated(&ty.id, f))
                    .collect(),
            })
            .collect()
    };
    AutomationTypes {
        triggers: shown(&t.triggers),
        conditions: shown(&t.conditions),
    }
}

fn ids(list: Vec<(u32, String)>) -> Vec<(u64, String)> {
    list.into_iter().map(|(id, s)| (u64::from(id), s)).collect()
}

fn kinds(list: &[AutomationType]) -> Vec<SharedString> {
    list.iter().map(|t| t.name.as_str().into()).collect()
}

fn schema<'a>(list: &'a [AutomationType], id: &str) -> &'a [SettingField] {
    list.iter()
        .find(|t| t.id == id)
        .map_or(&[], |t| t.fields.as_slice())
}

pub(crate) fn field_rows(
    fields: &[SettingField],
    values: &Map<String, Value>,
    lists: &dyn Lists,
) -> ModelRc<SettingFieldData> {
    rows_model(fields::rows(fields, values, lists))
}

/// Drawn rows as the `SettingFieldView` model.
pub(crate) fn rows_model(rows: Vec<fields::Row>) -> ModelRc<SettingFieldData> {
    let rows: Vec<SettingFieldData> = rows
        .into_iter()
        .map(|r| SettingFieldData {
            key: r.key.into(),
            label: r.label.into(),
            help: r.help.into(),
            control: r.control.code(),
            number: r.number as f32,
            min: r.min as f32,
            max: r.max as f32,
            unit: r.unit.into(),
            whole: r.whole,
            on: r.on,
            options: ModelRc::new(VecModel::from(
                r.options
                    .into_iter()
                    .map(SharedString::from)
                    .collect::<Vec<_>>(),
            )),
            index: r.index,
            picked: ModelRc::new(VecModel::from(r.picked)),
            across: r.across,
            dropdown: r.dropdown,
            text: r.text.into(),
            placeholder: r.placeholder.into(),
            suggestions: ModelRc::new(VecModel::from(
                r.suggestions
                    .into_iter()
                    .map(SharedString::from)
                    .collect::<Vec<_>>(),
            )),
            suggest_index: r.suggest_index,
            suggest_label: r.suggest_label.into(),
            suggest_placeholder: r.suggest_placeholder.into(),
            saved: r.saved,
            revealed: r.revealed,
        })
        .collect();
    ModelRc::new(VecModel::from(rows))
}

fn part_data(list: &[AutomationType], p: &Part, lists: &dyn Lists) -> RulePartData {
    RulePartData {
        type_index: list
            .iter()
            .position(|t| t.id == p.type_id)
            .and_then(|i| i32::try_from(i).ok())
            .unwrap_or(-1),
        fields: field_rows(schema(list, &p.type_id), &p.params, lists),
    }
}

/// The source a media-ended trigger names, if that is the trigger.
fn ending_source(d: &Draft) -> Option<u32> {
    if d.trigger.type_id != rbs_automation::builtin::MEDIA_ENDED {
        return None;
    }
    d.trigger
        .params
        .get("source")
        .and_then(Value::as_u64)
        .and_then(|id| u32::try_from(id).ok())
}

/// Whether Loop is on in `settings` (the stored ones), its type's default when unset.
fn loop_on(source: u32, settings: &std::collections::BTreeMap<String, Value>) -> bool {
    settings
        .get(rbs_sources::types::keys::LOOP)
        .and_then(Value::as_bool)
        .unwrap_or_else(|| NAMES.with(|n| n.borrow().loops_by_default.contains(&source)))
}

/// Whether the note "Loop is on" shows; asks the source's settings once when unknown.
fn loop_note(d: &Draft) -> bool {
    let Some(source) = ending_source(d) else {
        return false;
    };
    if let Some(on) = LOOPS.with(|l| l.borrow().iter().find(|(id, _)| *id == source).map(|x| x.1)) {
        return on;
    }
    let asked = ASKED_LOOP.with(|a| a.borrow().iter().any(|(_, id)| *id == source));
    if !asked && count() > 0 {
        ask_loop(
            Api::SourceGetSettings(rbs_api::request::GetSourceSettings { source }),
            source,
        );
    }
    false
}

/// Sends `call` about `source`'s Loop and notes its ticket.
fn ask_loop(call: Api, source: u32) {
    let Some(ctx) = CTX.with(|c| c.borrow().clone()) else {
        return;
    };
    // Marked now with ticket 0, so a redraw before the call goes out asks nothing more.
    ASKED_LOOP.with(|a| a.borrow_mut().push((0, source)));
    ctx.update(move |app| {
        ASKED_LOOP.with(|a| a.borrow_mut().retain(|(t, id)| !(*t == 0 && *id == source)));
        if app.studio.host.is_none() || count() == 0 {
            return;
        }
        let ticket = app.studio.ask_quietly(call);
        ASKED_LOOP.with(|a| a.borrow_mut().push((ticket, source)));
    });
}

/// Turn off Loop: sets the media-ended source's `loop` to false (one undo step).
fn turn_off_loop() {
    let Some(source) = DRAFT.with(|d| ending_source(&d.borrow())) else {
        return;
    };
    let mut settings = std::collections::BTreeMap::new();
    settings.insert(
        rbs_sources::types::keys::LOOP.to_owned(),
        Value::Bool(false),
    );
    LOOPS.with(|l| l.borrow_mut().retain(|(id, _)| *id != source));
    ask_loop(
        Api::SourceSetSettings(rbs_api::request::SetSourceSettings {
            source,
            settings,
            gesture: 0,
        }),
        source,
    );
    push();
}

/// Draws the draft.
fn push() {
    let types = TYPES
        .with(|t| t.borrow().clone())
        .unwrap_or(AutomationTypes {
            triggers: Vec::new(),
            conditions: Vec::new(),
        });
    let d = DRAFT.with(|d| d.borrow().clone());
    if count() > 0 {
        ask_suggestions(&d, &types);
    }
    let advanced = ADVANCED.get();
    each_window(|w| {
        let g = w.global::<Rule>();
        g.set_trigger_types(ModelRc::new(VecModel::from(kinds(&types.triggers))));
        g.set_trigger(part_data(&types.triggers, &d.trigger, lists_for(0, &d)));
        g.set_condition_types(ModelRc::new(VecModel::from(kinds(&types.conditions))));
        let conditions: Vec<RulePartData> = d
            .conditions
            .iter()
            .map(|c| part_data(&types.conditions, c, &Choices))
            .collect();
        g.set_conditions(ModelRc::new(VecModel::from(conditions)));
        let names = draft::action_names();
        let shown = if advanced { names.len() } else { CURATED.len() };
        let kinds: Vec<SharedString> = names[..shown].iter().map(|n| n.as_str().into()).collect();
        g.set_action_kinds(ModelRc::new(VecModel::from(kinds)));
        g.set_any_kind(i32::try_from(CURATED.len()).unwrap_or(0));
        let actions: Vec<RuleActionData> = d.actions.iter().map(action_data).collect();
        g.set_actions(ModelRc::new(VecModel::from(actions)));
        g.set_advanced(advanced);
        g.set_cooldown(d.cooldown_ms as f32 / 1000.0);
        g.set_priority(i32::try_from(d.priority).unwrap_or(0));
        g.set_not_while_live(d.not_while_live);
    });
    let note = loop_note(&d);
    each_window(|w| w.global::<Rule>().set_loop_note(note));
}

fn action_data(a: &ActionDraft) -> RuleActionData {
    let (kind, fields) = match a.curated {
        Some(i) => (
            i,
            field_rows(&draft::curated_fields(i), &a.params, &Choices),
        ),
        None => (CURATED.len(), field_rows(&[], &Map::new(), &Choices)),
    };
    RuleActionData {
        kind: i32::try_from(kind).unwrap_or(0),
        fields,
        method: a.method.as_str().into(),
        params: a.params_text.as_str().into(),
        delay: a.delay_ms as f32 / 1000.0,
    }
}

/// Changes the draft, then draws it again when `redraw`.
fn edit(redraw: bool, f: impl FnOnce(&mut Draft)) {
    DRAFT.with(|d| f(&mut d.borrow_mut()));
    each_window(|w| w.global::<Rule>().set_error(SharedString::new()));
    if redraw {
        push();
    }
}

/// A new trigger or condition of the type at `i` of `list`, with its defaults.
fn new_part(list: &[AutomationType], i: i32) -> Option<Part> {
    let t = usize::try_from(i).ok().and_then(|i| list.get(i))?;
    Some(Part {
        type_id: t.id.clone(),
        params: fields::defaults(&t.fields),
    })
}

fn triggers() -> Vec<AutomationType> {
    TYPES.with(|t| {
        t.borrow()
            .as_ref()
            .map(|t| t.triggers.clone())
            .unwrap_or_default()
    })
}

fn conditions() -> Vec<AutomationType> {
    TYPES.with(|t| {
        t.borrow()
            .as_ref()
            .map(|t| t.conditions.clone())
            .unwrap_or_default()
    })
}

/// The schema and values of a field's part: 0 the trigger, 1 condition `i`, 2 action
/// `i`; then applies `e` to `key`.
fn edit_field(part: i32, i: i32, key: &str, e: Edit) {
    let i = usize::try_from(i).unwrap_or(usize::MAX);
    // A typed or dragged number is written into the rows already shown: building
    // new row models would recreate the slider under the pointer and end the drag.
    let in_place = matches!(e, Edit::Number(_)) && !shown_depends_on(part, i, key);
    let redraw = !in_place && (!matches!(e, Edit::Text(_)) || shown_depends_on(part, i, key));
    let lists = lists_for(part, &DRAFT.with(|d| d.borrow().clone()));
    edit(redraw, |d| {
        let (schema, values) = match part {
            0 => (
                schema(&triggers(), &d.trigger.type_id).to_vec(),
                &mut d.trigger.params,
            ),
            1 => match d.conditions.get_mut(i) {
                Some(c) => (schema(&conditions(), &c.type_id).to_vec(), &mut c.params),
                None => return,
            },
            _ => match d.actions.get_mut(i) {
                Some(a) => (
                    a.curated.map(draft::curated_fields).unwrap_or_default(),
                    &mut a.params,
                ),
                None => return,
            },
        };
        fields::apply(&schema, values, key, e, lists);
    });
    if in_place {
        refresh_rows(part, i);
    }
}

/// Copies the rows of `new` into `shown` in place when both list the same keys; false
/// when the lists differ (the caller then draws the whole draft).
fn update_rows(shown: &ModelRc<SettingFieldData>, new: &ModelRc<SettingFieldData>) -> bool {
    use slint::Model;
    let n = new.row_count();
    if shown.row_count() != n {
        return false;
    }
    let same_keys = (0..n).all(|r| match (shown.row_data(r), new.row_data(r)) {
        (Some(a), Some(b)) => a.key == b.key,
        _ => false,
    });
    if !same_keys {
        return false;
    }
    for r in 0..n {
        if let Some(row) = new.row_data(r) {
            shown.set_row_data(r, row);
        }
    }
    true
}

/// Draws the values of part `part` (see `edit_field`) into its shown rows; draws the
/// whole draft when the rows do not line up.
fn refresh_rows(part: i32, i: usize) {
    use slint::Model;
    let types = TYPES.with(|t| t.borrow().clone());
    let d = DRAFT.with(|d| d.borrow().clone());
    let Some(types) = types else { return push() };
    let new = match part {
        0 => field_rows(
            schema(&types.triggers, &d.trigger.type_id),
            &d.trigger.params,
            lists_for(0, &d),
        ),
        1 => match d.conditions.get(i) {
            Some(c) => field_rows(schema(&types.conditions, &c.type_id), &c.params, &Choices),
            None => return,
        },
        _ => match d.actions.get(i) {
            Some(a) => action_data(a).fields,
            None => return,
        },
    };
    let done = Cell::new(true);
    each_window(|w| {
        let g = w.global::<Rule>();
        let shown = match part {
            0 => Some(g.get_trigger().fields),
            1 => g.get_conditions().row_data(i).map(|c| c.fields),
            _ => g.get_actions().row_data(i).map(|a| a.fields),
        };
        done.set(done.get() & shown.is_some_and(|s| update_rows(&s, &new)));
    });
    if !done.get() {
        push();
    }
}

/// A text field another field's visibility follows (none in the built-in schemas;
/// a redraw keeps the window right for a plugin's).
fn shown_depends_on(part: i32, i: usize, key: &str) -> bool {
    let d = DRAFT.with(|d| d.borrow().clone());
    let schema = match part {
        0 => schema(&triggers(), &d.trigger.type_id).to_vec(),
        1 => d
            .conditions
            .get(i)
            .map(|c| schema(&conditions(), &c.type_id).to_vec())
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    schema
        .iter()
        .any(|f| f.shown_when.as_ref().is_some_and(|w| w.key == key))
}

use crate::source_list_calls::range_of;

/// `v` held inside the declared range of `key` (NaN becomes the lowest value).
fn held(key: &str, v: f32) -> f32 {
    range_of(key).map_or(v, |(lo, hi)| if v.is_nan() { lo } else { v.clamp(lo, hi) })
}

fn install(ctx: &Ctx, w: &RuleWindow) {
    let g = w.global::<Rule>();
    g.on_limit_min(|key| entry::guard_or(|| f32::MIN, || range_of(&key).map_or(f32::MIN, |r| r.0)));
    g.on_limit_max(|key| entry::guard_or(|| f32::MAX, || range_of(&key).map_or(f32::MAX, |r| r.1)));
    g.on_set_name(|t| entry::guard(|| edit(false, |d| d.name = t.to_string())));
    g.on_set_trigger_type(|i| {
        entry::guard(|| {
            if let Some(p) = new_part(&triggers(), i) {
                edit(true, |d| d.trigger = p);
            }
        });
    });
    g.on_add_condition(|| {
        entry::guard(|| {
            if let Some(p) = new_part(&conditions(), 0) {
                edit(true, |d| d.conditions.push(p));
            }
        });
    });
    g.on_set_condition_type(|ci, i| {
        entry::guard(|| {
            let (Ok(ci), Some(p)) = (usize::try_from(ci), new_part(&conditions(), i)) else {
                return;
            };
            edit(true, |d| {
                if let Some(c) = d.conditions.get_mut(ci) {
                    *c = p;
                }
            });
        });
    });
    g.on_remove_condition(|ci| {
        entry::guard(|| {
            edit(true, |d| {
                if let Ok(ci) = usize::try_from(ci)
                    && ci < d.conditions.len()
                {
                    d.conditions.remove(ci);
                }
            });
        });
    });
    g.on_add_action(|| entry::guard(|| edit(true, |d| d.actions.push(ActionDraft::curated(0)))));
    g.on_set_action_kind(|ai, k| {
        entry::guard(|| {
            edit(true, |d| {
                let (Ok(ai), Ok(k)) = (usize::try_from(ai), usize::try_from(k)) else {
                    return;
                };
                let Some(a) = d.actions.get_mut(ai) else {
                    return;
                };
                if k < CURATED.len() {
                    let delay_ms = a.delay_ms;
                    *a = ActionDraft::curated(k);
                    a.delay_ms = delay_ms;
                } else {
                    a.to_any();
                }
            });
        });
    });
    g.on_remove_action(|ai| {
        entry::guard(|| {
            edit(true, |d| {
                if let Ok(ai) = usize::try_from(ai)
                    && ai < d.actions.len()
                    && d.actions.len() > 1
                {
                    d.actions.remove(ai);
                }
            });
        });
    });
    g.on_move_action(|ai, up| {
        entry::guard(|| {
            edit(true, |d| {
                let Ok(ai) = usize::try_from(ai) else { return };
                let to = if up { ai.checked_sub(1) } else { Some(ai + 1) };
                if let Some(to) = to.filter(|t| *t < d.actions.len())
                    && ai < d.actions.len()
                {
                    d.actions.swap(ai, to);
                }
            });
        });
    });
    g.on_set_action_method(|ai, t| entry::guard(|| with_action(ai, |a| a.method = t.to_string())));
    g.on_open_command_help(|ai| {
        entry::guard(|| {
            let method = DRAFT.with(|d| {
                let d = d.borrow();
                usize::try_from(ai)
                    .ok()
                    .and_then(|ai| d.actions.get(ai))
                    .map(|a| a.method.clone())
                    .unwrap_or_default()
            });
            let url = crate::reveal::command_reference_url(env!("CARGO_PKG_REPOSITORY"), &method);
            if !crate::reveal::open_url(&url) {
                let why =
                    rbs_ui::text::show(&rbs_ui::text::Message::app_ad_could_not_open(url.as_str()));
                each_window(|w| w.global::<Rule>().set_error(why.as_str().into()));
            }
        });
    });
    g.on_set_action_params(|ai, t| {
        entry::guard(|| with_action(ai, |a| a.params_text = t.to_string()));
    });
    g.on_set_action_delay(|ai, s| {
        entry::guard(|| {
            with_action(ai, |a| {
                a.delay_ms = (f64::from(held("rule.delay_s", s)) * 1000.0) as u64
            });
            push();
        });
    });
    g.on_field_number(|p, i, k, v| entry::guard(|| edit_field(p, i, &k, Edit::Number(v.into()))));
    g.on_field_toggle(|p, i, k, on| entry::guard(|| edit_field(p, i, &k, Edit::Toggle(on))));
    g.on_field_choose(|p, i, k, o| entry::guard(|| edit_field(p, i, &k, Edit::Choose(o))));
    g.on_field_text(|p, i, k, t| entry::guard(|| edit_field(p, i, &k, Edit::Text(t.into()))));
    g.on_field_pick(|p, i, k, o, on| entry::guard(|| edit_field(p, i, &k, Edit::Pick(o, on))));
    g.on_field_suggest(|p, i, k, o| entry::guard(|| edit_field(p, i, &k, Edit::Suggest(o))));
    g.on_set_cooldown(|s| {
        entry::guard(|| {
            edit(true, |d| {
                d.cooldown_ms = (f64::from(held("rule.cooldown_s", s)) * 1000.0) as u64
            });
        });
    });
    g.on_set_priority(|v| {
        entry::guard(|| {
            edit(true, |d| {
                d.priority = held("rule.priority", v).round() as i64
            })
        })
    });
    g.on_set_not_while_live(|on| entry::guard(|| edit(true, |d| d.not_while_live = on)));
    g.on_turn_off_loop(|| entry::guard(turn_off_loop));
    g.on_set_advanced(|on| {
        entry::guard(|| {
            ADVANCED.set(on);
            push();
        });
    });
    g.on_cancel(|| entry::guard(forget));
    let c = ctx.clone();
    g.on_save(move || {
        entry::guard(|| {
            let rule = DRAFT.with(|d| d.borrow().write());
            match rule {
                Err(why) => each_window(|w| w.global::<Rule>().set_error(why.as_str().into())),
                Ok(rule) => c.update(move |app| {
                    if app.studio.host.is_some() {
                        let set = AutomationCommand::Set(SetRule { rule });
                        SAVING.set(Some(app.studio.ask_quietly(Api::Automation(set))));
                    }
                }),
            }
        });
    });
}

fn with_action(ai: i32, f: impl FnOnce(&mut ActionDraft)) {
    edit(false, |d| {
        if let Some(a) = usize::try_from(ai)
            .ok()
            .and_then(|ai| d.actions.get_mut(ai))
        {
            f(a);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::Model;

    fn row(key: &str, number: f32) -> SettingFieldData {
        SettingFieldData {
            key: key.into(),
            number,
            ..Default::default()
        }
    }

    fn model(rows: &[(&str, f32)]) -> ModelRc<SettingFieldData> {
        ModelRc::new(VecModel::from(
            rows.iter().map(|(k, n)| row(k, *n)).collect::<Vec<_>>(),
        ))
    }

    /// A dragged number must change the rows already shown, not replace the list: a new
    /// list recreates the slider and the drag ends (the "Level" slider bug).
    #[test]
    fn a_number_edit_updates_the_shown_rows_in_place() {
        let shown = model(&[("level", -30.0), ("reset", -60.0)]);
        let same = shown.clone();
        assert!(update_rows(
            &shown,
            &model(&[("level", -19.0), ("reset", -60.0)])
        ));
        assert_eq!(same.row_data(0).map(|r| r.number), Some(-19.0));
    }

    /// Salih 2026-12-18: the media-ended source list offered every source. Every
    /// built-in trigger with a source field must name the sources it can work with,
    /// and conditions (which choose from the whole list) have none.
    #[test]
    fn every_source_field_of_a_trigger_has_a_filter() {
        let reg = rbs_automation::AutomationRegistry::with_builtins();
        let is_source = |f: &rbs_params::doc::DocField| {
            matches!(
                f.kind,
                rbs_params::doc::DocKind::Plain {
                    kind: rbs_params::FieldKind::Source,
                    ..
                }
            )
        };
        for t in reg.triggers() {
            if t.fields().iter().any(is_source) {
                assert!(
                    source_filter(t.id()).is_some(),
                    "trigger {} lists every source",
                    t.id()
                );
            }
        }
        for c in reg.conditions() {
            assert!(
                !c.fields().iter().any(is_source),
                "condition {} has a source field with no filter",
                c.id()
            );
        }
    }

    #[test]
    fn a_media_ended_rule_offers_only_media_files_and_slide_shows() {
        NAMES.with(|n| {
            *n.borrow_mut() = AutomationNames {
                sources: vec![
                    (1, "Mic".into()),
                    (2, "Film".into()),
                    (3, "Window".into()),
                    (4, "Slides".into()),
                ],
                with_sound: vec![1, 2],
                plays_to_end: vec![2, 4],
                ..AutomationNames::default()
            };
        });
        let lists = trigger_lists(rbs_automation::builtin::MEDIA_ENDED);
        assert_eq!(
            lists.sources(),
            vec![(2, "Film".to_owned()), (4, "Slides".to_owned())]
        );
        let sound = trigger_lists(rbs_automation::builtin::AUDIO_LEVEL);
        assert_eq!(
            sound.sources(),
            vec![(1, "Mic".to_owned()), (2, "Film".to_owned())]
        );
    }

    #[test]
    fn loop_is_read_from_the_setting_else_from_the_type_default() {
        NAMES.with(|n| {
            *n.borrow_mut() = AutomationNames {
                loops_by_default: vec![2],
                ..AutomationNames::default()
            };
        });
        let unset = std::collections::BTreeMap::new();
        let mut off = std::collections::BTreeMap::new();
        off.insert("loop".to_owned(), Value::Bool(false));
        assert!(loop_on(2, &unset), "a film loops by default");
        assert!(!loop_on(2, &off));
        assert!(!loop_on(3, &unset), "a type with no Loop");
    }

    #[test]
    fn media_files_and_slide_shows_loop_by_default() {
        use crate::studio_ui::source_look::automation_names::loop_default;
        use rbs_graph::node::NodeTypeId;
        for id in [
            rbs_sources::types::MEDIA_SOURCE,
            rbs_sources::types::AUDIO_FILE_SOURCE,
            rbs_sources::types::SLIDESHOW_SOURCE,
        ] {
            assert!(loop_default(&NodeTypeId::new(id)), "{id}");
        }
        assert!(!loop_default(&NodeTypeId::new(
            rbs_sources::types::DISPLAY_SOURCE
        )));
    }

    #[test]
    fn rows_that_do_not_line_up_ask_for_a_full_redraw() {
        let shown = model(&[("level", -30.0)]);
        assert!(!update_rows(
            &shown,
            &model(&[("level", 1.0), ("reset", 2.0)])
        ));
        assert!(!update_rows(&shown, &model(&[("other", 1.0)])));
    }
}
