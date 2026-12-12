//! Composition-root NDI supervisor and shared-memory ring reader (ADR-0229 decisions 2,
//! 3, 5, 12; spec `ndi-source.md`).
//!
//! One helper executable (`rbs-ndi-runner`) serves all NDI discovery and open receivers.
//! The studio checks only that the user's NDI runtime file exists (`rbs_ndi_shm::runtime_exists`,
//! never loading `libndi` into the studio process). Missing heartbeats (3 s) or helper
//! crashes mark every open feed lost, kill the helper, and restart under ADR-0024 back-off;
//! 5 crashes within 5 minutes stop automatic restarts (`ndi_helper_stopped`) until the
//! user retries.

use std::collections::{HashMap, VecDeque};
use std::io::{BufReader, BufWriter};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use rbs_core::media::{
    ColorPrimaries, ColorRange, ColorSpace, MatrixCoefficients, PixelFormat, TransferFunction,
};
use rbs_ndi_ipc::{
    HEARTBEAT_LIMIT, HelperToStudio, REASON_HELPER_STOPPED, REASON_RUNTIME_MISSING, StudioToHelper,
    decode_helper, encode_studio, read_frame, write_frame,
};
use rbs_ndi_shm::{ColorMatrix, NdiSection, PixelLayout};
use rbs_sources::ndi::{
    NdiDiscoveredSource, NdiFeed, NdiLinkStatus, NdiPictureFrame, NdiSettings, NdiSoundBlock,
    NdiTree,
};

/// Crash budget window (ADR-0229 decision 5: 5 crashes in 5 minutes stops restarts).
const CRASH_WINDOW: Duration = Duration::from_secs(300);
/// Maximum crashes allowed in [`CRASH_WINDOW`] before stopping automatic restarts.
const MAX_CRASHES: usize = 5;
/// Initial restart back-off (doubles up to 30 s, ADR-0024).
const BACKOFF_MIN: Duration = Duration::from_secs(1);
/// Maximum restart back-off.
const BACKOFF_MAX: Duration = Duration::from_secs(30);

/// Resolved helper executable and arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NdiRunner {
    /// Path to `rbs-ndi-runner` (or test override).
    pub program: PathBuf,
    /// Extra arguments (e.g. `["--fake"]` in tests).
    pub args: Vec<String>,
    /// True for the shipped runner (requires the user's NDI runtime on disk).
    pub needs_runtime: bool,
}

/// Resolves `rbs-ndi-runner`: `RBS_NDI_HELPER` override first, then
/// `CARGO_BIN_EXE_rbs-ndi-runner` (tests), otherwise `rbs-ndi-runner` beside the app.
pub fn resolve_runner() -> Option<NdiRunner> {
    let from_env = |key: &str| {
        std::env::var_os(key)
            .map(PathBuf::from)
            .filter(|p| p.is_file())
    };
    if let Some(program) = from_env("RBS_NDI_HELPER") {
        return Some(NdiRunner {
            program,
            args: Vec::new(),
            needs_runtime: false,
        });
    }
    if let Some(program) = from_env("CARGO_BIN_EXE_rbs-ndi-runner") {
        return Some(NdiRunner {
            program,
            args: vec!["--fake".into()],
            needs_runtime: false,
        });
    }
    let mut dir = std::env::current_exe().ok()?;
    dir.pop();
    let name = format!("rbs-ndi-runner{}", std::env::consts::EXE_SUFFIX);
    let candidate = dir.join(name);
    candidate.is_file().then_some(NdiRunner {
        program: candidate,
        args: Vec::new(),
        needs_runtime: true,
    })
}

struct HelperProcess {
    child: Child,
    stdin: BufWriter<ChildStdin>,
}

impl HelperProcess {
    fn send(&mut self, msg: &StudioToHelper) -> bool {
        let Ok(payload) = encode_studio(msg) else {
            return false;
        };
        write_frame(&mut self.stdin, &payload).is_ok()
    }
}

struct SharedState {
    runner: Option<NdiRunner>,
    process: Option<HelperProcess>,
    found: Vec<NdiDiscoveredSource>,
    find_active: bool,
    crashes: VecDeque<Instant>,
    stopped_due_to_crashes: bool,
    next_retry_at: Option<Instant>,
    backoff: Duration,
    links: HashMap<u64, NdiLinkStatus>,
    lost_flags: HashMap<u64, Arc<AtomicBool>>,
}

impl SharedState {
    fn new(runner: Option<NdiRunner>) -> Self {
        Self {
            runner,
            process: None,
            found: Vec::new(),
            find_active: false,
            crashes: VecDeque::new(),
            stopped_due_to_crashes: false,
            next_retry_at: None,
            backoff: BACKOFF_MIN,
            links: HashMap::new(),
            lost_flags: HashMap::new(),
        }
    }

    fn record_crash(&mut self, now: Instant) {
        if let Some(mut p) = self.process.take() {
            let _ = p.child.kill();
            let _ = p.child.wait();
        }
        self.find_active = false;
        for flag in self.lost_flags.values() {
            flag.store(true, Ordering::Release);
        }
        while self
            .crashes
            .front()
            .is_some_and(|t| now.saturating_duration_since(*t) > CRASH_WINDOW)
        {
            self.crashes.pop_front();
        }
        self.crashes.push_back(now);
        if self.crashes.len() >= MAX_CRASHES {
            self.stopped_due_to_crashes = true;
            for link in self.links.values_mut() {
                link.connected = false;
                link.reason = Some(REASON_HELPER_STOPPED.to_owned());
            }
        } else {
            self.next_retry_at = Some(now + self.backoff);
            self.backoff = (self.backoff * 2).min(BACKOFF_MAX);
        }
    }
}

/// Composition-root NDI supervisor implementing [`NdiTree`] (ADR-0229 decision 2).
pub struct RunnerNdiTree {
    state: Arc<Mutex<SharedState>>,
    next_receiver: AtomicU64,
}

impl RunnerNdiTree {
    /// Creates a supervisor for `runner` (none disables NDI cleanly).
    pub fn new(runner: Option<NdiRunner>) -> Self {
        Self {
            state: Arc::new(Mutex::new(SharedState::new(runner))),
            next_receiver: AtomicU64::new(1),
        }
    }

    /// Clears the crash-budget lockout after `ndi_helper_stopped` when the user retries.
    pub fn retry(&self) {
        if let Ok(mut s) = self.state.lock() {
            s.crashes.clear();
            s.stopped_due_to_crashes = false;
            s.next_retry_at = None;
            s.backoff = BACKOFF_MIN;
        }
    }

    fn ensure_helper(&self) -> Result<(), String> {
        let mut s = self
            .state
            .lock()
            .map_err(|_| "ndi supervisor lock poisoned".to_owned())?;
        if s.stopped_due_to_crashes {
            return Err(REASON_HELPER_STOPPED.to_owned());
        }
        if let Some(until) = s.next_retry_at
            && Instant::now() < until
        {
            return Err("ndi helper backing off".to_owned());
        }
        if s.process.is_some() {
            return Ok(());
        }
        let runner = s
            .runner
            .clone()
            .ok_or_else(|| REASON_RUNTIME_MISSING.to_owned())?;
        let mut child = Command::new(&runner.program)
            .args(&runner.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("spawn ndi helper: {e}"))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "ndi helper stdin missing".to_owned())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "ndi helper stdout missing".to_owned())?;
        s.process = Some(HelperProcess {
            child,
            stdin: BufWriter::new(stdin),
        });
        let state_c = Arc::clone(&self.state);
        let _ = thread::Builder::new()
            .name("rbs-ndi-ipc-rx".into())
            .spawn(move || reader_thread(stdout, state_c));
        Ok(())
    }
}

impl Drop for RunnerNdiTree {
    fn drop(&mut self) {
        if let Ok(mut s) = self.state.lock()
            && let Some(mut proc) = s.process.take()
        {
            let _ = proc.send(&StudioToHelper::Shutdown);
            let _ = proc.child.kill();
            let _ = proc.child.wait();
        }
    }
}

impl NdiTree for RunnerNdiTree {
    fn runtime_available(&self) -> bool {
        let Ok(s) = self.state.lock() else {
            return false;
        };
        let Some(runner) = &s.runner else {
            return false;
        };
        if !runner.needs_runtime {
            return true;
        }
        rbs_ndi_shm::runtime_exists()
    }

    fn targets(&self) -> Vec<NdiDiscoveredSource> {
        if !self.runtime_available() {
            return Vec::new();
        }
        if self.ensure_helper().is_ok()
            && let Ok(mut s) = self.state.lock()
        {
            if !s.find_active
                && let Some(proc) = &mut s.process
                && proc.send(&StudioToHelper::Find { active: true })
            {
                s.find_active = true;
            }
            return s.found.clone();
        }
        Vec::new()
    }

    fn open(&self, settings: &NdiSettings) -> Result<Box<dyn NdiFeed>, String> {
        self.ensure_helper()?;
        let cap = rbs_ndi_shm::default_picture_capacity(settings.alpha);
        let section = NdiSection::create(cap).map_err(|e| format!("ndi section: {e}"))?;
        let receiver = self.next_receiver.fetch_add(1, Ordering::Relaxed);
        let lost = Arc::new(AtomicBool::new(false));
        {
            let mut s = self
                .state
                .lock()
                .map_err(|_| "ndi supervisor lock poisoned".to_owned())?;
            s.lost_flags.insert(receiver, Arc::clone(&lost));
            s.links.insert(receiver, NdiLinkStatus::default());
            let open_msg = StudioToHelper::Open {
                receiver,
                ndi_name: settings.ndi_name.clone(),
                url_address: settings.url_address.clone(),
                quality: settings.quality,
                sound: settings.sound,
                alpha: settings.alpha,
                section: section.name().to_owned(),
            };
            let ok = s.process.as_mut().is_some_and(|p| p.send(&open_msg));
            if !ok {
                s.record_crash(Instant::now());
                return Err("ndi helper pipe closed".to_owned());
            }
        }
        Ok(Box::new(ShmNdiFeed {
            receiver,
            section,
            state: Arc::clone(&self.state),
            lost,
            last_heartbeat: 0,
            last_beat_at: Instant::now(),
            settings: settings.clone(),
        }))
    }
}

fn reader_thread(stdout: std::process::ChildStdout, state: Arc<Mutex<SharedState>>) {
    let mut reader = BufReader::new(stdout);
    while let Ok(Some(raw)) = read_frame(&mut reader) {
        let Ok(msg) = decode_helper(&raw) else {
            continue;
        };
        let Ok(mut s) = state.lock() else {
            break;
        };
        match msg {
            HelperToStudio::Hello { .. } => {
                s.backoff = BACKOFF_MIN;
                s.next_retry_at = None;
            }
            HelperToStudio::Found { sources } => {
                s.found = sources
                    .into_iter()
                    .map(|src| NdiDiscoveredSource {
                        ndi_name: src.name,
                        url_address: src.url,
                    })
                    .collect();
            }
            HelperToStudio::Opened { receiver, .. } => {
                if let Some(link) = s.links.get_mut(&receiver) {
                    link.connected = true;
                    link.reason = None;
                }
            }
            HelperToStudio::Status {
                receiver,
                connected,
                hx,
                fps,
                bit_rate,
                dropped,
            } => {
                if let Some(link) = s.links.get_mut(&receiver) {
                    link.connected = connected;
                    link.hx = hx;
                    link.fps = fps;
                    link.bit_rate = bit_rate;
                    link.dropped = dropped;
                }
            }
            HelperToStudio::Failed { receiver, reason } => {
                if receiver == 0 {
                    for link in s.links.values_mut() {
                        link.connected = false;
                        link.reason = Some(reason.clone());
                    }
                    for flag in s.lost_flags.values() {
                        flag.store(true, Ordering::Release);
                    }
                } else if let Some(link) = s.links.get_mut(&receiver) {
                    link.connected = false;
                    link.reason = Some(reason);
                }
            }
            HelperToStudio::Resized { .. } => {}
        }
    }
    if let Ok(mut s) = state.lock()
        && s.process.is_some()
    {
        s.record_crash(Instant::now());
    }
}

struct ShmNdiFeed {
    receiver: u64,
    section: NdiSection,
    state: Arc<Mutex<SharedState>>,
    lost: Arc<AtomicBool>,
    last_heartbeat: u64,
    last_beat_at: Instant,
    settings: NdiSettings,
}

impl ShmNdiFeed {
    fn check_heartbeat(&mut self) {
        let beat = self.section.heartbeat();
        if beat != self.last_heartbeat {
            self.last_heartbeat = beat;
            self.last_beat_at = Instant::now();
        } else if self.last_beat_at.elapsed() >= HEARTBEAT_LIMIT {
            self.lost.store(true, Ordering::Release);
            if let Ok(mut s) = self.state.lock() {
                s.record_crash(Instant::now());
            }
        }
    }
}

impl NdiFeed for ShmNdiFeed {
    fn poll_picture(&mut self) -> Option<NdiPictureFrame> {
        self.check_heartbeat();
        let owned = self.section.read_next_picture()?;
        let format = match owned.meta.format {
            PixelLayout::Nv12 => PixelFormat::Nv12,
            PixelLayout::Rgba8 => PixelFormat::Rgba8,
        };
        let color_space = match (owned.meta.format, owned.meta.matrix) {
            (PixelLayout::Rgba8, _) => ColorSpace::SRGB,
            (PixelLayout::Nv12, ColorMatrix::Bt601) => ColorSpace::new(
                ColorPrimaries::Bt709,
                TransferFunction::Bt709,
                MatrixCoefficients::Bt601,
                ColorRange::Limited,
            ),
            (PixelLayout::Nv12, ColorMatrix::Bt709) => ColorSpace::BT709_LIMITED,
        };
        Some(NdiPictureFrame {
            seq: owned.meta.seq,
            timestamp_ns: owned.meta.timestamp_ns,
            width: owned.meta.width,
            height: owned.meta.height,
            stride: owned.meta.stride,
            format,
            color_space,
            aspect_num: owned.meta.aspect_num,
            aspect_den: owned.meta.aspect_den,
            data: owned.data,
        })
    }

    fn poll_sound(&mut self) -> Option<NdiSoundBlock> {
        let owned = self.section.read_next_sound()?;
        Some(NdiSoundBlock {
            seq: owned.meta.seq,
            timestamp_ns: owned.meta.timestamp_ns,
            sample_rate: owned.meta.sample_rate,
            channels: owned.meta.channels,
            frames: owned.meta.frames,
            samples: owned.samples,
        })
    }

    fn set_video_enabled(&mut self, video: bool) {
        if let Ok(mut s) = self.state.lock()
            && let Some(proc) = &mut s.process
        {
            let _ = proc.send(&StudioToHelper::Bandwidth {
                receiver: self.receiver,
                video,
            });
        }
    }

    fn request_restart(&mut self) {
        if let Ok(mut s) = self.state.lock()
            && let Some(proc) = &mut s.process
        {
            let _ = proc.send(&StudioToHelper::Close {
                receiver: self.receiver,
            });
            let _ = proc.send(&StudioToHelper::Open {
                receiver: self.receiver,
                ndi_name: self.settings.ndi_name.clone(),
                url_address: self.settings.url_address.clone(),
                quality: self.settings.quality,
                sound: self.settings.sound,
                alpha: self.settings.alpha,
                section: self.section.name().to_owned(),
            });
        }
    }

    fn is_lost(&self) -> bool {
        self.lost.load(Ordering::Acquire)
    }

    fn link_status(&self) -> NdiLinkStatus {
        self.state
            .lock()
            .ok()
            .and_then(|s| s.links.get(&self.receiver).cloned())
            .unwrap_or_default()
    }
}

impl Drop for ShmNdiFeed {
    fn drop(&mut self) {
        if let Ok(mut s) = self.state.lock() {
            s.lost_flags.remove(&self.receiver);
            s.links.remove(&self.receiver);
            if let Some(proc) = &mut s.process {
                let _ = proc.send(&StudioToHelper::Close {
                    receiver: self.receiver,
                });
            }
        }
    }
}

/// Checks whether the NDI runtime capability (`ndi.runtime`) is present (path test only).
pub fn ndi_runtime_capability() -> bool {
    rbs_ndi_shm::runtime_exists()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crash_budget_stops_after_five_crashes_in_five_minutes_until_retry() {
        let tree = RunnerNdiTree::new(None);
        {
            let mut s = tree.state.lock().expect("lock");
            let now = Instant::now();
            for _ in 0..MAX_CRASHES {
                s.record_crash(now);
            }
            assert!(s.stopped_due_to_crashes);
        }
        assert_eq!(
            tree.open(&NdiSettings::default()).err().as_deref(),
            Some(REASON_HELPER_STOPPED)
        );
        tree.retry();
        assert_eq!(
            tree.open(&NdiSettings::default()).err().as_deref(),
            Some(REASON_RUNTIME_MISSING)
        );
    }

    #[test]
    fn none_runner_reports_runtime_unavailable_and_lists_no_targets() {
        let tree = RunnerNdiTree::new(None);
        assert!(!tree.runtime_available());
        assert!(tree.targets().is_empty());
    }
}
