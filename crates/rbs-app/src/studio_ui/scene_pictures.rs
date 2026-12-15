//! The Scenes grid's remembered pictures (ADR-0251 decision 7): each scene's last
//! picture, already shrunk, as a Slint image, in memory only. At most
//! [`MAX_REMEMBERED`] scenes; the least recently shown goes first and its tile falls
//! back to the layout sketch. Nothing is written to disk.

use slint::Image;

/// The most scenes whose picture is kept (about 64 MB at 16:9, 480 px wide).
pub(crate) const MAX_REMEMBERED: usize = 64;

/// Remembered pictures by scene id, the most recently shown last.
#[derive(Default)]
pub(crate) struct ScenePictures {
    kept: Vec<(u32, Image)>,
}

impl ScenePictures {
    /// The scene's remembered picture.
    pub(crate) fn get(&self, scene: u32) -> Option<&Image> {
        self.kept
            .iter()
            .find(|(id, _)| *id == scene)
            .map(|(_, p)| p)
    }

    /// Keeps `picture` as the scene's, the most recent one; drops the oldest past the cap.
    pub(crate) fn put(&mut self, scene: u32, picture: Image) {
        self.kept.retain(|(id, _)| *id != scene);
        if self.kept.len() >= MAX_REMEMBERED {
            self.kept.remove(0);
        }
        self.kept.push((scene, picture));
    }

    /// Drops the pictures of scenes `keep` says are gone; true when one was dropped.
    pub(crate) fn retain(&mut self, keep: impl Fn(u32) -> bool) -> bool {
        let before = self.kept.len();
        self.kept.retain(|(id, _)| keep(*id));
        self.kept.len() != before
    }

    /// Drops every picture (a collection switch, a canvas change, a studio restart).
    pub(crate) fn clear(&mut self) {
        self.kept.clear();
    }

    /// How many scenes have a picture.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.kept.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pic() -> Image {
        Image::from_rgba8(slint::SharedPixelBuffer::new(2, 2))
    }

    #[test]
    fn the_least_recently_shown_goes_first_past_the_cap() {
        let mut p = ScenePictures::default();
        for id in 0..MAX_REMEMBERED as u32 {
            p.put(id, pic());
        }
        // Shown again: scene 0 is now the most recent, so scene 1 is the oldest.
        p.put(0, pic());
        p.put(1000, pic());
        assert_eq!(p.len(), MAX_REMEMBERED);
        assert!(p.get(0).is_some());
        assert!(p.get(1).is_none());
        assert!(p.get(1000).is_some());
    }

    #[test]
    fn removed_scenes_lose_their_picture_and_clear_drops_all() {
        let mut p = ScenePictures::default();
        p.put(1, pic());
        p.put(2, pic());
        assert!(p.retain(|id| id != 2));
        assert!(!p.retain(|id| id != 2));
        assert!(p.get(1).is_some() && p.get(2).is_none());
        p.clear();
        assert_eq!(p.len(), 0);
    }
}
