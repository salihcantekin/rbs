//! The AAC magic cookie AudioToolbox decodes with: an MPEG-4 `ES_Descriptor` (as in an
//! `esds` box) around the `AudioSpecificConfig`, the form FFmpeg's AudioToolbox
//! decoder hands it.

/// Longest cookie: the descriptors (31 bytes) and a four-byte `AudioSpecificConfig`.
pub(crate) const MAX_COOKIE: usize = 31 + 4;

/// Writes a descriptor tag and its size in the four-byte form.
fn descriptor(out: &mut [u8; MAX_COOKIE], at: &mut usize, tag: u8, size: usize) {
    let bytes = [
        tag,
        ((size >> 21) as u8 & 0x7f) | 0x80,
        ((size >> 14) as u8 & 0x7f) | 0x80,
        ((size >> 7) as u8 & 0x7f) | 0x80,
        size as u8 & 0x7f,
    ];
    out[*at..*at + 5].copy_from_slice(&bytes);
    *at += 5;
}

/// The cookie for `asc` (at most four bytes; longer is cut) and its length.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn esds_cookie(asc: &[u8]) -> ([u8; MAX_COOKIE], usize) {
    let asc = &asc[..asc.len().min(4)];
    let mut out = [0u8; MAX_COOKIE];
    let mut at = 0;
    // ES_Descriptor: ES_ID 0, no flags.
    descriptor(&mut out, &mut at, 0x03, 3 + 5 + 13 + 5 + asc.len());
    at += 3;
    // DecoderConfigDescriptor: MPEG-4 audio (0x40), audio stream (0x15), buffer size
    // and bitrates 0.
    descriptor(&mut out, &mut at, 0x04, 13 + 5 + asc.len());
    out[at] = 0x40;
    out[at + 1] = 0x15;
    at += 13;
    // DecoderSpecificInfo: the AudioSpecificConfig.
    descriptor(&mut out, &mut at, 0x05, asc.len());
    out[at..at + asc.len()].copy_from_slice(asc);
    at += asc.len();
    (out, at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_the_asc_in_es_and_decoder_config_descriptors() {
        let (c, len) = esds_cookie(&[0x11, 0x90]);
        assert_eq!(len, 33);
        assert_eq!(&c[..5], &[0x03, 0x80, 0x80, 0x80, 28]);
        assert_eq!(&c[5..8], &[0, 0, 0]);
        assert_eq!(&c[8..13], &[0x04, 0x80, 0x80, 0x80, 20]);
        assert_eq!(&c[13..15], &[0x40, 0x15]);
        assert_eq!(&c[26..31], &[0x05, 0x80, 0x80, 0x80, 2]);
        assert_eq!(&c[31..33], &[0x11, 0x90]);
        let (_, he) = esds_cookie(&[0x2b, 0x11, 0x88, 0x00]);
        assert_eq!(he, MAX_COOKIE);
    }
}
