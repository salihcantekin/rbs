//! The Automation panel's model (ADR-0200 phase 2, approved proposal 2026-12-03): the
//! title row's state line, and one row per rule with its one-line summary ("When Zoom
//! comes to the front, switch to Meeting") and what happened to it, in plain words.
//! Pure: the window feeds it `automation.changed`'s value and name lookups, and draws
//! what comes back.

use rbs_api::request::{AutomationState, RuleState};
use rbs_ui::text::Message as Msg;
use serde_json::{Map, Value};

/// `message` in the window's words.
fn text(message: &Msg) -> String {
    crate::host_text::text(message)
}

/// Names of the collection's scenes, sources and scene items, for the summaries. A
/// missing scene or source reads as "a missing scene" (or source).
pub trait Names {
    /// A scene's name.
    fn scene(&self, id: u64) -> Option<String>;
    /// A source's name.
    fn source(&self, id: u64) -> Option<String>;
    /// A scene item's source name; `None` reads as "a source" (the window does not
    /// hold every scene's items).
    fn item(&self, id: u64) -> Option<String>;
}

/// The panel's title row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    /// "Automation on · 3 rules", "Paused", "Paused: too many actions in a short time".
    pub text: String,
    /// Automation is paused (the button reads Resume).
    pub paused: bool,
    /// The action limit paused it: the line is a warning.
    pub by_limit: bool,
}

/// One rule as the panel shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// The rule's id.
    pub id: u64,
    /// Its name.
    pub name: String,
    /// It is on.
    pub enabled: bool,
    /// What it does, in one line.
    pub summary: String,
    /// What happened to it: "Ran 2 min ago", or why it did not run. Empty when nothing
    /// happened yet.
    pub status: String,
    /// `status` is a problem the user should look at (drawn with the warning icon).
    pub problem: bool,
    /// The access token that saved it, `None` for this computer.
    pub author: Option<String>,
    /// Run now is offered (on, runnable, automation not paused).
    pub can_run: bool,
}

/// The title row for `state`.
pub fn header(state: &AutomationState) -> Header {
    let text = text(&if state.paused_by_limit {
        Msg::app_paused_by_limit()
    } else if state.paused {
        Msg::app_paused()
    } else {
        match state.rules.len() {
            0 => Msg::app_on(),
            n => Msg::app_on_rules(n as u64),
        }
    });
    Header {
        text,
        paused: state.paused,
        by_limit: state.paused_by_limit,
    }
}

/// The rows, in list order. `now_ms` is the wall time in milliseconds since the Unix
/// epoch.
pub fn rows(state: &AutomationState, names: &dyn Names, now_ms: u64) -> Vec<Row> {
    state
        .rules
        .iter()
        .map(|r| row(r, state.paused, names, now_ms))
        .collect()
}

fn row(r: &RuleState, paused: bool, names: &dyn Names, now_ms: u64) -> Row {
    let rule = &r.rule;
    let enabled = rule.get("enabled").and_then(Value::as_bool).unwrap_or(true);
    let (status, problem) = status(r, now_ms);
    Row {
        id: rule.get("id").and_then(Value::as_u64).unwrap_or(0),
        name: rule
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        enabled,
        summary: summary(rule, names),
        status,
        problem,
        author: rule
            .get("author")
            .and_then(|a| a.get("token"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        can_run: enabled && r.runnable && !paused,
    }
}

/// What happened to a rule, and whether it is a problem.
fn status(r: &RuleState, now_ms: u64) -> (String, bool) {
    if let Some(why) = &r.not_runnable {
        return (sentence(why), true);
    }
    if let Some(why) = &r.last_error {
        return (text(&Msg::app_failed(sentence(why))), true);
    }
    if let Some(skip) = r.last_skip.as_deref().and_then(skip_text) {
        return (text(&Msg::app_skipped(skip)), false);
    }
    match r.last_run_ms {
        Some(at) => (text(&Msg::app_ran(ago_message(now_ms, at))), false),
        None => (String::new(), false),
    }
}

/// The engine's sentence with a capital letter and without a closing full stop.
fn sentence(s: &str) -> String {
    let s = s.trim().trim_end_matches('.');
    let mut c = s.chars();
    match c.next() {
        Some(first) => first.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// Why a rule last fired without running (`RuleState::last_skip`), `None` for one
/// the panel does not show (`paused` and `not_runnable` say it elsewhere).
fn skip_text(skip: &str) -> Option<Msg> {
    Some(match skip {
        "cooldown" => Msg::app_skip_cooldown(),
        "running" => Msg::app_skip_running(),
        "live" => Msg::app_skip_live(),
        "manual_hold" => Msg::app_skip_manual_hold(),
        "conditions" => Msg::app_skip_conditions(),
        "priority" => Msg::app_skip_priority(),
        "chain" => Msg::app_skip_chain(),
        _ => return None,
    })
}

/// "just now", "5 min ago", "2 h ago", "3 days ago".
pub fn ago(now_ms: u64, then_ms: u64) -> String {
    text(&ago_message(now_ms, then_ms))
}

fn ago_message(now_ms: u64, then_ms: u64) -> Msg {
    let s = now_ms.saturating_sub(then_ms) / 1000;
    match s {
        0..60 => Msg::app_ago_now(),
        60..3600 => Msg::app_ago_min(s as i64 / 60),
        3600..86_400 => Msg::app_ago_hours(s as i64 / 3600),
        _ if s < 2 * 86_400 => Msg::app_ago_day(),
        _ => Msg::app_ago_days(s as i64 / 86_400),
    }
}

/// `"When <trigger>, <first action>"` and how many more actions follow.
pub fn summary(rule: &Map<String, Value>, names: &dyn Names) -> String {
    let when = rule
        .get("trigger")
        .map(|t| trigger_phrase(t, names))
        .unwrap_or_else(Msg::app_when_manual);
    let actions: Vec<&Value> = rule
        .get("actions")
        .and_then(Value::as_array)
        .map(|a| a.iter().collect())
        .unwrap_or_default();
    text(&match actions.split_first() {
        None => when,
        Some((first, [])) => Msg::app_summary(when, action_message(first, names)),
        Some((first, rest)) => {
            Msg::app_summary_more(when, action_message(first, names), rest.len() as i64)
        }
    })
}

fn params(v: &Value) -> Map<String, Value> {
    v.get("params")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

fn text_of<'a>(p: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    p.get(key).and_then(Value::as_str)
}

fn scene_name(p: &Map<String, Value>, key: &str, names: &dyn Names) -> String {
    p.get(key)
        .and_then(Value::as_u64)
        .and_then(|id| names.scene(id))
        .unwrap_or_else(|| text(&Msg::app_missing_scene()))
}

fn source_name(p: &Map<String, Value>, key: &str, names: &dyn Names) -> String {
    p.get(key)
        .and_then(Value::as_u64)
        .and_then(|id| names.source(id))
        .unwrap_or_else(|| text(&Msg::app_missing_source()))
}

/// The trigger as a "When ..." phrase.
fn trigger_phrase(t: &Value, names: &dyn Names) -> Msg {
    let p = params(t);
    match t.get("type").and_then(Value::as_str).unwrap_or_default() {
        "org.rbs.trigger.manual" => Msg::app_when_manual(),
        "org.rbs.trigger.app-focus" => {
            let app = text_of(&p, "app").map_or_else(|| text(&Msg::app_an_app()), str::to_owned);
            if text_of(&p, "when") == Some("loses") {
                Msg::app_when_app_leaves(app)
            } else {
                Msg::app_when_app_comes(app)
            }
        }
        "org.rbs.trigger.audio-level" => {
            let source = source_name(&p, "source", names);
            if text_of(&p, "when") == Some("below") {
                Msg::app_when_quiet(source)
            } else {
                Msg::app_when_heard(source)
            }
        }
        "org.rbs.trigger.state" => {
            let scene = p.get("scene").map(|_| scene_name(&p, "scene", names));
            match (text_of(&p, "event").unwrap_or_default(), scene) {
                ("stream_started", _) => Msg::app_when_stream_starts(),
                ("stream_stopped", _) => Msg::app_when_stream_ends(),
                ("recording_started", _) => Msg::app_when_recording_starts(),
                ("recording_stopped", _) => Msg::app_when_recording_stops(),
                ("program_changed", Some(s)) => Msg::app_when_scene_on_air(s),
                ("program_changed", None) => Msg::app_when_program_changes(),
                ("transition_finished", Some(s)) => Msg::app_when_transition_to_ends(s),
                _ => Msg::app_when_transition_ends(),
            }
        }
        "org.rbs.trigger.time" => time_phrase(&p, names),
        "org.rbs.trigger.media-ended" => Msg::app_when_media_ends(source_name(&p, "source", names)),
        other => Msg::app_when_other(other),
    }
}

fn time_phrase(p: &Map<String, Value>, names: &dyn Names) -> Msg {
    if text_of(p, "mode") == Some("on_air_for") {
        let secs = p.get("duration_s").and_then(Value::as_u64).unwrap_or(0);
        let what = match p.get("scene") {
            Some(_) => scene_name(p, "scene", names),
            None => text(&Msg::app_a_scene()),
        };
        return Msg::app_when_on_air_for(what, duration(secs));
    }
    let at = text_of(p, "at").unwrap_or("00:00");
    let at = at.get(..5).unwrap_or(at);
    match p.get("days").and_then(Value::as_array) {
        Some(days) if !days.is_empty() && days.len() < 7 => {
            let days: Vec<String> = days
                .iter()
                .filter_map(Value::as_str)
                .map(sentence)
                .collect();
            Msg::app_when_at_days(at, days.join(", "))
        }
        _ => Msg::app_when_every_day(at),
    }
}

/// "45 s", "5 min", "1 h 30 min".
fn duration(secs: u64) -> Msg {
    let (h, m, s) = (
        (secs / 3600) as i64,
        (secs % 3600 / 60) as i64,
        (secs % 60) as i64,
    );
    match (h, m, s) {
        (0, 0, s) => Msg::app_len_s(s),
        (0, m, 0) => Msg::app_len_min(m),
        (0, m, s) => Msg::app_len_min_s(m, s),
        (h, 0, _) => Msg::app_len_h(h),
        (h, m, _) => Msg::app_len_h_min(h, m),
    }
}

/// One action in a few words, starting with a lower-case verb.
pub fn action_phrase(a: &Value, names: &dyn Names) -> String {
    text(&action_message(a, names))
}

fn action_message(a: &Value, names: &dyn Names) -> Msg {
    let p = params(a);
    let item = || {
        p.get("item")
            .and_then(Value::as_u64)
            .and_then(|id| names.item(id))
            .unwrap_or_else(|| text(&Msg::app_unknown_source()))
    };
    match a.get("method").and_then(Value::as_str).unwrap_or_default() {
        "scene.switch" => Msg::app_do_switch(scene_name(&p, "scene", names)),
        "record.start" => Msg::app_do_record_start(),
        "record.stop" => Msg::app_do_record_stop(),
        "stream.start" => Msg::app_do_go_live(),
        "stream.stop" => Msg::app_do_end_stream(),
        "replay.save" => Msg::app_do_save_replay(),
        "source.set_muted" => {
            let source = source_name(&p, "source", names);
            if p.get("muted").and_then(Value::as_bool) == Some(false) {
                Msg::app_do_unmute(source)
            } else {
                Msg::app_do_mute(source)
            }
        }
        "item.set_visible" => {
            if p.get("visible").and_then(Value::as_bool) == Some(false) {
                Msg::app_do_hide(item())
            } else {
                Msg::app_do_show(item())
            }
        }
        other => Msg::app_do_other(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Book;

    impl Names for Book {
        fn scene(&self, id: u64) -> Option<String> {
            (id == 1).then(|| "Meeting".to_owned())
        }
        fn source(&self, id: u64) -> Option<String> {
            (id == 7).then(|| "Mic".to_owned())
        }
        fn item(&self, id: u64) -> Option<String> {
            (id == 9).then(|| "Camera".to_owned())
        }
    }

    fn rule(trigger: Value, actions: Value) -> Map<String, Value> {
        json!({"id": 3, "name": "R", "enabled": true, "trigger": trigger, "actions": actions})
            .as_object()
            .unwrap()
            .clone()
    }

    fn state(rule: Map<String, Value>) -> RuleState {
        RuleState {
            rule,
            runnable: true,
            not_runnable: None,
            last_run_ms: None,
            last_error: None,
            last_skip: None,
        }
    }

    #[test]
    fn summaries_read_as_one_sentence() {
        let cases = [
            (
                json!({"type": "org.rbs.trigger.app-focus", "params": {"app": "zoom.exe"}}),
                json!([{"method": "scene.switch", "params": {"scene": 1}}]),
                "When zoom.exe comes to the front, switch to Meeting",
            ),
            (
                json!({"type": "org.rbs.trigger.audio-level", "params": {"source": 7, "when": "below"}}),
                json!([{"method": "item.set_visible", "params": {"item": 9, "visible": false}},
                       {"method": "record.stop"}]),
                "When Mic goes quiet, hide Camera and 1 more",
            ),
            (
                json!({"type": "org.rbs.trigger.state", "params": {"event": "program_changed", "scene": 2}}),
                json!([{"method": "source.set_muted", "params": {"source": 7, "muted": true}}]),
                "When a missing scene goes on air, mute Mic",
            ),
            (
                json!({"type": "org.rbs.trigger.time", "params": {"at": "18:00:00", "days": ["mon", "fri"]}}),
                json!([{"method": "stream.start"}]),
                "At 18:00 on Mon, Fri, go live",
            ),
            (
                json!({"type": "org.rbs.trigger.time", "params": {"mode": "on_air_for", "duration_s": 5400}}),
                json!([{"method": "scene.step"}]),
                "When a scene has been on air for 1 h 30 min, run scene.step",
            ),
            (
                json!({"type": "org.rbs.trigger.media-ended", "params": {"source": 7}}),
                json!([{"method": "scene.switch", "params": {"scene": 1}}]),
                "When Mic ends, switch to Meeting",
            ),
            (
                json!({"type": "org.rbs.trigger.manual"}),
                json!([]),
                "When run by hand",
            ),
        ];
        for (trigger, actions, want) in cases {
            assert_eq!(summary(&rule(trigger, actions), &Book), want);
        }
    }

    #[test]
    fn a_problem_wins_over_the_last_run() {
        let mut r = state(rule(json!({"type": "org.rbs.trigger.manual"}), json!([])));
        assert_eq!(status(&r, 0), (String::new(), false));
        r.last_run_ms = Some(1_000);
        assert_eq!(status(&r, 121_000), ("Ran 2 min ago".to_owned(), false));
        r.last_skip = Some("cooldown".to_owned());
        assert_eq!(
            status(&r, 121_000),
            ("Skipped: it waits out its cooldown".to_owned(), false)
        );
        r.last_error = Some("the scene was removed.".to_owned());
        assert_eq!(
            status(&r, 121_000),
            ("Failed: The scene was removed".to_owned(), true)
        );
        r.not_runnable = Some("scene 9999 does not exist".to_owned());
        assert_eq!(
            status(&r, 121_000),
            ("Scene 9999 does not exist".to_owned(), true)
        );
    }

    #[test]
    fn rows_offer_run_only_when_it_can_run() {
        let mut on = state(rule(json!({"type": "org.rbs.trigger.manual"}), json!([])));
        on.rule.insert("author".into(), json!({"token": "Deck"}));
        let mut off = on.clone();
        off.rule.insert("enabled".into(), json!(false));
        let mut s = AutomationState {
            paused: false,
            paused_by_limit: false,
            manual_hold_ms: 10_000,
            rules: vec![on, off],
        };
        let r = rows(&s, &Book, 0);
        assert!(r[0].can_run && !r[1].can_run);
        assert_eq!(r[0].author.as_deref(), Some("Deck"));
        assert_eq!(header(&s).text, "Automation on · 2 rules");
        s.paused = true;
        assert!(!rows(&s, &Book, 0)[0].can_run);
        assert_eq!(header(&s).text, "Paused");
        s.paused_by_limit = true;
        let h = header(&s);
        assert!(h.by_limit && h.paused);
    }

    #[test]
    fn ages_round_down() {
        assert_eq!(ago(59_999, 0), "just now");
        assert_eq!(ago(60_000, 0), "1 min ago");
        assert_eq!(ago(7_200_000, 0), "2 h ago");
        assert_eq!(ago(90_000_000, 0), "1 day ago");
        assert_eq!(ago(3 * 86_400_000, 0), "3 days ago");
        assert_eq!(ago(0, 5_000), "just now");
    }
}
