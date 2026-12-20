//! Showing a file in the system's file manager (Show in folder).

use std::path::Path;

/// Opens the folder of `path` in the system's file manager with the file selected where
/// the system can. When `path` does not exist, opens the nearest folder above it that
/// does (a tool's configuration folder before the tool made its file). Does nothing
/// when no such folder exists.
pub fn show_in_folder(path: &Path) {
    let spawned = if path.is_file() {
        select(path)
    } else {
        match path.ancestors().find(|p| p.is_dir()) {
            Some(dir) => open(dir),
            None => return,
        }
    };
    if let Ok(mut child) = spawned {
        // Reaped off the UI thread; it ends at once.
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

fn select(path: &Path) -> std::io::Result<std::process::Child> {
    #[cfg(target_os = "macos")]
    return std::process::Command::new("open")
        .arg("-R")
        .arg(path)
        .spawn();
    // Explorer reads its own command line: the quotes go around the path alone. Quoting
    // the whole `/select,...` argument, as `arg` does for a path with a space, makes it
    // open the Documents folder instead.
    #[cfg(windows)]
    return {
        use std::os::windows::process::CommandExt;
        std::process::Command::new("explorer")
            .raw_arg(select_argument(path))
            .spawn()
    };
    #[cfg(not(any(target_os = "macos", windows)))]
    return open(path.parent().unwrap_or(path));
}

/// Explorer's `/select` argument for `path`: the path alone in quotes. Called on
/// Windows only; built everywhere so its test runs on every platform.
#[allow(dead_code)]
fn select_argument(path: &Path) -> String {
    format!("/select,\"{}\"", path.display())
}

fn open(dir: &Path) -> std::io::Result<std::process::Child> {
    #[cfg(target_os = "macos")]
    let program = "open";
    #[cfg(windows)]
    let program = "explorer";
    #[cfg(not(any(target_os = "macos", windows)))]
    let program = "xdg-open";
    std::process::Command::new(program).arg(dir).spawn()
}

/// The page that lists what changed in `version`: its GitHub release, whose notes
/// the release workflow copies from `CHANGELOG.md` (tag `v<version>`).
pub fn whats_new_url(repository: &str, version: &str) -> String {
    format!(
        "{}/releases/tag/v{version}",
        repository.trim_end_matches('/')
    )
}

/// The site's command reference (`site/commands.html`, published by GitHub Pages
/// from `repository`), opened at `method` when it looks like a method name
/// (`namespace.verb`), otherwise at the top of the list.
pub fn command_reference_url(repository: &str, method: &str) -> String {
    let repo = repository.trim_end_matches('/');
    let mut parts = repo.rsplit('/');
    let base = match (parts.next(), parts.next()) {
        (Some(name), Some(owner)) if repo.contains("github.com/") => {
            format!(
                "https://{}.github.io/{name}/commands.html",
                owner.to_ascii_lowercase()
            )
        }
        _ => format!("{repo}/blob/main/site/commands.html"),
    };
    let method = method.trim();
    let named = method.contains('.')
        && method
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'.');
    if named {
        format!("{base}#{method}")
    } else {
        base
    }
}

/// Opens `url` in the default browser; false when the opener did not start.
pub fn open_url(url: &str) -> bool {
    #[cfg(target_os = "macos")]
    let spawned = std::process::Command::new("open").arg(url).spawn();
    // `explorer <url>` hands it to the default browser without a console window.
    #[cfg(windows)]
    let spawned = std::process::Command::new("explorer").arg(url).spawn();
    #[cfg(not(any(target_os = "macos", windows)))]
    let spawned = std::process::Command::new("xdg-open").arg(url).spawn();
    match spawned {
        Ok(mut child) => {
            // Reaped off the UI thread; it ends at once.
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            true
        }
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::{command_reference_url, select_argument, whats_new_url};

    #[test]
    fn the_command_reference_opens_at_a_method_name_only() {
        let repo = "https://github.com/salihcantekin/rbs";
        let page = "https://salihcantekin.github.io/rbs/commands.html";
        assert_eq!(
            command_reference_url(repo, " record.start "),
            format!("{page}#record.start")
        );
        assert_eq!(command_reference_url(repo, ""), page);
        assert_eq!(command_reference_url(repo, "record"), page);
        assert_eq!(command_reference_url(repo, "a.b#x?y=1"), page);
        assert_eq!(
            command_reference_url(&format!("{repo}/"), "scene.switch"),
            format!("{page}#scene.switch")
        );
    }

    #[test]
    fn explorer_gets_the_path_alone_in_quotes() {
        let path = std::path::Path::new(r"C:\Users\A\Videos\RBS 2026-12-17 14-29-39\take 1.mp4");
        assert_eq!(
            select_argument(path),
            r#"/select,"C:\Users\A\Videos\RBS 2026-12-17 14-29-39\take 1.mp4""#
        );
    }

    #[test]
    fn whats_new_opens_the_release_of_the_running_version() {
        assert_eq!(
            whats_new_url("https://github.com/salihcantekin/rbs", "0.1.0-beta.2"),
            "https://github.com/salihcantekin/rbs/releases/tag/v0.1.0-beta.2"
        );
        assert_eq!(
            whats_new_url("https://github.com/salihcantekin/rbs/", "1.0.0"),
            "https://github.com/salihcantekin/rbs/releases/tag/v1.0.0"
        );
    }
}
