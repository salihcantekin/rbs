//! `cargo xtask device-check <scenario>`: one command for the checks that only a real
//! Mac, Windows or Linux machine can run (`docs/specs/testing-strategy.md`, "Device
//! checks"; stability plan Faz 4.6).
//!
//! Each scenario is a short list of steps. Every step's output is shown and also written
//! to `<target>/device-check/<scenario>-<unix seconds>/<step>.log`; a summary of each
//! step goes to `summary.txt` beside them, and one result line closes the run.
//!
//! - `lint`: `cargo clippy --workspace --all-targets -D warnings` on this OS, so the code
//!   behind `#[cfg(windows)]` or `#[cfg(target_os = "macos")]` is linted where it builds.
//! - `adapters`: the tests of this OS's adapter crates; hardware tests skip themselves.
//! - `hardware`: the hardware conformance suites, with their `RBS_*_HW` and
//!   `RBS_REQUIRE_*` variables set. Needs a logged-in desktop, a camera and audio
//!   endpoints (`docs/research/windows-checks-sc-pc.md`).
//! - `app`: builds `rbs`, runs it with the UI measure mode (`RBS_MEASURE_UI`, ADR-0120
//!   decision 13) for about `--seconds`, and reports the measure lines, panics, error
//!   lines, new crash reports and how long the quit took after the last measure line.
//!   A run that does not end by the deadline is stopped and reported as a hang. An
//!   idle line samples the app from outside during the idle phase: CPU, wake-ups
//!   (Linux: context switches; macOS: idle wake-ups; Windows: not sampled), resident
//!   memory and threads. `--fast` builds the `devrel` profile (device test builds,
//!   minutes, not for numbers), `--release` the release profile (numbers only).
//! - `all`: `lint`, `adapters`, then `app`.
//! - `live`: builds `rbs` and `rbs-cli`, starts RBS on an empty settings folder of its
//!   own and records, saves a replay clip and opens a browser page through the control
//!   API ([`live`]); not part of `all`, since no other RBS may serve control meanwhile.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::{Arc, OnceLock, mpsc};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

mod live;

pub const USAGE: &str = "\
usage: cargo xtask device-check <lint|adapters|hardware|app|all|live> [--seconds <n>]
                               [--fast | --release] [--fresh-config]
  lint      clippy -D warnings over the workspace, on this OS
  adapters  tests of this OS's adapter crates (hardware tests skip themselves)
  hardware  hardware conformance suites (logged-in desktop, camera, audio endpoints)
  app       build rbs, run it in the UI measure mode for about --seconds (default 60)
            and summarise its log and an idle line (CPU, wake-ups, memory, threads);
            --fast builds the devrel profile (device test builds, minutes), --release
            the release profile (slow, thin LTO; for numbers only), --fresh-config
            starts from an empty configuration (the first-run page)
  all       lint, adapters, then app
  live      build rbs and rbs-cli, start RBS on an empty settings folder of its own,
            record a few seconds, save a replay clip and open a browser page through
            the control API (needs no other RBS serving control; files stay in the
            log folder); --fast / --release as for app
  Logs and summary.txt go to <target>/device-check/<scenario>-<unix seconds>/.";

/// The measure mode's warm-up before its first phase (`rbs-app` `measure_ui`).
const MEASURE_WARM_UP_SECS: u64 = 3;
/// The measure mode's phases: idle, hover, resize, sweep, redraw.
const MEASURE_PHASES: u64 = 5;
/// Time past the planned run before the app counts as hung: startup, the report and a
/// quit that waits on outputs and helpers.
const HANG_GRACE: Duration = Duration::from_secs(60);
/// The most problem lines a summary lists for one step.
const LISTED: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Windows,
    Mac,
    Linux,
}

impl Os {
    fn current() -> Self {
        if cfg!(windows) {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::Mac
        } else {
            Os::Linux
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scenario {
    Lint,
    Adapters,
    Hardware,
    App,
    All,
    Live,
}

/// The cargo profile the app is built with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Profile {
    Dev,
    /// `devrel`: optimised, incremental, for device tests (CLAUDE.md "Device builds").
    Fast,
    Release,
}

impl Profile {
    /// The folder under the target directory and the extra `cargo build` arguments.
    fn dir_and_args(self) -> (&'static str, &'static [&'static str]) {
        match self {
            Profile::Dev => ("debug", &[]),
            Profile::Fast => ("devrel", &["--profile", "devrel"]),
            Profile::Release => ("release", &["--release"]),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Options {
    scenario: Scenario,
    seconds: u64,
    profile: Profile,
    fresh_config: bool,
}

fn parse(args: &[String]) -> Result<Options, String> {
    let mut iter = args.iter();
    let scenario = match iter.next().map(String::as_str) {
        Some("lint") => Scenario::Lint,
        Some("adapters") => Scenario::Adapters,
        Some("hardware") => Scenario::Hardware,
        Some("app") => Scenario::App,
        Some("all") => Scenario::All,
        Some("live") => Scenario::Live,
        Some(other) => return Err(format!("unknown scenario {other}\n{USAGE}")),
        None => return Err(USAGE.to_owned()),
    };
    let mut options = Options {
        scenario,
        seconds: 60,
        profile: Profile::Dev,
        fresh_config: false,
    };
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--seconds" => {
                let value = iter.next().ok_or("--seconds needs a number")?;
                options.seconds = value
                    .parse()
                    .ok()
                    .filter(|s| *s >= MEASURE_WARM_UP_SECS + MEASURE_PHASES)
                    .ok_or_else(|| {
                        format!(
                            "--seconds needs a whole number of at least {}",
                            MEASURE_WARM_UP_SECS + MEASURE_PHASES
                        )
                    })?;
            }
            "--release" | "--fast" => {
                if options.profile != Profile::Dev {
                    return Err("give at most one of --fast and --release".to_owned());
                }
                options.profile = if arg == "--fast" {
                    Profile::Fast
                } else {
                    Profile::Release
                };
            }
            "--fresh-config" => options.fresh_config = true,
            other => return Err(format!("unknown argument {other}\n{USAGE}")),
        }
    }
    Ok(options)
}

/// One `cargo` run of a scenario: its name in the summary, arguments and environment.
#[derive(Debug, PartialEq, Eq)]
struct CargoStep {
    name: String,
    args: Vec<String>,
    env: Vec<(&'static str, &'static str)>,
}

fn step(name: &str, args: &[&str], env: &[(&'static str, &'static str)]) -> CargoStep {
    CargoStep {
        name: name.to_owned(),
        args: args.iter().map(|a| (*a).to_owned()).collect(),
        env: env.to_vec(),
    }
}

/// The adapter crates that build only on `os` (or only do real work there).
fn adapter_crates(os: Os) -> &'static [&'static str] {
    match os {
        Os::Windows => &[
            "rbs-capture-wgc",
            "rbs-capture-mf",
            "rbs-media-mf",
            "rbs-vcam-mf",
            "rbs-vcam-mf-source",
            "rbs-codec-mf",
            "rbs-codec-nvenc",
            "rbs-codec-amf",
            "rbs-codec-qsv",
            "rbs-audio-io-wasapi",
            "rbs-input-win",
        ],
        Os::Mac => &[
            "rbs-capture-sck",
            "rbs-capture-avf",
            "rbs-media-avf",
            "rbs-audio-io-coreaudio",
            "rbs-codec-videotoolbox",
            "rbs-codec-audiotoolbox",
            "rbs-input-mac",
        ],
        Os::Linux => &[
            "rbs-capture-pipewire",
            "rbs-audio-io-pipewire",
            "rbs-codec-vaapi",
        ],
    }
}

fn lint_steps() -> Vec<CargoStep> {
    vec![
        step(
            "clippy",
            &[
                "clippy",
                "--workspace",
                "--all-targets",
                "--",
                "-D",
                "warnings",
            ],
            &[],
        ),
        // The CEF runner is outside the workspace; its `clippy.toml` forbids waits in
        // CEF's callbacks (ADR-0157 decision 1). `cef/dox` needs no CEF download.
        step(
            "clippy-browser-runner",
            &[
                "clippy",
                "--manifest-path",
                "crates/rbs-browser-cef/Cargo.toml",
                "--all-targets",
                "--features",
                "cef/dox",
                "--",
                "-D",
                "warnings",
            ],
            &[],
        ),
    ]
}

fn adapter_steps(os: Os) -> Vec<CargoStep> {
    let mut args = vec!["test"];
    for name in adapter_crates(os) {
        args.extend(["-p", name]);
    }
    vec![step("adapters", &args, &[])]
}

/// The hardware suites of `os` (`docs/research/windows-checks-sc-pc.md` for Windows).
fn hardware_steps(os: Os) -> Vec<CargoStep> {
    const CAPTURE: (&str, &str) = ("RBS_CAPTURE_HW", "1");
    const AUDIO: (&str, &str) = ("RBS_AUDIO_HW", "1");
    let nocapture = "--nocapture";
    match os {
        Os::Windows => vec![
            step(
                "display",
                &[
                    "test",
                    "-p",
                    "rbs-capture-wgc",
                    "--test",
                    "conformance",
                    "--",
                    "hardware_session",
                    "hardware_thumbnails",
                    nocapture,
                ],
                &[CAPTURE],
            ),
            step(
                "camera",
                &[
                    "test",
                    "-p",
                    "rbs-capture-mf",
                    "--test",
                    "conformance",
                    "--",
                    "hardware_session_passes_conformance",
                    nocapture,
                ],
                &[CAPTURE],
            ),
            step(
                "audio",
                &[
                    "test",
                    "-p",
                    "rbs-audio-io-wasapi",
                    "--test",
                    "conformance",
                    "--",
                    "--ignored",
                    nocapture,
                ],
                &[AUDIO],
            ),
            step(
                "nvenc",
                &[
                    "test",
                    "-p",
                    "rbs-codec-nvenc",
                    "--test",
                    "conformance",
                    "--test",
                    "hardware",
                    "--",
                    nocapture,
                ],
                &[("RBS_REQUIRE_NVENC", "1")],
            ),
            step(
                "amf",
                &["test", "-p", "rbs-codec-amf", "--", nocapture],
                &[("RBS_REQUIRE_AMF", "1")],
            ),
            step(
                "mf-aac",
                &[
                    "test",
                    "-p",
                    "rbs-codec-mf",
                    "--test",
                    "conformance",
                    "--",
                    "media_foundation_passes_the_audio_suite",
                    nocapture,
                ],
                &[],
            ),
        ],
        Os::Mac => vec![
            step(
                "display",
                &[
                    "test",
                    "-p",
                    "rbs-capture-sck",
                    "--test",
                    "conformance",
                    "--",
                    nocapture,
                ],
                &[CAPTURE],
            ),
            step(
                "camera",
                &[
                    "test",
                    "-p",
                    "rbs-capture-avf",
                    "--test",
                    "conformance",
                    "--",
                    nocapture,
                ],
                &[CAPTURE],
            ),
            step(
                "audio",
                &[
                    "test",
                    "-p",
                    "rbs-audio-io-coreaudio",
                    "--test",
                    "conformance",
                    "--",
                    "--ignored",
                    nocapture,
                ],
                &[AUDIO],
            ),
            step(
                "videotoolbox",
                &[
                    "test",
                    "-p",
                    "rbs-codec-videotoolbox",
                    "--test",
                    "conformance",
                    "--",
                    nocapture,
                ],
                &[("RBS_REQUIRE_VIDEOTOOLBOX", "1")],
            ),
        ],
        Os::Linux => vec![
            step(
                "capture",
                &[
                    "test",
                    "-p",
                    "rbs-capture-pipewire",
                    "--test",
                    "conformance",
                    "--",
                    nocapture,
                ],
                &[CAPTURE],
            ),
            step(
                "audio",
                &[
                    "test",
                    "-p",
                    "rbs-audio-io-pipewire",
                    "--test",
                    "conformance",
                    "--",
                    "--ignored",
                    nocapture,
                ],
                &[AUDIO],
            ),
        ],
    }
}

/// The measure mode's seconds per phase for a run of about `seconds`.
fn phase_seconds(seconds: u64) -> u64 {
    (seconds.saturating_sub(MEASURE_WARM_UP_SECS) / MEASURE_PHASES).max(1)
}

/// What one step found, for the summary and the result line.
#[derive(Debug, Default, PartialEq)]
struct StepReport {
    name: String,
    ok: bool,
    /// Short facts for the result line, such as "3 warnings".
    facts: Vec<String>,
    /// Lines worth reading first: lint locations, panics, errors.
    lines: Vec<String>,
}

/// Clippy's and rustc's diagnostics in `log`: each `warning:` or `error:` heading with
/// the location on its `-->` line.
fn summarize_lint(log: &str) -> (usize, usize, Vec<String>) {
    let (mut warnings, mut errors) = (0, 0);
    let mut found = Vec::new();
    let mut heading: Option<String> = None;
    for line in log.lines() {
        let trimmed = line.trim_start();
        let is_total = trimmed.contains("generated") && trimmed.contains("warning")
            || trimmed.starts_with("error: could not compile")
            || trimmed.starts_with("error: aborting")
            || trimmed.starts_with("warning: build failed");
        if is_total {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("warning: ") {
            warnings += 1;
            heading = Some(format!("warning: {rest}"));
        } else if trimmed.starts_with("error: ") || trimmed.starts_with("error[") {
            errors += 1;
            heading = Some(trimmed.to_owned());
        } else if let Some(at) = trimmed.strip_prefix("--> ")
            && let Some(h) = heading.take()
        {
            found.push(format!("{at}: {h}"));
        }
    }
    found.sort();
    found.dedup();
    (warnings, errors, found)
}

/// What the app's log says: measure lines, panics and error lines.
#[derive(Debug, Default, PartialEq)]
struct AppLog {
    measure: Vec<String>,
    panics: Vec<String>,
    errors: Vec<String>,
}

fn summarize_app_log(log: &str) -> AppLog {
    let mut out = AppLog::default();
    for line in log.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("rbs measure:") {
            out.measure.push(trimmed.to_owned());
        } else if trimmed.contains("panicked at") {
            out.panics.push(trimmed.to_owned());
        } else {
            let lower = trimmed.to_ascii_lowercase();
            if ["error", "failed", "fault", "lost"]
                .iter()
                .any(|w| lower.contains(w))
            {
                out.errors.push(trimmed.to_owned());
            }
        }
    }
    out.errors.dedup();
    out
}

/// The configuration directory `rbs` uses: `RBS_CONFIG_DIR`, else the platform's.
/// Mirrors `rbs-remote-settings` `config_dir`.
fn app_config_dir() -> Option<PathBuf> {
    let var = std::env::var_os;
    if let Some(d) = var("RBS_CONFIG_DIR") {
        return Some(PathBuf::from(d));
    }
    match Os::current() {
        Os::Windows => var("APPDATA").map(|d| PathBuf::from(d).join("RBS")),
        Os::Mac => var("HOME").map(|h| {
            PathBuf::from(h)
                .join("Library")
                .join("Application Support")
                .join("RBS")
        }),
        Os::Linux => var("XDG_CONFIG_HOME")
            .filter(|d| !d.is_empty())
            .map(|d| PathBuf::from(d).join("rbs"))
            .or_else(|| var("HOME").map(|h| PathBuf::from(h).join(".config").join("rbs"))),
    }
}

fn file_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|e| e.file_name().into_string().ok())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

pub fn run(root: &Path, args: &[String]) -> Result<ExitCode, String> {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        eprintln!("{USAGE}");
        return Ok(ExitCode::SUCCESS);
    }
    let options = parse(args)?;
    let os = Os::current();
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target"));
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let name = format!("{:?}", options.scenario).to_ascii_lowercase();
    let out = target.join("device-check").join(format!("{name}-{stamp}"));
    fs::create_dir_all(&out).map_err(|e| format!("create {}: {e}", out.display()))?;

    let mut steps = Vec::new();
    let (lint, adapters, hardware, app) = match options.scenario {
        Scenario::Lint => (true, false, false, false),
        Scenario::Adapters => (false, true, false, false),
        Scenario::Hardware => (false, false, true, false),
        Scenario::App => (false, false, false, true),
        Scenario::All => (true, true, false, true),
        Scenario::Live => {
            let reports = live::run(root, &target, &out, &options)?;
            return finish(&out, &name, os, &reports);
        }
    };
    if lint {
        steps.extend(lint_steps());
    }
    if adapters {
        steps.extend(adapter_steps(os));
    }
    if hardware {
        steps.extend(hardware_steps(os));
    }
    let mut reports = Vec::new();
    for s in &steps {
        reports.push(run_cargo_step(root, &out, s)?);
    }
    if app && reports.iter().all(|r| r.ok) {
        reports.extend(run_app(root, &target, &out, &options)?);
    }
    finish(&out, &name, os, &reports)
}

fn finish(out: &Path, name: &str, os: Os, reports: &[StepReport]) -> Result<ExitCode, String> {
    let all_ok = reports.iter().all(|r| r.ok);
    let parts: Vec<String> = reports
        .iter()
        .map(|r| {
            let state = if r.ok { "ok" } else { "FAILED" };
            if r.facts.is_empty() {
                format!("{} {state}", r.name)
            } else {
                format!("{} {state} ({})", r.name, r.facts.join(", "))
            }
        })
        .collect();
    let line = format!(
        "device-check {name} on {os:?}: {}: {}",
        if all_ok { "passed" } else { "FAILED" },
        parts.join(", ")
    );
    let mut summary = String::new();
    for r in reports {
        if r.lines.is_empty() {
            continue;
        }
        summary.push_str(&format!("[{}]\n", r.name));
        for l in r.lines.iter().take(LISTED) {
            summary.push_str(&format!("  {l}\n"));
        }
        if r.lines.len() > LISTED {
            summary.push_str(&format!(
                "  ... {} more in {}.log\n",
                r.lines.len() - LISTED,
                r.name
            ));
        }
    }
    summary.push_str(&line);
    summary.push('\n');
    let path = out.join("summary.txt");
    fs::write(&path, &summary).map_err(|e| format!("write {}: {e}", path.display()))?;
    eprintln!("\n{summary}logs: {}", out.display());
    Ok(if all_ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}

fn run_cargo_step(root: &Path, out: &Path, s: &CargoStep) -> Result<StepReport, String> {
    let (cargo, mut command) = crate::cargo_command();
    command.current_dir(root).args(&s.args);
    for (k, v) in &s.env {
        command.env(k, v);
    }
    eprintln!("device-check: {} (cargo {})", s.name, s.args.join(" "));
    let started = Instant::now();
    let child = spawn_piped(&mut command).map_err(|e| format!("run {cargo}: {e}"))?;
    let log_path = out.join(format!("{}.log", s.name));
    let (status, log, _) = tee(child, &log_path, None, None)?;
    let mut report = StepReport {
        name: s.name.clone(),
        ok: status == Some(true),
        ..StepReport::default()
    };
    if s.args.first().is_some_and(|a| a == "clippy") {
        let (warnings, errors, found) = summarize_lint(&log);
        report.facts.push(format!("{warnings} warnings"));
        if errors > 0 {
            report.facts.push(format!("{errors} errors"));
        }
        report.lines = found;
    } else {
        report.lines = log
            .lines()
            .filter(|l| l.contains("FAILED") || l.contains("panicked at"))
            .map(|l| l.trim().to_owned())
            .collect();
    }
    report
        .facts
        .push(format!("{} s", started.elapsed().as_secs()));
    Ok(report)
}

fn spawn_piped(command: &mut Command) -> std::io::Result<Child> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
}

/// Copies the child's stdout and stderr to this process's stderr and to `log_path`,
/// waits for it and returns whether it succeeded (`None` when it was stopped at
/// `deadline`), the whole log and when the last `rbs measure:` line arrived.
fn tee(
    mut child: Child,
    log_path: &Path,
    deadline: Option<Instant>,
    first_line: Option<&OnceLock<Instant>>,
) -> Result<(Option<bool>, String, Option<Instant>), String> {
    let (send, lines) = mpsc::channel::<(Instant, String)>();
    let mut readers = Vec::new();
    let pipes: Vec<Box<dyn Read + Send>> = [
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    ]
    .into_iter()
    .flatten()
    .collect();
    for pipe in pipes {
        let send = send.clone();
        readers.push(thread::spawn(move || {
            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                if send.send((Instant::now(), line)).is_err() {
                    break;
                }
            }
        }));
    }
    drop(send);
    let mut file =
        fs::File::create(log_path).map_err(|e| format!("create {}: {e}", log_path.display()))?;
    let mut log = String::new();
    let mut last_measure = None;
    let mut stopped = false;
    loop {
        match lines.recv_timeout(Duration::from_millis(200)) {
            Ok((at, line)) => {
                if let Some(first) = first_line {
                    let _ = first.set(at);
                }
                eprintln!("{line}");
                let _ = writeln!(file, "{line}");
                if line.trim_start().starts_with("rbs measure:") {
                    last_measure = Some(at);
                }
                log.push_str(&line);
                log.push('\n');
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if !stopped && deadline.is_some_and(|d| Instant::now() >= d) {
            // A hung app: stop it; its pipes close and the readers end.
            let _ = child.kill();
            stopped = true;
        }
    }
    for r in readers {
        let _ = r.join();
    }
    let status = child.wait().map_err(|e| format!("wait: {e}"))?;
    Ok((
        if stopped {
            None
        } else {
            Some(status.success())
        },
        log,
        last_measure,
    ))
}

/// Whether an RBS holds the lock of `config` now (ADR-0181). The file is opened
/// without truncating and the lock, if taken, is dropped at once. `File::try_lock` is
/// newer than the workspace's MSRV; xtask runs on the toolchain that builds RBS, which
/// already needs it (rbs-user-data, rbs-app).
#[allow(clippy::incompatible_msrv)]
fn rbs_running_in(config: &Path) -> bool {
    let Ok(file) = fs::OpenOptions::new()
        .write(true)
        .truncate(false)
        .open(config.join("instance.lock"))
    else {
        return false;
    };
    matches!(file.try_lock(), Err(fs::TryLockError::WouldBlock))
}

fn run_app(
    root: &Path,
    target: &Path,
    out: &Path,
    options: &Options,
) -> Result<Vec<StepReport>, String> {
    let (profile_dir, profile_args) = options.profile.dir_and_args();
    let mut build_args = vec!["build", "-p", "rbs-app", "--bin", "rbs"];
    build_args.extend(profile_args);
    let build = run_cargo_step(root, out, &step("build", &build_args, &[]))?;
    if !build.ok {
        return Ok(vec![build]);
    }
    let mut reports = vec![build];
    let exe = target
        .join(profile_dir)
        .join(format!("rbs{}", std::env::consts::EXE_SUFFIX));
    let config = if options.fresh_config {
        Some(out.join("config"))
    } else {
        app_config_dir()
    };
    // One RBS per settings folder (ADR-0181): a run would only bring that RBS forward.
    if config.as_deref().is_some_and(rbs_running_in) {
        reports.push(StepReport {
            name: "app".into(),
            ok: false,
            facts: vec!["another RBS is running".into()],
            lines: vec![
                "Another RBS holds this settings folder: quit it, or run with --fresh-config."
                    .into(),
            ],
        });
        return Ok(reports);
    }
    let crash_dir = config.as_ref().map(|c| c.join("crash-reports"));
    let crashes_before = crash_dir.as_deref().map(file_names).unwrap_or_default();

    let phase = phase_seconds(options.seconds);
    let planned = Duration::from_secs(MEASURE_WARM_UP_SECS + MEASURE_PHASES * phase);
    let mut command = Command::new(&exe);
    command
        .current_dir(root)
        .env("RBS_MEASURE_UI", phase.to_string());
    if let Some(c) = config.as_ref().filter(|_| options.fresh_config) {
        command.env("RBS_CONFIG_DIR", c);
    }
    eprintln!(
        "device-check: app ({} for about {} s)",
        exe.display(),
        planned.as_secs()
    );
    let started = Instant::now();
    let child = spawn_piped(&mut command).map_err(|e| format!("run {}: {e}", exe.display()))?;
    let first_line = Arc::new(OnceLock::new());
    let sampler = {
        let pid = child.id();
        let first_line = Arc::clone(&first_line);
        let give_up = started + planned;
        thread::spawn(move || idle_sample(pid, &first_line, phase, give_up))
    };
    let (status, log, last_measure) = tee(
        child,
        &out.join("app.log"),
        Some(started + planned + HANG_GRACE),
        Some(&first_line),
    )?;
    let ended = Instant::now();
    let idle = sampler.join().ok().flatten();

    let found = summarize_app_log(&log);
    let new_crashes: Vec<String> = crash_dir
        .as_deref()
        .map(file_names)
        .unwrap_or_default()
        .into_iter()
        // `running-<pid>.lock` is the running marker (ADR-0055), not a report.
        .filter(|n| !n.ends_with(".lock") && !crashes_before.contains(n))
        .collect();
    let mut report = StepReport {
        name: "app".to_owned(),
        ..StepReport::default()
    };
    report
        .facts
        .push(format!("{} s", (ended - started).as_secs()));
    match (status, last_measure) {
        (None, _) => report.facts.push("HUNG, stopped".to_owned()),
        (Some(false), _) => report.facts.push("exited with an error".to_owned()),
        (Some(true), None) => report.facts.push("no measure report".to_owned()),
        (Some(true), Some(at)) => report
            .facts
            .push(format!("quit {} ms", (ended - at).as_millis())),
    }
    report.facts.push(format!("{} panics", found.panics.len()));
    report
        .facts
        .push(format!("{} error lines", found.errors.len()));
    if !new_crashes.is_empty() {
        report
            .facts
            .push(format!("{} crash reports", new_crashes.len()));
    }
    if let Some(idle) = &idle {
        report
            .facts
            .push(format!("idle {:.1} % CPU", idle.cpu_percent));
        report.lines.push(idle.line());
    }
    match options.profile {
        Profile::Dev => report.facts.push("dev build".to_owned()),
        Profile::Fast => report.facts.push("devrel build".to_owned()),
        Profile::Release => {}
    }
    report.ok = status == Some(true)
        && last_measure.is_some()
        && found.panics.is_empty()
        && new_crashes.is_empty();
    report.lines.extend(found.measure);
    report.lines.extend(found.panics);
    report
        .lines
        .extend(new_crashes.iter().map(|n| format!("crash report: {n}")));
    report.lines.extend(found.errors);
    reports.push(report);
    Ok(reports)
}

/// One reading of a running process.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ProcessSample {
    /// User plus system CPU time so far.
    cpu: Duration,
    rss_kib: u64,
    threads: u64,
    /// Wake-ups so far: context switches on Linux, idle wake-ups on macOS.
    wakeups: Option<u64>,
}

/// The idle line: rates between two samples in the measure mode's idle phase.
#[derive(Debug, Clone, PartialEq)]
struct IdleLine {
    seconds: f64,
    cpu_percent: f64,
    wakeups_per_second: Option<f64>,
    rss_mib: f64,
    threads: u64,
}

impl IdleLine {
    fn between(a: &ProcessSample, b: &ProcessSample, elapsed: Duration) -> Option<Self> {
        let seconds = elapsed.as_secs_f64();
        if seconds <= 0.0 {
            return None;
        }
        let cpu = b.cpu.saturating_sub(a.cpu).as_secs_f64();
        Some(IdleLine {
            seconds,
            cpu_percent: cpu / seconds * 100.0,
            wakeups_per_second: a
                .wakeups
                .zip(b.wakeups)
                .map(|(x, y)| y.saturating_sub(x) as f64 / seconds),
            rss_mib: b.rss_kib as f64 / 1024.0,
            threads: b.threads,
        })
    }

    fn line(&self) -> String {
        let wakeups = self
            .wakeups_per_second
            .map_or_else(|| "n/a".to_owned(), |w| format!("{w:.0}/s"));
        format!(
            "rbs idle: cpu={:.1}% wakeups={wakeups} rss_mib={:.0} threads={} over {:.1} s (sampled from outside, idle phase)",
            self.cpu_percent, self.rss_mib, self.threads, self.seconds
        )
    }
}

/// Samples process `pid` twice inside the idle phase: the phase starts about
/// [`MEASURE_WARM_UP_SECS`] after the app's first output line and lasts `phase`
/// seconds. `None` when the app gave no output by `give_up` or cannot be read.
fn idle_sample(
    pid: u32,
    first_line: &OnceLock<Instant>,
    phase: u64,
    give_up: Instant,
) -> Option<IdleLine> {
    let first = loop {
        if let Some(at) = first_line.get() {
            break *at;
        }
        if Instant::now() >= give_up {
            return None;
        }
        thread::sleep(Duration::from_millis(100));
    };
    // Leave a second of the warm-up for start-up work that ends late, and end before
    // the hover phase starts.
    let from = first + Duration::from_secs(MEASURE_WARM_UP_SECS + 1);
    let to = first + Duration::from_secs(MEASURE_WARM_UP_SECS + phase.max(2));
    thread::sleep(from.saturating_duration_since(Instant::now()));
    let a = sample_process(pid)?;
    let at_a = Instant::now();
    thread::sleep(to.saturating_duration_since(Instant::now()));
    let b = sample_process(pid)?;
    IdleLine::between(&a, &b, at_a.elapsed())
}

#[cfg(target_os = "linux")]
fn sample_process(pid: u32) -> Option<ProcessSample> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let status = fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    // Clock ticks per second; 100 on every Linux RBS runs on.
    linux_sample(&stat, &status, 100)
}

/// Parses `/proc/<pid>/stat` and `/proc/<pid>/status`.
#[cfg(any(target_os = "linux", test))]
fn linux_sample(stat: &str, status: &str, ticks_per_second: u64) -> Option<ProcessSample> {
    // Fields after the command name in parentheses: state is field 3, utime 14, stime 15.
    let rest = &stat[stat.rfind(')')? + 2..];
    let fields: Vec<&str> = rest.split_whitespace().collect();
    let utime: u64 = fields.get(11)?.parse().ok()?;
    let stime: u64 = fields.get(12)?.parse().ok()?;
    let field = |name: &str| -> Option<u64> {
        status
            .lines()
            .find_map(|l| l.strip_prefix(name))?
            .split_whitespace()
            .next()?
            .parse()
            .ok()
    };
    let switches = field("voluntary_ctxt_switches:")? + field("nonvoluntary_ctxt_switches:")?;
    Some(ProcessSample {
        cpu: Duration::from_millis((utime + stime) * 1000 / ticks_per_second),
        rss_kib: field("VmRSS:")?,
        threads: field("Threads:")?,
        wakeups: Some(switches),
    })
}

#[cfg(target_os = "macos")]
fn sample_process(pid: u32) -> Option<ProcessSample> {
    let pid = pid.to_string();
    let ps = Command::new("ps")
        .args(["-o", "time=,rss=", "-p", &pid])
        .output()
        .ok()?;
    let threads = Command::new("ps").args(["-M", "-p", &pid]).output().ok()?;
    let top = Command::new("top")
        .args(["-l", "1", "-pid", &pid, "-stats", "idlew"])
        .output()
        .ok()?;
    mac_sample(
        &String::from_utf8_lossy(&ps.stdout),
        &String::from_utf8_lossy(&threads.stdout),
        &String::from_utf8_lossy(&top.stdout),
    )
}

/// Parses `ps -o time=,rss=`, `ps -M` and `top -stats idlew` output.
#[cfg(any(target_os = "macos", test))]
fn mac_sample(ps: &str, threads: &str, top: &str) -> Option<ProcessSample> {
    let mut fields = ps.split_whitespace();
    let cpu = ps_time(fields.next()?)?;
    let rss_kib = fields.next()?.parse().ok()?;
    // `ps -M` prints a header and one line per thread.
    let threads = threads.lines().filter(|l| !l.trim().is_empty()).count() as u64;
    let wakeups = top
        .lines()
        .rev()
        .find_map(|l| l.trim().trim_end_matches('+').parse().ok());
    Some(ProcessSample {
        cpu,
        rss_kib,
        threads: threads.saturating_sub(1),
        wakeups,
    })
}

/// `ps` CPU time: `[[dd-]hh:]mm:ss[.cc]`.
#[cfg(any(target_os = "macos", test))]
fn ps_time(text: &str) -> Option<Duration> {
    let (days, rest) = match text.split_once('-') {
        Some((d, r)) => (d.parse::<f64>().ok()?, r),
        None => (0.0, text),
    };
    let mut seconds = 0.0;
    for part in rest.split(':') {
        seconds = seconds * 60.0 + part.parse::<f64>().ok()?;
    }
    Some(Duration::from_secs_f64(days * 86_400.0 + seconds))
}

#[cfg(windows)]
fn sample_process(pid: u32) -> Option<ProcessSample> {
    let script = format!(
        "$p = Get-Process -Id {pid}; \"$($p.TotalProcessorTime.TotalMilliseconds) $($p.WorkingSet64) $($p.Threads.Count)\""
    );
    let out = Command::new("powershell")
        .args(["-NoProfile", "-Command", &script])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut fields = text.split_whitespace();
    let cpu_ms: f64 = fields.next()?.replace(',', ".").parse().ok()?;
    let rss: u64 = fields.next()?.parse().ok()?;
    let threads = fields.next()?.parse().ok()?;
    Some(ProcessSample {
        cpu: Duration::from_secs_f64(cpu_ms / 1000.0),
        rss_kib: rss / 1024,
        threads,
        wakeups: None,
    })
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn sample_process(_pid: u32) -> Option<ProcessSample> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|a| (*a).to_owned()).collect()
    }

    #[test]
    fn parses_a_scenario_and_its_options() {
        let o = parse(&args(&["app", "--seconds", "30", "--fresh-config"])).unwrap();
        assert_eq!(o.scenario, Scenario::App);
        assert_eq!(o.seconds, 30);
        assert!(o.fresh_config && o.profile == Profile::Dev);
        assert_eq!(
            parse(&args(&["app", "--fast"])).unwrap().profile,
            Profile::Fast
        );
        assert_eq!(
            parse(&args(&["app", "--release"])).unwrap().profile,
            Profile::Release
        );
        assert!(parse(&args(&["app", "--fast", "--release"])).is_err());
        assert_eq!(parse(&args(&["lint"])).unwrap().seconds, 60);
        let live = parse(&args(&["live", "--fast"])).unwrap();
        assert_eq!(live.scenario, Scenario::Live);
        assert_eq!(live.profile, Profile::Fast);
        assert!(parse(&args(&[])).is_err());
        assert!(parse(&args(&["fly"])).is_err());
        assert!(parse(&args(&["app", "--seconds", "3"])).is_err());
        assert!(parse(&args(&["app", "--seconds"])).is_err());
    }

    #[test]
    fn a_minute_is_five_phases_after_the_warm_up() {
        assert_eq!(phase_seconds(60), 11);
        assert_eq!(phase_seconds(8), 1);
        assert_eq!(phase_seconds(0), 1);
    }

    #[test]
    fn every_listed_crate_is_in_the_workspace() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        for os in [Os::Windows, Os::Mac, Os::Linux] {
            let mut names: Vec<String> =
                adapter_crates(os).iter().map(|n| (*n).to_owned()).collect();
            for s in hardware_steps(os) {
                let at = s.args.iter().position(|a| a == "-p").unwrap();
                names.push(s.args[at + 1].clone());
            }
            for name in names {
                assert!(
                    root.join("crates").join(&name).join("Cargo.toml").is_file(),
                    "{name} ({os:?}) is not a workspace crate"
                );
            }
        }
    }

    #[test]
    fn adapter_tests_name_each_crate() {
        let s = &adapter_steps(Os::Mac)[0];
        assert_eq!(s.args[0], "test");
        assert_eq!(
            s.args.iter().filter(|a| *a == "-p").count(),
            adapter_crates(Os::Mac).len()
        );
    }

    #[test]
    fn lint_lists_each_diagnostic_with_its_location() {
        let log = "\
warning: unused variable: `x`
  --> crates/rbs-app/src/thumbnail.rs:109:9
   |
error: this could be a `const fn`
 --> crates/rbs-cli/src/interrupt.rs:89:1
warning: `rbs-app` (lib) generated 1 warning
error: could not compile `rbs-cli` due to 1 previous error
";
        let (w, e, found) = summarize_lint(log);
        assert_eq!((w, e), (1, 1));
        assert_eq!(
            found,
            [
                "crates/rbs-app/src/thumbnail.rs:109:9: warning: unused variable: `x`",
                "crates/rbs-cli/src/interrupt.rs:89:1: error: this could be a `const fn`",
            ]
        );
        assert_eq!(
            summarize_lint("    Finished `dev` profile\n"),
            (0, 0, vec![])
        );
    }

    #[test]
    fn the_app_log_separates_measure_lines_panics_and_errors() {
        let log = "\
rbs: starting
rbs measure: effects=theme scale=2 phase=idle frames=3
thread 'main' panicked at crates/rbs-app/src/main.rs:1:1:
rbs: camera start failed: busy
rbs: camera start failed: busy
";
        let found = summarize_app_log(log);
        assert_eq!(found.measure.len(), 1);
        assert_eq!(found.panics.len(), 1);
        assert_eq!(found.errors, ["rbs: camera start failed: busy"]);
    }

    #[test]
    fn linux_process_files_are_read() {
        let stat =
            "4242 (rbs (main)) S 1 4242 4242 0 -1 4194304 100 0 0 0 250 50 0 0 20 0 42 0 1 0 0";
        let status = "Name:\trbs\nVmRSS:\t  317440 kB\nThreads:\t42\nvoluntary_ctxt_switches:\t900\nnonvoluntary_ctxt_switches:\t100\n";
        let s = linux_sample(stat, status, 100).unwrap();
        assert_eq!(s.cpu, Duration::from_secs(3));
        assert_eq!((s.rss_kib, s.threads, s.wakeups), (317_440, 42, Some(1000)));
    }

    #[test]
    fn mac_tool_output_is_read() {
        let s = mac_sample(
            "  1:02.50 204800\n",
            "USER PID TT\nme 1 s000\nme 1 s000\nme 1 s000\n",
            "Processes: 1 total\nIDLEW\n1234+\n",
        )
        .unwrap();
        assert_eq!(s.cpu, Duration::from_millis(62_500));
        assert_eq!((s.rss_kib, s.threads, s.wakeups), (204_800, 3, Some(1234)));
        assert_eq!(ps_time("1-00:00:01"), Some(Duration::from_secs(86_401)));
    }

    #[test]
    fn the_idle_line_gives_rates() {
        let a = ProcessSample {
            cpu: Duration::from_millis(1000),
            rss_kib: 1024,
            threads: 40,
            wakeups: Some(100),
        };
        let b = ProcessSample {
            cpu: Duration::from_millis(1100),
            rss_kib: 2048 * 100,
            threads: 41,
            wakeups: Some(600),
        };
        let line = IdleLine::between(&a, &b, Duration::from_secs(10)).unwrap();
        assert!((line.cpu_percent - 1.0).abs() < 1e-9);
        assert_eq!(line.wakeups_per_second, Some(50.0));
        assert_eq!(
            line.line(),
            "rbs idle: cpu=1.0% wakeups=50/s rss_mib=200 threads=41 over 10.0 s (sampled from outside, idle phase)"
        );
        assert!(IdleLine::between(&a, &b, Duration::ZERO).is_none());
    }
}
