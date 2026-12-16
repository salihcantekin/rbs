//! A recording's cursor layer: finding it in the manifest, loading the cursor file
//! and its shapes, and the manifest entry of the finished layer.

use std::fmt;
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use rbs_cursor::ReadError;
use rbs_manifest::{CURSOR_LAYER, FileTiming, ManifestFile, Picture, RecordingManifest};

use crate::clock::FileClock;
use crate::draw::Image;
use crate::layer::{Layer, LayerSize};
use crate::style::Style;
use crate::timeline::Timeline;
use crate::write::Rendered;

/// What the cursor file is named after: `<master stem>.cursor.jsonl`.
const CURSOR_SUFFIX: &str = ".cursor.jsonl";
/// Largest shape PNG read; a cursor image is a few kilobytes.
const MAX_SHAPE_BYTES: u64 = 4 * 1024 * 1024;

/// Why a recording's layer cannot be made.
#[derive(Debug)]
pub enum JobError {
    /// The manifest's master has no cursor file, or no timing with a picture yet.
    NoCursorTrack,
    /// The cursor file could not be read.
    Read(ReadError),
    /// The cursor file could not be opened.
    Io(std::io::Error),
}

impl fmt::Display for JobError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            JobError::NoCursorTrack => f.write_str("the recording has no cursor track"),
            JobError::Read(e) => write!(f, "cursor file: {e}"),
            JobError::Io(e) => write!(f, "cursor file: {e}"),
        }
    }
}

impl std::error::Error for JobError {}

/// The layer of one recording: where its inputs are and where it goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerJob {
    /// The master's file name.
    pub master: String,
    /// The cursor file.
    pub cursor_file: PathBuf,
    /// The folder of shape PNGs.
    pub shapes: PathBuf,
    /// The layer file to write, `<master stem>.cursor.mov`.
    pub out: PathBuf,
    /// The master's picture.
    pub picture: Picture,
    /// The layer's size, rate and length (the master's).
    pub size: LayerSize,
    /// Layer time to the cursor file's time.
    pub clock: FileClock,
    start_offset_ns: u64,
}

impl LayerJob {
    /// The layer of the recording in `folder` described by `manifest`: the master's
    /// cursor file, size, rate, length, offset and pauses.
    pub fn of(folder: &Path, manifest: &RecordingManifest) -> Result<Self, JobError> {
        let master = manifest
            .files
            .iter()
            .find(|f| f.role == "master")
            .ok_or(JobError::NoCursorTrack)?;
        let cursor = master.cursor.as_deref().ok_or(JobError::NoCursorTrack)?;
        let timing = master.timing.as_ref().ok_or(JobError::NoCursorTrack)?;
        let picture = timing.picture.ok_or(JobError::NoCursorTrack)?;
        if !plain_name(cursor) {
            return Err(JobError::NoCursorTrack);
        }
        let stem = cursor.strip_suffix(CURSOR_SUFFIX).unwrap_or(cursor);
        Ok(Self {
            master: master.file_name.clone(),
            cursor_file: folder.join(cursor),
            shapes: folder.join(format!("{stem}.cursors")),
            out: folder.join(format!("{stem}.cursor.mov")),
            picture,
            size: master_size(folder, &master.file_name, picture, timing.duration_ns),
            clock: FileClock::new(timing.start_offset_ns, &manifest.pauses),
            start_offset_ns: timing.start_offset_ns,
        })
    }

    /// Reads the cursor file and its shapes into a layer with `style`. A shape whose
    /// PNG is missing, too large or unreadable is drawn as the standard arrow.
    pub fn load(&self, style: Style) -> Result<Layer, JobError> {
        let file = File::open(&self.cursor_file).map_err(JobError::Io)?;
        let timeline = Timeline::read(BufReader::new(file)).map_err(JobError::Read)?;
        let shapes = timeline
            .shapes()
            .iter()
            .map(|s| self.shape(&s.png))
            .collect();
        Ok(Layer::new(
            timeline,
            shapes,
            style,
            self.clock.clone(),
            self.size,
        ))
    }

    /// The shape PNGs the cursor file names, in the shapes folder: what the clean-up
    /// after a made layer removes (ADR-0255). A name with a folder part is left out.
    pub fn shape_files(&self) -> Result<Vec<PathBuf>, JobError> {
        let file = File::open(&self.cursor_file).map_err(JobError::Io)?;
        let timeline = Timeline::read(BufReader::new(file)).map_err(JobError::Read)?;
        Ok(timeline
            .shapes()
            .iter()
            .filter(|s| plain_name(&s.png))
            .map(|s| self.shapes.join(&s.png))
            .collect())
    }

    fn shape(&self, name: &str) -> Option<Image> {
        if !plain_name(name) {
            return None;
        }
        let path = self.shapes.join(name);
        if std::fs::metadata(&path).ok()?.len() > MAX_SHAPE_BYTES {
            return None;
        }
        Image::decode_png(&std::fs::read(path).ok()?)
    }

    /// The manifest entry of the finished layer: role `cursor-layer`, `of` the
    /// master, the master's offset and picture, and the layer's length.
    pub fn entry(&self, rendered: &Rendered) -> ManifestFile {
        let name = self
            .out
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        let mut file = ManifestFile::listed(CURSOR_LAYER, name);
        file.of = Some(self.master.clone());
        file.timing = Some(FileTiming {
            start_offset_ns: self.start_offset_ns,
            duration_ns: self.size.time_ns(rendered.frames),
            picture: Some(self.picture),
            sound: None,
        });
        file
    }
}

/// Whether the recording's layer is owed: its master has a cursor file and no
/// `cursor-layer` file names it (ADR-0247 decision 9: owed renders are found, not
/// stored).
pub fn owed(manifest: &RecordingManifest) -> bool {
    let Some(master) = manifest
        .files
        .iter()
        .find(|f| f.role == "master" && f.cursor.is_some())
    else {
        return false;
    };
    !manifest
        .files
        .iter()
        .any(|f| f.role == CURSOR_LAYER && f.of.as_deref() == Some(master.file_name.as_str()))
}

/// The layer's size: the master's picture, and its video frame count read from the
/// master file when it is an MP4 or MOV (the manifest's duration also spans sound
/// that ends after the last picture); otherwise the duration in whole frames.
fn master_size(folder: &Path, name: &str, picture: Picture, duration_ns: u64) -> LayerSize {
    let mut size = LayerSize::for_duration(
        picture.width,
        picture.height,
        picture.frame_rate,
        duration_ns,
    );
    if plain_name(name)
        && let Some(frames) = crate::master::video_frames(&folder.join(name))
        && frames > 0
    {
        size.frames = frames;
    }
    size
}

/// A file name with no folder part, so a manifest or cursor file cannot point
/// outside the recording folder.
fn plain_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', ':'])
}
