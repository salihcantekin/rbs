//! macOS live AAC decoder over `AudioConverter`.
//!
//! This is the adapter's low-level module (principle P11): every `unsafe` block states
//! its invariant.
//!
//! The converter decodes from the stream's AAC format (described by
//! `kAudioFormatProperty_FormatInfo` from the magic cookie) to interleaved `Float32`
//! at the stream's output rate and channels, synchronously on the calling thread. The
//! input callback hands over the one access unit of the current `decode` call, then
//! reports [`NEED_MORE`], so the converter returns what it decoded so far and keeps its
//! state for the next packet.

use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::NonNull;

use objc2_audio_toolbox::{
    AudioConverterDispose, AudioConverterFillComplexBuffer, AudioConverterNew, AudioConverterRef,
    AudioConverterReset, AudioConverterSetProperty, AudioFormatGetProperty,
    kAudioConverterDecompressionMagicCookie, kAudioFormatProperty_FormatInfo,
};
use objc2_core_audio_types::{
    AudioBuffer, AudioBufferList, AudioStreamBasicDescription, AudioStreamPacketDescription,
    kAudioFormatFlagIsFloat, kAudioFormatFlagIsPacked, kAudioFormatLinearPCM, kAudioFormatMPEG4AAC,
    kAudioFormatMPEG4AAC_HE,
};
use rbs_codec::aac::{AacInput, AacStream, Concealer, MAX_CHANNELS, MAX_FRAMES, stream_changed};
use rbs_codec::{AudioDecoder, AudioDecoderConfig, CreateError, DecodeError};
use rbs_core::media::{AudioFormat, EncodedPacket};

use crate::cookie::esds_cookie;

/// Status the input callback returns once its packet was taken (not end of stream).
const NEED_MORE: i32 = i32::from_be_bytes(*b"more");

/// Status the input callback returns when it panicked. `decode` turns it into a failure.
const BAD_INPUT: i32 = i32::from_be_bytes(*b"bad!");

/// Fill calls for one packet before the session gives up (each can return
/// [`SCRATCH_FRAMES`]; one packet decodes to at most [`MAX_FRAMES`]).
const MAX_ROUNDS: usize = 4;

/// Output frames the scratch buffer holds per fill call: two SBR packets, so a
/// converter that releases a held-back packet with the next one still fits.
const SCRATCH_FRAMES: usize = 2 * MAX_FRAMES;

/// What the input callback hands to the converter during one fill call.
struct Input {
    data: *const u8,
    len: u32,
    channels: u32,
    /// True until the packet was handed over.
    pending: bool,
    /// The description the converter reads the packet's size from.
    description: AudioStreamPacketDescription,
}

/// The converter's input callback: the one pending access unit, then [`NEED_MORE`].
unsafe extern "C-unwind" fn input_proc(
    _converter: AudioConverterRef,
    packets: NonNull<u32>,
    data: NonNull<AudioBufferList>,
    descriptions: *mut *mut AudioStreamPacketDescription,
    user: *mut c_void,
) -> i32 {
    let run = || {
        // SAFETY: `user` is the `Input` that `Session::fill` passed for this call; it
        // is not otherwise accessed while the converter runs.
        let input = unsafe { &mut *user.cast::<Input>() };
        if !input.pending {
            // SAFETY: `packets` is the converter's valid in/out count.
            unsafe { packets.write(0) };
            return NEED_MORE;
        }
        input.pending = false;
        let list = data.as_ptr();
        // SAFETY: the converter passes a list with at least one buffer for a packed
        // compressed format; only the first is written.
        unsafe {
            (*list).mNumberBuffers = 1;
            let b = &mut *std::ptr::addr_of_mut!((*list).mBuffers).cast::<AudioBuffer>();
            b.mNumberChannels = input.channels;
            b.mDataByteSize = input.len;
            b.mData = input.data.cast_mut().cast();
        }
        input.description = AudioStreamPacketDescription {
            mStartOffset: 0,
            mVariableFramesInPacket: 0,
            mDataByteSize: input.len,
        };
        if !descriptions.is_null() {
            // SAFETY: the converter asks for a description through a valid pointer;
            // `input` (and the description in it) outlives the fill call.
            unsafe { descriptions.write(&raw mut input.description) };
        }
        // SAFETY: valid in/out count.
        unsafe { packets.write(1) };
        0
    };
    // Never unwind into AudioToolbox.
    catch_unwind(AssertUnwindSafe(run)).unwrap_or_else(|_| {
        // SAFETY: valid in/out count.
        unsafe { packets.write(0) };
        BAD_INPUT
    })
}

/// One converter for one stream.
struct Session {
    converter: AudioConverterRef,
    channels: usize,
    scratch: Box<[f32]>,
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: the converter was created by `AudioConverterNew` and is disposed once.
        unsafe { AudioConverterDispose(self.converter) };
    }
}

fn device(what: &str, status: i32) -> CreateError {
    CreateError::Device(format!("{what} failed with OSStatus {status}"))
}

/// The stream's AAC format, from the magic cookie, or built from the stream when
/// AudioToolbox does not describe it.
fn source_format(stream: &AacStream, cookie: &[u8]) -> AudioStreamBasicDescription {
    let mut asbd = AudioStreamBasicDescription {
        mSampleRate: 0.0,
        mFormatID: kAudioFormatMPEG4AAC,
        mFormatFlags: 0,
        mBytesPerPacket: 0,
        mFramesPerPacket: 0,
        mBytesPerFrame: 0,
        mChannelsPerFrame: 0,
        mBitsPerChannel: 0,
        mReserved: 0,
    };
    let mut size = std::mem::size_of::<AudioStreamBasicDescription>() as u32;
    // SAFETY: the cookie is read for its stated length; `asbd` is written for `size`
    // bytes, its own size.
    let status = unsafe {
        AudioFormatGetProperty(
            kAudioFormatProperty_FormatInfo,
            cookie.len() as u32,
            cookie.as_ptr().cast(),
            &mut size,
            (&raw mut asbd).cast(),
        )
    };
    if status != 0 || asbd.mSampleRate <= 0.0 || asbd.mChannelsPerFrame == 0 {
        asbd.mFormatID = if stream.sbr {
            kAudioFormatMPEG4AAC_HE
        } else {
            kAudioFormatMPEG4AAC
        };
        asbd.mSampleRate = f64::from(stream.output_rate());
        asbd.mFramesPerPacket = stream.frames_per_packet() as u32;
        asbd.mChannelsPerFrame = u32::from(stream.channels);
    }
    asbd
}

impl Session {
    fn open(stream: &AacStream) -> Result<Self, CreateError> {
        let (asc, len) = stream.decoder_asc();
        let (cookie, cookie_len) = esds_cookie(&asc[..len]);
        let cookie = &cookie[..cookie_len];
        let source = source_format(stream, cookie);
        let channels = usize::from(stream.channels);
        let bytes = 4 * channels as u32;
        let destination = AudioStreamBasicDescription {
            mSampleRate: f64::from(stream.output_rate()),
            mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked,
            mBytesPerPacket: bytes,
            mFramesPerPacket: 1,
            mBytesPerFrame: bytes,
            mChannelsPerFrame: channels as u32,
            mBitsPerChannel: 32,
            mReserved: 0,
        };
        let mut converter: AudioConverterRef = std::ptr::null_mut();
        // SAFETY: valid descriptions and out pointer; the converter is disposed on drop.
        let status = unsafe {
            AudioConverterNew(
                NonNull::from(&source),
                NonNull::from(&destination),
                NonNull::from(&mut converter),
            )
        };
        if status != 0 || converter.is_null() {
            return Err(CreateError::Unsupported {
                what: format!(
                    "AudioToolbox cannot decode AAC at {} Hz, {channels} channel(s) (OSStatus {status})",
                    stream.core_rate()
                ),
            });
        }
        // From here on, dropping `session` disposes the converter on every error path.
        let session = Self {
            converter,
            channels,
            scratch: vec![0.0; SCRATCH_FRAMES * channels].into_boxed_slice(),
        };
        // SAFETY: valid converter; the cookie is read for its stated length during
        // the call.
        let status = unsafe {
            AudioConverterSetProperty(
                converter,
                kAudioConverterDecompressionMagicCookie,
                cookie.len() as u32,
                NonNull::from(cookie).cast(),
            )
        };
        if status != 0 {
            return Err(device("kAudioConverterDecompressionMagicCookie", status));
        }
        Ok(session)
    }

    /// Decodes one access unit and appends its samples to `out`.
    fn fill(&mut self, payload: &[u8], out: &mut Vec<f32>) -> Result<(), DecodeError> {
        let mut input = Input {
            data: payload.as_ptr(),
            len: payload.len() as u32,
            channels: self.channels as u32,
            pending: true,
            description: AudioStreamPacketDescription {
                mStartOffset: 0,
                mVariableFramesInPacket: 0,
                mDataByteSize: 0,
            },
        };
        let frames_room = self.scratch.len() / self.channels;
        let mut rounds = 0;
        loop {
            let mut list = AudioBufferList {
                mNumberBuffers: 1,
                mBuffers: [AudioBuffer {
                    mNumberChannels: self.channels as u32,
                    mDataByteSize: (self.scratch.len() * 4) as u32,
                    mData: self.scratch.as_mut_ptr().cast(),
                }],
            };
            let mut frames = frames_room as u32;
            // SAFETY: the converter is valid; `input`, the payload it points at and the
            // scratch buffer outlive the call; PCM output needs no packet descriptions.
            let status = unsafe {
                AudioConverterFillComplexBuffer(
                    self.converter,
                    Some(input_proc),
                    (&raw mut input).cast(),
                    NonNull::from(&mut frames),
                    NonNull::from(&mut list),
                    std::ptr::null_mut(),
                )
            };
            if status == BAD_INPUT {
                return Err(DecodeError::Failed {
                    reason: "the AudioConverter input callback failed".into(),
                    recoverable: false,
                });
            }
            let got = (frames as usize).min(frames_room) * self.channels;
            out.extend_from_slice(&self.scratch[..got]);
            // The callback was asked again after handing the packet over, so the
            // converter no longer reads the payload (its data stays valid only until
            // the next callback): the packet is done.
            if status == NEED_MORE {
                return Ok(());
            }
            if status != 0 {
                return Err(DecodeError::Corrupt(format!(
                    "AudioConverter could not decode the packet (OSStatus {status})"
                )));
            }
            // Status 0: the scratch buffer is full and the converter has more.
            rounds += 1;
            if frames == 0 || rounds >= MAX_ROUNDS {
                return Err(DecodeError::Failed {
                    reason: "AudioConverter kept producing output for one packet".into(),
                    recoverable: false,
                });
            }
        }
    }

    fn reset(&mut self) {
        // SAFETY: valid converter. A failed reset leaves the old state, which decodes.
        let _ = unsafe { AudioConverterReset(self.converter) };
    }
}

/// One live AAC decoder session over AudioToolbox.
pub struct AacDecoder {
    input: AacInput,
    /// The stream the converter is set up for.
    stream: AacStream,
    /// `format()`: the configured format until the first decode that gives samples.
    format: AudioFormat,
    final_format: bool,
    concealer: Concealer,
    session: Session,
}

// SAFETY: an AudioConverter has no thread affinity; the session (and with it the
// converter) is used by one thread at a time (port rule).
unsafe impl Send for AacDecoder {}

impl AacDecoder {
    pub(crate) fn open(config: &AudioDecoderConfig) -> Result<Self, CreateError> {
        let input = AacInput::new(config)?;
        let stream = input.stream();
        let session = Session::open(&stream)?;
        Ok(Self {
            input,
            stream,
            format: config.format,
            final_format: false,
            concealer: Concealer::new(),
            session,
        })
    }
}

impl AudioDecoder for AacDecoder {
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
            self.session = Session::open(&unit.stream).map_err(|e| DecodeError::Failed {
                reason: e.to_string(),
                recoverable: false,
            })?;
            self.stream = unit.stream;
        }
        if let Err(e) = self.session.fill(unit.payload, out) {
            out.clear();
            self.session.reset();
            return Err(e);
        }
        let channels = usize::from(self.stream.channels).clamp(1, MAX_CHANNELS);
        let frames = out.len() / channels;
        if frames > 0 {
            self.format = self.stream.output_format();
            self.final_format = true;
            self.concealer.remember(out, channels);
        }
        Ok(frames)
    }

    fn conceal(&mut self, frames: usize, out: &mut Vec<f32>) -> Result<usize, DecodeError> {
        let channels = usize::from(self.stream.channels);
        self.concealer.conceal(
            frames,
            self.stream.frames_per_packet(),
            MAX_FRAMES,
            channels,
            out,
        )
    }

    fn reset(&mut self) {
        self.session.reset();
        self.concealer.clear();
    }
}
