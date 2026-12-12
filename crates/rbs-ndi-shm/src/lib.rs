//! Studio-allocated shared memory rings and runtime path lookup for the NDI helper
//! process (ADR-0229 decisions 2, 3 and 5; spec `ndi-source.md`).
//!
//! This crate is `Class::Support` and isolates OS shared-memory mappings and runtime
//! path permission checks so `rbs-ndi-ipc` stays OS-free and `rbs-sources` stays pure.

mod os;
pub mod ring;
pub mod runtime;
pub mod validate;

pub use os::remove_section;
pub use ring::{
    HEADER_BYTES, NdiSection, OwnedPicture, OwnedSound, SLOT_HEADER_BYTES, section_bytes,
};
pub use runtime::{
    PathClass, RuntimeCandidate, find_runtime_library, is_safe_env_library, runtime_exists,
};
pub use validate::{
    ColorMatrix, ColorRange, DEFAULT_SOUND_SLOT_BYTES, LAYOUT_VERSION, MAGIC, MAX_DIMENSION,
    MAX_FRAME_BYTES, MAX_SAMPLE_RATE, MAX_SOUND_CHANNELS, MIN_SAMPLE_RATE, PIC_SLOTS, PictureMeta,
    PixelLayout, RawHeader, RawPictureMeta, RawSoundMeta, SOUND_SLOTS, SoundMeta, ValidationError,
    default_picture_capacity, fuzz_validate_bytes, validate_header, validate_picture_meta,
    validate_sound_meta,
};
