//! Automation rules of one scene collection (`automation/<collection id>.toml`, `kind =
//! "automation"`, format 1; ADR-0200 decision 10). Outside the collection, so the
//! scene format does not change and sharing a collection never carries them.
//!
//! The rules are kept as TOML tables: their shape belongs to `rbs-automation`, which
//! this crate does not see. A rule this build cannot read is kept as it is and saved
//! back unchanged. Spec: `docs/specs/user-data.md`, "Automation rules".

use serde::{Deserialize, Serialize};

use crate::document::{self, BodyError, Document};

/// Largest automation file, in bytes.
pub const MAX_AUTOMATION_FILE: u64 = 1024 * 1024;

/// Most rules one collection may hold.
pub const MAX_RULES: usize = 256;

/// Longest manual hold: ten minutes.
pub const MAX_MANUAL_HOLD_MS: u32 = 600_000;

/// The automation document of one scene collection.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AutomationRules {
    /// After a scene change by hand, scene-switching rules wait this long (0: off).
    #[serde(default = "default_hold")]
    pub manual_hold_ms: u32,
    /// Automation paused by the user (`automation.pause`); kept across restarts.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub paused: bool,
    /// The rules in list order; each has an integer `id`, unique in the document.
    #[serde(default, rename = "rule", skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<toml::Table>,
}

fn default_hold() -> u32 {
    10_000
}

impl Default for AutomationRules {
    fn default() -> Self {
        Self {
            manual_hold_ms: default_hold(),
            paused: false,
            rules: Vec::new(),
        }
    }
}

impl Document for AutomationRules {
    const KIND: &'static str = "automation";
    const FORMAT: u32 = 1;
    const MAX_SIZE: u64 = MAX_AUTOMATION_FILE;

    fn from_body(body: toml::Table) -> Result<Self, BodyError> {
        let doc: AutomationRules = document::from_body(body)?;
        doc.check()?;
        Ok(doc)
    }

    fn to_body(&self) -> Result<toml::Table, BodyError> {
        self.check()?;
        document::body_of(self)
    }
}

impl AutomationRules {
    /// The id of a rule table, when it has a valid one.
    pub fn rule_id(rule: &toml::Table) -> Option<u32> {
        rule.get("id")
            .and_then(toml::Value::as_integer)
            .and_then(|i| u32::try_from(i).ok())
    }

    /// An id no rule uses: one above the highest.
    pub fn next_id(&self) -> u32 {
        self.rules
            .iter()
            .filter_map(Self::rule_id)
            .max()
            .map_or(1, |m| m.saturating_add(1))
    }

    fn check(&self) -> Result<(), BodyError> {
        if self.manual_hold_ms > MAX_MANUAL_HOLD_MS {
            return Err(BodyError::Value(format!(
                "manual_hold_ms above {MAX_MANUAL_HOLD_MS}"
            )));
        }
        if self.rules.len() > MAX_RULES {
            return Err(BodyError::Value(format!("more than {MAX_RULES} rules")));
        }
        let mut seen = Vec::with_capacity(self.rules.len());
        for rule in &self.rules {
            let Some(id) = Self::rule_id(rule) else {
                return Err(BodyError::Value("a rule has no valid id".to_owned()));
            };
            if seen.contains(&id) {
                return Err(BodyError::Value(format!("rule id {id} is used twice")));
            }
            seen.push(id);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EntryId, UserData};

    fn dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("rbs-automation-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn rule(id: i64, extra: &str) -> toml::Table {
        format!("id = {id}\nname = \"r\"\n{extra}").parse().unwrap()
    }

    #[test]
    fn a_collection_without_a_file_has_no_rules_and_writes_round_trip() {
        let d = dir("round-trip");
        let data = UserData::new(&d);
        let id = EntryId::parse("show").unwrap();
        let (doc, err) = data.automation(&id);
        assert_eq!(doc, AutomationRules::default());
        assert!(err.is_none());
        let lock = data.try_lock().unwrap().unwrap();
        let set = AutomationRules {
            manual_hold_ms: 0,
            paused: true,
            // A future key of a rule is kept as it is.
            rules: vec![rule(3, "future = { a = 1 }"), rule(1, "")],
        };
        data.set_automation(&lock, &id, &set).unwrap();
        assert_eq!(data.automation(&id).0, set);
        assert_eq!(set.next_id(), 4);
        let text = std::fs::read_to_string(data.automation_path(&id)).unwrap();
        assert!(text.contains("kind = \"automation\""), "{text}");
        assert!(text.contains("[[rule]]"), "{text}");
        data.delete_automation(&lock, &id).unwrap();
        assert_eq!(data.automation(&id).0, AutomationRules::default());
        data.delete_automation(&lock, &id).unwrap();
        std::fs::remove_dir_all(d).ok();
    }

    #[test]
    fn ids_must_be_present_and_unique() {
        let mut doc = AutomationRules {
            rules: vec![rule(1, ""), rule(1, "")],
            ..AutomationRules::default()
        };
        assert!(doc.to_body().is_err());
        doc.rules = vec!["name = \"x\"".parse().unwrap()];
        assert!(doc.to_body().is_err());
        doc.rules = vec![rule(-1, "")];
        assert!(doc.to_body().is_err());
        doc.rules = vec![];
        doc.manual_hold_ms = MAX_MANUAL_HOLD_MS + 1;
        assert!(doc.to_body().is_err());
        assert_eq!(AutomationRules::default().next_id(), 1);
    }
}
