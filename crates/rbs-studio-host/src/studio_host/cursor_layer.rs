//! The cursor layer made when a recording stops (ADR-0247 decision 9): a worker
//! thread reads the finished cursor file, renders `<master stem>.cursor.mov` with
//! the MOV muxer, adds its `cursor-layer` entry to the manifest and writes the
//! editor project again so the layer has its lane. Nothing runs while no layer is
//! being made (P13). The render waits while a recording, a stream or the replay
//! buffer is live, and stops when asked (quit), removing its partial file.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use rbs_core::log::Area;
use rbs_cursor_render::{Control, Layer, LayerJob, RenderError, Rendered, Style};

use super::{Host, Msg, Update};

/// How long the paused render sleeps between looks at the live flag. The worker is
/// a cold thread; this is not a timing the result depends on.
const PAUSED_LOOK: Duration = Duration::from_millis(250);

/// What the window hears about a layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CursorLayerUpdate {
    /// A layer for the master `file` started.
    Started {
        /// The master's file name.
        file: String,
    },
    /// How far it is, in whole percent; sent when the percent changes.
    Progress(u32),
    /// It finished: the layer file, or why not (stopped or failed).
    Done(Result<PathBuf, String>),
}

/// The layer being made, if one is.
#[derive(Default)]
pub(super) struct CursorLayers {
    running: Option<Running>,
}

struct Running {
    gate: Arc<Gate>,
    handle: std::thread::JoinHandle<()>,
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

    /// Whether the outputs are live: the render waits while they are.
    pub(super) fn set_live(&self, live: bool) {
        if let Some(r) = &self.running
            && r.gate.live.swap(live, Ordering::AcqRel) != live
            && !live
        {
            r.handle.thread().unpark();
        }
    }

    /// Stops the render (Quit anyway); the worker removes the partial file and
    /// reports `Done(Err)`.
    pub(super) fn stop(&self) {
        if let Some(r) = &self.running {
            r.gate.stop.store(true, Ordering::Release);
            r.handle.thread().unpark();
        }
    }

    /// The worker reported: it is gone.
    ///
    /// Dropping the host (quit) stops a render still running and waits for its
    /// worker, which removes the partial file within a few pictures; the layer is
    /// then owed and found again later (ADR-0247 decision 9, Quit anyway).
    fn finished(&mut self) {
        if let Some(r) = self.running.take() {
            let _ = r.handle.join();
        }
    }
}

impl Drop for CursorLayers {
    fn drop(&mut self) {
        self.stop();
        self.finished();
    }
}

/// The inputs of one render, taken from the stopped recording.
#[derive(Clone)]
pub(super) struct LayerOrder {
    pub(super) dir: PathBuf,
    pub(super) manifest_name: String,
    pub(super) manifest: rbs_manifest::RecordingManifest,
    pub(super) project: Option<rbs_project::Format>,
    pub(super) pause_markers: bool,
}

impl Host {
    /// Starts the layer of a stopped recording, when the setting asks for one. One
    /// at a time: a second stop while one renders leaves its layer owed (found
    /// again later, ADR-0247 decision 9).
    /// `order` comes back when no layer starts, so the stop writes its editor
    /// project itself.
    pub(super) fn start_cursor_layer(
        &mut self,
        order: LayerOrder,
        notify: &dyn Fn(Update),
    ) -> Option<LayerOrder> {
        if !self.recording.cursor_render_at_stop || self.cursor_layers.running.is_some() {
            return Some(order);
        }
        let job = match LayerJob::of(&order.dir, &order.manifest) {
            Ok(job) => job,
            Err(e) => {
                rbs_core::warn!(Area::Record, "cursor layer not made: {e}");
                return Some(order);
            }
        };
        let Some(factory) = self
            .adapters
            .muxer_with(rbs_core::media::ContainerId::Mov, "mov.png")
        else {
            rbs_core::warn!(
                Area::Record,
                "cursor layer not made: no MOV muxer takes PNG"
            );
            return Some(order);
        };
        let gate = Arc::new(Gate {
            inbox: std::sync::Weak::clone(&self.inbox),
            ..Gate::default()
        });
        gate.live.store(self.outputs_live(), Ordering::Release);
        let inbox = std::sync::Weak::clone(&self.inbox);
        let worker = Arc::clone(&gate);
        let master = job.master.clone();
        let taken = order.clone();
        let spawned = std::thread::Builder::new()
            .name("rbs-cursor-layer".into())
            .spawn(move || {
                let write = |layer: &mut Layer, path: &std::path::Path, gate: &Gate| {
                    rbs_cursor_render::render_to_file(layer, factory.as_ref(), path, gate)
                };
                let result = render(&job, &taken, write, worker.as_ref());
                if let Some(tx) = inbox.upgrade() {
                    let _ = tx.send(Msg::CursorLayerDone(result));
                }
            });
        match spawned {
            Ok(handle) => {
                rbs_core::info!(Area::Record, "cursor layer started");
                self.cursor_layers.running = Some(Running { gate, handle });
                notify(Update::CursorLayer(CursorLayerUpdate::Started {
                    file: master,
                }));
                None
            }
            Err(e) => {
                rbs_core::warn!(Area::Record, "cursor layer worker did not start: {e}");
                Some(order)
            }
        }
    }

    /// The worker finished.
    pub(super) fn cursor_layer_done(
        &mut self,
        result: Result<PathBuf, String>,
        notify: &dyn Fn(Update),
    ) {
        self.cursor_layers.finished();
        match &result {
            Ok(_) => rbs_core::info!(Area::Record, "cursor layer done"),
            Err(why) => rbs_core::warn!(Area::Record, "cursor layer not made: {why}"),
        }
        notify(Update::CursorLayer(CursorLayerUpdate::Done(result)));
    }

    /// A recording, a stream or the replay buffer is live.
    pub(super) fn outputs_live(&self) -> bool {
        self.any_recording() || self.any_streaming() || self.studio.replay_armed()
    }
}

/// The worker: render, then the manifest entry, then the editor project, which the
/// stop left to it so the layer has its lane. The project is written whatever the
/// render's outcome; a stopped or failed render leaves it without the lane.
fn render(
    job: &LayerJob,
    order: &LayerOrder,
    write: impl FnOnce(&mut Layer, &std::path::Path, &Gate) -> Result<Rendered, RenderError>,
    gate: &Gate,
) -> Result<PathBuf, String> {
    let made = make(job, order, write, gate);
    if let Some(format) = order.project {
        let mut options = rbs_project::Options::default();
        options.pause_markers = order.pause_markers;
        if let Err(e) =
            rbs_project::export_with(&order.dir, &order.manifest_name, format, false, options)
        {
            rbs_core::warn!(Area::Record, "editor project after the cursor layer: {e}");
            if made.is_ok() {
                return Err(format!(
                    "The cursor layer was made but the editor project was not written: {e}"
                ));
            }
        }
    }
    made
}

fn make(
    job: &LayerJob,
    order: &LayerOrder,
    write: impl FnOnce(&mut Layer, &std::path::Path, &Gate) -> Result<Rendered, RenderError>,
    gate: &Gate,
) -> Result<PathBuf, String> {
    let mut layer = job
        .load(Style::default())
        .map_err(|e| format!("The cursor layer was not made: {e}"))?;
    let rendered = write(&mut layer, &job.out, gate)
        .map_err(|e| format!("The cursor layer was not made: {e}"))?;
    let mut manifest = order.manifest.clone();
    manifest.files.push(job.entry(&rendered));
    rbs_manifest::write(&order.dir, &order.manifest_name, &manifest)
        .map_err(|e| format!("The cursor layer was made but not listed in the manifest: {e}"))?;
    Ok(job.out.clone())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::Ordering;

    use rbs_cursor_render::Control;

    use super::Gate;

    #[test]
    fn the_gate_reports_progress_in_per_mille_and_stops_when_asked() {
        let gate = Gate::default();
        gate.progress(1, 4);
        assert_eq!(gate.per_mille.load(Ordering::Relaxed), 250);
        gate.progress(9, 0);
        assert_eq!(gate.per_mille.load(Ordering::Relaxed), 1000);
        assert!(gate.keep_going());
        gate.stop.store(true, Ordering::Release);
        assert!(!gate.keep_going());
    }

    #[test]
    fn a_live_output_holds_the_render_until_it_ends() {
        let gate = Arc::new(Gate::default());
        gate.live.store(true, Ordering::Release);
        let worker = Arc::clone(&gate);
        let handle = std::thread::spawn(move || worker.keep_going());
        // The worker waits; ending the output lets it go on (no sleep for timing:
        // the join is the condition, its bound is the test runner's).
        gate.live.store(false, Ordering::Release);
        handle.thread().unpark();
        assert!(handle.join().unwrap_or(false));
    }
}
