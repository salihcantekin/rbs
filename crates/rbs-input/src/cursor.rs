//! The shape of the system cursor (ADR-0247 decision 7): a cold-path read for the
//! cursor track, never called on a real-time thread.

/// One cursor image as the OS shows it.
///
/// Sizes and the hot spot are in the cursor's points; the image is `width` by `height`
/// pixels of straight-alpha sRGB RGBA, `scale` pixels per point.
#[derive(Debug, Clone, PartialEq)]
pub struct CursorShape {
    /// Identifies the shape so a reader can tell a known one without comparing pixels:
    /// the cursor handle on Windows, a hash of the drawn image on macOS.
    pub key: u64,
    /// Size in points.
    pub size_pt: [f32; 2],
    /// Hot spot in points from the top-left.
    pub hot_pt: [f32; 2],
    /// Image pixels per point.
    pub scale: f32,
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
    /// `width * height * 4` bytes, straight-alpha sRGB RGBA, rows top to bottom.
    pub rgba: Vec<u8>,
    /// A standard cursor's name when the OS tells it (`"arrow"`, `"ibeam"`, ...).
    pub name: Option<&'static str>,
    /// The OS cursor inverts the pixels under it in places; the image shows them black
    /// with a white outline.
    pub invert: bool,
}

impl CursorShape {
    /// Whether the image holds exactly `width * height * 4` bytes and a size above 0.
    pub fn is_well_formed(&self) -> bool {
        self.width > 0
            && self.height > 0
            && self.rgba.len() as u64 == u64::from(self.width) * u64::from(self.height) * 4
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(width: u32, height: u32, bytes: usize) -> CursorShape {
        CursorShape {
            key: 1,
            size_pt: [width as f32, height as f32],
            hot_pt: [0.0, 0.0],
            scale: 1.0,
            width,
            height,
            rgba: vec![0; bytes],
            name: None,
            invert: false,
        }
    }

    #[test]
    fn a_shape_is_well_formed_only_with_the_right_byte_count() {
        assert!(shape(2, 3, 24).is_well_formed());
        assert!(!shape(2, 3, 23).is_well_formed());
        assert!(!shape(0, 3, 0).is_well_formed());
    }
}
