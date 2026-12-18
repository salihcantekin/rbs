//! The cursor layer of a recording (ADR-0247 decision 9): a worker thread reads the
//! finished cursor file, renders `<master stem>.cursor.mov` with the MOV muxer, adds
//! its `cursor-layer` entry to the manifest and writes the editor project again so
//! the layer has its lane. Layers are made one at a time, in the order they were
//! asked for (a stop, `recording.render_cursor`, an owed layer); nothing runs while
//! none is asked for (P13). The worker runs in the background thread class, waits
//! while a recording, a stream or the replay buffer is live, and stops when asked
//! (quit), removing its partial file.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use rbs_core::log::Area;
use rbs_cursor_render::{Control, Layer, LayerJob, RenderError, Rendered, Style};

use super::{Host, Msg, Update};

mod owed;

/// How long the paused render sleeps between looks at the live flag. The worker is
/// a cold thread; this is not a timing the result depends on.
const PAUSED_LOOK: Duration = Duration::from_millis(250);

/// What the window hears about cursor layers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CursorLayerUpdate {
    /// A layer for the master `file` started.
    Started {
        /// The master's file name.
        file: String,
    },
    /// How far it is, in whole percent; sent when the percent changes.
    Progress(u32),
    /// The layer being made waits while an output is live (`true`), or goes on
    /// (`false`).
    Waiting(bool),
    /// It finished: the layer file, or why not (stopped or failed).
    Done(Result<PathBuf, String>),
    /// The recordings whose layer is owed and not yet asked for, newest first, as
    /// `recording.render_cursor` names them; empty: none (the offer goes).
    Owed(Vec<String>),
}

/// The layers being made and asked for, and the owed ones found.
#[derive(Default)]
pub(super) struct CursorLayers {
    running: Option<Running>,
    queue: VecDeque<Queued>,
    /// Owed layers found in the recordings folder and not asked for yet.
    owed: Vec<String>,
    /// Whether the owed search ran once since the feature was turned on.
    searched: bool,
}

struct Running {
    gate: Arc<Gate>,
    handle: std::thread::JoinHandle<()>,
    out: PathBuf,
    /// The name the owed list knows it by, when it was asked for by name.
    name: Option<String>,
    waiting: bool,
}

/// A layer asked for and not started yet.
struct Queued {
    job: LayerJob,
    order: LayerOrder,
    name: Option<String>,
}

/// What the worker and the control thread share: the stop and live flags and the
/// progress in per mille. Each new whole percent goes to the control thread as a
/// message, which also wakes it.
#[derive(Default)]
struct Gate {
    stop: AtomicBool,
    live: AtomicBool,
    per_mille: AtomicU32,
    inbox: std::sync::Weak<super::control_out::ControlOut>,
}

impl Control for Gate {
    fn keep_going(&self) -> bool {
        while self.live.load(Ordering::Acquire) && !self.stop.load(Ordering::Acquire) {
            std::thread::park_timeout(PAUSED_LOOK);
        }
        !self.stop.load(Ordering::Acquire)
    }

    fn progress(&self, done: u64, total: u64) {
        let p = (done.saturating_mul(1000) / total.max(1)).min(1000) as u32;
        let was = self.per_mille.swap(p, Ordering::Relaxed);
        if p / 10 != was / 10
            && let Some(tx) = self.inbox.upgrade()
        {
            let _ = tx.send(Msg::CursorLayerProgress(p / 10));
        }
    }
}

impl CursorLayers {
    /// A layer is being made; its progress in per mille.
    pub(super) fn progress(&self) -> Option<u32> {
        self.running
            .as_ref()
            .map(|r| r.gate.per_mille.load(Ordering::Relaxed))
    }

    /// Whether the outputs are live: the render waits while they are. Returns the
    /// new waiting state when it changed.
    pub(super) fn set_live(&mut self, live: bool) -> Option<bool> {
        let r = self.running.as_mut()?;
        r.gate.live.store(live, Ordering::Release);
        if !live {
            r.handle.thread().unpark();
        }
        (r.waiting != live).then(|| {
            r.waiting = live;
            live
        })
    }

    /// Stops the render (Quit anyway); the worker removes the partial file and
    /// reports `Done(Err)`.
    pub(super) fn stop(&self) {
        if let Some(r) = &self.running {
            r.gate.stop.store(true, Ordering::Release);
            r.handle.thread().unpark();
        }
    }

    /// Whether the layer file `out` is being made or waits to be.
    fn asked(&self, out: &std::path::Path) -> bool {
        self.running.as_ref().is_some_and(|r| r.out == out)
            || self.queue.iter().any(|q| q.job.out == out)
    }

    /// The owed layers not asked for yet.
    fn offer(&self) -> Vec<String> {
        self.owed.clone()
    }

    /// The worker reported: it is gone.
    ///
    /// Dropping the host (quit) stops a render still running and waits for its
    /// worker, which removes the partial file within a few pictures; the layer is
    /// then owed and found again later (ADR-0247 decision 9, Quit anyway).
    /// Returns the name it was asked for by, if any.
    fn finished(&mut self) -> Option<String> {
        let Running { handle, name, .. } = self.running.take()?;
        let _ = handle.join();
        name
    }
}

impl Drop for CursorLayers {
    /// Quit: the running layer stops (owed, found again at the next start); a layer
    /// still waiting gets the editor project its stop left to it, without the lane,
    /// so the take is not left without one.
    fn drop(&mut self) {
        self.stop();
        if let Some(r) = self.running.take() {
            let _ = r.handle.join();
        }
        for q in self.queue.drain(..) {
            write_project(&q.order);
        }
    }
}

/// The inputs of one render, taken from the stopped recording or read from its
/// manifest.
#[derive(Clone)]
pub(super) struct LayerOrder {
    pub(super) dir: PathBuf,
    pub(super) manifest_name: String,
    pub(super) manifest: rbs_manifest::RecordingManifest,
    pub(super) project: Option<rbs_project::Format>,
    pub(super) pause_markers: bool,
    /// The cursor's size in the layer, as a factor (1 is the recorded size).
    pub(super) size: f32,
}

impl Host {
    /// Asks for the layer of a stopped recording, when the setting asks for one; it
    /// starts at once or after the layers asked for before it.
    /// `order` comes back when no layer is asked for, so the stop writes its editor
    /// project itself.
    pub(super) fn start_cursor_layer(
        &mut self,
        mut order: LayerOrder,
        notify: &dyn Fn(Update),
    ) -> Option<LayerOrder> {
        if !self.recording.cursor_render_at_stop {
            return Some(order);
        }
        let job = match LayerJob::of(&order.dir, &order.manifest) {
            Ok(job) => job,
            Err(e) => {
                rbs_core::warn!(Area::Record, "cursor layer not made: {e}");
                return Some(order);
            }
        };
        if !self.has_layer_muxer() {
            rbs_core::warn!(
                Area::Record,
                "cursor layer not made: no MOV muxer takes PNG"
            );
            return Some(order);
        }
        order.size = size_factor(self.recording.cursor_layer_size);
        self.cursor_layers.queue.push_back(Queued {
            job,
            order,
            name: None,
        });
        self.next_cursor_layer(notify);
        None
    }

    /// Whether this build has a MOV muxer that takes PNG samples.
    pub(super) fn has_layer_muxer(&self) -> bool {
        self.adapters
            .muxer_with(rbs_core::media::ContainerId::Mov, "mov.png")
            .is_some()
    }

    /// Starts the next layer asked for, when none is being made.
    fn next_cursor_layer(&mut self, notify: &dyn Fn(Update)) {
        while self.cursor_layers.running.is_none() {
            let Some(q) = self.cursor_layers.queue.pop_front() else {
                return;
            };
            let Some(factory) = self
                .adapters
                .muxer_with(rbs_core::media::ContainerId::Mov, "mov.png")
            else {
                write_project(&q.order);
                continue;
            };
            let gate = Arc::new(Gate {
                inbox: std::sync::Weak::clone(&self.inbox),
                ..Gate::default()
            });
            let live = self.outputs_live();
            gate.live.store(live, Ordering::Release);
            let inbox = std::sync::Weak::clone(&self.inbox);
            let worker = Arc::clone(&gate);
            let policy = self.seams.thread_policy.clone();
            let master = q.job.master.clone();
            let out = q.job.out.clone();
            let (job, order) = (q.job, q.order);
            // Kept for a worker that does not start: its stop left the project to it.
            let fallback = order.clone();
            let spawned = std::thread::Builder::new()
                .name("rbs-cursor-layer".into())
                .spawn(move || {
                    // The background class (ADR-0247 decision 9); without a policy or
                    // when it is refused, the default class.
                    let _class = policy.and_then(|p| {
                        p.0.enter(&rbs_core::thread::ThreadRequest::new(
                            "rbs-cursor-layer",
                            rbs_core::thread::ThreadClass::Background,
                        ))
                        .ok()
                    });
                    let write = |layer: &mut Layer, path: &std::path::Path, gate: &Gate| {
                        rbs_cursor_render::render_to_file(layer, factory.as_ref(), path, gate)
                    };
                    let result = render(&job, &order, write, worker.as_ref());
                    if let Some(tx) = inbox.upgrade() {
                        let _ = tx.send(Msg::CursorLayerDone(result));
                    }
                });
            match spawned {
                Ok(handle) => {
                    rbs_core::info!(Area::Record, "cursor layer started");
                    self.cursor_layers.running = Some(Running {
                        gate,
                        handle,
                        out,
                        name: q.name,
                        waiting: live,
                    });
                    notify(Update::CursorLayer(CursorLayerUpdate::Started {
                        file: master,
                    }));
                    if live {
                        notify(Update::CursorLayer(CursorLayerUpdate::Waiting(true)));
                    }
                }
                Err(e) => {
                    rbs_core::warn!(Area::Record, "cursor layer worker did not start: {e}");
                    // The thread never ran: the project its stop left to it.
                    write_project(&fallback);
                }
            }
        }
    }

    /// The worker finished; the next layer asked for starts.
    pub(super) fn cursor_layer_done(
        &mut self,
        result: Result<PathBuf, String>,
        notify: &dyn Fn(Update),
    ) {
        let done = self.cursor_layers.finished();
        match &result {
            Ok(_) => rbs_core::info!(Area::Record, "cursor layer done"),
            Err(why) => rbs_core::warn!(Area::Record, "cursor layer not made: {why}"),
        }
        notify(Update::CursorLayer(CursorLayerUpdate::Done(result)));
        if let Some(name) = done {
            // A layer asked for by name and not made stays owed on disk: the next
            // search finds it again; it is not offered again in this run.
            self.cursor_layers.owed.retain(|n| *n != name);
        }
        self.next_cursor_layer(notify);
    }

    /// A recording, a stream or the replay buffer is live.
    pub(super) fn outputs_live(&self) -> bool {
        self.any_recording() || self.any_streaming() || self.studio.replay_armed()
    }
}

/// The cursor size the layer draws for a percent.
pub(super) fn size_factor(percent: u32) -> f32 {
    percent as f32 / 100.0
}

/// The worker: render, then the manifest entry, then the editor project, which the
/// stop left to it so the layer has its lane. The project is written whatever the
/// render's outcome; a stopped or failed render leaves it without the lane. Only
/// when all of it succeeded are the files that served to make the layer removed
/// (ADR-0255).
fn render(
    job: &LayerJob,
    order: &LayerOrder,
    write: impl FnOnce(&mut Layer, &std::path::Path, &Gate) -> Result<Rendered, RenderError>,
    gate: &Gate,
) -> Result<PathBuf, String> {
    let made = make(job, order, write, gate);
    if let Some(e) = write_project(order) {
        if let Ok((_, keep)) = &made {
            // The layer is made and listed; the kept manifest lets the project
            // be exported again, so the cursor data still goes (ADR-0255).
            clean_up(job, order, *keep);
            return Err(format!(
                "The cursor layer was made but the editor project was not written: {e}"
            ));
        }
    }
    let (out, keep_manifest) = made?;
    clean_up(job, order, keep_manifest);
    Ok(out)
}

/// Writes the order's editor project, when it asks for one; the error, logged.
fn write_project(order: &LayerOrder) -> Option<rbs_project::ProjectError> {
    let format = order.project?;
    let mut options = rbs_project::Options::default();
    options.pause_markers = order.pause_markers;
    let e =
        rbs_project::export_with(&order.dir, &order.manifest_name, format, false, options).err()?;
    rbs_core::warn!(Area::Record, "editor project after the cursor layer: {e}");
    Some(e)
}

/// Removes the shape PNGs the cursor file names, then the empty shapes folder, the
/// cursor file and, when it carries nothing else, the manifest (ADR-0255). Run
/// after every made layer. A removal that fails is logged and left.
fn clean_up(job: &LayerJob, order: &LayerOrder, keep_manifest: bool) {
    let mut gone: Vec<std::io::Result<()>> = match job.shape_files() {
        Ok(files) => files.iter().map(std::fs::remove_file).collect(),
        Err(e) => vec![Err(std::io::Error::other(e.to_string()))],
    };
    gone.push(std::fs::remove_dir(&job.shapes));
    gone.push(std::fs::remove_file(&job.cursor_file));
    if !keep_manifest {
        gone.push(std::fs::remove_file(order.dir.join(&order.manifest_name)));
    }
    for e in gone.into_iter().filter_map(Result::err) {
        rbs_core::warn!(Area::Record, "cursor data not removed: {e}");
    }
}

/// Whether the manifest carries more than the layer needs: an editor project, a
/// marker or a file besides the master and the layer (ADR-0255 decision 2).
fn keeps_manifest(manifest: &rbs_manifest::RecordingManifest, project: bool) -> bool {
    project
        || !manifest.markers.is_empty()
        || manifest
            .files
            .iter()
            .any(|f| f.role != "master" && f.role != rbs_manifest::CURSOR_LAYER)
}

fn make(
    job: &LayerJob,
    order: &LayerOrder,
    write: impl FnOnce(&mut Layer, &std::path::Path, &Gate) -> Result<Rendered, RenderError>,
    gate: &Gate,
) -> Result<(PathBuf, bool), String> {
    let mut layer = job
        .load(Style {
            size: order.size,
            ..Style::default()
        })
        .map_err(|e| format!("The cursor layer was not made: {e}"))?;
    let rendered = write(&mut layer, &job.out, gate)
        .map_err(|e| format!("The cursor layer was not made: {e}"))?;
    let mut manifest = order.manifest.clone();
    manifest.files.push(job.entry(&rendered));
    let keep = keeps_manifest(&manifest, order.project.is_some());
    if keep {
        // The cursor file goes after the render (ADR-0255): no reader looks for it.
        for f in manifest.files.iter_mut().filter(|f| f.role == "master") {
            f.cursor = None;
        }
    }
    rbs_manifest::write(&order.dir, &order.manifest_name, &manifest)
        .map_err(|e| format!("The cursor layer was made but not listed in the manifest: {e}"))?;
    Ok((job.out.clone(), keep))
}

#[cfg(test)]
mod tests;
