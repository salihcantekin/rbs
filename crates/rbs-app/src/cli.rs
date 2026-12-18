//! The app's command line (platform-shell spec, "Command line"): `--help` and
//! `--version` answer on standard output and end the process before anything else
//! starts (no settings folder, lock, log or window); every other argument starts RBS
//! as before.

/// What the command line asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Launch {
    /// Start RBS.
    Run,
    /// Print [`HELP`] and end.
    Help,
    /// Print the version line and end.
    Version,
}

/// The answer to `--help`.
pub const HELP: &str = "\
RBS, a live production studio.

Usage: rbs [options]

Options:
  -h, --help            Print this help and exit.
  -V, --version         Print the version and exit.
      --second-copy     Start a second copy with its own settings (Settings > Advanced).
      --reset-appearance
                        Move appearance.toml aside and start with the default look.
      --demo-live       Show a made-up live and recording state (development aid).

Environment:
  RBS_CONFIG_DIR        Use this folder for settings instead of the default one.";

/// Reads the arguments after the program name. The first of `--help` or `--version`
/// wins; anything else (including arguments the OS adds) starts RBS.
pub fn parse<I, S>(args: I) -> Launch
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    for arg in args {
        match arg.as_ref() {
            "-h" | "--help" | "-?" | "/?" => return Launch::Help,
            "-V" | "--version" => return Launch::Version,
            _ => {}
        }
    }
    Launch::Run
}

/// The version line.
pub fn version_line() -> String {
    format!("RBS {}", env!("CARGO_PKG_VERSION"))
}

/// Answers `launch` on standard output, through the console RBS was started from
/// (`attach_parent_console`). Returns false for [`Launch::Run`], which prints nothing.
pub fn answer(launch: Launch) -> bool {
    let text = match launch {
        Launch::Run => return false,
        Launch::Help => HELP.to_owned(),
        Launch::Version => version_line(),
    };
    let _ = crate::shell::current().attach_parent_console();
    rbs_crash::outln!("{text}");
    true
}

/// Run first in `main`: answers `--help` or `--version` and ends the process, before
/// any settings, lock, log or window; else whether `--second-copy` was given.
pub fn second_copy_or_answer() -> bool {
    if answer(parse(std::env::args().skip(1))) {
        std::process::exit(0);
    }
    std::env::args().any(|a| a == "--second-copy")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_and_version_end_before_the_app_starts() {
        // SC-PC 2026-12-18: `rbs.exe --help` opened RBS with the real settings.
        for arg in ["--help", "-h", "-?", "/?"] {
            assert_eq!(parse([arg]), Launch::Help, "{arg}");
        }
        for arg in ["--version", "-V"] {
            assert_eq!(parse([arg]), Launch::Version, "{arg}");
        }
        assert_eq!(parse(["--second-copy", "--help"]), Launch::Help);
        assert_eq!(parse(["--version", "--help"]), Launch::Version);
    }

    #[test]
    fn other_arguments_start_rbs() {
        assert_eq!(parse::<[&str; 0], &str>([]), Launch::Run);
        for arg in [
            "--second-copy",
            "--reset-appearance",
            "--demo-live",
            "-psn_0_1234",
        ] {
            assert_eq!(parse([arg]), Launch::Run, "{arg}");
        }
    }

    #[test]
    fn help_names_every_option_main_reads() {
        for option in [
            "--second-copy",
            "--reset-appearance",
            "--demo-live",
            "--version",
        ] {
            assert!(HELP.contains(option), "{option}");
        }
        assert!(version_line().starts_with("RBS "));
    }
}
