//! Where the native picture of a picture panel goes below its strips (the audio-only
//! strip, ADR-0237's problem strip), and whether this system draws native picture
//! layers at all.

/// The window draws native picture layers (Core Animation on macOS, DirectComposition
/// on Windows, ADR-0034, ADR-0036); Linux has none, so its picture panels show a notice.
pub(crate) const LAYERS: bool = cfg!(any(target_os = "macos", windows));

/// The picture area of a panel `[x, y, w, h]`: below its `strips` strips of height `strip` each (the audio-only strip, the problem strip of
/// ADR-0237), unless the panel is too short to keep them and the picture (then the
/// strips sit over the picture). The Slint panel uses the same rule
/// (`ProgramPanel.strip`), so presses, marks and the native picture line up.
pub(crate) fn below_strip(area: [f32; 4], strips: u32, strip: f32) -> [f32; 4] {
    let [x, y, w, h] = area;
    let n = strips as f32;
    if strips == 0 || h <= strip * (n + 1.0) {
        area
    } else {
        [x, y + strip * n, w, h - strip * n]
    }
}

#[cfg(test)]
mod tests {
    use super::below_strip;

    #[test]
    fn audio_only_picture_starts_below_the_strip() {
        assert_eq!(
            below_strip([10.0, 20.0, 400.0, 700.0], 1, 32.0),
            [10.0, 52.0, 400.0, 668.0]
        );
    }

    #[test]
    fn audio_only_and_a_problem_stack_their_strips() {
        assert_eq!(
            below_strip([10.0, 20.0, 400.0, 700.0], 2, 32.0),
            [10.0, 84.0, 400.0, 636.0]
        );
    }

    #[test]
    fn a_panel_too_short_for_the_strips_keeps_the_whole_picture() {
        let area = [0.0, 0.0, 400.0, 96.0];
        assert_eq!(below_strip(area, 2, 32.0), area);
        assert_eq!(below_strip(area, 1, 32.0), [0.0, 32.0, 400.0, 64.0]);
    }

    #[test]
    fn video_picture_keeps_the_whole_panel() {
        let area = [10.0, 20.0, 400.0, 700.0];
        assert_eq!(below_strip(area, 0, 32.0), area);
    }

    #[test]
    fn short_panel_keeps_the_whole_panel() {
        let area = [0.0, 0.0, 400.0, 64.0];
        assert_eq!(below_strip(area, 1, 32.0), area);
    }
}
