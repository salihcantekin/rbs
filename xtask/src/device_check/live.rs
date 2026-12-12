//! `cargo xtask device-check live`: the checks that used to need the owner's hands
//! (recording, the replay buffer, a browser source), run against an RBS this command
//! starts itself, with an empty settings folder of its own under the run's log folder.
//! The owner's settings, collections and recordings are never touched: every file goes
//! to the log folder, and the run refuses to start while another RBS serves control on
//! this computer (the local control endpoint is one per user, so its requests would
//! reach that RBS).
//!
//! It talks to the app with `rbs-cli app call` over local IPC as the same user (control
//! API spec, "Local IPC"): no token, so no access token of the owner's is needed or
//! changed. `rbs-cli remote on` turns on remote control in the new settings folder
//! first, since RBS serves IPC only then.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{Options, StepReport, run_cargo_step, step};

/// The WebSocket port of the started RBS: not the default 4456, so an RBS of the
/// owner's that is not serving IPC keeps its port.
const PORT: &str = "4467";
/// How long the started app may take before it answers.
const START_LIMIT: Duration = Duration::from_secs(90);
/// How long a recording runs, and how long the replay buffer fills before a save.
const RUN_FOR: Duration = Duration::from_secs(4);
/// How long a stop, a clip save or a browser page may take.
const SETTLE_LIMIT: Duration = Duration::from_secs(30);
/// Between two polls of a state.
const POLL: Duration = Duration::from_millis(500);

/// Builds `rbs` and `rbs-cli`, starts the app on a new settings folder and runs the
/// checks; the app is stopped at the end whatever happened.
pub(super) fn run(
    root: &Path,
    target: &Path,
    out: &Path,
    options: &Options,
) -> Result<Vec<StepReport>, String> {
    let (profile_dir, profile_args) = options.profile.dir_and_args();
    // `--workspace` with two bins builds the workspace's feature variant, which the
    // other builds of this checkout already hold; `-p` would build a second one.
    let mut args = vec!["build", "--workspace", "--bin", "rbs", "--bin", "rbs-cli"];
    args.extend(profile_args);
    let build = run_cargo_step(root, out, &step("build", &args, &[]))?;
    if !build.ok {
        return Ok(vec![build]);
    }
    let mut reports = vec![build];
    let bin = target.join(profile_dir);
    let exe = bin.join(format!("rbs{}", std::env::consts::EXE_SUFFIX));
    let cli = Cli {
        exe: bin.join(format!("rbs-cli{}", std::env::consts::EXE_SUFFIX)),
        config: out.join("config"),
    };

    if cli.call("studio.get", &json!({})).is_ok() {
        reports.push(failed(
            "start",
            "another RBS serves control here",
            "Another RBS answers on this computer's control endpoint: quit it, or turn off its Remote control, then run again.",
        ));
        return Ok(reports);
    }
    fs::create_dir_all(&cli.config).map_err(|e| format!("create {}: {e}", cli.config.display()))?;
    if let Err(e) = cli.run(&["remote", "on", "--port", PORT]) {
        reports.push(failed("start", "remote on failed", &e));
        return Ok(reports);
    }
    let log = fs::File::create(out.join("live-app.log"))
        .map_err(|e| format!("create live-app.log: {e}"))?;
    let err_log = log.try_clone().map_err(|e| format!("live-app.log: {e}"))?;
    eprintln!("device-check: live ({})", exe.display());
    let child = Command::new(&exe)
        .current_dir(root)
        .env("RBS_CONFIG_DIR", &cli.config)
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(err_log)
        .spawn()
        .map_err(|e| format!("run {}: {e}", exe.display()))?;
    let mut app = Running(child);
    let started = Instant::now();
    let ready = loop {
        if cli.call("studio.get", &json!({})).is_ok() {
            break true;
        }
        if app.exited() || started.elapsed() > START_LIMIT {
            break false;
        }
        thread::sleep(POLL);
    };
    if !ready {
        reports.push(failed(
            "start",
            "the app did not answer",
            "See live-app.log in the log folder.",
        ));
        return Ok(reports);
    }
    reports.push(StepReport {
        name: "start".into(),
        ok: true,
        facts: vec![format!("{} s", started.elapsed().as_secs())],
        lines: Vec::new(),
    });
    reports.push(record(&cli, out));
    reports.push(replay(&cli, out));
    reports.push(browser(&cli, out));
    drop(app);
    Ok(reports)
}

/// The started app; stopped when dropped.
struct Running(Child);

impl Running {
    fn exited(&mut self) -> bool {
        !matches!(self.0.try_wait(), Ok(None))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // The app has no quit request; its settings folder is thrown away with the run.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// `rbs-cli` with the run's settings folder.
struct Cli {
    exe: PathBuf,
    config: PathBuf,
}

impl Cli {
    /// Runs `rbs-cli` with `args`; its output, or its error line.
    fn run(&self, args: &[&str]) -> Result<String, String> {
        let output = Command::new(&self.exe)
            .args(args)
            .env("RBS_CONFIG_DIR", &self.config)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("run {}: {e}", self.exe.display()))?;
        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).into_owned())
        } else {
            Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
        }
    }

    /// One control API request; the result, without the `data` wrapper a read with
    /// event sequence numbers carries.
    fn call(&self, method: &str, params: &Value) -> Result<Value, String> {
        let text = self.run(&["app", "call", method, &params.to_string()])?;
        let v: Value = serde_json::from_str(text.trim())
            .map_err(|e| format!("{method}: the answer is not JSON ({e})"))?;
        Ok(v.get("data").cloned().unwrap_or(v))
    }

    /// Polls `method` until `done` says so or the limit passes; the last answer.
    fn until(&self, method: &str, done: impl Fn(&Value) -> bool) -> Result<Value, String> {
        let end = Instant::now() + SETTLE_LIMIT;
        loop {
            let v = self.call(method, &json!({}))?;
            if done(&v) || Instant::now() > end {
                return Ok(v);
            }
            thread::sleep(POLL);
        }
    }
}

fn failed(name: &str, fact: &str, line: &str) -> StepReport {
    StepReport {
        name: name.into(),
        ok: false,
        facts: vec![fact.into()],
        lines: vec![line.into()],
    }
}

/// The size of the file at `path` when it has any bytes.
fn written(path: &Path) -> Option<u64> {
    fs::metadata(path).ok().map(|m| m.len()).filter(|n| *n > 0)
}

/// Records the program for a few seconds into the log folder with the first recording
/// profile, then checks the file.
fn record(cli: &Cli, out: &Path) -> StepReport {
    let name = "record";
    let attempt = || -> Result<StepReport, String> {
        let settings = cli.call("settings.get", &json!({}))?;
        let profile = &settings["profiles"][0];
        let id = profile["id"]
            .as_str()
            .ok_or("settings.get lists no recording profile")?;
        let ext = profile["container"].as_str().unwrap_or("mkv");
        let path = out.join(format!("live-record.{ext}"));
        let path_text = path.to_string_lossy();
        cli.call(
            "record.start_to_file",
            &json!({"profile": id, "path": path_text}),
        )?;
        thread::sleep(RUN_FOR);
        cli.call("record.stop", &json!({}))?;
        let status = cli.until("record.status", |v| v["state"] == "idle")?;
        if status["state"] != "idle" {
            return Ok(failed(name, "did not stop", &status.to_string()));
        }
        Ok(match written(&path) {
            Some(bytes) => StepReport {
                name: name.into(),
                ok: true,
                facts: vec![format!("{} KB", bytes / 1024)],
                lines: vec![format!("file: {}", path.display())],
            },
            None => failed(name, "no file", &path.display().to_string()),
        })
    };
    attempt().unwrap_or_else(|e| failed(name, "refused", &e))
}

/// Arms the replay buffer with its folder in the log folder, saves a clip and checks it.
fn replay(cli: &Cli, out: &Path) -> StepReport {
    let name = "replay";
    let attempt = || -> Result<StepReport, String> {
        let settings = cli.call("settings.get", &json!({}))?;
        let mut replay = settings["replay"].clone();
        if !replay.is_object() {
            return Ok(failed(name, "no replay settings", &settings.to_string()));
        }
        let folder = out.join("replay");
        fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        replay["folder"] = json!(folder.to_string_lossy());
        cli.call("settings.set", &json!({"replay": replay}))?;
        cli.call("replay.arm", &json!({}))?;
        thread::sleep(RUN_FOR);
        cli.call("replay.save", &json!({}))?;
        let status = cli.until("replay.status", |v| {
            v.get("last_saved").is_some() || v.get("last_error").is_some()
        })?;
        let _ = cli.call("replay.disarm", &json!({}));
        let saved = status["last_saved"].as_str().map(PathBuf::from);
        Ok(match saved.as_deref().and_then(written) {
            Some(bytes) => StepReport {
                name: name.into(),
                ok: true,
                facts: vec![format!("{} KB clip", bytes / 1024)],
                lines: vec![format!("clip: {}", status["last_saved"])],
            },
            None => failed(name, "no clip", &status.to_string()),
        })
    };
    attempt().unwrap_or_else(|e| failed(name, "refused", &e))
}

/// `path` as a `file:` address (`file:///C:/...` on Windows).
fn file_url(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    if text.starts_with('/') {
        format!("file://{text}")
    } else {
        format!("file:///{text}")
    }
}

/// Adds a browser source with a small page to the program scene and waits until it
/// runs; a missing browser engine is reported as such.
fn browser(cli: &Cli, out: &Path) -> StepReport {
    let name = "browser";
    let attempt = || -> Result<StepReport, String> {
        // A page in the log folder: the source takes http, https and file addresses.
        let page = out.join("live-page.html");
        fs::write(&page, "<!doctype html><h1>RBS live check</h1>")
            .map_err(|e| format!("{}: {e}", page.display()))?;
        let added = cli.call(
            "source.add",
            &json!({
                "kind": "browser",
                "adapter": "",
                "target": "",
                "name": "Live check page",
                "url": file_url(&page),
            }),
        )?;
        let id = added["source"].clone();
        let row = |v: &Value| -> Value {
            v.as_array()
                .and_then(|rows| rows.iter().find(|r| r["id"] == id).cloned())
                .unwrap_or(Value::Null)
        };
        let list = cli.until("source.list", |v| {
            let state = &row(v)["status"]["state"];
            state == "running" || state == "failed" || state == "unavailable"
        })?;
        let mut status = row(&list).clone();
        if status["status"]["state"] == "running" {
            // A runner that cannot start the engine fails within seconds: the page must
            // still run after that.
            thread::sleep(2 * RUN_FOR);
            status = row(&cli.call("source.list", &json!({}))?);
        }
        let _ = cli.call("source.delete", &json!({"source": id}));
        Ok(if status["status"]["state"] == "running" {
            StepReport {
                name: name.into(),
                ok: true,
                facts: vec!["page runs".into()],
                lines: vec![format!("source: {status}")],
            }
        } else {
            failed(name, "page did not run", &status.to_string())
        })
    };
    attempt().unwrap_or_else(|e| failed(name, "refused", &e))
}
