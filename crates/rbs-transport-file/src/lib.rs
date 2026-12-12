//! File transport adapter for the RBS transport port (`rbs-transport`).
//!
//! Writes the chunks of any muxer (`container.*` input) to a local file. All file I/O,
//! including opening, runs on a thread the session starts in `start` and stops in
//! `finish` or `Drop`; `send` only moves the chunk (a reference-count increment) into
//! a wait-free single-producer single-consumer ring and never blocks.
//!
//! Behaviour:
//! - Files never drop data. When the queue limits are reached (bytes, or media
//!   duration between the newest queued chunk and the last written one), or the ring
//!   is full, `send` returns the recoverable `TransportError::QueueFull` and nothing
//!   is queued; the output worker retries (output-ports spec, "QueueFull").
//! - The I/O thread is woken per batch, not per chunk: at 128 KiB queued (or half the
//!   byte limit), half the ring, half the duration limit, or a header, trailer or
//!   patch; otherwise it takes what is queued at most 250 ms later (perf audit E-12).
//! - `Patch` chunks are applied (`transport.seekable`): the writer seeks, overwrites
//!   and returns to the end.
//! - `finish` writes what is queued, flushes, syncs the data to disk (regular files)
//!   and joins the thread within the timeout. If the timeout passes, the rest is discarded, the
//!   thread is stopped after its current write, and `Timeout` is returned.
//! - Write errors are reported once as `TransportEvent::Disconnected`, returned once by
//!   `send` (later calls return `Closed`); the file is not retried.
//! - `finish(timeout)` never blocks longer than `timeout`; `Drop` waits at most 200 ms.
//!   A thread stuck in an OS call past that is detached (output-ports invariant 4).
//!
//! URLs: `file:///absolute/path` or `file://localhost/absolute/path`; on Windows also
//! `file:///C:/path`, `file://C:\path` and `file://host/share/path` (UNC). Percent-escapes
//! are decoded; relative paths and (outside Windows) remote hosts are refused. An
//! existing file is truncated. A secret and a reconnect policy have no meaning for a
//! file and are ignored; adapter options are refused (there are none).

mod session;

use std::path::PathBuf;

use rbs_core::capability::{CapabilitySet, CapabilityValue};
use rbs_core::media::ContainerId;
use rbs_core::registry::{AdapterFactory, AdapterId, ProbeError};
use rbs_transport::{
    CreateError, Transport, TransportConfig, TransportFactory, TransportInput, caps,
};

/// Stable adapter id.
pub const ADAPTER_ID: &str = "org.rbs.transport.file";

/// Factory for file transport sessions. Probing is free: no files are touched.
#[derive(Debug, Default, Clone, Copy)]
pub struct FileTransportFactory;

impl AdapterFactory for FileTransportFactory {
    fn id(&self) -> AdapterId {
        AdapterId::new(ADAPTER_ID)
    }

    fn display_name(&self) -> &str {
        "File"
    }

    fn probe(&self) -> Result<CapabilitySet, ProbeError> {
        let inputs = ContainerId::ALL
            .iter()
            .map(|c| c.transport_input().to_owned())
            .collect();
        Ok(CapabilitySet::new()
            .with(caps::SCHEMES, CapabilityValue::Set(vec!["file".to_owned()]))
            .with(caps::INPUT, CapabilityValue::Set(inputs))
            .with(caps::SEEKABLE, CapabilityValue::Flag(true)))
    }
}

impl TransportFactory for FileTransportFactory {
    fn create(&self, config: &TransportConfig) -> Result<Box<dyn Transport>, CreateError> {
        if config.scheme().as_deref() != Some("file") {
            return Err(CreateError::Unsupported {
                what: "URL scheme (this adapter writes file:// URLs)".into(),
            });
        }
        if config.input == TransportInput::Packets {
            return Err(CreateError::Unsupported {
                what: "packet input (files take muxer chunks)".into(),
            });
        }
        if let Some((key, _)) = config.adapter_options.first() {
            return Err(CreateError::Unsupported {
                what: format!("adapter option {key:?} (the file transport has none)"),
            });
        }
        let path = file_path(&config.url).map_err(CreateError::InvalidConfig)?;
        Ok(Box::new(session::FileTransport::new(path, config.queue)))
    }
}

/// The `file://` URL of an absolute path; defined in the port so the studio host can
/// build output URLs without naming this adapter (ADR-0159).
pub use rbs_transport::file_url;

/// The path of a `file://` URL (RFC 8089): `file:///abs/path` or
/// `file://localhost/abs/path`; on Windows also `file:///C:/path`, `file://C:\path` and
/// `file://host/share/path` (a UNC path). Percent-escapes are decoded. The path must be
/// absolute.
fn file_path(url: &str) -> Result<PathBuf, String> {
    let rest = url
        .split_once("://")
        .map(|(_, rest)| rest)
        .ok_or("not a URL")?;
    let rest = percent_decode(rest)?;
    let (host, path) = match rest.find('/') {
        Some(0) => ("", rest.as_str()),
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest.as_str(), ""),
    };
    let path = match host {
        "" | "localhost" => strip_drive_slash(path).to_owned(),
        _ if is_drive(host) => rest.clone(),
        _ if cfg!(windows) => format!(r"\\{host}{}", path.replace('/', r"\")),
        _ => return Err(format!("remote host {host:?} in a file URL")),
    };
    if path.is_empty() {
        return Err("file URL without a path".into());
    }
    let path = PathBuf::from(path);
    if !path.is_absolute() {
        return Err("file URL with a relative path".into());
    }
    Ok(path)
}

/// Whether `s` starts with a Windows drive (`C:` then a separator or nothing). Only
/// on Windows; elsewhere `C:` is an ordinary (relative) name.
fn is_drive(s: &str) -> bool {
    let b = s.as_bytes();
    cfg!(windows)
        && b.len() >= 2
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && b.get(2).is_none_or(|c| matches!(c, b'/' | b'\\'))
}

/// `/C:/x` becomes `C:/x` on Windows.
fn strip_drive_slash(path: &str) -> &str {
    match path.strip_prefix('/') {
        Some(rest) if is_drive(rest) => rest,
        _ => path,
    }
}

fn percent_decode(s: &str) -> Result<String, String> {
    if !s.contains('%') {
        return Ok(s.to_owned());
    }
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = s
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
                .ok_or("bad percent-escape in the file URL")?;
            out.push(hex);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| "file URL path is not UTF-8".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `file_url` is the inverse of the URL parsing: the path comes back.
    #[test]
    fn file_urls_round_trip() {
        let dir = std::env::temp_dir().join("rbs url a b%#?");
        let path = dir.join("rec 1.mkv");
        assert_eq!(file_path(&file_url(&path)).unwrap(), path);
    }

    #[test]
    fn parses_file_urls() {
        let ok = |url: &str| file_path(url).unwrap();
        #[cfg(unix)]
        {
            assert_eq!(ok("file:///tmp/a.ts"), PathBuf::from("/tmp/a.ts"));
            assert_eq!(ok("file://localhost/tmp/a.ts"), PathBuf::from("/tmp/a.ts"));
            assert_eq!(
                ok("file:///tmp/my%20rec.ts"),
                PathBuf::from("/tmp/my rec.ts")
            );
            assert!(file_path("file://host/share/a.ts").is_err(), "remote host");
            assert!(file_path("file:///C:/a.ts").is_ok(), "an absolute /C:/a.ts");
            assert!(file_path("file://C:/a.ts").is_err(), "a host named C:");
        }
        #[cfg(windows)]
        {
            assert_eq!(ok("file:///C:/rec/a.mp4"), PathBuf::from("C:/rec/a.mp4"));
            assert_eq!(ok("file://C:\\rec\\a.mp4"), PathBuf::from("C:\\rec\\a.mp4"));
            assert_eq!(ok("file://localhost/C:/a.mp4"), PathBuf::from("C:/a.mp4"));
            assert_eq!(
                ok("file://server/share/a.mp4"),
                PathBuf::from(r"\\server\share\a.mp4")
            );
        }
        assert!(file_path("file://").is_err());
        assert!(file_path("file:///").is_ok() || cfg!(windows));
        assert!(file_path("file://rel/x").is_err() || cfg!(windows));
        assert!(file_path("file:///a%2").is_err(), "bad escape");
        assert!(file_path("file:///a%ff").is_err(), "not UTF-8");
        assert!(file_path("/tmp/a").is_err());
    }
}
