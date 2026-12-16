//! The cursor track's files and thread (ADR-0247 decisions 5 and 6): one cold thread
//! per recording that wakes every 8 ms and calls [`Track::tick`]; the shapes go to
//! `<master stem>.cursors/` as PNG files. Started and stopped by the studio on its
//! control thread; nothing here runs on a real-time thread.

use std::fs::{self, File};
use std::io::{self, BufWriter};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

use rbs_core::log::Area;
use rbs_core::time::{Clock, Timestamp};
use rbs_cursor::Header;
use rbs_input::{CursorShape, InputMonitor, InputReader, Subscription};

use super::writer::{Place, ShapeStore, Track, TrackStats, WAKE};

/// The cursor file and shapes folder beside a master file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TrackPaths {
    /// `<master stem>.cursor.jsonl`.
    pub file: PathBuf,
    /// `<master stem>.cursors/`.
    pub shapes: PathBuf,
}

impl TrackPaths {
    /// The paths for the master file `master`.
    pub(crate) fn beside(master: &Path) -> Self {
        let stem = master
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let dir = master.parent().unwrap_or(Path::new(""));
        Self {
            file: dir.join(format!("{stem}.cursor.jsonl")),
            shapes: dir.join(format!("{stem}.cursors")),
        }
    }

    /// The cursor file's name, as the manifest's `cursor` key holds it.
    pub(crate) fn file_name(&self) -> String {
        self.file
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

/// Writes each new shape as `<id>.png` (straight-alpha sRGB RGBA) into the folder,
/// creating it on the first shape.
pub(crate) struct PngShapes {
    dir: PathBuf,
}

impl PngShapes {
    pub(crate) fn new(dir: PathBuf) -> Self {
        Self { dir }
    }
}

impl ShapeStore for PngShapes {
    fn save(&mut self, id: &str, shape: &CursorShape) -> io::Result<String> {
        fs::create_dir_all(&self.dir)?;
        let name = format!("{id}.png");
        let file = File::create(self.dir.join(&name))?;
        let mut encoder = png::Encoder::new(BufWriter::new(file), shape.width, shape.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        let mut writer = encoder.write_header().map_err(io::Error::other)?;
        writer
            .write_image_data(&shape.rgba)
            .map_err(io::Error::other)?;
        writer.finish().map_err(io::Error::other)?;
        Ok(name)
    }
}

/// A running cursor track. Dropping it without [`RunningTrack::stop`] also stops it.
pub(crate) struct RunningTrack {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    subscription: Option<Subscription>,
}

impl RunningTrack {
    /// Opens the cursor file and starts the thread `rbs-cursor-track`. `t0` is the
    /// manifest's, `place` maps desktop points to master pixels. The subscription is
    /// held here and dropped at stop.
    pub(crate) fn start(
        paths: &TrackPaths,
        header: &Header,
        t0: Timestamp,
        clock: Arc<dyn Clock>,
        monitor: InputMonitor,
        (subscription, reader): (Subscription, InputReader),
        place: Arc<dyn Place + Send + Sync>,
    ) -> io::Result<Self> {
        let out = BufWriter::new(File::create(&paths.file)?);
        let start = clock.now();
        let track = Track::new(out, header, PngShapes::new(paths.shapes.clone()), t0, start)?;
        let stop = Arc::new(AtomicBool::new(false));
        let thread = std::thread::Builder::new()
            .name("rbs-cursor-track".into())
            .spawn({
                let stop = Arc::clone(&stop);
                move || {
                    run(
                        track,
                        &stop,
                        clock.as_ref(),
                        &monitor,
                        reader,
                        place.as_ref(),
                    )
                }
            })?;
        Ok(Self {
            stop,
            thread: Some(thread),
            subscription: Some(subscription),
        })
    }

    /// Stops the thread after its last tick and flush, then drops the subscription.
    pub(crate) fn stop(mut self) {
        self.halt();
    }

    fn halt(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        self.subscription.take();
    }
}

impl Drop for RunningTrack {
    fn drop(&mut self) {
        self.halt();
    }
}

fn run<W: io::Write, S: ShapeStore>(
    mut track: Track<W, S>,
    stop: &AtomicBool,
    clock: &dyn Clock,
    monitor: &InputMonitor,
    mut reader: InputReader,
    place: &(dyn Place + Send + Sync),
) {
    let mut failed = None;
    while !stop.load(Ordering::Acquire) {
        std::thread::sleep(WAKE);
        if let Err(e) = track.tick(clock.now(), &mut reader, monitor, &place) {
            failed = Some(e.kind());
            break;
        }
    }
    if failed.is_none()
        && let Err(e) = track.tick(clock.now(), &mut reader, monitor, &place)
    {
        failed = Some(e.kind());
    }
    let stats = match track.finish(&place) {
        Ok((_, stats)) => stats,
        Err(e) => {
            failed.get_or_insert(e.kind());
            TrackStats::default()
        }
    };
    match failed {
        None => rbs_core::info!(
            Area::Record,
            "cursor track ended: {} lines, {} gaps, {} shapes, {} positions shown, {} not \
             shown, hidden by the OS {} times",
            stats.lines,
            stats.gaps,
            stats.shapes,
            stats.shown,
            stats.not_shown,
            stats.hidden
        ),
        Some(kind) => rbs_core::warn!(Area::Record, "cursor track stopped writing: {kind:?}"),
    }
}

impl<P: Place + ?Sized> Place for &P {
    fn place(&self, at: rbs_input::DesktopPoint, time: Timestamp) -> super::writer::Placed {
        (**self).place(at, time)
    }
}
