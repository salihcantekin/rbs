//! QuickTime Animation (`rle `) pictures at 24 and 32 bits per pixel, drawn over the
//! previous picture into a straight-alpha `Rgba8` canvas (ADR-0280 decision 1).
//!
//! A sample is a 4-byte size, a 16-bit header and, when the header's bit 3 is set, the
//! first line and the number of lines it changes (each followed by 2 unused bytes).
//! Each changed line starts with a skip byte (pixels to skip plus one), then codes: 0
//! is another skip byte, -1 ends the line, a negative `n` repeats the next pixel `n`
//! times, a positive `n` copies the next `n` pixels. Pixels are A R G B (32 bits) or
//! R G B (24 bits). A sample of 8 bytes or less changes nothing.

use rbs_media_decode::DecodeError;

fn damaged() -> DecodeError {
    DecodeError::Failed("damaged QuickTime Animation picture".into())
}

/// Whether `sample` changes nothing (the picture repeats).
pub(crate) fn is_repeat(sample: &[u8]) -> bool {
    sample.len() <= 8
}

/// Applies `sample` to `canvas` (`width` x `height` straight-alpha `Rgba8`, stored
/// orientation). `depth` is 24 or 32.
pub(crate) fn apply(
    sample: &[u8],
    canvas: &mut [u8],
    width: u32,
    height: u32,
    depth: u16,
) -> Result<(), DecodeError> {
    if is_repeat(sample) {
        return Ok(());
    }
    let bpp = match depth {
        32 => 4usize,
        24 => 3,
        _ => return Err(DecodeError::Unsupported(format!("{depth}-bit Animation"))),
    };
    let (w, h) = (width as usize, height as usize);
    if canvas.len() != w * h * 4 {
        return Err(damaged());
    }
    let mut r = Reader {
        data: sample,
        at: 4,
    };
    let header = r.u16()?;
    let (start, lines) = if header & 0x0008 != 0 {
        let start = usize::from(r.u16()?);
        r.skip(2)?;
        let lines = usize::from(r.u16()?);
        r.skip(2)?;
        (start, lines)
    } else {
        (0, h)
    };
    if start.checked_add(lines).is_none_or(|end| end > h) {
        return Err(damaged());
    }
    for line in start..start + lines {
        let row = &mut canvas[line * w * 4..(line + 1) * w * 4];
        // Pixel position on the line; the skip byte is the pixels to skip plus one.
        let mut x = usize::from(r.u8()?).checked_sub(1).ok_or_else(damaged)?;
        loop {
            let code = r.u8()? as i8;
            match code {
                -1 => break,
                0 => {
                    let skip = usize::from(r.u8()?).checked_sub(1).ok_or_else(damaged)?;
                    x += skip;
                }
                n if n < 0 => {
                    let count = usize::from(n.unsigned_abs());
                    let pixel = r.pixel(bpp)?;
                    let end = x
                        .checked_add(count)
                        .filter(|&e| e <= w)
                        .ok_or_else(damaged)?;
                    for px in row[x * 4..end * 4].chunks_exact_mut(4) {
                        px.copy_from_slice(&pixel);
                    }
                    x = end;
                }
                n => {
                    let count = n as usize;
                    let end = x
                        .checked_add(count)
                        .filter(|&e| e <= w)
                        .ok_or_else(damaged)?;
                    for i in x..end {
                        let pixel = r.pixel(bpp)?;
                        row[i * 4..i * 4 + 4].copy_from_slice(&pixel);
                    }
                    x = end;
                }
            }
        }
    }
    Ok(())
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn u8(&mut self) -> Result<u8, DecodeError> {
        let v = *self.data.get(self.at).ok_or_else(damaged)?;
        self.at += 1;
        Ok(v)
    }

    fn u16(&mut self) -> Result<u16, DecodeError> {
        Ok(u16::from_be_bytes([self.u8()?, self.u8()?]))
    }

    fn skip(&mut self, n: usize) -> Result<(), DecodeError> {
        self.at = self
            .at
            .checked_add(n)
            .filter(|&a| a <= self.data.len())
            .ok_or_else(damaged)?;
        Ok(())
    }

    /// One pixel as `Rgba8`: A R G B for 32 bits, R G B (opaque) for 24.
    fn pixel(&mut self, bpp: usize) -> Result<[u8; 4], DecodeError> {
        let bytes = self.data.get(self.at..self.at + bpp).ok_or_else(damaged)?;
        self.at += bpp;
        Ok(match bytes {
            [a, r, g, b] => [*r, *g, *b, *a],
            [r, g, b] => [*r, *g, *b, 255],
            _ => return Err(damaged()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 4x2 32-bit sample: line 0 copies two pixels then repeats one twice; line 1
    /// skips one pixel and copies one.
    fn sample() -> Vec<u8> {
        let mut s = vec![0, 0, 0, 0, 0x00, 0x08, 0, 0, 0, 0, 0, 2, 0, 0];
        s.extend_from_slice(&[
            1, 2, 10, 11, 12, 13, 20, 21, 22, 23, 0xFE, 30, 31, 32, 33, 0xFF,
        ]);
        s.extend_from_slice(&[2, 1, 40, 41, 42, 43, 0xFF]);
        s
    }

    #[test]
    fn codes_copy_repeat_and_skip() {
        let mut canvas = vec![9u8; 4 * 2 * 4];
        apply(&sample(), &mut canvas, 4, 2, 32).unwrap();
        assert_eq!(
            &canvas[..16],
            &[
                11, 12, 13, 10, 21, 22, 23, 20, 31, 32, 33, 30, 31, 32, 33, 30
            ]
        );
        // The skipped pixel keeps the previous picture.
        assert_eq!(&canvas[16..20], &[9, 9, 9, 9]);
        assert_eq!(&canvas[20..24], &[41, 42, 43, 40]);
    }

    #[test]
    fn a_short_sample_changes_nothing() {
        let mut canvas = vec![7u8; 16];
        apply(&[0, 0, 0, 8, 0, 0, 0, 0], &mut canvas, 2, 2, 32).unwrap();
        assert!(canvas.iter().all(|&b| b == 7));
    }

    #[test]
    fn a_run_past_the_line_is_refused() {
        let mut s = vec![0, 0, 0, 0, 0x00, 0x00];
        // Line 0 of a 2-pixel picture repeats a pixel 3 times.
        s.extend_from_slice(&[1, 0xFD, 1, 2, 3, 4, 0xFF]);
        let mut canvas = vec![0u8; 8];
        assert!(apply(&s, &mut canvas, 2, 1, 32).is_err());
        // Cut short.
        assert!(apply(&s[..9], &mut canvas, 2, 1, 32).is_err());
    }
}
