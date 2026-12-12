//! Versioned binary control messages between the studio and `rbs-ndi-runner`
//! (ADR-0229 decisions 2, 5, 13; spec `ndi-source.md`).
//!
//! Pure Rust with no OS bindings and no external crates (`Class::Helper`).
//! Frames are little-endian length-prefixed binary (`u32 len | payload`), never
//! newline-delimited, and bounded by [`MAX_PAYLOAD`] so a corrupt length cannot
//! allocate without bound.

#![forbid(unsafe_code)]

use std::io::{self, Read, Write};
use std::time::Duration;

/// Control protocol version carried in [`HelperToStudio::Hello`] (ADR-0229 decision 13).
pub const PROTOCOL_VERSION: u32 = 1;
/// Largest binary control frame payload accepted.
pub const MAX_PAYLOAD: usize = 64 * 1024;
/// How often the helper beats its section heartbeat.
pub const HEARTBEAT_PERIOD: Duration = Duration::from_millis(500);
/// Missing heartbeat for this long triggers a helper kill and restart (ADR-0229 decision 5).
pub const HEARTBEAT_LIMIT: Duration = Duration::from_secs(3);
/// Idle helper exits this long after the last receiver and picker close (ADR-0229 decision 5).
pub const IDLE_EXIT_AFTER: Duration = Duration::from_secs(10);

/// Reason id: no NDI runtime library found on this computer.
pub const REASON_RUNTIME_MISSING: &str = "ndi_runtime_missing";
/// Reason id: installed NDI runtime does not export `NDIlib_v5_load`.
pub const REASON_RUNTIME_TOO_OLD: &str = "ndi_runtime_too_old";
/// Reason id: configured NDI sender is not reachable.
pub const REASON_SOURCE_OFFLINE: &str = "ndi_source_offline";
/// Reason id: helper crashed 5 times in 5 minutes; restarts paused until user retries.
pub const REASON_HELPER_STOPPED: &str = "ndi_helper_stopped";
/// Reason id: macOS browse returned nothing after 8 s (Local Network permission hint).
pub const REASON_LOCAL_NETWORK: &str = "ndi_local_network";

/// Requested NDI receive quality (`quality` setting, ADR-0229 decision 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NdiQuality {
    /// Highest quality (`NDIlib_recv_bandwidth_highest`).
    Full,
    /// Low-bandwidth preview stream (`NDIlib_recv_bandwidth_lowest`).
    LowBandwidth,
}

impl NdiQuality {
    fn to_byte(self) -> u8 {
        match self {
            Self::Full => 0,
            Self::LowBandwidth => 1,
        }
    }

    fn from_byte(b: u8) -> Result<Self, WireError> {
        match b {
            0 => Ok(Self::Full),
            1 => Ok(Self::LowBandwidth),
            _ => Err(WireError::InvalidEnum("quality", b)),
        }
    }
}

/// One NDI sender reported by discovery (`Found`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundSource {
    /// Full NDI name (`MACHINE (Source)`).
    pub name: String,
    /// Sender IP/port address reported by NDI find.
    pub url: String,
}

/// Control messages sent from the studio to `rbs-ndi-runner`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StudioToHelper {
    /// Start (`active = true`) or stop (`active = false`) NDI discovery.
    Find {
        /// Whether discovery is active.
        active: bool,
    },
    /// Open a receiver writing into the studio-allocated shared memory `section`.
    Open {
        /// Studio-assigned receiver handle.
        receiver: u64,
        /// Full NDI sender name.
        ndi_name: String,
        /// Optional last-known private/link-local/loopback sender address.
        url_address: Option<String>,
        /// Requested bandwidth quality.
        quality: NdiQuality,
        /// Whether to receive audio.
        sound: bool,
        /// Whether to request alpha channel (`Rgba8`).
        alpha: bool,
        /// Name of the shared memory section created by the studio.
        section: String,
    },
    /// Switch an open receiver between normal video and audio-only (`video = false`).
    Bandwidth {
        /// Receiver handle.
        receiver: u64,
        /// `true` for normal configured quality, `false` for `audio_only`.
        video: bool,
    },
    /// Close an open receiver.
    Close {
        /// Receiver handle.
        receiver: u64,
    },
    /// Ask the helper process to shut down cleanly.
    Shutdown,
}

/// Control messages sent from `rbs-ndi-runner` to the studio.
#[derive(Debug, Clone, PartialEq)]
pub enum HelperToStudio {
    /// First message after helper start and runtime load.
    Hello {
        /// Wire protocol version ([`PROTOCOL_VERSION`]).
        version: u32,
        /// NDI runtime version string reported by `NDIlib_version()`.
        runtime_version: String,
    },
    /// Current list of discovered NDI senders.
    Found {
        /// Discovered senders.
        sources: Vec<FoundSource>,
    },
    /// A receiver has delivered its first frame geometry.
    Opened {
        /// Receiver handle.
        receiver: u64,
        /// Picture width in pixels.
        width: u32,
        /// Picture height in pixels.
        height: u32,
    },
    /// A receiver switched to a new shared memory section after a mid-stream resize.
    Resized {
        /// Receiver handle.
        receiver: u64,
        /// Name of the new shared memory section.
        section: String,
    },
    /// Periodic receiver status update.
    Status {
        /// Receiver handle.
        receiver: u64,
        /// Whether the receiver is currently connected to a sender.
        connected: bool,
        /// Whether the stream is NDI HX.
        hx: bool,
        /// Measured frame rate.
        fps: f32,
        /// Measured bit rate in bits per second.
        bit_rate: u64,
        /// Total dropped frames reported by the helper.
        dropped: u64,
    },
    /// A receiver (or `receiver == 0` for the helper itself) failed with a reason id.
    Failed {
        /// Receiver handle, or `0` for helper-level failure.
        receiver: u64,
        /// Machine-readable reason id (e.g. [`REASON_RUNTIME_TOO_OLD`]).
        reason: String,
    },
}

/// Wire encoding/decoding errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WireError {
    /// Payload exceeded [`MAX_PAYLOAD`].
    TooLarge(usize),
    /// Unexpected end of payload buffer.
    Truncated,
    /// Trailing unread bytes in payload.
    TrailingBytes(usize),
    /// Unknown message tag byte.
    UnknownTag(u8),
    /// Invalid byte for an enum or bool field.
    InvalidEnum(&'static str, u8),
    /// Invalid UTF-8 string.
    InvalidUtf8,
}

impl std::fmt::Display for WireError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLarge(n) => write!(f, "control payload too large ({n} bytes)"),
            Self::Truncated => write!(f, "truncated control payload"),
            Self::TrailingBytes(n) => write!(f, "{n} trailing bytes in control payload"),
            Self::UnknownTag(t) => write!(f, "unknown control message tag {t}"),
            Self::InvalidEnum(name, v) => write!(f, "invalid {name} value {v}"),
            Self::InvalidUtf8 => write!(f, "invalid utf-8 in control payload"),
        }
    }
}

impl std::error::Error for WireError {}

/// Encodes a [`StudioToHelper`] message into a payload buffer.
pub fn encode_studio(msg: &StudioToHelper) -> Result<Vec<u8>, WireError> {
    let mut w = Writer::new();
    match msg {
        StudioToHelper::Find { active } => {
            w.u8(1);
            w.bool(*active);
        }
        StudioToHelper::Open {
            receiver,
            ndi_name,
            url_address,
            quality,
            sound,
            alpha,
            section,
        } => {
            w.u8(2);
            w.u64(*receiver);
            w.str(ndi_name)?;
            w.opt_str(url_address.as_deref())?;
            w.u8(quality.to_byte());
            w.bool(*sound);
            w.bool(*alpha);
            w.str(section)?;
        }
        StudioToHelper::Bandwidth { receiver, video } => {
            w.u8(3);
            w.u64(*receiver);
            w.bool(*video);
        }
        StudioToHelper::Close { receiver } => {
            w.u8(4);
            w.u64(*receiver);
        }
        StudioToHelper::Shutdown => {
            w.u8(5);
        }
    }
    w.finish()
}

/// Decodes a [`StudioToHelper`] message from a payload slice.
pub fn decode_studio(buf: &[u8]) -> Result<StudioToHelper, WireError> {
    if buf.len() > MAX_PAYLOAD {
        return Err(WireError::TooLarge(buf.len()));
    }
    let mut r = Reader::new(buf);
    let tag = r.u8()?;
    let msg = match tag {
        1 => StudioToHelper::Find { active: r.bool()? },
        2 => StudioToHelper::Open {
            receiver: r.u64()?,
            ndi_name: r.string()?,
            url_address: r.opt_string()?,
            quality: NdiQuality::from_byte(r.u8()?)?,
            sound: r.bool()?,
            alpha: r.bool()?,
            section: r.string()?,
        },
        3 => StudioToHelper::Bandwidth {
            receiver: r.u64()?,
            video: r.bool()?,
        },
        4 => StudioToHelper::Close { receiver: r.u64()? },
        5 => StudioToHelper::Shutdown,
        other => return Err(WireError::UnknownTag(other)),
    };
    r.finish()?;
    Ok(msg)
}

/// Encodes a [`HelperToStudio`] message into a payload buffer.
pub fn encode_helper(msg: &HelperToStudio) -> Result<Vec<u8>, WireError> {
    let mut w = Writer::new();
    match msg {
        HelperToStudio::Hello {
            version,
            runtime_version,
        } => {
            w.u8(1);
            w.u32(*version);
            w.str(runtime_version)?;
        }
        HelperToStudio::Found { sources } => {
            w.u8(2);
            let count =
                u16::try_from(sources.len()).map_err(|_| WireError::TooLarge(sources.len()))?;
            w.u16(count);
            for s in sources {
                w.str(&s.name)?;
                w.str(&s.url)?;
            }
        }
        HelperToStudio::Opened {
            receiver,
            width,
            height,
        } => {
            w.u8(3);
            w.u64(*receiver);
            w.u32(*width);
            w.u32(*height);
        }
        HelperToStudio::Resized { receiver, section } => {
            w.u8(4);
            w.u64(*receiver);
            w.str(section)?;
        }
        HelperToStudio::Status {
            receiver,
            connected,
            hx,
            fps,
            bit_rate,
            dropped,
        } => {
            w.u8(5);
            w.u64(*receiver);
            w.bool(*connected);
            w.bool(*hx);
            w.f32(*fps);
            w.u64(*bit_rate);
            w.u64(*dropped);
        }
        HelperToStudio::Failed { receiver, reason } => {
            w.u8(6);
            w.u64(*receiver);
            w.str(reason)?;
        }
    }
    w.finish()
}

/// Decodes a [`HelperToStudio`] message from a payload slice.
pub fn decode_helper(buf: &[u8]) -> Result<HelperToStudio, WireError> {
    if buf.len() > MAX_PAYLOAD {
        return Err(WireError::TooLarge(buf.len()));
    }
    let mut r = Reader::new(buf);
    let tag = r.u8()?;
    let msg = match tag {
        1 => HelperToStudio::Hello {
            version: r.u32()?,
            runtime_version: r.string()?,
        },
        2 => {
            let count = usize::from(r.u16()?);
            let mut sources = Vec::with_capacity(count.min(256));
            for _ in 0..count {
                let name = r.string()?;
                let url = r.string()?;
                sources.push(FoundSource { name, url });
            }
            HelperToStudio::Found { sources }
        }
        3 => HelperToStudio::Opened {
            receiver: r.u64()?,
            width: r.u32()?,
            height: r.u32()?,
        },
        4 => HelperToStudio::Resized {
            receiver: r.u64()?,
            section: r.string()?,
        },
        5 => HelperToStudio::Status {
            receiver: r.u64()?,
            connected: r.bool()?,
            hx: r.bool()?,
            fps: r.f32()?,
            bit_rate: r.u64()?,
            dropped: r.u64()?,
        },
        6 => HelperToStudio::Failed {
            receiver: r.u64()?,
            reason: r.string()?,
        },
        other => return Err(WireError::UnknownTag(other)),
    };
    r.finish()?;
    Ok(msg)
}

/// Writes one length-prefixed binary frame (`u32 le | payload`) to `out` and flushes.
pub fn write_frame(out: &mut impl Write, payload: &[u8]) -> io::Result<()> {
    if payload.len() > MAX_PAYLOAD {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("frame too large ({} bytes)", payload.len()),
        ));
    }
    let len = u32::try_from(payload.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "frame length overflow"))?;
    out.write_all(&len.to_le_bytes())?;
    out.write_all(payload)?;
    out.flush()
}

/// Reads one length-prefixed binary frame. Returns `Ok(None)` on clean EOF before the
/// length prefix.
pub fn read_frame(input: &mut impl Read) -> io::Result<Option<Vec<u8>>> {
    let mut header = [0u8; 4];
    match input.read_exact(&mut header) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_le_bytes(header) as usize;
    if len > MAX_PAYLOAD {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("frame exceeds limit ({len} > {MAX_PAYLOAD})"),
        ));
    }
    let mut buf = vec![0u8; len];
    input.read_exact(&mut buf)?;
    Ok(Some(buf))
}

struct Writer(Vec<u8>);

impl Writer {
    fn new() -> Self {
        Self(Vec::with_capacity(64))
    }

    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }

    fn bool(&mut self, v: bool) {
        self.u8(u8::from(v));
    }

    fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }

    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }

    fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }

    fn f32(&mut self, v: f32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }

    fn str(&mut self, s: &str) -> Result<(), WireError> {
        let len = u16::try_from(s.len()).map_err(|_| WireError::TooLarge(s.len()))?;
        self.u16(len);
        self.0.extend_from_slice(s.as_bytes());
        Ok(())
    }

    fn opt_str(&mut self, s: Option<&str>) -> Result<(), WireError> {
        match s {
            Some(v) => {
                self.bool(true);
                self.str(v)
            }
            None => {
                self.bool(false);
                Ok(())
            }
        }
    }

    fn finish(self) -> Result<Vec<u8>, WireError> {
        if self.0.len() > MAX_PAYLOAD {
            return Err(WireError::TooLarge(self.0.len()));
        }
        Ok(self.0)
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self(buf)
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], WireError> {
        if self.0.len() < n {
            return Err(WireError::Truncated);
        }
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        Ok(head)
    }

    fn u8(&mut self) -> Result<u8, WireError> {
        Ok(self.take(1)?[0])
    }

    fn bool(&mut self) -> Result<bool, WireError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            b => Err(WireError::InvalidEnum("bool", b)),
        }
    }

    fn u16(&mut self) -> Result<u16, WireError> {
        let b: [u8; 2] = self.take(2)?.try_into().map_err(|_| WireError::Truncated)?;
        Ok(u16::from_le_bytes(b))
    }

    fn u32(&mut self) -> Result<u32, WireError> {
        let b: [u8; 4] = self.take(4)?.try_into().map_err(|_| WireError::Truncated)?;
        Ok(u32::from_le_bytes(b))
    }

    fn u64(&mut self) -> Result<u64, WireError> {
        let b: [u8; 8] = self.take(8)?.try_into().map_err(|_| WireError::Truncated)?;
        Ok(u64::from_le_bytes(b))
    }

    fn f32(&mut self) -> Result<f32, WireError> {
        let b: [u8; 4] = self.take(4)?.try_into().map_err(|_| WireError::Truncated)?;
        Ok(f32::from_le_bytes(b))
    }

    fn string(&mut self) -> Result<String, WireError> {
        let len = usize::from(self.u16()?);
        let bytes = self.take(len)?;
        std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| WireError::InvalidUtf8)
    }

    fn opt_string(&mut self) -> Result<Option<String>, WireError> {
        if self.bool()? {
            Ok(Some(self.string()?))
        } else {
            Ok(None)
        }
    }

    fn finish(self) -> Result<(), WireError> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(WireError::TrailingBytes(self.0.len()))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    #[test]
    fn studio_messages_round_trip_through_binary_frames() {
        let messages = [
            StudioToHelper::Find { active: true },
            StudioToHelper::Find { active: false },
            StudioToHelper::Open {
                receiver: 42,
                ndi_name: "PHONE (NDI HX Camera)".into(),
                url_address: Some("192.168.1.50:5961".into()),
                quality: NdiQuality::LowBandwidth,
                sound: true,
                alpha: false,
                section: "rbs-ndi-abc123".into(),
            },
            StudioToHelper::Open {
                receiver: 7,
                ndi_name: "STUDIO (vMix)".into(),
                url_address: None,
                quality: NdiQuality::Full,
                sound: false,
                alpha: true,
                section: "rbs-ndi-def456".into(),
            },
            StudioToHelper::Bandwidth {
                receiver: 42,
                video: false,
            },
            StudioToHelper::Close { receiver: 42 },
            StudioToHelper::Shutdown,
        ];
        let mut wire = Vec::new();
        for msg in &messages {
            let payload = encode_studio(msg).expect("encode");
            write_frame(&mut wire, &payload).expect("write");
        }
        let mut cur = Cursor::new(wire);
        for expected in &messages {
            let raw = read_frame(&mut cur).expect("read").expect("frame");
            assert_eq!(&decode_studio(&raw).expect("decode"), expected);
        }
        assert_eq!(read_frame(&mut cur).expect("eof"), None);
    }

    #[test]
    fn helper_messages_round_trip_through_binary_frames() {
        let messages = [
            HelperToStudio::Hello {
                version: PROTOCOL_VERSION,
                runtime_version: "6.0.1.0".into(),
            },
            HelperToStudio::Found {
                sources: vec![
                    FoundSource {
                        name: "MAC (OBS)".into(),
                        url: "192.168.1.10:5961".into(),
                    },
                    FoundSource {
                        name: "PHONE (Camera)".into(),
                        url: "192.168.1.22:5961".into(),
                    },
                ],
            },
            HelperToStudio::Opened {
                receiver: 1,
                width: 1920,
                height: 1080,
            },
            HelperToStudio::Resized {
                receiver: 1,
                section: "rbs-ndi-new".into(),
            },
            HelperToStudio::Status {
                receiver: 1,
                connected: true,
                hx: true,
                fps: 59.94,
                bit_rate: 12_500_000,
                dropped: 3,
            },
            HelperToStudio::Failed {
                receiver: 0,
                reason: REASON_RUNTIME_TOO_OLD.into(),
            },
        ];
        let mut wire = Vec::new();
        for msg in &messages {
            let payload = encode_helper(msg).expect("encode");
            write_frame(&mut wire, &payload).expect("write");
        }
        let mut cur = Cursor::new(wire);
        for expected in &messages {
            let raw = read_frame(&mut cur).expect("read").expect("frame");
            assert_eq!(&decode_helper(&raw).expect("decode"), expected);
        }
    }

    #[test]
    fn malformed_frames_are_rejected_without_panicking() {
        assert_eq!(decode_studio(&[]), Err(WireError::Truncated));
        assert_eq!(decode_studio(&[99]), Err(WireError::UnknownTag(99)));
        assert_eq!(
            decode_studio(&[1, 2]),
            Err(WireError::InvalidEnum("bool", 2))
        );
        assert_eq!(decode_studio(&[5, 0]), Err(WireError::TrailingBytes(1)));
        let oversized = ((MAX_PAYLOAD as u32) + 1).to_le_bytes();
        let mut cur = Cursor::new(oversized);
        assert!(read_frame(&mut cur).is_err());
    }
}
