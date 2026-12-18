//! The Automation panel's model (ADR-0200 phase 2, approved proposal 2026-12-03): the
//! title row's state line, and one row per rule with its one-line summary ("When Zoom
//! comes to the front, switch to Meeting") and what happened to it, in plain words.
//! Pure: the window feeds it `automation.changed`'s value and name lookups, and draws
//! what comes back.

use rbs_api::request::{AutomationState, RuleState};
use serde_json::{Map, Value};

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
    let text = if state.paused_by_limit {
        "Paused: too many actions in a short time".to_owned()
    } else if state.paused {
        "Paused".to_owned()
    } else {
        match state.rules.len() {
            0 => "Automation on".to_owned(),
            1 => "Automation on · 1 rule".to_owned(),
            n => format!("Automation on · {n} rules"),
        }
    };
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
        return (format!("Failed: {}", sentence(why)), true);
    }
    if let Some(skip) = r.last_skip.as_deref().and_then(skip_text) {
        return (format!("Skipped: {skip}"), false);
    }
    match r.last_run_ms {
        Some(at) => (format!("Ran {}", ago(now_ms, at)), false),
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
fn skip_text(skip: &str) -> Option<&'static str> {
    Some(match skip {
        "cooldown" => "it waits out its cooldown",
        "running" => "its last run had not finished",
        "live" => "it does not run while live",
        "manual_hold" => "a scene was just changed by hand",
        "conditions" => "its conditions were not met",
        "priority" => "a rule with a higher priority ran",
        "chain" => "too many rules set each other off",
        _ => return None,
    })
}

/// "just now", "5 min ago", "2 h ago", "3 days ago".
pub fn ago(now_ms: u64, then_ms: u64) -> String {
    let s = now_ms.saturating_sub(then_ms) / 1000;
    match s {
        0..60 => "just now".to_owned(),
        60..3600 => format!("{} min ago", s / 60),
        3600..86_400 => format!("{} h ago", s / 3600),
        _ if s < 2 * 86_400 => "1 day ago".to_owned(),
        _ => format!("{} days ago", s / 86_400),
    }
}

/// `"When <trigger>, <first action>"` and how many more actions follow.
pub fn summary(rule: &Map<String, Value>, names: &dyn Names) -> String {
    let when = rule
        .get("trigger")
        .map(|t| trigger_phrase(t, names))
        .unwrap_or_else(|| "When run by hand".to_owned());
    let actions: Vec<&Value> = rule
        .get("actions")
        .and_then(Value::as_array)
        .map(|a| a.iter().collect())
        .unwrap_or_default();
    match actions.split_first() {
        None => when,
        Some((first, [])) => format!("{when}, {}", action_phrase(first, names)),
        Some((first, rest)) => format!(
            "{when}, {} and {} more",
            action_phrase(first, names),
            rest.len()
        ),
    }
}

fn params(v: &Value) -> Map<String, Value> {
    v.get("params")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

fn text<'a>(p: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    p.get(key).and_then(Value::as_str)
}

fn scene_name(p: &Map<String, Value>, key: &str, names: &dyn Names) -> String {
    p.get(key)
        .and_then(Value::as_u64)
        .and_then(|id| names.scene(id))
        .unwrap_or_else(|| "a missing scene".to_owned())
}

fn source_name(p: &Map<String, Value>, key: &str, names: &dyn Names) -> String {
    p.get(key)
        .and_then(Value::as_u64)
        .and_then(|id| names.source(id))
        .unwrap_or_else(|| "a missing source".to_owned())
}

/// The trigger as a "When ..." phrase.
fn trigger_phrase(t: &Value, names: &dyn Names) -> String {
    let p = params(t);
    match t.get("type").and_then(Value::as_str).unwrap_or_default() {
        "org.rbs.trigger.manual" => "When run by hand".to_owned(),
        "org.rbs.trigger.app-focus" => {
            let app = text(&p, "app").unwrap_or("an app");
            if text(&p, "when") == Some("loses") {
                format!("When {app} leaves the front")
            } else {
                format!("When {app} comes to the front")
            }
        }
        "org.rbs.trigger.audio-level" => {
            let source = source_name(&p, "source", names);
            if text(&p, "when") == Some("below") {
                format!("When {source} goes quiet")
            } else {
                format!("When {source} is heard")
            }
        }
        "org.rbs.trigger.state" => {
            let scene = p.get("scene").map(|_| scene_name(&p, "scene", names));
            match (text(&p, "event").unwrap_or_default(), scene) {
                ("stream_started", _) => "When the stream starts".to_owned(),
                ("stream_stopped", _) => "When the stream ends".to_owned(),
                ("recording_started", _) => "When recording starts".to_owned(),
                ("recording_stopped", _) => "When recording stops".to_owned(),
                ("program_changed", Some(s)) => format!("When {s} goes on air"),
                ("program_changed", None) => "When the scene on air changes".to_owned(),
                ("transition_finished", Some(s)) => format!("When a transition to {s} ends"),
                _ => "When a transition ends".to_owned(),
            }
        }
        "org.rbs.trigger.time" => time_phrase(&p, names),
        "org.rbs.trigger.media-ended" => {
            format!("When {} ends", source_name(&p, "source", names))
        }
        other => format!("When {other} fires"),
    }
}

fn time_phrase(p: &Map<String, Value>, names: &dyn Names) -> String {
    if text(p, "mode") == Some("on_air_for") {
        let secs = p.get("duration_s").and_then(Value::as_u64).unwrap_or(0);
        let what = match p.get("scene") {
            Some(_) => scene_name(p, "scene", names),
            None => "a scene".to_owned(),
        };
        return format!("When {what} has been on air for {}", duration(secs));
    }
    let at = text(p, "at").unwrap_or("00:00");
    let at = at.get(..5).unwrap_or(at);
    match p.get("days").and_then(Value::as_array) {
        Some(days) if !days.is_empty() && days.len() < 7 => {
            let days: Vec<String> = days
                .iter()
                .filter_map(Value::as_str)
                .map(sentence)
                .collect();
            format!("At {at} on {}", days.join(", "))
        }
        _ => format!("Every day at {at}"),
    }
}

/// "45 s", "5 min", "1 h 30 min".
fn duration(secs: u64) -> String {
    match (secs / 3600, secs % 3600 / 60, secs % 60) {
        (0, 0, s) => format!("{s} s"),
        (0, m, 0) => format!("{m} min"),
        (0, m, s) => format!("{m} min {s} s"),
        (h, 0, _) => format!("{h} h"),
        (h, m, _) => format!("{h} h {m} min"),
    }
}

/// One action in a few words, starting with a lower-case verb.
pub fn action_phrase(a: &Value, names: &dyn Names) -> String {
    let p = params(a);
    let item = || {
        p.get("item")
            .and_then(Value::as_u64)
            .and_then(|id| names.item(id))
            .unwrap_or_else(|| "a source".to_owned())
    };
    match a.get("method").and_then(Value::as_str).unwrap_or_default() {
        "scene.switch" => format!("switch to {}", scene_name(&p, "scene", names)),
        "record.start" => "start recording".to_owned(),
        "record.stop" => "stop recording".to_owned(),
        "stream.start" => "go live".to_owned(),
        "stream.stop" => "end the stream".to_owned(),
        "replay.save" => "save a replay".to_owned(),
        "source.set_muted" => {
            let source = source_name(&p, "source", names);
            if p.get("muted").and_then(Value::as_bool) == Some(false) {
                format!("unmute {source}")
            } else {
                format!("mute {source}")
            }
        }
        "item.set_visible" => {
            if p.get("visible").and_then(Value::as_bool) == Some(false) {
                format!("hide {}", item())
            } else {
                format!("show {}", item())
            }
        }
        other => format!("run {other}"),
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
