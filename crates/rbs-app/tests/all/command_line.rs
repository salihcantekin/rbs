//! `rbs --help` and `rbs --version` answer and end before RBS starts (platform-shell
//! spec, "Command line"; SC-PC 2026-12-18: `--help` opened RBS with the real
//! settings). Runs the real executable with a settings folder that must stay unmade.

#![allow(clippy::expect_used)] // Tests fail by panicking.

use std::process::Command;

fn run(arg: &str) -> (std::process::Output, std::path::PathBuf) {
    let config = std::env::temp_dir().join(format!(
        "rbs-cli-test-{}-{}",
        std::process::id(),
        arg.trim_start_matches('-')
    ));
    let _ = std::fs::remove_dir_all(&config);
    let output = Command::new(env!("CARGO_BIN_EXE_rbs"))
        .arg(arg)
        .env("RBS_CONFIG_DIR", &config)
        .output()
        .expect("the rbs executable runs");
    (output, config)
}

#[test]
fn version_prints_and_ends_without_making_settings() {
    let (out, config) = run("--version");
    assert!(out.status.success(), "{out:?}");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.starts_with("RBS "), "{text}");
    assert!(!config.exists(), "the settings folder was made");
}

#[test]
fn help_prints_and_ends_without_making_settings() {
    let (out, config) = run("--help");
    assert!(out.status.success(), "{out:?}");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("Usage: rbs"), "{text}");
    assert!(!config.exists(), "the settings folder was made");
}
