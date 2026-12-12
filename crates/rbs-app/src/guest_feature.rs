//! Whether the guest feature is on (ADR-0209). It is off by default while it is
//! unfinished: its pages, menu items and control API methods are hidden or refused.
//!
//! It is turned on, for local work, by the environment variable `RBS_GUESTS=1`, or by
//! `guests = true` in `experimental.toml` in the settings folder. The answer is read
//! once per run, so nothing of the feature polls or checks it per frame.
//!
//! Download builds are made without the `guests` cargo feature (ADR-0245): then the
//! answer is always off and neither the variable nor the file is read.

use std::path::Path;
use std::sync::OnceLock;

static ON: OnceLock<bool> = OnceLock::new();

/// Resolves whether the guest feature is on using `config` (ADR-0230 decision 3). Call
/// once at start-up with the resolved settings folder before [`enabled`] is read.
pub fn init(config: &Path) -> bool {
    *ON.get_or_init(|| from(std::env::var("RBS_GUESTS").ok().as_deref(), config))
}

/// Whether the guest feature is on in this run.
pub fn enabled() -> bool {
    *ON.get_or_init(|| {
        from(
            std::env::var("RBS_GUESTS").ok().as_deref(),
            &rbs_remote_settings::config_dir(),
        )
    })
}

/// The pure part of [`enabled`] for this build: `env` is the variable's value, `config`
/// the settings folder. Always off in a build without the `guests` feature (ADR-0245).
pub fn from(env: Option<&str>, config: &Path) -> bool {
    resolve(cfg!(feature = "guests"), env, config)
}

/// [`from`] with the build's feature as an argument, so both answers are testable in
/// one build. `compiled_in` false answers off without reading `env` or `config`. Else
/// the variable wins when it is set to something it understands.
pub fn resolve(compiled_in: bool, env: Option<&str>, config: &Path) -> bool {
    if !compiled_in {
        return false;
    }
    match env.map(str::trim) {
        Some("1" | "true" | "on") => return true,
        Some("0" | "false" | "off") => return false,
        _ => {}
    }
    std::fs::read_to_string(config.join("experimental.toml"))
        .ok()
        .and_then(|text| text.parse::<toml::Table>().ok())
        .and_then(|t| t.get("guests").and_then(toml::Value::as_bool))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_by_default_on_by_variable_or_file() {
        let d = std::env::temp_dir().join(format!("rbs-guest-feature-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        assert!(!resolve(true, None, &d));
        assert!(!resolve(true, Some("nonsense"), &d));
        assert!(resolve(true, Some("1"), &d));
        std::fs::write(d.join("experimental.toml"), "guests = true\n").unwrap();
        assert!(resolve(true, None, &d));
        assert!(!resolve(true, Some("0"), &d), "the variable wins");
        assert!(
            !resolve(false, Some("1"), &d),
            "a download build ignores the variable (ADR-0245)"
        );
        assert!(!resolve(false, None, &d), "and the file");
        std::fs::write(d.join("experimental.toml"), "guests = [").unwrap();
        assert!(!resolve(true, None, &d), "a broken file means off");
        let _ = std::fs::remove_dir_all(&d);
    }
}
