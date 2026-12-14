//! Platform-neutral part of the cursor shape read (ADR-0247 decision 7): turning the
//! bitmaps `GetIconInfo` gives into straight RGBA. Pure, so its tests run on every OS.
//!
//! A Windows cursor is one of three kinds:
//!
//! - **Colour with alpha**: a 32-bit colour bitmap whose alpha channel is used; the
//!   mask is ignored.
//! - **Colour without alpha**: a colour bitmap and a 1-bit AND mask. AND 0 shows the
//!   colour; AND 1 with black colour is transparent; AND 1 with any other colour
//!   inverts (XORs) the screen under it.
//! - **Monochrome**: no colour bitmap; one 1-bit bitmap twice the cursor's height, the
//!   AND mask on top and the XOR mask below. AND 0 XOR 0 black, AND 0 XOR 1 white,
//!   AND 1 XOR 0 transparent, AND 1 XOR 1 inverts.
//!
//! Straight alpha cannot invert, so an inverting pixel becomes opaque black and every
//! transparent pixel touching one (8 neighbours) becomes opaque white: a one-pixel
//! outline that reads on dark and light pictures alike. The shape then says `invert`.

/// A converted image: `width * height * 4` straight RGBA bytes, rows top down.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pixels {
    pub rgba: Vec<u8>,
    pub invert: bool,
}

/// Reads bit `x` of a 1-bit row (most significant bit first, as in a DIB).
fn bit(row: &[u8], x: usize) -> bool {
    row.get(x / 8).is_some_and(|b| b & (0x80 >> (x % 8)) != 0)
}

/// Bytes per row of a 1-bit DIB: rows are padded to 4 bytes.
pub(crate) fn mono_stride(width: u32) -> usize {
    (width as usize).div_ceil(32) * 4
}

const BLACK: [u8; 4] = [0, 0, 0, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];
const CLEAR: [u8; 4] = [0, 0, 0, 0];

/// What one pixel does before the outline pass.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Px {
    Rgba([u8; 4]),
    Invert,
}

/// A colour cursor. `bgra`: top-down 32-bit rows (`width * 4` bytes each), as
/// `GetDIBits` gives them with a negative height. `and_mask`: top-down 1-bit rows of
/// [`mono_stride`] bytes, or empty when the cursor has none. Returns `None` when a
/// buffer is too short for the size.
pub(crate) fn from_colour(bgra: &[u8], and_mask: &[u8], width: u32, height: u32) -> Option<Pixels> {
    let (w, h) = (width as usize, height as usize);
    if bgra.len() < w * h * 4 {
        return None;
    }
    let has_alpha = bgra.chunks_exact(4).take(w * h).any(|p| p[3] != 0);
    let stride = mono_stride(width);
    if !has_alpha && !and_mask.is_empty() && and_mask.len() < stride * h {
        return None;
    }
    let mut px = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) * 4;
            let [b, g, r, a] = [bgra[i], bgra[i + 1], bgra[i + 2], bgra[i + 3]];
            px.push(if has_alpha {
                Px::Rgba([r, g, b, a])
            } else {
                let and = !and_mask.is_empty() && bit(&and_mask[y * stride..], x);
                match (and, r | g | b != 0) {
                    (false, _) => Px::Rgba([r, g, b, 255]),
                    (true, false) => Px::Rgba(CLEAR),
                    (true, true) => Px::Invert,
                }
            });
        }
    }
    Some(finish(&px, w, h))
}

/// A monochrome cursor. `mask`: top-down 1-bit rows of [`mono_stride`] bytes,
/// `2 * height` of them (AND mask, then XOR mask). Returns `None` when it is too short.
pub(crate) fn from_mono(mask: &[u8], width: u32, height: u32) -> Option<Pixels> {
    let (w, h) = (width as usize, height as usize);
    let stride = mono_stride(width);
    if mask.len() < stride * h * 2 {
        return None;
    }
    let mut px = Vec::with_capacity(w * h);
    for y in 0..h {
        let and_row = &mask[y * stride..];
        let xor_row = &mask[(y + h) * stride..];
        for x in 0..w {
            px.push(match (bit(and_row, x), bit(xor_row, x)) {
                (false, false) => Px::Rgba(BLACK),
                (false, true) => Px::Rgba(WHITE),
                (true, false) => Px::Rgba(CLEAR),
                (true, true) => Px::Invert,
            });
        }
    }
    Some(finish(&px, w, h))
}

/// Inverting pixels to black, their transparent neighbours to white.
fn finish(px: &[Px], w: usize, h: usize) -> Pixels {
    let invert = px.contains(&Px::Invert);
    let mut rgba = Vec::with_capacity(w * h * 4);
    for (i, p) in px.iter().enumerate() {
        let out = match *p {
            Px::Invert => BLACK,
            Px::Rgba(c) if invert && c[3] == 0 && touches_invert(px, w, h, i) => WHITE,
            Px::Rgba(c) => c,
        };
        rgba.extend_from_slice(&out);
    }
    Pixels { rgba, invert }
}

fn touches_invert(px: &[Px], w: usize, h: usize, i: usize) -> bool {
    let (x, y) = ((i % w) as isize, (i / w) as isize);
    (-1..=1).any(|dy| {
        (-1..=1).any(|dx| {
            let (nx, ny) = (x + dx, y + dy);
            (dx, dy) != (0, 0)
                && (0..w as isize).contains(&nx)
                && (0..h as isize).contains(&ny)
                && px[ny as usize * w + nx as usize] == Px::Invert
        })
    })
}

/// The standard cursors whose names the track records (`shape_def.name`), in the
/// order `IDC_*` ids are looked up. The names are the file format's, not Windows'.
pub(crate) const STANDARD: [(u16, &str); 13] = [
    (32512, "arrow"),       // IDC_ARROW
    (32513, "ibeam"),       // IDC_IBEAM
    (32514, "wait"),        // IDC_WAIT
    (32515, "crosshair"),   // IDC_CROSS
    (32649, "hand"),        // IDC_HAND
    (32644, "resize_ew"),   // IDC_SIZEWE
    (32645, "resize_ns"),   // IDC_SIZENS
    (32642, "resize_nwse"), // IDC_SIZENWSE
    (32643, "resize_nesw"), // IDC_SIZENESW
    (32646, "move"),        // IDC_SIZEALL
    (32648, "not_allowed"), // IDC_NO
    (32650, "progress"),    // IDC_APPSTARTING
    (32651, "help"),        // IDC_HELP
];

#[cfg(test)]
mod tests {
    use super::*;

    /// A 2x1 monochrome cursor: one 4-byte row per mask row.
    fn mono(and: u8, xor: u8) -> Vec<u8> {
        vec![and, 0, 0, 0, xor, 0, 0, 0]
    }

    #[test]
    fn mono_truth_table() {
        // Pixel 0: AND 0 XOR 0 (black); pixel 1: AND 0 XOR 1 (white).
        let p = from_mono(&mono(0b0000_0000, 0b0100_0000), 2, 1).unwrap();
        assert_eq!(p.rgba, [BLACK, WHITE].concat());
        assert!(!p.invert);
        // Pixel 0: AND 1 XOR 0 (clear); pixel 1: AND 1 XOR 1 (inverts).
        let p = from_mono(&mono(0b1100_0000, 0b0100_0000), 2, 1).unwrap();
        assert_eq!(
            p.rgba,
            [WHITE, BLACK].concat(),
            "clear pixel beside an inverting one is the outline"
        );
        assert!(p.invert);
    }

    #[test]
    fn outline_rings_an_inverting_pixel_and_stops_one_pixel_out() {
        // 4x4, every pixel AND 1; only (1,1) has XOR 1.
        let mut mask = [0xF0, 0, 0, 0].repeat(4);
        mask.extend([[0, 0, 0, 0], [0x40, 0, 0, 0], [0, 0, 0, 0], [0, 0, 0, 0]].concat());
        let p = from_mono(&mask, 4, 4).unwrap();
        let at = |x: usize, y: usize| &p.rgba[(y * 4 + x) * 4..][..4];
        assert_eq!(at(1, 1), BLACK);
        for (x, y) in [
            (0, 0),
            (1, 0),
            (2, 0),
            (0, 1),
            (2, 1),
            (0, 2),
            (1, 2),
            (2, 2),
        ] {
            assert_eq!(at(x, y), WHITE, "({x},{y})");
        }
        for (x, y) in [(3, 0), (3, 3), (0, 3), (3, 1)] {
            assert_eq!(at(x, y), CLEAR, "({x},{y})");
        }
    }

    #[test]
    fn colour_with_alpha_is_copied_and_ignores_the_mask() {
        let bgra = [10, 20, 30, 128, 0, 0, 0, 0];
        let p = from_colour(&bgra, &[0xFF, 0, 0, 0], 2, 1).unwrap();
        assert_eq!(p.rgba, [30, 20, 10, 128, 0, 0, 0, 0]);
        assert!(!p.invert);
    }

    #[test]
    fn colour_without_alpha_uses_the_and_mask() {
        // Pixel 0 AND 0 red; pixel 1 AND 1 black (clear); pixel 2 AND 1 white (inverts).
        let bgra = [0, 0, 255, 0, 0, 0, 0, 0, 255, 255, 255, 0];
        let p = from_colour(&bgra, &[0b0110_0000, 0, 0, 0], 3, 1).unwrap();
        assert_eq!(p.rgba, [[255, 0, 0, 255], WHITE, BLACK].concat());
        assert!(p.invert);
    }

    #[test]
    fn short_buffers_are_refused() {
        assert_eq!(from_mono(&[0; 7], 2, 1), None);
        assert_eq!(from_colour(&[0; 7], &[], 2, 1), None);
        assert_eq!(from_colour(&[0; 8], &[0; 3], 2, 1), None);
        assert_eq!(mono_stride(1), 4);
        assert_eq!(mono_stride(33), 8);
    }
}
