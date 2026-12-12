//! Build-order edges between the generated UI crates (ADR-0240).
//!
//! ADR-0138 lets a UI crate name another only from the facade or towards the base.
//! ADR-0240 adds one exception: `rbs-app-ui-main` depends on `rbs-app-ui-settings` on
//! Linux only, so the two largest crates never compile through their peaks at once in a
//! 15 GB cloud container. The edge orders the build and nothing else, so it must stay in
//! the Linux target table and the main crate's code must never name the settings crate.
//! The split of ADR-0138 decision 8 removes the edge and deletes this module.

use std::fs;
use std::path::Path;

use toml::Value;

/// The one allowed edge: (from, to).
const EDGE: (&str, &str) = ("rbs-app-ui-main", "rbs-app-ui-settings");

/// The only dependency table the edge may sit in.
const LINUX: &str = "cfg(target_os = \"linux\")";

/// Whether `from -> to` is the build-order edge `check-layers` allows (ADR-0240).
pub(crate) fn allowed(from: &str, to: &str) -> bool {
    (from, to) == EDGE
}

/// Checks the edge's manifest and the main crate's sources in the workspace at `root`.
pub(crate) fn run(root: &Path) -> Vec<String> {
    let dir = root.join("crates").join(EDGE.0);
    let manifest = match fs::read_to_string(dir.join("Cargo.toml")) {
        Ok(text) => text,
        Err(e) => return vec![format!("read {}/Cargo.toml: {e}", EDGE.0)],
    };
    let mut errors = manifest_errors(&manifest);
    let mut sources = Vec::new();
    collect_rs(&dir.join("src"), &mut sources);
    for (path, text) in sources {
        errors.extend(source_error(&path, &text));
    }
    errors
}

/// The edge may appear only in the Linux target table, as a normal dependency.
fn manifest_errors(text: &str) -> Vec<String> {
    let value: Value = match toml::from_str(text) {
        Ok(value) => value,
        Err(e) => return vec![format!("parse {}/Cargo.toml: {e}", EDGE.0)],
    };
    // A renamed dependency (`settings = { package = "rbs-app-ui-settings", ... }`) counts too.
    let names = |table: Option<&Value>| {
        table.and_then(Value::as_table).is_some_and(|deps| {
            deps.iter().any(|(key, dep)| {
                key == EDGE.1 || dep.get("package").and_then(Value::as_str) == Some(EDGE.1)
            })
        })
    };
    let mut errors = Vec::new();
    let mut tables = vec![
        ("dependencies".to_owned(), value.get("dependencies")),
        ("dev-dependencies".to_owned(), value.get("dev-dependencies")),
        (
            "build-dependencies".to_owned(),
            value.get("build-dependencies"),
        ),
    ];
    if let Some(targets) = value.get("target").and_then(Value::as_table) {
        for (cfg, target) in targets {
            if cfg != LINUX {
                tables.push((
                    format!("target.'{cfg}'.dependencies"),
                    target.get("dependencies"),
                ));
            }
            tables.push((
                format!("target.'{cfg}'.dev-dependencies"),
                target.get("dev-dependencies"),
            ));
            tables.push((
                format!("target.'{cfg}'.build-dependencies"),
                target.get("build-dependencies"),
            ));
        }
    }
    for (table, deps) in tables {
        if names(deps) {
            errors.push(format!(
                "{} names {} in [{table}]; the build-order edge belongs only in [target.'{LINUX}'.dependencies] (ADR-0240)",
                EDGE.0, EDGE.1
            ));
        }
    }
    errors
}

/// The main crate's code must not use the settings crate: the edge orders the build only.
fn source_error(path: &Path, text: &str) -> Option<String> {
    text.contains("rbs_app_ui_settings").then(|| {
        format!(
            "{} names rbs_app_ui_settings; the edge from {} is for build order only (ADR-0240)",
            path.display(),
            EDGE.0
        )
    })
}

fn collect_rs(dir: &Path, out: &mut Vec<(std::path::PathBuf, String)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_rs(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs")
            && let Ok(text) = fs::read_to_string(&path)
        {
            out.push((path, text));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "[package]\nname = \"rbs-app-ui-main\"\n";

    #[test]
    fn only_the_main_to_settings_edge_is_allowed() {
        assert!(allowed("rbs-app-ui-main", "rbs-app-ui-settings"));
        assert!(!allowed("rbs-app-ui-settings", "rbs-app-ui-main"));
        assert!(!allowed("rbs-app-ui-dialogs", "rbs-app-ui-settings"));
    }

    #[test]
    fn the_edge_in_the_linux_table_passes() {
        let text = format!(
            "{HEAD}[target.'cfg(target_os = \"linux\")'.dependencies]\nrbs-app-ui-settings = {{ path = \"x\" }}\n"
        );
        assert_eq!(manifest_errors(&text), Vec::<String>::new());
    }

    #[test]
    fn the_edge_on_every_platform_fails() {
        let text = format!("{HEAD}[dependencies]\nrbs-app-ui-settings = {{ path = \"x\" }}\n");
        assert_eq!(manifest_errors(&text).len(), 1);
    }

    #[test]
    fn the_edge_for_another_platform_fails() {
        let text = format!(
            "{HEAD}[target.'cfg(windows)'.dependencies]\nrbs-app-ui-settings = {{ path = \"x\" }}\n"
        );
        assert_eq!(manifest_errors(&text).len(), 1);
    }

    #[test]
    fn a_renamed_edge_outside_the_linux_table_fails() {
        let text = format!(
            "{HEAD}[dependencies]\nsettings = {{ package = \"rbs-app-ui-settings\", path = \"x\" }}\n"
        );
        assert_eq!(manifest_errors(&text).len(), 1);
    }

    #[test]
    fn code_that_names_the_settings_crate_fails() {
        let path = Path::new("src/lib.rs");
        assert!(source_error(path, "use rbs_app_ui_settings::SettingsWindow;").is_some());
        assert!(source_error(path, "slint::include_modules!();").is_none());
    }

    #[test]
    fn the_workspace_follows_the_rule() {
        assert_eq!(run(&crate::workspace_root()), Vec::<String>::new());
    }
}
