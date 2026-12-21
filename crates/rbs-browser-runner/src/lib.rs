//! Studio side of the browser helper, and the test-double helper (ADR-0109).
//!
//! The binary in this crate is the tree root a real CEF build replaces (ADR-0132
//! decision 1). CEF is a process tree (browser, GPU, renderer, utilities). This
//! process is one executable so tests run without CEF. The studio does not link or
//! load CEF.
//!
//! The studio allocates the frame section before spawn ([`FrameRing::create`]) and
//! names it in `configure`. The helper paints into it and beats its heartbeat. The
//! studio copies the newest frame out on its control thread; dropping the section or
//! the copy never joins the child. A process exit or a lost heartbeat is Unavailable
//! and counts toward back-off.

#![forbid(unsafe_code)]

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rbs_browser_ipc::control::Control;
use rbs_browser_ipc::{
    Configure, GpuShare, HEARTBEAT_PERIOD, MAX_PAYLOAD, encode_configure, heartbeat_lost,
    restart_delay, startup_lost,
};
use rbs_browser_shm::{
    BellPush, Doorbell, FrameRing, OwnedSoundPacket, PopupBox, RingReader, SlotLayout, SoundRing,
};
use rbs_core::log::Area;

mod gpu_gate;

pub use gpu_gate::{FENCE_JUMP, FENCE_WAIT_FRAMES, FenceView, GatePass, GpuGate, IMPORT_FAILURES};

/// How long the studio offers a page's surfaces after the helper's first heartbeat
/// (macOS, ADR-0167 decision 3); then the tree falls back with `open`.
pub const HANDOVER_LIMIT: Duration = Duration::from_secs(5);

/// Where a surface handover stands (ADR-0167 decision 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandoverPoll {
    /// No valid request yet.
    Waiting,
    /// The helper has the surfaces.
    Done,
    /// The handover failed.
    Failed,
}

/// The studio's side of a page's surface handover, polled on the supervisor's pass.
/// Implementations never wait (zero-timeout calls only).
pub trait SurfaceHandover: Send + std::fmt::Debug {
    /// Answers a valid request if one is queued.
    fn poll(&mut self) -> HandoverPoll;
    /// Withdraws the offer (deadline or stop).
    fn close(&mut self);
}

/// A running (or exited) helper as the studio sees it.
#[derive(Debug)]
pub struct HelperChild {
    child: Option<Child>,
    /// Kept open: the helper runs until its stdin closes. Control messages follow
    /// `configure` on it (ADR-0132 decision 8).
    stdin: Option<ChildStdin>,
    ring: FrameRing,
    reader: RingReader,
    /// The helper rings it after each publish; the supervisor waits on it.
    bell: Doorbell,
    /// The fence gate of a GPU page (ADR-0157); `None` on the shared-memory path.
    gate: Option<GpuGate>,
    /// The fence gate failed: the tree falls back to shared memory.
    gpu_failed: bool,
    /// `Configure` carried a GPU block.
    gpu_requested: bool,
    /// The surfaces still on offer (macOS), and the offer's deadline once the helper
    /// has beaten.
    handover: Option<Box<dyn SurfaceHandover>>,
    handover_deadline: Option<Instant>,
    /// The page's sound section, when the studio asked for sound.
    sound: Option<SoundRing>,
    /// The pop-up section, when the studio asked for one (ADR-0278 decision 11).
    popups: Option<Arc<PopupBox>>,
    sound_scratch: Vec<f32>,
    last_beat: u64,
    last_beat_at: Instant,
    /// Studio-owned pixels: the newest frame copied out of the section. Empty until
    /// the first frame.
    pub frame: Vec<u8>,
    /// Width of `frame` once a frame arrived.
    pub width: u32,
    /// Height of `frame` once a frame arrived.
    pub height: u32,
    /// OS monotonic nanoseconds at which the helper painted `frame`; 0 = unknown.
    pub painted: u64,
    /// The helper is not running (exited, killed, or lost its heartbeat).
    pub unavailable: bool,
    /// Exit status once the process ended by itself (`None`: running, killed by the
    /// studio, or ended by a signal).
    pub exit_code: Option<i32>,
    /// Exits counted toward back-off. A live child stays at 0.
    pub attempts: u32,
    /// ADR-0024 delay after `attempts`.
    pub retry_after: Duration,
}

impl HelperChild {
    /// The pop-up section, when the studio asked for one (ADR-0278 decision 11): the
    /// studio's control thread reads it, so it outlives the supervisor's hold.
    pub fn popups(&self) -> Option<Arc<PopupBox>> {
        self.popups.clone()
    }

    /// True when the OS process is still running. Never waits.
    pub fn process_alive(&mut self) -> bool {
        match self.child.as_mut().and_then(|child| child.try_wait().ok()) {
            Some(None) => true,
            Some(Some(status)) => {
                self.exit_code = status.code();
                self.note_exit();
                false
            }
            None => false,
        }
    }

    /// The name of the studio-allocated frame section.
    pub fn frame_name(&self) -> &str {
        self.ring.name()
    }

    /// Gates this page's GPU pictures, painted at `fps`, on `fence` (ADR-0157
    /// decision 2).
    pub fn set_gpu_gate(&mut self, fence: Box<dyn FenceView>, fps: u32) {
        self.gate = Some(GpuGate::new(fence, fps));
    }

    /// Gates this page's pictures without a fence: the helper publishes finished
    /// copies only (macOS, ADR-0167 decision 6). `view` gives the failed imports.
    pub fn set_fenceless_gate(&mut self, view: Box<dyn FenceView>, fps: u32) {
        self.gate = Some(GpuGate::fenceless(view, fps));
    }

    /// Offers the page's surfaces through `handover` until the helper takes them or
    /// [`HANDOVER_LIMIT`] after its first heartbeat (ADR-0167 decision 3).
    pub fn set_handover(&mut self, handover: Box<dyn SurfaceHandover>) {
        self.handover = Some(handover);
        self.handover_deadline = None;
    }

    /// Polls the surface handover. `false` once it failed or ran out of time: the GPU
    /// path ends with reason `open`. Never waits.
    fn poll_handover(&mut self, now: Instant) -> bool {
        let Some(handover) = self.handover.as_mut() else {
            return true;
        };
        match handover.poll() {
            HandoverPoll::Done => {
                self.handover = None;
                return true;
            }
            HandoverPoll::Failed => {}
            HandoverPoll::Waiting => {
                if self.handover_deadline.is_none()
                    && (self.last_beat != 0 || self.ring.heartbeat() != 0)
                {
                    self.handover_deadline = Some(now + HANDOVER_LIMIT);
                }
                if self.handover_deadline.is_none_or(|at| now < at) {
                    return true;
                }
                handover.close();
            }
        }
        self.handover = None;
        false
    }

    /// True when `Configure` carried a GPU block (the helper copies into studio
    /// textures), whether or not a gate was set.
    pub fn gpu_requested(&self) -> bool {
        self.gpu_requested
    }

    /// True on the GPU path.
    pub fn is_gpu(&self) -> bool {
        self.gate.is_some()
    }

    /// True once the fence gate failed (the tree falls back to shared memory).
    pub fn gpu_failed(&self) -> bool {
        self.gpu_failed
    }

    /// A GPU picture whose copy has finished, with its lease held for the caller.
    /// Does not copy pixels. Supervisor thread only; never waits.
    pub fn take_gpu(&mut self, now: Instant) -> Option<rbs_browser_shm::GpuPicture> {
        if !self.poll_handover(now) {
            if let Some(gate) = self.gate.as_mut() {
                gate.release(&self.ring);
            }
            self.gpu_failed = true;
            rbs_core::warn!(
                Area::Browser,
                "browser page falls back to shared memory: open"
            );
            return None;
        }
        let gate = self.gate.as_mut()?;
        match gate.pass(&self.ring, now) {
            GatePass::Ready(picture) => {
                self.width = self.ring.width();
                self.height = self.ring.height();
                self.painted = picture.painted;
                Some(picture)
            }
            GatePass::Nothing => None,
            GatePass::Failed => {
                self.gpu_failed = true;
                let reason = gate.reason().unwrap_or("fence");
                rbs_core::warn!(
                    Area::Browser,
                    "browser page falls back to shared memory: {reason}"
                );
                None
            }
        }
    }

    /// The latest finished GPU picture once more (a page shown again), leased.
    pub fn take_gpu_again(&mut self) -> Option<rbs_browser_shm::GpuPicture> {
        self.gate.as_mut()?.again(&self.ring)
    }

    /// Gives back the leases of the pictures waiting at the fence gate (a stop, an
    /// exit or a fallback).
    pub fn release_gate(&mut self) {
        if let Some(gate) = self.gate.as_mut() {
            gate.release(&self.ring);
        }
    }

    /// Gives back a GPU lease the caller did not hand on.
    pub fn release_gpu(&self, slot: u32) {
        self.ring.lease_sub(slot);
    }

    /// Copies the newest published frame into [`HelperChild::frame`]. Returns true
    /// when a new frame arrived. Control thread only; never waits.
    pub fn refresh(&mut self) -> bool {
        if !self.ring.take_latest(&mut self.reader, &mut self.frame) {
            return false;
        }
        self.width = self.ring.width();
        self.height = self.ring.height();
        self.painted = self.ring.painted(&self.reader);
        true
    }

    /// Calls `each` for every sound packet the helper wrote since the last call, in
    /// order. `each` returns a spare buffer for the next copy, not the packet it
    /// still holds. Control thread only; never waits.
    pub fn read_sound(&mut self, each: impl FnMut(OwnedSoundPacket) -> Vec<f32>) {
        if let Some(sound) = self.sound.as_ref() {
            sound.read_spare(&mut self.sound_scratch, each);
        }
    }

    /// Clears the pending ring before a pass reads the section, so the helper rings
    /// again after its next publish.
    fn rearm_bell(&self) {
        self.ring.rearm_bell();
    }

    /// True when a new picture can come without a ring: a helper without a bell, a
    /// GPU picture waiting for its fence, or a surface handover in progress. The
    /// supervisor then polls at the page rate.
    fn needs_poll(&self) -> bool {
        !self.ring.helper_rings()
            || self.handover.is_some()
            || self.gate.as_ref().is_some_and(GpuGate::waiting)
    }

    /// True when the helper rings the studio's bell after each publish
    /// ([`rbs_browser_shm::bell`]); false for a helper that is polled.
    pub fn helper_rings(&self) -> bool {
        self.ring.helper_rings()
    }

    /// Waits up to `timeout` for the helper's bell or the studio's push. True when
    /// it rang.
    fn wait_bell(&self, timeout: Duration) -> bool {
        self.bell.wait(timeout)
    }

    /// True when the helper has a sound section.
    pub fn has_sound(&self) -> bool {
        self.sound.is_some()
    }

    /// Pixel layout of [`HelperChild::frame`].
    pub fn layout(&self) -> SlotLayout {
        self.ring.layout()
    }

    /// Checks the heartbeat against `now` (the caller's clock). A helper whose counter
    /// has not moved for [`rbs_browser_ipc::HEARTBEAT_LIMIT`] is stopped and counted as
    /// an exit; before its first beat the limit is [`rbs_browser_ipc::STARTUP_LIMIT`]
    /// from spawn. Returns false when the heartbeat was lost.
    pub fn check_heartbeat(&mut self, now: Instant) -> bool {
        let beat = self.ring.heartbeat();
        if beat != self.last_beat {
            self.last_beat = beat;
            self.last_beat_at = now;
            return true;
        }
        let silent = now.saturating_duration_since(self.last_beat_at);
        let lost = if self.last_beat == 0 {
            startup_lost(silent)
        } else {
            heartbeat_lost(silent)
        };
        if lost {
            self.stop();
            self.note_exit();
            return false;
        }
        true
    }

    /// True once the helper beat its heartbeat: its first hello.
    pub fn has_beaten(&self) -> bool {
        self.last_beat != 0 || self.ring.heartbeat() != 0
    }

    /// The engine-level cause of the exit (add-ons spec "Browser engine
    /// consumer"). Meaningful once the helper is unavailable.
    pub fn exit_cause(&self) -> rbs_browser_ipc::exit::Cause {
        rbs_browser_ipc::exit::cause(self.exit_code, self.has_beaten())
    }

    /// Writes a control message (ADR-0132 decision 8); false when stdin is closed or
    /// the write failed. Can wait while the pipe is full, so the studio calls it on
    /// the supervisor thread, never on the control or UI thread.
    pub fn send(&mut self, message: &Control) -> bool {
        let Some(stdin) = self.stdin.as_mut() else {
            return false;
        };
        let bytes = rbs_browser_ipc::control::encode(message);
        stdin.write_all(&bytes).is_ok() && stdin.flush().is_ok()
    }

    /// Frames the helper has published so far.
    pub fn frames_written(&self) -> u64 {
        self.ring.frames_written()
    }

    /// Closes stdin, the helper's stop signal, and gives it `grace` to exit on its
    /// own (an engine removes its temporary profile then); kills it after that. Not
    /// for the render thread: it can wait up to `grace`.
    pub fn close(&mut self, grace: Duration) {
        self.stdin.take();
        if let Some(child) = self.child.as_mut() {
            let deadline = Instant::now() + grace;
            while matches!(child.try_wait(), Ok(None)) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        self.stop();
    }

    /// Kills and reaps the child on the control path. A dead child holds no slot.
    pub fn stop(&mut self) {
        self.stdin.take();
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.unavailable = true;
    }

    /// The studio's frame. Dropping the returned `Vec` does not touch the child.
    pub fn take_frame(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.frame)
    }

    fn note_exit(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.wait();
        }
        if !self.unavailable || self.attempts == 0 {
            self.attempts = self.attempts.max(1);
            self.retry_after = restart_delay(self.attempts);
            self.unavailable = true;
        }
    }
}

impl Drop for HelperChild {
    fn drop(&mut self) {
        self.stdin.take();
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// The child environment that points a CEF runner at an installed engine (add-ons
/// spec "Browser engine consumer"): [`rbs_browser_ipc::runtime::RUNTIME_ENV`] names
/// the runtime directory, and on Linux `LD_LIBRARY_PATH` names its library directory,
/// because release runners have no `rpath` and `libcef.so` is a load-time dependency.
/// Set on the runner child only; every CEF process inherits it.
pub fn runtime_env(runtime: &Path, library_dir: &Path) -> Vec<(OsString, OsString)> {
    let mut env = vec![(
        OsString::from(rbs_browser_ipc::runtime::RUNTIME_ENV),
        runtime.as_os_str().to_owned(),
    )];
    if cfg!(target_os = "linux") {
        env.push((
            OsString::from("LD_LIBRARY_PATH"),
            library_dir.as_os_str().to_owned(),
        ));
    }
    let _ = library_dir;
    env
}

/// Allocates the frame section, and the sound section when `config.sample_rate` is not
/// 0 (the studio takes page sound), then spawns `program` with `configure` on its
/// stdin. Returns at once: frames and exits are seen by later polls. Never panics when
/// the child exits.
pub fn spawn_helper(
    program: &Path,
    args: &[&str],
    config: &Configure,
    layout: SlotLayout,
) -> Result<HelperChild, String> {
    spawn_helper_with_env(program, args, &[], config, layout)
}

/// As [`spawn_helper`], with `env` added to the child's environment (the browser
/// engine's [`rbs_browser_ipc::runtime::RUNTIME_ENV`] and the loader path).
pub fn spawn_helper_with_env(
    program: &Path,
    args: &[&str],
    env: &[(OsString, OsString)],
    config: &Configure,
    layout: SlotLayout,
) -> Result<HelperChild, String> {
    spawn_helper_prepared(program, args, env, config, layout, |_| None)
}

/// As [`spawn_helper_with_env`]. `prepare` runs after the process exists and before
/// `configure` is written, so it can duplicate texture handles into that process.
/// `Some` selects the GPU path for this tree (ADR-0109 decision 8).
pub fn spawn_helper_prepared(
    program: &Path,
    args: &[&str],
    env: &[(OsString, OsString)],
    config: &Configure,
    layout: SlotLayout,
    prepare: impl FnOnce(u32) -> Option<GpuShare>,
) -> Result<HelperChild, String> {
    // The studio owns this section before the process exists (ADR-0109 decision 8).
    let ring = FrameRing::create(config.width, config.height, layout).map_err(|e| e.to_string())?;
    let sound = if config.sample_rate > 0 {
        Some(SoundRing::create().map_err(|e| e.to_string())?)
    } else {
        None
    };
    // A panel's page asks for a pop-up section (ADR-0278 decision 11); a source's
    // page has none and the runner cancels its pop-ups.
    let popups = if config.popups == rbs_browser_ipc::WANT_POPUPS {
        Some(Arc::new(PopupBox::create().map_err(|e| e.to_string())?))
    } else {
        None
    };
    let bell = Doorbell::create(ring.name()).map_err(|e| e.to_string())?;
    let mut configure = config.clone();
    configure.frames = ring.name().to_owned();
    configure.popups = popups
        .as_ref()
        .map_or_else(String::new, |popups| popups.name().to_owned());
    configure.sound = sound
        .as_ref()
        .map_or_else(String::new, |sound| sound.name().to_owned());
    // Unix: the helper's standard output is the bell (Windows: a named event).
    #[cfg(unix)]
    let stdout = bell.child_stdout().map_err(|e| e.to_string())?;
    #[cfg(not(unix))]
    let stdout = Stdio::null();
    let mut command = Command::new(program);
    command
        .args(args)
        .envs(env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::piped())
        .stdout(stdout)
        .stderr(Stdio::piped());
    // The runner is a console program and the studio is not: without this flag Windows
    // opens a console window for every tree, which flashes on screen until it exits.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
        // When RBS runs as administrator the engine would restart itself without
        // elevation and end this process (exit code 38, NORMAL_EXIT_AUTO_DE_ELEVATED),
        // taking our pipes with it. The runner stays in RBS's own session instead.
        command.arg("--do-not-de-elevate");
    }
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    if let Some(stderr) = child.stderr.take() {
        forward_stderr(stderr);
    }
    if let Some(gpu) = prepare(child.id()) {
        // Before `configure`: the helper opens the section only after reading it.
        ring.set_gpu_slots(gpu.count());
        configure.gpu = Some(gpu);
    }
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| "helper stdin was not piped".to_owned())?;
    let _ = stdin.write_all(&encode_configure(&configure));
    let _ = stdin.flush();
    let reader = ring.reader();
    Ok(HelperChild {
        gate: None,
        handover: None,
        handover_deadline: None,
        gpu_failed: false,
        gpu_requested: configure.gpu.is_some(),
        child: Some(child),
        stdin: Some(stdin),
        ring,
        reader,
        bell,
        sound,
        popups,
        sound_scratch: Vec::new(),
        last_beat: 0,
        last_beat_at: Instant::now(),
        frame: Vec::new(),
        painted: 0,
        width: 0,
        height: 0,
        unavailable: false,
        exit_code: None,
        attempts: 0,
        retry_after: Duration::ZERO,
    })
}

/// The longest helper line the studio log takes; the rest is cut.
const MAX_LINE: usize = 1000;

/// Hands the helper tree's standard error to the studio's diagnostics log (ADR-0158,
/// spec `diagnostics-log.md`): the helper's own lines (`rbs-browser-…:`) at Info, the
/// engine's at Debug, both in `Area::Browser`. A thread named `rbs-browser-log` reads
/// them while the helper runs and ends when every process of the tree has closed the
/// pipe; without it the pipe would fill and stop the helper.
fn forward_stderr(stderr: impl Read + Send + 'static) {
    let spawned = std::thread::Builder::new()
        .name("rbs-browser-log".to_owned())
        .spawn(move || {
            use std::io::BufRead;
            let mut reader = std::io::BufReader::new(stderr);
            let mut line = Vec::new();
            loop {
                line.clear();
                match reader.read_until(b'\n', &mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => log_line(&line),
                }
            }
        });
    if let Err(e) = spawned {
        rbs_core::warn!(Area::Browser, "helper output is not logged: {e}");
    }
}

fn log_line(raw: &[u8]) {
    let text = String::from_utf8_lossy(raw);
    let text = text.trim_end();
    if text.is_empty() {
        return;
    }
    let text = match text.char_indices().nth(MAX_LINE) {
        Some((cut, _)) => &text[..cut],
        None => text,
    };
    if text.starts_with("rbs-browser") {
        rbs_core::info!(Area::Browser, "{text}");
    } else {
        rbs_core::debug!(Area::Browser, "helper: {text}");
    }
}

/// How long a stopped helper may take to exit on its own before it is killed.
pub const STOP_GRACE: Duration = Duration::from_secs(1);

fn encode_cause(cause: rbs_browser_ipc::exit::Cause) -> u8 {
    use rbs_browser_ipc::exit::Cause;
    match cause {
        Cause::Other => 0,
        Cause::RuntimeMissing => 1,
        Cause::RuntimeMismatch => 2,
        Cause::GpuFallback => CAUSE_GPU_FALLBACK,
    }
}

/// The supervisor's code for [`rbs_browser_ipc::exit::Cause::GpuFallback`].
const CAUSE_GPU_FALLBACK: u8 = 3;

/// Studio-side supervisor thread for one running helper (ADR-0109 decision 8). It
/// exists only while the source is Active (P13). It waits on the helper's bell
/// ([`rbs_browser_shm::bell`]), and with page sound until the next sound block is
/// due; a helper without a bell is polled at twice the page rate. It copies the
/// newest frame out of the section and hands that buffer to `publish` with its paint
/// time (OS monotonic nanoseconds, 0 = unknown) and whether the frame is new. A page
/// shown again calls `publish` with `fresh` false; the buffer may then be a spare the
/// next copy will overwrite, so the closure republishes the picture it stored. It checks the
/// process and the heartbeat. It never runs on the render thread.
#[derive(Debug)]
pub struct Supervisor {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    exited: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// The cause of the exit, set before `exited` (0 other, 1 missing, 2 mismatch).
    cause: std::sync::Arc<std::sync::atomic::AtomicU8>,
    thread: Option<std::thread::JoinHandle<HelperChild>>,
    /// Control messages for the supervisor thread to write; bounded, so a helper
    /// that stops reading never makes the sender wait.
    outbox: std::sync::mpsc::SyncSender<Control>,
    /// False while the page is a hidden background page (ADR-0149 decision 5).
    shown: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Set when a hidden page is shown again: the supervisor publishes its last
    /// picture once more, since a still page paints nothing new and the studio's
    /// picture node took the old one before it left the schedule.
    republish: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Wakes the supervisor thread while it waits on the bell.
    push: BellPush,
}

/// Control messages that may wait for the supervisor thread.
const OUTBOX: usize = 8;

/// Where the supervisor hands page sound (ADR-0109 decision 6). Runs on the supervisor
/// thread, never on the render or audio thread.
pub trait PageSound: Send + 'static {
    /// First in each poll: the OS monotonic time just read
    /// ([`rbs_browser_shm::os_monotonic_nanos`]), for the edge mapping.
    fn observe(&mut self, os_now: u64);
    /// One packet the helper wrote, in order. Returns a spare buffer for the next
    /// copy. That spare is not the packet's own samples.
    fn packet(&mut self, packet: OwnedSoundPacket) -> Vec<f32>;
    /// Last in each poll, after its packets.
    fn pump(&mut self);
    /// After [`pump`](Self::pump): how long until the next block is due, so the
    /// supervisor reads the sound then and not on a fixed poll. `None`: poll every
    /// [`SOUND_POLL`].
    fn next_due(&self) -> Option<Duration> {
        None
    }
}

/// What the supervisor hands the studio for one poll.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PagePicture {
    /// Shared-memory pixels in the buffer. `fresh` is false when the page was shown
    /// again and has not painted: the studio republishes the picture it kept.
    Bytes {
        /// A new paint, rather than the picture already held.
        fresh: bool,
    },
    /// A studio texture the helper finished copying (its fence has completed). No
    /// pixels in the buffer. The slot's lease is held for the closure, which hands it
    /// to a frame (ADR-0157 decision 4).
    Texture {
        /// GPU slot.
        slot: u32,
        /// Fence value the copy completed at.
        fence: u64,
    },
}

/// How often the supervisor reads page sound when the sound does not say when its
/// next block is due ([`PageSound::next_due`]): often enough that a block is pushed
/// well inside the audio graph's latency.
pub const SOUND_POLL: Duration = Duration::from_millis(5);

/// The longest wait on a helper that rings its bell: the heartbeat, the process and
/// failed GPU imports are checked at least this often.
pub const IDLE_WAIT: Duration = Duration::from_millis(250);

/// How often the supervisor drains and drops a hidden background page's sound
/// (ADR-0149 decision 5): a quarter of the 65 536-sample ring's length at 48 kHz
/// stereo is about 170 ms, so 100 ms keeps the helper from ever finding it full.
pub const HIDDEN_SOUND_DRAIN: Duration = Duration::from_millis(100);

/// How often the supervisor polls a hidden background page without sound: twice per
/// second, as for a page painting once per second.
pub const HIDDEN_POLL: Duration = Duration::from_millis(500);

/// How long a started page may show no picture before the supervisor writes one Warn
/// line (diagnostics log spec, `browser` row): a helper that runs but never paints,
/// such as an engine that cannot draw on this machine, otherwise leaves no trace at
/// the default level. Once per start.
pub const NO_PICTURE_WARN: Duration = Duration::from_secs(15);

impl Supervisor {
    /// Moves `child` onto a new supervisor thread.
    pub fn start(
        child: HelperChild,
        fps: u32,
        publish: impl FnMut(&mut Vec<u8>, u32, u32, u64, PagePicture) + Send + 'static,
    ) -> Result<Self, String> {
        Self::start_inner(child, fps, publish, None)
    }

    /// As [`Supervisor::start`], and hands the page's sound to `sound`. Polls at
    /// least every [`SOUND_POLL`] while the child has a sound section.
    pub fn start_with_sound(
        child: HelperChild,
        fps: u32,
        publish: impl FnMut(&mut Vec<u8>, u32, u32, u64, PagePicture) + Send + 'static,
        sound: Box<dyn PageSound>,
    ) -> Result<Self, String> {
        Self::start_inner(child, fps, publish, Some(sound))
    }

    fn start_inner(
        mut child: HelperChild,
        fps: u32,
        mut publish: impl FnMut(&mut Vec<u8>, u32, u32, u64, PagePicture) + Send + 'static,
        mut sound: Option<Box<dyn PageSound>>,
    ) -> Result<Self, String> {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        let stop = Arc::new(AtomicBool::new(false));
        let exited = Arc::new(AtomicBool::new(false));
        let cause = Arc::new(std::sync::atomic::AtomicU8::new(0));
        let (stop_flag, exited_flag) = (Arc::clone(&stop), Arc::clone(&exited));
        let cause_flag = Arc::clone(&cause);
        let (outbox, inbox) = std::sync::mpsc::sync_channel::<Control>(OUTBOX);
        let shown = Arc::new(AtomicBool::new(true));
        let shown_flag = Arc::clone(&shown);
        let republish = Arc::new(AtomicBool::new(false));
        let republish_flag = Arc::clone(&republish);
        // Without a ring, poll twice per page frame so a new frame waits at most half
        // a period. A ringing helper is passed at most twice as often as that.
        let period = Duration::from_secs(1) / fps.clamp(1, 60) / 2;
        let min_gap = period / 2;
        if !child.has_sound() {
            sound = None;
        }
        let hidden_period = if sound.is_some() {
            HIDDEN_SOUND_DRAIN
        } else {
            HIDDEN_POLL
        };
        let mut was_shown = true;
        let push = child.bell.push();
        let thread = std::thread::Builder::new()
            .name("rbs-browser-supervisor".into())
            .spawn(move || {
                // A control thread, not a real-time one (ADR-0055).
                rbs_crash::report_panics_on_this_thread();
                let mut last_rung = None;
                let mut blank = Some(Instant::now());
                while !stop_flag.load(Ordering::Acquire) {
                    // Before the reads: a publish after this rings again.
                    child.rearm_bell();
                    while let Ok(message) = inbox.try_recv() {
                        child.send(&message);
                    }
                    let shown = shown_flag.load(Ordering::Acquire);
                    if let Some(sound) = sound.as_mut() {
                        if shown && was_shown {
                            sound.observe(rbs_browser_shm::os_monotonic_nanos());
                            child.read_sound(|packet| sound.packet(packet));
                            sound.pump();
                        } else {
                            // Hidden, or shown again just now: drop what the ring
                            // holds, so a shown page plays from the present with no
                            // backlog (ADR-0149 decision 5).
                            child.read_sound(|packet| packet.samples);
                        }
                    }
                    was_shown = shown;
                    // Shown again: the last picture once more, so a page that
                    // paints nothing new still shows (its paint time stays, so it
                    // is due at once).
                    if child.is_gpu() {
                        let again = republish_flag.swap(false, Ordering::AcqRel);
                        let picture = match child.take_gpu(Instant::now()) {
                            Some(p) => Some(p),
                            // A failed tree publishes nothing more.
                            None if again && !child.gpu_failed() => child.take_gpu_again(),
                            None => None,
                        };
                        if let Some(p) = picture {
                            blank = None;
                            publish(
                                &mut child.frame,
                                child.ring.width(),
                                child.ring.height(),
                                p.painted,
                                PagePicture::Texture {
                                    slot: p.slot,
                                    fence: p.fence,
                                },
                            );
                        }
                        if child.gpu_failed() {
                            // The studio starts this page again on shared memory.
                            child.close(STOP_GRACE);
                            cause_flag.store(CAUSE_GPU_FALLBACK, Ordering::Release);
                            exited_flag.store(true, Ordering::Release);
                            break;
                        }
                    } else {
                        let fresh = child.refresh();
                        // Shown again: the last picture once more, so a page that
                        // paints nothing new still shows (its paint time stays, so it
                        // is due at once). `fresh` is false then: the closure republishes
                        // the sink's bytes and does not read `frame`, which may be the
                        // spare buffer waiting for the next section copy.
                        let again = republish_flag.swap(false, Ordering::AcqRel);
                        if fresh || (again && child.width > 0 && child.height > 0) {
                            blank = None;
                            publish(
                                &mut child.frame,
                                child.width,
                                child.height,
                                child.painted,
                                PagePicture::Bytes { fresh },
                            );
                        }
                    }
                    if blank.is_some_and(|since| since.elapsed() >= NO_PICTURE_WARN) {
                        blank = None;
                        rbs_core::warn!(
                            Area::Browser,
                            "a browser page has shown no picture {} s after its helper started",
                            NO_PICTURE_WARN.as_secs()
                        );
                    }
                    if !child.process_alive() || !child.check_heartbeat(Instant::now()) {
                        let cause = child.exit_cause();
                        if cause == rbs_browser_ipc::exit::Cause::GpuFallback {
                            // The helper's reason is in its own line just before.
                            rbs_core::warn!(
                                Area::Browser,
                                "browser page falls back to shared memory: helper"
                            );
                        } else {
                            // Not asked to stop: it crashed, hung or could not start.
                            rbs_core::error!(
                                Area::Browser,
                                "the browser helper exited (code {:?}, {cause:?})",
                                child.exit_code
                            );
                        }
                        cause_flag.store(encode_cause(cause), Ordering::Release);
                        exited_flag.store(true, Ordering::Release);
                        break;
                    }
                    if !shown {
                        std::thread::park_timeout(hidden_period);
                        continue;
                    }
                    let mut timeout = if child.needs_poll() {
                        period
                    } else {
                        IDLE_WAIT
                    };
                    if let Some(sound) = sound.as_ref() {
                        let due = sound.next_due().unwrap_or(SOUND_POLL);
                        timeout = timeout.min(due.min(HIDDEN_SOUND_DRAIN));
                    }
                    if child.wait_bell(timeout) {
                        // An untrusted helper may ring without pause: rung passes
                        // keep a gap. A sound pass in between does not count, so a
                        // page's frames are never held back by its sound.
                        let since = last_rung.map_or(min_gap, |at: Instant| at.elapsed());
                        if since < min_gap {
                            std::thread::sleep(min_gap - since);
                        }
                        last_rung = Some(Instant::now());
                    }
                }
                // The pictures still waiting at the fence gate give their leases back.
                child.release_gate();
                // A stop, not an exit: let the helper shut down cleanly, here and not
                // on the caller's thread.
                if !exited_flag.load(Ordering::Acquire) {
                    child.close(STOP_GRACE);
                }
                child
            })
            .map_err(|error| error.to_string())?;
        Ok(Self {
            stop,
            exited,
            cause,
            thread: Some(thread),
            outbox,
            shown,
            republish,
            push,
        })
    }

    /// Wakes the supervisor thread, whether it waits on the bell or, for a hidden
    /// page, parks. Never waits.
    fn wake(&self) {
        self.push.ring();
        if let Some(thread) = self.thread.as_ref() {
            thread.thread().unpark();
        }
    }

    /// Hides (false) or shows (true) a background page (ADR-0149 decision 5): tells
    /// the helper, which paints once per second while hidden, and has the supervisor
    /// read its frames at that rate and drain and drop its sound every
    /// [`HIDDEN_SOUND_DRAIN`]. Shown again, the sound skips to the present. True when
    /// the helper took the message. Never waits.
    pub fn set_shown(&self, shown: bool) -> bool {
        use std::sync::atomic::Ordering;
        if self.shown.swap(shown, Ordering::AcqRel) == shown {
            return true;
        }
        if shown {
            self.republish.store(true, Ordering::Release);
            // Not after a hidden poll's 500 ms wait.
            self.wake();
        }
        self.send(&Control::Shown(shown))
    }

    /// False while the page is a hidden background page. Never waits.
    pub fn shown(&self) -> bool {
        self.shown.load(std::sync::atomic::Ordering::Acquire)
    }

    /// Queues a control message for the running helper (ADR-0132 decision 8); the
    /// supervisor thread writes it at its next poll. False once the helper stopped or
    /// when `OUTBOX` messages already wait. Never waits.
    pub fn send(&self, message: &Control) -> bool {
        if self.exited() || self.thread.is_none() {
            return false;
        }
        let queued = self.outbox.try_send(message.clone()).is_ok();
        self.wake();
        queued
    }

    /// True once the helper exited or lost its heartbeat. Never waits.
    pub fn exited(&self) -> bool {
        self.exited.load(std::sync::atomic::Ordering::Acquire)
    }

    /// Why the helper exited, once [`Supervisor::exited`] is true. Never waits.
    pub fn exit_cause(&self) -> rbs_browser_ipc::exit::Cause {
        use rbs_browser_ipc::exit::Cause;
        match self.cause.load(std::sync::atomic::Ordering::Acquire) {
            1 => Cause::RuntimeMissing,
            2 => Cause::RuntimeMismatch,
            CAUSE_GPU_FALLBACK => Cause::GpuFallback,
            _ => Cause::Other,
        }
    }

    /// Stops the helper and waits for the thread, up to [`STOP_GRACE`] plus one
    /// poll. Returns the stopped child. Tests and shutdown only.
    pub fn stop(&mut self) -> Option<HelperChild> {
        self.stop.store(true, std::sync::atomic::Ordering::Release);
        self.push.ring();
        let thread = self.thread.take()?;
        thread.thread().unpark();
        let mut child = thread.join().ok()?;
        child.stop();
        Some(child)
    }

    /// Asks the helper to stop and returns at once. The thread closes the helper
    /// (at most [`STOP_GRACE`], then a kill) and ends by itself. Control path.
    pub fn stop_detached(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Release);
        self.push.ring();
        if let Some(thread) = self.thread.take() {
            thread.thread().unpark();
        }
    }
}

impl Drop for Supervisor {
    fn drop(&mut self) {
        self.stop_detached();
    }
}

/// Reads one length-prefixed control message.
pub fn read_message(input: &mut impl Read) -> Result<Vec<u8>, String> {
    let mut len_buf = [0u8; 4];
    input
        .read_exact(&mut len_buf)
        .map_err(|error| error.to_string())?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if len > MAX_PAYLOAD {
        return Err("control message is larger than the cap".into());
    }
    let mut body = vec![0u8; len];
    input
        .read_exact(&mut body)
        .map_err(|error| error.to_string())?;
    let mut message = Vec::with_capacity(4 + len);
    message.extend_from_slice(&len_buf);
    message.extend_from_slice(&body);
    Ok(message)
}

/// How the test-double helper behaves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelperMode {
    /// Paint one frame, beat once, exit.
    Once,
    /// Paint at `fps` and beat until stdin closes.
    Run,
    /// Paint one frame, then stay alive without beating (a hung page).
    Hang,
    /// Paint one frame, then beat until stdin closes without painting again (a still
    /// page, which a browser engine does not paint again).
    Still,
}

/// A fault the test-double helper injects in [`HelperMode::Run`] (WP-H fault
/// injection, ADR-0109 decision 12). The studio must survive each one: a dead or
/// hung helper is Unavailable, a bad value costs only that page's picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HelperFault {
    /// None: a well-behaved helper.
    #[default]
    None,
    /// Abort after this many published pictures, without a clean exit. On the GPU
    /// path the helper first claims the next slot, so it dies holding `WRITING`.
    CrashAfter(u32),
    /// Stop painting and beating after this many published pictures, and stay alive
    /// (a page stuck in script, a hung engine) until stdin closes.
    FreezeAfter(u32),
    /// Publish every GPU picture with this fence value instead of the next one
    /// (`u64::MAX`, 0, a value already published).
    Fence(u64),
}

/// The test-double helper process: a moving bright checker, so a missing CEF page
/// is obvious on Program. Opaque (the helper applies `transparent` = false itself;
/// the studio does no per-frame pass).
pub fn helper_main(mode: HelperMode) -> Result<(), String> {
    helper_main_with(mode, false)
}

/// As [`helper_main`]; with `tone` and a sound section, `Run` also writes a 440 Hz
/// stereo tone at the asked rate (tests only: the app never passes it).
pub fn helper_main_with(mode: HelperMode, tone: bool) -> Result<(), String> {
    helper_main_faulty(mode, tone, HelperFault::None)
}

/// As [`helper_main_with`], injecting `fault` in [`HelperMode::Run`] (tests only).
/// When `configure` names GPU slots, `Run` publishes GPU pictures (no texture
/// exists: the slot protocol and the fence values are what the studio sees) with
/// fence values 1, 2, 3, ... and the shared-memory frame as well.
pub fn helper_main_faulty(mode: HelperMode, tone: bool, fault: HelperFault) -> Result<(), String> {
    helper_main_belled(mode, tone, fault, true)
}

/// As [`helper_main_faulty`]; without `bell` the helper does not ring the studio's
/// bell, as a helper from before the bell, so the studio polls (tests only).
pub fn helper_main_belled(
    mode: HelperMode,
    tone: bool,
    fault: HelperFault,
    bell: bool,
) -> Result<(), String> {
    let mut stdin = std::io::stdin();
    let raw = read_message(&mut stdin)?;
    let config = rbs_browser_ipc::decode_configure(&raw).ok_or_else(|| "configure".to_owned())?;
    let ring = FrameRing::open(&config.frames, config.width, config.height)
        .map_err(|error| error.to_string())?;
    if bell && let Some(bell) = rbs_browser_shm::HelperBell::open(&config.frames) {
        ring.attach_bell(&bell);
    }
    let mut writer = ring.writer();
    let width = config.width as usize;
    let mut shift = 0usize;
    // The count and code of the last control message, shown in the first pixel once
    // one arrived, so tests can see it.
    let mut mark = [0u8; 2];
    let mut paint = |shift: usize, mark: [u8; 2]| {
        ring.publish_with(&mut writer, |rgba| {
            checker(rgba, width, shift);
            if mark[0] == 0 {
                return;
            }
            if let Some(first) = rgba.get_mut(..4) {
                first.copy_from_slice(&[mark[0], mark[1], 0, 255]);
            }
        });
    };
    paint(shift, mark);
    ring.beat();
    match mode {
        HelperMode::Once => Ok(()),
        HelperMode::Hang => {
            let mut rest = [0u8; 1];
            let _ = stdin.read(&mut rest);
            Ok(())
        }
        HelperMode::Still => {
            // Beats while stdin is open; never paints again.
            let (closed_tx, closed_rx) = std::sync::mpsc::channel::<()>();
            std::thread::spawn(move || {
                while rbs_browser_ipc::control::read(&mut stdin).is_ok() {}
                let _ = closed_tx.send(());
            });
            while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) =
                closed_rx.recv_timeout(HEARTBEAT_PERIOD / 2)
            {
                ring.beat();
            }
            Ok(())
        }
        HelperMode::Run => {
            // `None` when stdin closed: the stop signal.
            let (closed_tx, closed_rx) = std::sync::mpsc::channel::<Option<Control>>();
            std::thread::spawn(move || {
                loop {
                    match rbs_browser_ipc::control::read(&mut stdin) {
                        Ok(Some(message)) => {
                            if closed_tx.send(Some(message)).is_err() {
                                return;
                            }
                        }
                        Ok(None) => {}
                        Err(_) => break,
                    }
                }
                let _ = closed_tx.send(None);
            });
            let mut count = 0u8;
            let period = Duration::from_secs(1) / config.fps.clamp(1, 60);
            let mut since_beat = Duration::ZERO;
            let mut tone = (tone && !config.sound.is_empty())
                .then(|| SoundRing::open(&config.sound).ok())
                .flatten()
                .map(|ring| Tone::new(ring, config.sample_rate.max(8_000)));
            let gpu = config.gpu.is_some() && ring.gpu_slots() > 0;
            let mut published = 1u32;
            let mut fence = 0u64;
            loop {
                match closed_rx.recv_timeout(period) {
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                    Ok(Some(message)) => {
                        count = count.wrapping_add(1).max(1);
                        mark = [count, control_mark(&message)];
                    }
                    _ => return Ok(()),
                }
                match fault {
                    HelperFault::CrashAfter(n) if published >= n => {
                        if gpu {
                            // Dies holding `WRITING` on the slot it claimed.
                            let _ = ring.claim_gpu();
                        }
                        std::process::abort();
                    }
                    HelperFault::FreezeAfter(n) if published >= n => {
                        // Alive, silent: no paint, no beat, until stdin closes.
                        while let Ok(Some(_)) = closed_rx.recv() {}
                        return Ok(());
                    }
                    _ => {}
                }
                if let Some(tone) = tone.as_mut() {
                    tone.write(rbs_browser_shm::os_monotonic_nanos());
                }
                shift = shift.wrapping_add(4);
                paint(shift, mark);
                if gpu && let Some(slot) = ring.claim_gpu() {
                    fence += 1;
                    let value = match fault {
                        HelperFault::Fence(value) => value,
                        _ => fence,
                    };
                    ring.publish_gpu(slot, value);
                }
                published = published.saturating_add(1);
                since_beat += period;
                if since_beat >= HEARTBEAT_PERIOD / 2 {
                    ring.beat();
                    since_beat = Duration::ZERO;
                }
            }
        }
    }
}

/// The test double's page sound: a continuous 440 Hz sine, written in packets that
/// cover the OS time since the last one.
struct Tone {
    ring: SoundRing,
    rate: u32,
    /// OS time of the next frame to write; 0 before the first packet.
    next_os: u64,
    frame: u64,
    left: Vec<f32>,
}

impl Tone {
    fn new(ring: SoundRing, rate: u32) -> Self {
        Self {
            ring,
            rate,
            next_os: 0,
            frame: 0,
            left: Vec::new(),
        }
    }

    fn write(&mut self, os_now: u64) {
        if self.next_os == 0 {
            // Start 10 ms back, so the first packet has sound in it.
            self.next_os = os_now.saturating_sub(10_000_000);
        }
        let due = os_now.saturating_sub(self.next_os);
        let frames = (u128::from(due) * u128::from(self.rate) / 1_000_000_000) as usize;
        if frames == 0 {
            return;
        }
        self.left.clear();
        let step = std::f64::consts::TAU * 440.0 / f64::from(self.rate);
        self.left.extend(
            (0..frames as u64).map(|i| (0.25 * ((self.frame + i) as f64 * step).sin()) as f32),
        );
        self.ring
            .write_planar(self.next_os, self.rate, &[&self.left, &self.left], frames);
        self.frame += frames as u64;
        self.next_os += (frames as u128 * 1_000_000_000 / u128::from(self.rate)) as u64;
    }
}

/// The test double's code for a control message in its first pixel's green byte.
pub fn control_mark(message: &Control) -> u8 {
    match message {
        Control::Reload {
            bypass_cache: false,
        } => 1,
        Control::Reload { bypass_cache: true } => 2,
        Control::RunScript(None) => 3,
        Control::RunScript(Some(_)) => 4,
        Control::Page(_) => 5,
        Control::Input(_) => 6,
        Control::Shown(false) => 7,
        Control::Shown(true) => 8,
    }
}

fn checker(rgba: &mut [u8], width: usize, shift: usize) {
    for (index, pixel) in rgba.chunks_exact_mut(4).enumerate() {
        let x = index % width.max(1) + shift;
        let y = index / width.max(1);
        let light = ((x / 32) + (y / 32)).is_multiple_of(2);
        let (r, g, b) = if light { (40, 180, 255) } else { (20, 40, 120) };
        pixel.copy_from_slice(&[r, g, b, 255]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_checker_is_opaque_and_bright() {
        let mut rgba = vec![0u8; 2 * 2 * 4];
        checker(&mut rgba, 2, 0);
        assert_eq!(&rgba[..4], &[40, 180, 255, 255]);
        assert!(rgba.chunks_exact(4).all(|p| p[3] == 255));
    }
}
