//! Rendering a layer into its MOV file.

use std::fmt;
use std::fs::File;
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::path::Path;
use std::time::Duration;

use rbs_core::media::{
    BitstreamFormat, Bytes, ChunkKind, CodecId, ColorSpace, ContainerId, EncodedPacket, MuxChunk,
    PixelFormat, Size, StreamDescriptor, StreamIndex, StreamParams, VideoFormat,
};
use rbs_core::time::Timestamp;
use rbs_mux::{CreateError, MuxError, MuxerConfig, MuxerFactory};

use crate::layer::{Layer, State};

/// The muxer's interleaving bound. An offline render has nothing to interleave, and
/// with the default 1 s bound the fMP4 writer puts media time 0 a bound before the
/// second picture when that comes sooner, so the layer started late (0.77 s in the
/// owner's take, 2026-12-15). Shorter than any picture, the first picture is at 0,
/// where the master's first frame is.
pub(crate) const MUX_BOUND: Duration = Duration::from_micros(1);
/// Pictures between two calls of [`Control::keep_going`].
const CHECK_EVERY: u64 = 64;

/// The caller's hold on a running render: background priority, pausing while
/// something is live, quitting.
pub trait Control {
    /// Called every few pictures. Block here to pause the render (the host waits
    /// while a recording, stream or replay buffer is live); return `false` to stop it.
    fn keep_going(&self) -> bool;

    /// How many of the layer's pictures are done.
    fn progress(&self, done: u64, total: u64) {
        let _ = (done, total);
    }
}

/// A finished layer file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rendered {
    /// Pictures of the layer (its length in frames).
    pub frames: u64,
    /// Samples written: one per picture, as many as `frames` (ADR-0259).
    pub samples: u64,
    /// Pictures encoded: one per change. The other samples carry a copy of the
    /// picture before them.
    pub pictures: u64,
    /// File size in bytes.
    pub bytes: u64,
}

/// Why a render did not finish. The partial file is removed in every case.
#[derive(Debug)]
pub enum RenderError {
    /// The muxer refused the layer's stream.
    Create(CreateError),
    /// The muxer refused a sample.
    Mux(MuxError),
    /// A picture could not be encoded.
    Png(String),
    /// The file could not be written.
    Io(io::Error),
    /// [`Control::keep_going`] returned `false`.
    Stopped,
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RenderError::Create(e) => write!(f, "cursor layer muxer: {e}"),
            RenderError::Mux(e) => write!(f, "cursor layer sample: {e}"),
            RenderError::Png(e) => write!(f, "cursor layer picture: {e}"),
            RenderError::Io(e) => write!(f, "cursor layer file: {e}"),
            RenderError::Stopped => f.write_str("cursor layer render stopped"),
        }
    }
}

impl std::error::Error for RenderError {}

impl From<io::Error> for RenderError {
    fn from(e: io::Error) -> Self {
        RenderError::Io(e)
    }
}

/// The layer's stream: PNG pictures with alpha at the layer's size and rate.
fn stream(layer: &Layer) -> StreamDescriptor {
    let size = layer.size();
    StreamDescriptor::new(
        CodecId::Png,
        BitstreamFormat::Raw,
        Bytes::new(),
        StreamParams::video(
            VideoFormat::new(
                Size::new(size.width, size.height),
                PixelFormat::Rgba8,
                ColorSpace::BT709_FULL,
            ),
            size.frame_rate,
        ),
    )
}

/// Writes muxer chunks to the file, applying `Patch` chunks in place.
struct Sink {
    file: BufWriter<File>,
    written: u64,
}

impl Sink {
    fn put(&mut self, chunks: &mut Vec<MuxChunk>) -> io::Result<()> {
        for chunk in chunks.drain(..) {
            if let ChunkKind::Patch { offset } = chunk.kind {
                self.file.seek(SeekFrom::Start(offset))?;
                self.file.write_all(&chunk.data)?;
                self.file.seek(SeekFrom::End(0))?;
            } else {
                self.file.write_all(&chunk.data)?;
                self.written += chunk.data.len() as u64;
            }
        }
        Ok(())
    }
}

/// Renders `layer` into a new MOV file at `path` with a muxer from `factory`
/// (the MOV writer the composition root takes from its mux registry). On any error
/// or a stop the partial file is removed.
pub fn render_to_file(
    layer: &mut Layer,
    factory: &dyn MuxerFactory,
    path: &Path,
    control: &dyn Control,
) -> Result<Rendered, RenderError> {
    let result = render(layer, factory, path, control);
    if result.is_err() {
        let _ = std::fs::remove_file(path);
    }
    result
}

fn render(
    layer: &mut Layer,
    factory: &dyn MuxerFactory,
    path: &Path,
    control: &dyn Control,
) -> Result<Rendered, RenderError> {
    let config =
        MuxerConfig::new(ContainerId::Mov, vec![stream(layer)]).with_fragment_duration(MUX_BOUND);
    let mut muxer = factory.create(&config).map_err(RenderError::Create)?;
    let mut sink = Sink {
        file: BufWriter::new(File::create(path)?),
        written: 0,
    };
    let mut chunks = Vec::new();
    muxer.begin(&mut chunks).map_err(RenderError::Mux)?;
    sink.put(&mut chunks)?;

    // Every picture of the layer is a sample, so the file has a constant frame rate
    // and exactly the master's frame count: an editor that reads the rate from the
    // sample count (Resolve, 2026-12-16) lines it up frame for frame (ADR-0259). An
    // unchanged picture is the same `Bytes` again (not encoded again); the MOV writer
    // stores a whole copy for every frame, which Resolve needs.
    let size = *layer.size();
    let mut last: Option<(State, Bytes)> = None;
    let mut samples = 0u64;
    let mut pictures = 0u64;
    for index in 0..size.frames {
        if index % CHECK_EVERY == 0 {
            if !control.keep_going() {
                return Err(RenderError::Stopped);
            }
            control.progress(index, size.frames);
        }
        let t = size.time_ns(index);
        let state = layer.state(index);
        let data = match &last {
            Some((s, png)) if *s == state => png.clone(),
            _ => {
                pictures += 1;
                Bytes::from(
                    layer
                        .draw(&state)
                        .map_err(|e| RenderError::Png(e.to_string()))?,
                )
            }
        };
        let at = Timestamp::from_nanos(t);
        let packet = EncodedPacket::new(
            CodecId::Png,
            BitstreamFormat::Raw,
            at,
            at,
            true,
            data.clone(),
        )
        .map_err(|e| RenderError::Png(e.to_string()))?;
        muxer
            .write(StreamIndex(0), &packet, &mut chunks)
            .map_err(RenderError::Mux)?;
        sink.put(&mut chunks)?;
        samples += 1;
        last = Some((state, data));
    }
    muxer.finish(&mut chunks).map_err(RenderError::Mux)?;
    sink.put(&mut chunks)?;
    sink.file.flush()?;
    // On disk before the caller removes the cursor data it was made from (ADR-0255).
    sink.file.get_ref().sync_all()?;
    control.progress(size.frames, size.frames);
    Ok(Rendered {
        frames: size.frames,
        samples,
        pictures,
        bytes: sink.written,
    })
}
