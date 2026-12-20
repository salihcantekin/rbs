//! Windows session over Microsoft's AAC decoder MFT.
//!
//! Low-level module (principle P11): every `unsafe` block states its invariant. Every
//! call here is a plain COM call on objects this module created and holds a reference
//! to; the MTA is kept alive by [`crate::win::ensure_mta`]. The MFT is synchronous:
//! `ProcessInput` takes one access unit, then `ProcessOutput` is called until it needs
//! more input, all on the calling thread.

use std::mem::ManuallyDrop;

use rbs_codec::aac::{
    AacInput, AacStream, CORE_FRAMES, Concealer, MAX_CHANNELS, MAX_FRAMES, stream_changed,
};
use rbs_codec::{AudioDecoder, AudioDecoderConfig, CreateError, DecodeError};
use rbs_core::media::{AudioFormat, ChannelLayout, EncodedPacket};
use rbs_core::timing::SampleRate;
use windows::Win32::Foundation::REGDB_E_CLASSNOTREG;
use windows::Win32::Media::MediaFoundation::{
    CMSAACDecMFT, IMFMediaBuffer, IMFMediaType, IMFTransform, MF_E_NOTACCEPTING,
    MF_E_TRANSFORM_NEED_MORE_INPUT, MF_E_TRANSFORM_STREAM_CHANGE, MF_MT_AAC_PAYLOAD_TYPE,
    MF_MT_AUDIO_BITS_PER_SAMPLE, MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND,
    MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_MT_USER_DATA, MFAudioFormat_AAC, MFAudioFormat_Float,
    MFAudioFormat_PCM, MFCreateMediaType, MFMediaType_Audio, MFT_MESSAGE_COMMAND_FLUSH,
    MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, MFT_MESSAGE_NOTIFY_END_STREAMING,
    MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_OUTPUT_DATA_BUFFER, MFT_OUTPUT_STREAM_PROVIDES_SAMPLES,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};

use crate::win::{OwnedSample, Runtime, ensure_mta};

/// Largest access unit the input sample takes: an ADTS frame is at most 8191 bytes.
const INPUT_BYTES: u32 = 8192;

/// Output sample size when the MFT asks for less: one SBR packet of stereo `f32`.
const OUTPUT_BYTES: u32 = (MAX_FRAMES * MAX_CHANNELS * 4) as u32;

/// `HEAACWAVEINFO` profile and level: "no audio profile specified".
const PROFILE_UNSPECIFIED: u16 = 0xfe;

/// Most `ProcessOutput` stream changes followed in one call before giving up.
const MAX_STREAM_CHANGES: usize = 4;

/// 100 ns units per second (Media Foundation time).
const HNS_PER_SEC: i64 = 10_000_000;

/// A new instance of the AAC decoder MFT.
pub(super) fn create_mft() -> windows::core::Result<IMFTransform> {
    ensure_mta();
    // SAFETY: plain COM activation of an in-process class; the MTA is alive.
    unsafe { CoCreateInstance(&CMSAACDecMFT, None, CLSCTX_INPROC_SERVER) }
}

/// Sample layout of the MFT's output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pcm {
    F32,
    I16,
}

/// The MFT and its samples for one stream. Field order is drop order: the runtime
/// shuts down last.
struct Engine {
    mft: IMFTransform,
    input: OwnedSample,
    /// The output sample, or `None` when the MFT provides its own.
    output: Option<OwnedSample>,
    pcm: Pcm,
    /// The output format as this adapter gives it (mono when `fold`).
    format: AudioFormat,
    /// The stream is mono but the MFT gives stereo (it does for HE-AAC, which may
    /// carry parametric stereo): each frame's two equal channels are folded to one, so
    /// the output keeps the stream's channel count on every platform.
    fold: bool,
    /// The stream's own channel count is 1.
    mono: bool,
    /// Media Foundation time of the next input sample.
    time: i64,
    frame_hns: i64,
    _runtime: Runtime,
}

/// One AAC decoder session over Media Foundation.
pub struct MfAacDecoder {
    input: AacInput,
    /// The stream the MFT is set up for.
    stream: AacStream,
    /// `format()`: the configured format until the first decode that gives samples.
    format: AudioFormat,
    final_format: bool,
    concealer: Concealer,
    replaced: u64,
    engine: Engine,
}

// SAFETY: the AAC decoder MFT (ThreadingModel Both) and Media Foundation samples are
// agile, free-threaded in-process objects without thread affinity; the session is used
// by one thread at a time (port rule).
unsafe impl Send for MfAacDecoder {}

fn device(what: &'static str) -> impl Fn(windows::core::Error) -> CreateError {
    move |e| CreateError::Device(format!("{what}: {e}"))
}

/// `MF_MT_USER_DATA` of the AAC input type: the `HEAACWAVEINFO` fields after its
/// `WAVEFORMATEX` (payload type 0, raw; profile unspecified; struct type 0; two
/// reserved fields) and the `AudioSpecificConfig`.
fn user_data(asc: &[u8]) -> ([u8; 16], usize) {
    let mut data = [0u8; 16];
    data[2..4].copy_from_slice(&PROFILE_UNSPECIFIED.to_le_bytes());
    let len = asc.len().min(4);
    data[12..12 + len].copy_from_slice(&asc[..len]);
    (data, 12 + len)
}

fn aac_input_type(asc: &[u8], rate: u32, channels: u8) -> windows::core::Result<IMFMediaType> {
    let (data, len) = user_data(asc);
    // SAFETY: plain attribute calls on a new media type.
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        t.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)?;
        t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, rate)?;
        t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, u32::from(channels))?;
        t.SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0)?;
        t.SetBlob(&MF_MT_USER_DATA, &data[..len])?;
        Ok(t)
    }
}

/// Sets the input type, trying the forms the decoder may want for SBR: the explicit
/// `AudioSpecificConfig` at the output and at the core rate, then plain AAC LC at the
/// core rate (the MFT then reports the real output rate itself).
fn set_input_type(mft: &IMFTransform, stream: &AacStream) -> Result<(), CreateError> {
    let (explicit, len) = stream.decoder_asc();
    let core = stream.core_asc();
    let sbr = [
        (&explicit[..len], stream.output_rate()),
        (&explicit[..len], stream.core_rate()),
        (&core[..], stream.core_rate()),
    ];
    let tried = if stream.sbr { &sbr[..] } else { &sbr[2..] };
    let mut last = None;
    for &(asc, rate) in tried {
        let t = aac_input_type(asc, rate, stream.channels).map_err(device("AAC input type"))?;
        // SAFETY: type negotiation on our MFT with our media type.
        match unsafe { mft.SetInputType(0, &t, 0) } {
            Ok(()) => return Ok(()),
            Err(e) => last = Some(e),
        }
    }
    Err(CreateError::Unsupported {
        what: format!(
            "the Media Foundation AAC decoder refused {} Hz, {} channel(s): {}",
            stream.core_rate(),
            stream.channels,
            last.map(|e| e.to_string()).unwrap_or_default()
        ),
    })
}

/// Picks the MFT's float output type (16-bit PCM otherwise), sets it and returns its
/// layout and format.
fn set_output_type(mft: &IMFTransform) -> windows::core::Result<(Pcm, AudioFormat)> {
    let mut pcm16 = None;
    let mut chosen = None;
    for i in 0.. {
        // SAFETY: plain MFT query; the index range ends with an error.
        let Ok(t) = (unsafe { mft.GetOutputAvailableType(0, i) }) else {
            break;
        };
        // SAFETY: plain attribute reads on the MFT's media type.
        let (subtype, bits) = unsafe {
            (
                t.GetGUID(&MF_MT_SUBTYPE)?,
                t.GetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE).unwrap_or(0),
            )
        };
        if subtype == MFAudioFormat_Float && bits == 32 {
            chosen = Some((Pcm::F32, t));
            break;
        }
        if subtype == MFAudioFormat_PCM && bits == 16 && pcm16.is_none() {
            pcm16 = Some((Pcm::I16, t));
        }
    }
    let Some((pcm, t)) = chosen.or(pcm16) else {
        return Err(windows::core::Error::new(
            MF_E_TRANSFORM_STREAM_CHANGE,
            "no float or 16-bit output type",
        ));
    };
    // SAFETY: type negotiation and attribute reads on our MFT and its type.
    let (rate, channels) = unsafe {
        mft.SetOutputType(0, &t, 0)?;
        (
            t.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?,
            t.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)?,
        )
    };
    let layout = match channels {
        1 => ChannelLayout::Mono,
        2 => ChannelLayout::Stereo,
        _ => {
            return Err(windows::core::Error::new(
                MF_E_TRANSFORM_STREAM_CHANGE,
                "output of more than 2 channels",
            ));
        }
    };
    let sample_rate = SampleRate::new(rate)
        .ok_or_else(|| windows::core::Error::new(MF_E_TRANSFORM_STREAM_CHANGE, "output rate 0"))?;
    let mut format = AudioFormat::STEREO_48K;
    format.sample_rate = sample_rate;
    format.channels = layout;
    Ok((pcm, format))
}

/// The adapter's format for the MFT's `format`: mono, and folding, when the stream is
/// mono and the MFT gives stereo.
fn folded(mut format: AudioFormat, mono: bool) -> (AudioFormat, bool) {
    let fold = mono && format.channels == ChannelLayout::Stereo;
    if fold {
        format.channels = ChannelLayout::Mono;
    }
    (format, fold)
}

/// Folds the interleaved stereo samples of `out[start..]` to mono in place: each pair
/// becomes its mean. A trailing half pair is dropped.
fn fold_to_mono(out: &mut Vec<f32>, start: usize) {
    let pairs = (out.len() - start) / 2;
    for i in 0..pairs {
        let l = out[start + 2 * i];
        let r = out[start + 2 * i + 1];
        out[start + i] = 0.5 * (l + r);
    }
    out.truncate(start + pairs);
}

impl Engine {
    fn open(stream: &AacStream) -> Result<Self, CreateError> {
        let runtime = Runtime::start()?;
        let mft = create_mft().map_err(|e| {
            if e.code() == REGDB_E_CLASSNOTREG {
                CreateError::Unsupported {
                    what: "this Windows has no Media Foundation AAC decoder".into(),
                }
            } else {
                CreateError::Device(format!("creating the AAC decoder: {e}"))
            }
        })?;
        set_input_type(&mft, stream)?;
        let (pcm, format) = set_output_type(&mft).map_err(|e| CreateError::Unsupported {
            what: format!("the AAC decoder's output: {e}"),
        })?;
        // SAFETY: plain MFT query.
        let info = unsafe { mft.GetOutputStreamInfo(0) }.map_err(device("GetOutputStreamInfo"))?;
        let provides = info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 != 0;
        let output = if provides {
            None
        } else {
            let bytes = info.cbSize.max(OUTPUT_BYTES);
            Some(OwnedSample::new(bytes).map_err(device("output sample"))?)
        };
        let input = OwnedSample::new(INPUT_BYTES).map_err(device("input sample"))?;
        // SAFETY: plain MFT messages; a synchronous MFT accepts them in any state.
        unsafe {
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)
                .map_err(device("begin streaming"))?;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)
                .map_err(device("start of stream"))?;
        }
        let frame_hns = CORE_FRAMES as i64 * HNS_PER_SEC / i64::from(stream.core_rate().max(1));
        let mono = stream.channels == 1;
        let (format, fold) = folded(format, mono);
        Ok(Self {
            mft,
            input,
            output,
            pcm,
            format,
            fold,
            mono,
            time: 0,
            frame_hns,
            _runtime: runtime,
        })
    }

    /// Forgets the MFT's state (after a damaged packet or on `reset`).
    fn flush(&mut self) {
        // SAFETY: plain MFT messages; failures leave the old state, which still decodes.
        unsafe {
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
            let _ = self
                .mft
                .ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0);
        }
    }

    /// Copies `payload` into the input sample. `replaced` counts new samples made
    /// because the MFT still held the old one.
    fn stage(&mut self, payload: &[u8], replaced: &mut u64) -> Result<(), DecodeError> {
        if payload.len() > INPUT_BYTES as usize {
            return Err(DecodeError::InvalidInput(format!(
                "access unit of {} bytes",
                payload.len()
            )));
        }
        if self.input.held_elsewhere() {
            self.input = OwnedSample::new(INPUT_BYTES).map_err(|e| failed("input sample", &e))?;
            *replaced += 1;
        }
        let mut data = std::ptr::null_mut();
        // SAFETY: our buffer of `INPUT_BYTES`, not referenced by the MFT (checked
        // above); `data` is writable for that many bytes until `Unlock`, and the
        // payload is at most that long (checked above).
        unsafe {
            self.input
                .buffer
                .Lock(&mut data, None, None)
                .map_err(|e| failed("Lock", &e))?;
            std::ptr::copy_nonoverlapping(payload.as_ptr(), data, payload.len());
            self.input
                .buffer
                .Unlock()
                .map_err(|e| failed("Unlock", &e))?;
            self.input
                .buffer
                .SetCurrentLength(payload.len() as u32)
                .map_err(|e| failed("SetCurrentLength", &e))?;
            self.input
                .sample
                .SetSampleTime(self.time)
                .map_err(|e| failed("SetSampleTime", &e))?;
            self.input
                .sample
                .SetSampleDuration(self.frame_hns)
                .map_err(|e| failed("SetSampleDuration", &e))?;
        }
        self.time += self.frame_hns;
        Ok(())
    }

    /// Hands the staged access unit to the MFT and appends what it decodes to `out`.
    fn run(&mut self, out: &mut Vec<f32>) -> Result<(), DecodeError> {
        // SAFETY: a sample for stream 0; the MFT references it until consumed.
        match unsafe { self.mft.ProcessInput(0, &self.input.sample, 0) } {
            Ok(()) => {}
            Err(e) if e.code() == MF_E_NOTACCEPTING => {
                // Output is pending: take it, then the input fits.
                self.pull(out)?;
                // SAFETY: as above.
                unsafe { self.mft.ProcessInput(0, &self.input.sample, 0) }
                    .map_err(|e| corrupt("ProcessInput", &e))?;
            }
            Err(e) => return Err(corrupt("ProcessInput", &e)),
        }
        self.pull(out)
    }

    /// Calls `ProcessOutput` until the MFT needs more input, appending the samples.
    fn pull(&mut self, out: &mut Vec<f32>) -> Result<(), DecodeError> {
        let mut changes = 0;
        loop {
            if let Some(o) = &self.output {
                // SAFETY: our buffer, not locked.
                unsafe { o.buffer.SetCurrentLength(0) }
                    .map_err(|e| failed("SetCurrentLength", &e))?;
            }
            let mut buffers = [MFT_OUTPUT_DATA_BUFFER {
                dwStreamID: 0,
                pSample: ManuallyDrop::new(self.output.as_ref().map(|o| o.sample.clone())),
                dwStatus: 0,
                pEvents: ManuallyDrop::new(None),
            }];
            let mut status = 0u32;
            // SAFETY: one output buffer for stream 0, as the MFT has one stream.
            let result = unsafe { self.mft.ProcessOutput(0, &mut buffers, &mut status) };
            // SAFETY: each field is taken once, so the references the struct holds
            // (our clone, or the MFT's sample, and any event collection) drop once.
            let (sample, _events) = unsafe {
                (
                    ManuallyDrop::take(&mut buffers[0].pSample),
                    ManuallyDrop::take(&mut buffers[0].pEvents),
                )
            };
            match result {
                Ok(()) => {}
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(()),
                Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                    changes += 1;
                    if changes > MAX_STREAM_CHANGES {
                        return Err(failed("ProcessOutput stream changes", &e));
                    }
                    let (pcm, format) =
                        set_output_type(&self.mft).map_err(|e| failed("SetOutputType", &e))?;
                    self.pcm = pcm;
                    (self.format, self.fold) = folded(format, self.mono);
                    continue;
                }
                Err(e) => return Err(corrupt("ProcessOutput", &e)),
            }
            let buffer = match (&self.output, sample) {
                (Some(o), _) => o.buffer.clone(),
                (None, Some(s)) => {
                    // SAFETY: plain sample call on the MFT's output sample.
                    unsafe { s.ConvertToContiguousBuffer() }
                        .map_err(|e| failed("ConvertToContiguousBuffer", &e))?
                }
                (None, None) => return Ok(()),
            };
            self.append(&buffer, out)?;
        }
    }

    /// Appends the samples of an output buffer to `out` as `f32`.
    fn append(&self, buffer: &IMFMediaBuffer, out: &mut Vec<f32>) -> Result<(), DecodeError> {
        let mut data = std::ptr::null_mut();
        let mut len = 0u32;
        // SAFETY: the buffer is valid; on success `data` points at `len` readable bytes
        // until `Unlock`.
        unsafe { buffer.Lock(&mut data, None, Some(&mut len)) }.map_err(|e| failed("Lock", &e))?;
        if !data.is_null() {
            // SAFETY: see above; the slice is dropped before `Unlock`. Bytes are read
            // as bytes, so no alignment is assumed.
            let bytes = unsafe { std::slice::from_raw_parts(data, len as usize) };
            let start = out.len();
            match self.pcm {
                Pcm::F32 => out.extend(
                    bytes
                        .chunks_exact(4)
                        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])),
                ),
                Pcm::I16 => out.extend(
                    bytes
                        .chunks_exact(2)
                        .map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32_768.0),
                ),
            }
            if self.fold {
                fold_to_mono(out, start);
            }
        }
        // SAFETY: balances the successful `Lock`.
        unsafe { buffer.Unlock() }.map_err(|e| failed("Unlock", &e))
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // SAFETY: plain MFT message; failures do not matter while tearing down.
        let _ = unsafe { self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0) };
    }
}

fn failed(what: &str, e: &windows::core::Error) -> DecodeError {
    DecodeError::Failed {
        reason: format!("{what}: {e}"),
        recoverable: false,
    }
}

fn corrupt(what: &str, e: &windows::core::Error) -> DecodeError {
    DecodeError::Corrupt(format!("{what}: {e}"))
}

impl MfAacDecoder {
    pub(super) fn open(config: &AudioDecoderConfig) -> Result<Self, CreateError> {
        let input = AacInput::new(config)?;
        let stream = input.stream();
        let engine = Engine::open(&stream)?;
        Ok(Self {
            input,
            stream,
            format: config.format,
            final_format: false,
            concealer: Concealer::new(),
            replaced: 0,
            engine,
        })
    }

    /// Times an access unit went into a new input sample because the MFT still held
    /// the previous one.
    pub fn input_samples_replaced(&self) -> u64 {
        self.replaced
    }

    /// Output frames of one packet in the current format.
    fn granule(&self) -> usize {
        let rate = self.engine.format.sample_rate.hz();
        if rate > self.stream.core_rate() {
            MAX_FRAMES
        } else {
            CORE_FRAMES
        }
    }
}

impl AudioDecoder for MfAacDecoder {
    fn format(&self) -> AudioFormat {
        self.format
    }

    fn max_frames(&self) -> usize {
        MAX_FRAMES
    }

    fn decode(&mut self, packet: &EncodedPacket, out: &mut Vec<f32>) -> Result<usize, DecodeError> {
        out.clear();
        let unit = self.input.split(packet)?;
        if unit.stream != self.stream {
            if self.final_format {
                return Err(stream_changed(self.stream, unit.stream));
            }
            // Before the first decode the header has the last word: reopen once.
            self.engine = Engine::open(&unit.stream).map_err(|e| DecodeError::Failed {
                reason: e.to_string(),
                recoverable: false,
            })?;
            self.stream = unit.stream;
        }
        self.engine.stage(unit.payload, &mut self.replaced)?;
        if let Err(e) = self.engine.run(out) {
            out.clear();
            if e.is_recoverable() {
                self.engine.flush();
            }
            return Err(e);
        }
        let format = self.engine.format;
        if self.final_format && format != self.format {
            out.clear();
            return Err(DecodeError::Failed {
                reason: "the AAC decoder changed its output format; recreate the session".into(),
                recoverable: false,
            });
        }
        let channels = format.channels.channels();
        out.truncate(out.len() / channels * channels);
        let frames = out.len() / channels;
        if frames > 0 {
            self.format = format;
            self.final_format = true;
            self.concealer.remember(out, channels);
        }
        Ok(frames)
    }

    fn conceal(&mut self, frames: usize, out: &mut Vec<f32>) -> Result<usize, DecodeError> {
        let channels = self.engine.format.channels.channels();
        self.concealer
            .conceal(frames, self.granule(), MAX_FRAMES, channels, out)
    }

    fn reset(&mut self) {
        self.engine.flush();
        self.concealer.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_data_is_the_heaacwaveinfo_tail_then_the_asc() {
        let (data, len) = user_data(&[0x11, 0x90]);
        assert_eq!(len, 14);
        assert_eq!(
            &data[..14],
            &[0, 0, 0xfe, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x11, 0x90]
        );
    }
}

#[cfg(test)]
mod fold_tests {
    use super::*;

    #[test]
    fn a_mono_stream_with_stereo_output_folds_to_its_mean() {
        let (format, fold) = folded(AudioFormat::STEREO_48K, true);
        assert!(fold);
        assert_eq!(format.channels, ChannelLayout::Mono);
        assert_eq!(
            folded(AudioFormat::STEREO_48K, false),
            (AudioFormat::STEREO_48K, false)
        );
        let mut out = vec![9.0, 0.25, 0.75, -1.0, 0.0, 0.5];
        fold_to_mono(&mut out, 1);
        assert_eq!(out, vec![9.0, 0.5, -0.5]);
    }
}
