//! Build-order edges between the generated UI crates (ADR-0240, ADR-0258).
//!
//! ADR-0138 lets a UI crate name another only from the facade or towards the base.
//! ADR-0240 adds one exception: `rbs-app-ui-main` depends on `rbs-app-ui-settings` on
//! Linux, so the two largest crates never compile through their peaks at once in a 15 GB
//! cloud container. ADR-0258 adds the same edge, and two more (dialogs after main, probes
//! after dialogs), under the `rbs_ui_order` cfg that only the macOS CI job sets: its
//! 7.5 GB runner otherwise compiles three UI crates at once and swaps. The edges order
//! the build and nothing else, so each stays in its own target table and a crate's code
//! never names the crate it waits for. The split that ADR-0241 decision 5 leaves to a
//! Slint upgrade removes the edges and deletes this module.

use std::fs;
use std::path::Path;

use toml::Value;

/// The table of the main to settings edge: Linux, or a build with `--cfg rbs_ui_order`.
const LINUX_OR_ORDER: &str = "cfg(any(target_os = \"linux\", rbs_ui_order))";
/// The table of the edges only an ordered build (`--cfg rbs_ui_order`) has.
const ORDER: &str = "cfg(rbs_ui_order)";

/// The allowed edges: (from, to, the only dependency table it may sit in).
const EDGES: [(&str, &str, &str); 3] = [
    ("rbs-app-ui-main", "rbs-app-ui-settings", LINUX_OR_ORDER),
    ("rbs-app-ui-dialogs", "rbs-app-ui-main", ORDER),
    ("rbs-app-ui-probes", "rbs-app-ui-dialogs", ORDER),
];

/// Whether `from -> to` is a build-order edge `check-layers` allows.
pub(crate) fn allowed(from: &str, to: &str) -> bool {
    EDGES.iter().any(|&(f, t, _)| (f, t) == (from, to))
}

/// Checks each edge's manifest and its crate's sources in the workspace at `root`.
pub(crate) fn run(root: &Path) -> Vec<String> {
    let mut errors = Vec::new();
    for edge in EDGES {
        let dir = root.join("crates").join(edge.0);
        match fs::read_to_string(dir.join("Cargo.toml")) {
            Ok(text) => errors.extend(manifest_errors(edge, &text)),
            Err(e) => errors.push(format!("read {}/Cargo.toml: {e}", edge.0)),
        }
        let mut sources = Vec::new();
        collect_rs(&dir.join("src"), &mut sources);
        for (path, text) in sources {
            errors.extend(source_error(edge, &path, &text));
        }
    }
    errors
}

/// An edge may appear only in its own target table, as a normal dependency.
fn manifest_errors((from, to, only): (&str, &str, &str), text: &str) -> Vec<String> {
    let value: Value = match toml::from_str(text) {
        Ok(value) => value,
        Err(e) => return vec![format!("parse {from}/Cargo.toml: {e}")],
    };
    // A renamed dependency (`settings = { package = "rbs-app-ui-settings", ... }`) counts too.
    let names = |table: Option<&Value>| {
        table.and_then(Value::as_table).is_some_and(|deps| {
            deps.iter().any(|(key, dep)| {
                key == to || dep.get("package").and_then(Value::as_str) == Some(to)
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
            if cfg != only {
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
                "{from} names {to} in [{table}]; the build-order edge belongs only in [target.'{only}'.dependencies] (ADR-0240, ADR-0258)"
            ));
        }
    }
    errors
}

/// A crate's code must not use the crate it waits for: the edge orders the build only.
fn source_error((from, to, _): (&str, &str, &str), path: &Path, text: &str) -> Option<String> {
    let ident = to.replace('-', "_");
    text.contains(&ident).then(|| {
        format!(
            "{} names {ident}; the edge from {from} is for build order only (ADR-0240, ADR-0258)",
            path.display()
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
    const MAIN: (&str, &str, &str) = EDGES[0];
    const DIALOGS: (&str, &str, &str) = EDGES[1];

    #[test]
    fn only_the_listed_edges_are_allowed() {
        assert!(allowed("rbs-app-ui-main", "rbs-app-ui-settings"));
        assert!(allowed("rbs-app-ui-dialogs", "rbs-app-ui-main"));
        assert!(allowed("rbs-app-ui-probes", "rbs-app-ui-dialogs"));
        assert!(!allowed("rbs-app-ui-settings", "rbs-app-ui-main"));
        assert!(!allowed("rbs-app-ui-dialogs", "rbs-app-ui-settings"));
        assert!(!allowed("rbs-app-ui-main", "rbs-app-ui-dialogs"));
    }

    #[test]
    fn the_edge_in_its_own_table_passes() {
        let text = format!(
            "{HEAD}[target.'cfg(any(target_os = \"linux\", rbs_ui_order))'.dependencies]\nrbs-app-ui-settings = {{ path = \"x\" }}\n"
        );
        assert_eq!(manifest_errors(MAIN, &text), Vec::<String>::new());
        let text = format!(
            "{HEAD}[target.'cfg(rbs_ui_order)'.dependencies]\nrbs-app-ui-main = {{ path = \"x\" }}\n"
        );
        assert_eq!(manifest_errors(DIALOGS, &text), Vec::<String>::new());
    }

    #[test]
    fn the_edge_on_every_platform_fails() {
        let text = format!("{HEAD}[dependencies]\nrbs-app-ui-settings = {{ path = \"x\" }}\n");
        assert_eq!(manifest_errors(MAIN, &text).len(), 1);
    }

    #[test]
    fn the_edge_in_another_table_fails() {
        let text = format!(
            "{HEAD}[target.'cfg(windows)'.dependencies]\nrbs-app-ui-settings = {{ path = \"x\" }}\n"
        );
        assert_eq!(manifest_errors(MAIN, &text).len(), 1);
        // An ordered-build edge in the Linux table would order every Linux build.
        let text = format!(
            "{HEAD}[target.'cfg(any(target_os = \"linux\", rbs_ui_order))'.dependencies]\nrbs-app-ui-main = {{ path = \"x\" }}\n"
        );
        assert_eq!(manifest_errors(DIALOGS, &text).len(), 1);
    }

    #[test]
    fn a_renamed_edge_outside_its_table_fails() {
        let text = format!(
            "{HEAD}[dependencies]\nsettings = {{ package = \"rbs-app-ui-settings\", path = \"x\" }}\n"
        );
        assert_eq!(manifest_errors(MAIN, &text).len(), 1);
    }

    #[test]
    fn code_that_names_the_crate_it_waits_for_fails() {
        let path = Path::new("src/lib.rs");
        assert!(source_error(MAIN, path, "use rbs_app_ui_settings::SettingsWindow;").is_some());
        assert!(source_error(DIALOGS, path, "use rbs_app_ui_main::MainWindow;").is_some());
        assert!(source_error(MAIN, path, "slint::include_modules!();").is_none());
    }

    #[test]
    fn the_workspace_follows_the_rule() {
        assert_eq!(run(&crate::workspace_root()), Vec::<String>::new());
    }
}
