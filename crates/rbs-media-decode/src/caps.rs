//! Capability keys of the media-file decode port (ADR-0108 decision 4).

use rbs_core::capability::CapabilityKey;

/// Pixel path: a set containing `zero-copy`, `cpu-upload`, or both.
/// The host prefers `zero-copy`.
pub const PIXEL: CapabilityKey = CapabilityKey::new_static("media.decode.pixel");

/// `open` and the first picture return at once: the adapter never reads the file or
/// opens a device (the scripted test adapter). When every candidate adapter of a
/// source declares it, the host opens on the control thread; otherwise the probe and
/// every open run on the source's worker thread (ADR-0108 decisions 3 and 7).
pub const OPEN_INSTANT: CapabilityKey = CapabilityKey::new_static("media.open.instant");

/// The adapter honours [`crate::DecodeTarget::sound_only`] (ADR-0277 decision 3): it
/// overrides `open_for` to open only the sound. Only adapters that declare it are
/// candidates of an audio file source. A flag.
pub const SOUND_ONLY: CapabilityKey = CapabilityKey::new_static("media.decode.sound_only");
