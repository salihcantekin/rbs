//! `panic = "abort"` would turn every panic boundary into a process end (ADR-0055,
//! ADR-0099 decision 6). Checked by `cargo xtask check-layers`, so `verify --quick`
//! holds it while GitHub CI is off.

use std::fs;
use std::path::Path;

/// Errors for every manifest that sets `panic = "abort"` and every `.cargo` config that
/// passes `panic=abort`.
pub fn run(root: &Path) -> Vec<String> {
    let mut errors = Vec::new();
    let mut manifests = vec![root.join("Cargo.toml"), root.join("xtask/Cargo.toml")];
    if let Ok(entries) = fs::read_dir(root.join("crates")) {
        manifests.extend(entries.flatten().map(|e| e.path().join("Cargo.toml")));
    }
    for m in manifests {
        if let Ok(text) = fs::read_to_string(&m)
            && sets_abort(&text)
        {
            errors.push(format!(
                "{} sets panic = \"abort\", which breaks the panic boundaries of ADR-0055",
                m.display()
            ));
        }
    }
    for name in ["config.toml", "config"] {
        let path = root.join(".cargo").join(name);
        if let Ok(text) = fs::read_to_string(&path)
            && text
                .lines()
                .any(|l| !l.trim_start().starts_with('#') && l.contains("panic=abort"))
        {
            errors.push(format!(
                "{} passes panic=abort, which breaks the panic boundaries of ADR-0055",
                path.display()
            ));
        }
    }
    errors
}

/// Whether a manifest line, not a comment, sets `panic = "abort"`.
fn sets_abort(manifest: &str) -> bool {
    manifest.lines().any(|line| {
        let line = line.split('#').next().unwrap_or_default();
        let Some((key, value)) = line.split_once('=') else {
            return false;
        };
        key.trim() == "panic" && value.trim().trim_matches('"') == "abort"
    })
}

#[cfg(test)]
mod tests {
    use super::sets_abort;

    #[test]
    fn only_an_uncommented_abort_counts() {
        assert!(sets_abort("[profile.release]\npanic = \"abort\"\n"));
        assert!(sets_abort("panic=\"abort\""));
        assert!(!sets_abort("panic = \"unwind\""));
        assert!(!sets_abort("# panic = \"abort\""));
        assert!(!sets_abort("panic_strategy = \"abort\""));
    }

    #[test]
    fn the_workspace_sets_no_abort() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        assert_eq!(super::run(&root), Vec::<String>::new());
    }
}
