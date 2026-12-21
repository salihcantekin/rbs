//! The shared settings-field renderer's model (ADR-0213, ADR-0200 phase 2): turns a
//! document schema as the control API describes it (`SettingField`, which
//! `rbs_automation::describe::setting_field` makes from an `rbs-params` `DocField`)
//! and the stored values (a JSON map, as a rule's `params` or a source's settings) into
//! rows the `SettingFieldView` component draws, and applies the user's edits back to
//! the map. Pure: the window supplies the scene, source and host lists.
//!
//! A type registered later (a plugin's trigger) needs no change here: every kind the
//! schema has is drawn the same way.

use rbs_api::request::SettingField;
use serde_json::{Map, Value, json};

/// The control a field gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    /// A number with its unit (`number`, `int`).
    Number,
    /// An on/off switch.
    Toggle,
    /// One of a list: a fixed choice, a scene, a source or a host list.
    Choice,
    /// A line of text (also a colour, checked when saved).
    Text,
    /// A time of day: hour and minute dropdowns; `number` is seconds since midnight.
    Time,
    /// Several of a list: scenes, sources or weekdays.
    Picks,
    /// A kind this build does not know: shown, not editable.
    Unknown,
    /// A write-only text (`hint: secret`, ADR-0275 decision 5): a password box that
    /// never shows the stored value, *Saved* while the host keeps one (the `has_<key>`
    /// marker), with Clear and a reveal that asks the host only when pressed.
    Secret,
}

impl Control {
    /// Its number in `SettingFieldData.control`.
    pub fn code(self) -> i32 {
        match self {
            Control::Number => 0,
            Control::Toggle => 1,
            Control::Choice => 2,
            Control::Text => 3,
            Control::Picks => 4,
            Control::Unknown => 5,
            Control::Time => 6,
            Control::Secret => 7,
        }
    }
}

/// The lists a field may choose from.
pub trait Lists {
    /// `(id, name)` of each scene, in panel order.
    fn scenes(&self) -> Vec<(u64, String)>;
    /// `(id, name)` of each source.
    fn sources(&self) -> Vec<(u64, String)>;
    /// `(key, label)` of each option of the host's list `list`; empty while unknown.
    fn host(&self, list: &str) -> Vec<(String, String)>;
    /// `(value, label)` the server offers now for a field whose `suggest` is `list`
    /// (`automation.field_options`, `source.field_options`); empty while unknown.
    fn suggested(&self, list: &str) -> Vec<(String, String)> {
        let _ = list;
        Vec::new()
    }
}

/// One field as drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// Its key.
    pub key: String,
    /// Its label.
    pub label: String,
    /// Its sentence of help; may be empty.
    pub help: String,
    /// The control.
    pub control: Control,
    /// A number's value, smallest and largest, and whether it is whole.
    pub number: f64,
    /// Smallest number.
    pub min: f64,
    /// Largest number.
    pub max: f64,
    /// Whole numbers only.
    pub whole: bool,
    /// Shown after a number.
    pub unit: String,
    /// A switch's state.
    pub on: bool,
    /// A choice's or a pick list's option labels.
    pub options: Vec<String>,
    /// The chosen option, -1 for none.
    pub index: i32,
    /// For a pick list: whether each option is picked.
    pub picked: Vec<bool>,
    /// A short pick list drawn side by side (weekdays).
    pub across: bool,
    /// A choice from a list that changes (scenes, sources, a host list): always a
    /// dropdown, never side-by-side buttons.
    pub dropdown: bool,
    /// A text's value.
    pub text: String,
    /// What a choice shows while nothing is chosen ("Choose a scene").
    pub placeholder: String,
    /// A text's suggested values, as labels; picking one writes its value.
    pub suggestions: Vec<String>,
    /// The suggestion the text holds, -1 for none.
    pub suggest_index: i32,
    /// The suggestions' label ("Running apps") and what they show unpicked.
    pub suggest_label: String,
    /// What the suggestions show while none is picked ("Choose a running app").
    pub suggest_placeholder: String,
    /// A secret: the host keeps a value for it (its `has_<key>` marker is true).
    pub saved: bool,
    /// A secret whose saved value Show asked for: `text` holds it until hidden. Set by
    /// the owner of the form ([`reveal`]), never from the stored settings.
    pub revealed: bool,
}

/// An edit of one field.
#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    /// A number typed or stepped.
    Number(f64),
    /// A switch flipped.
    Toggle(bool),
    /// An option chosen by index; -1 clears an optional field.
    Choose(i32),
    /// Text accepted.
    Text(String),
    /// An option of a pick list turned on or off.
    Pick(i32, bool),
    /// A text's suggested value picked by index: the text becomes that value.
    Suggest(i32),
    /// A secret's saved value removed: the field is written empty, which the host
    /// takes as "remove it from the store" (ADR-0275 decision 5).
    Clear,
}

/// The day keys of a weekdays field and their labels.
const DAYS: [(&str, &rbs_ui::text::Entry); 7] = [
    ("mon", &rbs_ui::text::catalogue::app_words::entry::app_w_mon),
    ("tue", &rbs_ui::text::catalogue::app_words::entry::app_w_tue),
    ("wed", &rbs_ui::text::catalogue::app_words::entry::app_w_wed),
    ("thu", &rbs_ui::text::catalogue::app_words::entry::app_w_thu),
    ("fri", &rbs_ui::text::catalogue::app_words::entry::app_w_fri),
    ("sat", &rbs_ui::text::catalogue::app_words::entry::app_w_sat),
    ("sun", &rbs_ui::text::catalogue::app_words::entry::app_w_sun),
];

/// The value a field has: the stored one, else its default.
fn value<'a>(f: &'a SettingField, values: &'a Map<String, Value>) -> Option<&'a Value> {
    values.get(&f.key).or(f.default.as_ref())
}

/// Whether a field is shown with these values (`shown_when`).
pub fn shown(f: &SettingField, fields: &[SettingField], values: &Map<String, Value>) -> bool {
    let Some(when) = &f.shown_when else {
        return true;
    };
    let current = fields
        .iter()
        .find(|o| o.key == when.key)
        .and_then(|o| value(o, values))
        .and_then(Value::as_str);
    current.is_some_and(|c| c == when.option || when.also.iter().any(|o| o == c))
}

/// `(key, label)` options of a choosing field, as stored keys.
fn options(f: &SettingField, lists: &dyn Lists) -> Vec<(Value, String)> {
    let ids = |l: Vec<(u64, String)>| l.into_iter().map(|(id, n)| (json!(id), n)).collect();
    match f.kind.as_str() {
        "choice" => f
            .options
            .iter()
            .map(|o| (json!(o.key), o.label.clone()))
            .collect(),
        "scene" => any_first(f, ids(lists.scenes())),
        "source" => any_first(f, ids(lists.sources())),
        "scenes" => ids(lists.scenes()),
        "sources" => ids(lists.sources()),
        "host_choice" => lists
            .host(f.list.as_deref().unwrap_or_default())
            .into_iter()
            .map(|(k, l)| (json!(k), l))
            .collect(),
        "weekdays" => DAYS
            .iter()
            .map(|(k, l)| (json!(k), rbs_ui::text::show_entry(l)))
            .collect(),
        _ => Vec::new(),
    }
}

/// The marker key that says a secret `key` is saved (`has_<key>`, ADR-0275).
#[must_use]
pub fn secret_marker(key: &str) -> String {
    format!("has_{key}")
}

/// A write-only text field (`hint: secret`).
fn is_secret(f: &SettingField) -> bool {
    f.kind == "text" && f.hint.as_deref() == Some("secret")
}

fn field_control(f: &SettingField) -> Control {
    if is_secret(f) {
        Control::Secret
    } else {
        control(&f.kind)
    }
}

/// An optional scene or source starts its list with "Any scene" or "Any source"
/// (stored as no value), so a chosen one can be emptied again (owner, 2026-12-20).
fn any_first(f: &SettingField, list: Vec<(Value, String)>) -> Vec<(Value, String)> {
    if !f.optional {
        return list;
    }
    let any = match f.kind.as_str() {
        "scene" => rbs_ui::text::Message::app_w_any_scene(),
        _ => rbs_ui::text::Message::app_w_any_source(),
    };
    std::iter::once((Value::Null, rbs_ui::text::show(&any)))
        .chain(list)
        .collect()
}

fn control(kind: &str) -> Control {
    match kind {
        "number" | "int" => Control::Number,
        "toggle" => Control::Toggle,
        "choice" | "scene" | "source" | "host_choice" => Control::Choice,
        "text" | "color" => Control::Text,
        "time_of_day" => Control::Time,
        "scenes" | "sources" | "weekdays" => Control::Picks,
        _ => Control::Unknown,
    }
}

/// The label and the unpicked text of a suggestion list.
fn suggest_names(list: &str) -> (String, String) {
    match list {
        "running_apps" => (
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_running_apps()),
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_choose_a_running_app()),
        ),
        _ => (
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_suggestions()),
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_choose()),
        ),
    }
}

/// `(value, "Label (value)")` suggestions of a text field.
fn suggestions(f: &SettingField, lists: &dyn Lists) -> Vec<(String, String)> {
    match (field_control(f), f.suggest.as_deref()) {
        (Control::Text, Some(list)) => lists
            .suggested(list)
            .into_iter()
            .map(|(v, l)| {
                let label = if l == v { l } else { format!("{l} ({v})") };
                (v, label)
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn placeholder(kind: &str) -> String {
    match kind {
        "scene" => rbs_ui::text::show(&rbs_ui::text::Message::app_w_choose_a_scene()),
        "source" => rbs_ui::text::show(&rbs_ui::text::Message::app_w_choose_a_source()),
        _ => rbs_ui::text::show(&rbs_ui::text::Message::app_w_choose()),
    }
}

/// `f` with its label, help and option labels in the language shown, looked up under
/// the schema's type id (`param.<type id>.<key>`, ADR-0273 decision 7).
#[must_use]
pub fn translated(type_id: &str, f: &SettingField) -> SettingField {
    let mut f = f.clone();
    f.label = rbs_ui::text::param_label(type_id, &f.key, &f.label);
    if !f.help.is_empty() {
        f.help = rbs_ui::text::param_help(type_id, &f.key, &f.help);
    }
    for o in &mut f.options {
        o.label = rbs_ui::text::param_option(type_id, &f.key, &o.key, &o.label);
    }
    f
}

/// The shown fields as rows, in schema order.
pub fn rows(fields: &[SettingField], values: &Map<String, Value>, lists: &dyn Lists) -> Vec<Row> {
    fields
        .iter()
        .filter(|f| shown(f, fields, values))
        .map(|f| row(f, values, lists))
        .collect()
}

fn row(f: &SettingField, values: &Map<String, Value>, lists: &dyn Lists) -> Row {
    let v = value(f, values);
    let opts = options(f, lists);
    let control = field_control(f);
    let secret = control == Control::Secret;
    let (suggest_label, suggest_placeholder) =
        suggest_names(f.suggest.as_deref().unwrap_or_default());
    let suggested = suggestions(f, lists);
    let index = match (control, v) {
        (Control::Choice, v) => opts
            .iter()
            .position(|(k, _)| v.map_or(k.is_null(), |v| same(k, v)))
            .map_or(-1, |i| i32::try_from(i).unwrap_or(-1)),
        _ => -1,
    };
    let picked = match (control, v.and_then(Value::as_array)) {
        (Control::Picks, Some(list)) => opts
            .iter()
            .map(|(k, _)| list.iter().any(|x| same(k, x)))
            .collect(),
        (Control::Picks, None) => vec![false; opts.len()],
        _ => Vec::new(),
    };
    Row {
        key: f.key.clone(),
        label: f.label.clone(),
        help: f.help.clone(),
        control,
        number: if control == Control::Time {
            v.and_then(Value::as_str)
                .and_then(rbs_params::doc::parse_time_of_day)
                .map_or(0.0, f64::from)
        } else {
            v.and_then(Value::as_f64).unwrap_or(f.min.unwrap_or(0.0))
        },
        min: f.min.unwrap_or(f64::MIN),
        max: f.max.unwrap_or(f64::MAX),
        whole: f.kind == "int",
        unit: f.unit.clone(),
        on: v.and_then(Value::as_bool).unwrap_or(false),
        options: opts.into_iter().map(|(_, l)| l).collect(),
        index,
        picked,
        across: f.kind == "weekdays",
        dropdown: matches!(f.kind.as_str(), "scene" | "source" | "host_choice"),
        // A secret's value is never drawn: the stored settings hold only its marker.
        text: if secret {
            String::new()
        } else {
            v.and_then(Value::as_str).unwrap_or_default().to_owned()
        },
        // A text box has no "Choose" prompt; its owner may set a hint (SRT address).
        placeholder: if control == Control::Text {
            String::new()
        } else {
            placeholder(&f.kind)
        },
        suggest_index: suggested
            .iter()
            .position(|(s, _)| v.and_then(Value::as_str) == Some(s.as_str()))
            .map_or(-1, |i| i32::try_from(i).unwrap_or(-1)),
        suggestions: suggested.into_iter().map(|(_, l)| l).collect(),
        suggest_label: suggest_label.to_owned(),
        suggest_placeholder: suggest_placeholder.to_owned(),
        saved: secret
            && values
                .get(&secret_marker(&f.key))
                .and_then(Value::as_bool)
                .unwrap_or(false),
        revealed: false,
    }
}

/// Puts a secret's value, as the host read it for Show, into its row. Does nothing for
/// a row that is not a saved secret.
pub fn reveal(rows: &mut [Row], key: &str, value: &str) {
    if let Some(r) = rows
        .iter_mut()
        .find(|r| r.key == key && r.control == Control::Secret && r.saved)
    {
        r.text = value.to_owned();
        r.revealed = true;
    }
}

/// Two stored values name the same option: ids compare as numbers.
fn same(a: &Value, b: &Value) -> bool {
    match (a.as_u64(), b.as_u64()) {
        (Some(x), Some(y)) => x == y,
        _ => a == b,
    }
}

/// Applies `edit` to the field `key`. Returns false when the field or the option is
/// not there (nothing changes).
pub fn apply(
    fields: &[SettingField],
    values: &mut Map<String, Value>,
    key: &str,
    edit: Edit,
    lists: &dyn Lists,
) -> bool {
    let Some(f) = fields.iter().find(|f| f.key == key) else {
        return false;
    };
    let new = match edit {
        Edit::Number(n) if f.kind == "time_of_day" => {
            json!(rbs_params::doc::time_text(n.clamp(0.0, 86_399.0) as u32))
        }
        Edit::Number(n) => {
            let n = n.clamp(f.min.unwrap_or(f64::MIN), f.max.unwrap_or(f64::MAX));
            if f.kind == "int" {
                json!(n.round() as i64)
            } else {
                json!(n)
            }
        }
        Edit::Toggle(on) => json!(on),
        // An empty secret would read as "remove it": Clear says that, typing does not.
        Edit::Text(t) if is_secret(f) && t.is_empty() => return false,
        Edit::Text(t) => json!(t),
        Edit::Clear if is_secret(f) => json!(""),
        Edit::Clear => return false,
        Edit::Suggest(i) => {
            let list = suggestions(f, lists);
            match usize::try_from(i)
                .ok()
                .and_then(|i| list.into_iter().nth(i))
            {
                Some((v, _)) => json!(v),
                None => return false,
            }
        }
        Edit::Choose(i) => {
            let Ok(i) = usize::try_from(i) else {
                values.remove(key);
                return true;
            };
            match options(f, lists).into_iter().nth(i) {
                Some((Value::Null, _)) => {
                    values.remove(key);
                    return true;
                }
                Some((k, _)) => k,
                None => return false,
            }
        }
        Edit::Pick(i, on) => {
            let opts = options(f, lists);
            let Some((k, _)) = usize::try_from(i).ok().and_then(|i| opts.get(i)) else {
                return false;
            };
            let mut list: Vec<Value> = value(f, values)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            list.retain(|x| !same(x, k));
            if on {
                list.push(k.clone());
            }
            // Keep the list order (weekdays Monday first).
            list.sort_by_key(|x| opts.iter().position(|(o, _)| same(o, x)));
            Value::Array(list)
        }
    };
    values.insert(key.to_owned(), new);
    true
}

/// The values a new part of this schema starts with: each default that has one.
pub fn defaults(fields: &[SettingField]) -> Map<String, Value> {
    fields
        .iter()
        .filter_map(|f| f.default.clone().map(|d| (f.key.clone(), d)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbs_api::request::{SettingOption, ShownWhen};

    struct L;

    impl Lists for L {
        fn scenes(&self) -> Vec<(u64, String)> {
            vec![(3, "Game".into()), (7, "BRB".into())]
        }
        fn sources(&self) -> Vec<(u64, String)> {
            vec![(1, "Mic".into())]
        }
        fn host(&self, _: &str) -> Vec<(String, String)> {
            Vec::new()
        }
        fn suggested(&self, list: &str) -> Vec<(String, String)> {
            match list {
                "running_apps" => vec![("game.exe".into(), "Game".into())],
                _ => Vec::new(),
            }
        }
    }

    fn field(key: &str, kind: &str) -> SettingField {
        serde_json::from_value(json!({"key": key, "label": key, "kind": kind})).unwrap()
    }

    fn mode() -> SettingField {
        let mut f = field("mode", "choice");
        f.options = vec![
            SettingOption {
                key: "a".into(),
                label: "A".into(),
            },
            SettingOption {
                key: "b".into(),
                label: "B".into(),
            },
        ];
        f.default = Some(json!("a"));
        f
    }

    #[test]
    fn a_choice_shows_its_default_and_hides_fields_of_other_options() {
        let mut only_b = field("at", "time_of_day");
        only_b.shown_when = Some(ShownWhen {
            key: "mode".into(),
            option: "b".into(),
            also: Vec::new(),
        });
        let fields = vec![mode(), only_b];
        let mut values = Map::new();
        let r = rows(&fields, &values, &L);
        assert_eq!(r.len(), 1);
        assert_eq!((r[0].control, r[0].index), (Control::Choice, 0));
        assert!(apply(&fields, &mut values, "mode", Edit::Choose(1), &L));
        assert_eq!(values["mode"], json!("b"));
        assert_eq!(rows(&fields, &values, &L).len(), 2);
    }

    #[test]
    fn a_field_shown_for_several_options_shows_for_each_of_them_only() {
        // The state trigger's Scene (protocol 1.173): shown for two events, hidden for
        // Recording started.
        let mut scene = field("scene", "scene");
        scene.shown_when = Some(ShownWhen {
            key: "mode".into(),
            option: "a".into(),
            also: vec!["c".into()],
        });
        let mut m = mode();
        m.options.push(SettingOption {
            key: "c".into(),
            label: "C".into(),
        });
        let fields = vec![m, scene];
        let mut values = Map::new();
        assert_eq!(rows(&fields, &values, &L).len(), 2, "a (the default)");
        assert!(apply(&fields, &mut values, "mode", Edit::Choose(1), &L));
        assert_eq!(rows(&fields, &values, &L).len(), 1, "b hides it");
        assert!(apply(&fields, &mut values, "mode", Edit::Choose(2), &L));
        assert_eq!(rows(&fields, &values, &L).len(), 2, "c shows it");
    }

    #[test]
    fn a_time_of_day_is_edited_as_seconds_and_stored_as_text() {
        let mut f = field("at", "time_of_day");
        f.default = Some(json!("07:30"));
        let fields = vec![f];
        let mut values = Map::new();
        let r = rows(&fields, &values, &L);
        assert_eq!((r[0].control, r[0].number), (Control::Time, 27_000.0));
        assert!(apply(
            &fields,
            &mut values,
            "at",
            Edit::Number(72_060.0),
            &L
        ));
        assert_eq!(values["at"], json!("20:01"));
        assert_eq!(rows(&fields, &values, &L)[0].number, 72_060.0);
    }

    #[test]
    fn a_scene_is_stored_by_id_and_cleared_by_minus_one() {
        let fields = vec![field("scene", "scene")];
        let mut values = Map::new();
        assert_eq!(rows(&fields, &values, &L)[0].index, -1);
        apply(&fields, &mut values, "scene", Edit::Choose(1), &L);
        assert_eq!(values["scene"], json!(7));
        assert_eq!(rows(&fields, &values, &L)[0].index, 1);
        apply(&fields, &mut values, "scene", Edit::Choose(-1), &L);
        assert!(values.is_empty());
    }

    #[test]
    fn an_optional_scene_starts_with_any_scene_and_choosing_it_empties_the_field() {
        // The trigger's Scene filter (owner, 2026-12-20): once a scene was chosen, the
        // list must offer a way back to no scene.
        let mut f = field("scene", "scene");
        f.optional = true;
        let fields = vec![f];
        let mut values = Map::new();
        let r = rows(&fields, &values, &L);
        assert_eq!(r[0].options, vec!["Any scene", "Game", "BRB"]);
        assert_eq!(r[0].index, 0, "nothing stored shows Any scene");
        assert!(apply(&fields, &mut values, "scene", Edit::Choose(2), &L));
        assert_eq!(values["scene"], json!(7));
        assert_eq!(rows(&fields, &values, &L)[0].index, 2);
        assert!(apply(&fields, &mut values, "scene", Edit::Choose(0), &L));
        assert!(values.is_empty());
        assert_eq!(rows(&fields, &values, &L)[0].index, 0);
    }

    #[test]
    fn picks_keep_list_order_and_ints_are_whole_and_in_range() {
        let mut n = field("hold", "int");
        n.min = Some(0.0);
        n.max = Some(10.0);
        let fields = vec![field("days", "weekdays"), n];
        let mut values = Map::new();
        apply(&fields, &mut values, "days", Edit::Pick(4, true), &L);
        apply(&fields, &mut values, "days", Edit::Pick(0, true), &L);
        assert_eq!(values["days"], json!(["mon", "fri"]));
        apply(&fields, &mut values, "days", Edit::Pick(4, false), &L);
        assert_eq!(values["days"], json!(["mon"]));
        apply(&fields, &mut values, "hold", Edit::Number(12.6), &L);
        assert_eq!(values["hold"], json!(10));
        let r = rows(&fields, &values, &L);
        assert_eq!(
            r[0].picked,
            vec![true, false, false, false, false, false, false]
        );
    }

    #[test]
    fn a_suggestion_writes_its_value_into_the_text() {
        let mut app = field("app", "text");
        app.suggest = Some("running_apps".into());
        let fields = vec![app, field("title", "text")];
        let mut values = Map::new();
        let r = rows(&fields, &values, &L);
        assert_eq!(r[0].suggestions, vec!["Game (game.exe)".to_owned()]);
        assert_eq!(
            (r[0].suggest_label.as_str(), r[0].suggest_index),
            ("Running apps", -1)
        );
        assert!(r[1].suggestions.is_empty());
        assert!(apply(&fields, &mut values, "app", Edit::Suggest(0), &L));
        assert_eq!(values["app"], json!("game.exe"));
        assert!(!apply(&fields, &mut values, "app", Edit::Suggest(3), &L));
        let r = rows(&fields, &values, &L);
        assert_eq!((r[0].text.as_str(), r[0].suggest_index), ("game.exe", 0));
    }

    fn secret(key: &str) -> SettingField {
        let mut f = field(key, "text");
        f.hint = Some("secret".into());
        f.optional = true;
        f
    }

    #[test]
    fn a_secret_is_a_password_box_that_never_shows_a_value_and_is_saved_by_its_marker() {
        let fields = vec![secret("passphrase"), field("address", "text")];
        let mut values = Map::new();
        // Even a value that slipped into the map is never drawn.
        values.insert("passphrase".into(), json!("leaked-value"));
        values.insert("address".into(), json!("10.0.0.2"));
        let r = rows(&fields, &values, &L);
        assert_eq!(
            (r[0].control, r[0].text.as_str(), r[0].saved),
            (Control::Secret, "", false)
        );
        assert_eq!(r[0].control.code(), 7);
        assert_eq!(
            (r[1].control, r[1].text.as_str()),
            (Control::Text, "10.0.0.2")
        );
        values.insert(secret_marker("passphrase"), json!(true));
        assert!(rows(&fields, &values, &L)[0].saved);
        // A plain text field never reads a marker.
        values.insert(secret_marker("address"), json!(true));
        assert!(!rows(&fields, &values, &L)[1].saved);
    }

    #[test]
    fn a_secret_is_written_when_typed_and_cleared_only_by_clear() {
        let fields = vec![secret("stream_id"), field("title", "text")];
        let mut values = Map::new();
        assert!(!apply(
            &fields,
            &mut values,
            "stream_id",
            Edit::Text(String::new()),
            &L
        ));
        assert!(values.is_empty());
        assert!(apply(
            &fields,
            &mut values,
            "stream_id",
            Edit::Text("live/cam1".into()),
            &L
        ));
        assert_eq!(values["stream_id"], json!("live/cam1"));
        assert!(apply(&fields, &mut values, "stream_id", Edit::Clear, &L));
        assert_eq!(values["stream_id"], json!(""));
        // Clear means nothing for a field that is not a secret.
        assert!(!apply(&fields, &mut values, "title", Edit::Clear, &L));
        assert!(!values.contains_key("title"));
    }
}
