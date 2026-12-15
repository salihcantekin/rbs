//! The Scenes grid's remembered pictures (ADR-0251 decision 7): each scene's last
//! picture, already shrunk, as a Slint image, in memory only. At most
//! [`MAX_REMEMBERED`] scenes; the least recently shown goes first and its tile falls
//! back to the layout sketch. Nothing is written to disk.

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use rbs_core::media::{FramePayload, PixelFormat, VideoFrame};
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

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

/// The longer side of a remembered picture, in pixels (480 x 270 at 16:9).
pub(crate) const PICTURE_LONG_SIDE: u32 = 480;

thread_local! {
    /// A shrink runs on its worker (UI thread's view).
    static BUSY: Cell<bool> = const { Cell::new(false) };
    /// The newest frame that came while one was shrunk; it replaces an older one.
    static NEXT: RefCell<Option<(u32, Arc<VideoFrame>)>> = const { RefCell::new(None) };
}

/// The size a `w` x `h` picture is shrunk to: its longer side at most
/// [`PICTURE_LONG_SIDE`], the shape kept, never larger than it is.
pub(crate) fn shrunk_size(w: u32, h: u32) -> (u32, u32) {
    let long = w.max(h);
    if long <= PICTURE_LONG_SIDE || long == 0 {
        return (w, h);
    }
    let scale = |v: u32| {
        u32::try_from(u64::from(v) * u64::from(PICTURE_LONG_SIDE) / u64::from(long))
            .unwrap_or(1)
            .max(1)
    };
    (scale(w), scale(h))
}

/// A frame's straight RGBA rows packed without padding, with its size; `None` for a
/// frame that is not an RGBA system frame.
fn packed_rgba(frame: &VideoFrame) -> Option<(Vec<u8>, u32, u32)> {
    let FramePayload::System(sys) = frame.payload() else {
        return None;
    };
    let format = frame.format();
    if format.pixel_format != PixelFormat::Rgba8 {
        return None;
    }
    let (w, h) = (format.size.width, format.size.height);
    let (bytes, stride) = sys.plane(0)?;
    let row = w as usize * 4;
    let mut out = Vec::with_capacity(row * h as usize);
    for y in 0..h as usize {
        out.extend_from_slice(bytes.get(y * stride..y * stride + row)?);
    }
    Some((out, w, h))
}

/// The shrunk picture of `frame` as a pixel buffer (worker thread).
fn shrink(frame: &VideoFrame) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
    let (rgba, w, h) = packed_rgba(frame)?;
    let (dw, dh) = shrunk_size(w, h);
    let small = if (dw, dh) == (w, h) {
        rgba
    } else {
        rbs_app::thumbnail::shrink_rgba(&rgba, w, h, dw, dh)
    };
    (!small.is_empty()).then(|| SharedPixelBuffer::clone_from_slice(&small, dw, dh))
}

/// A scene's raw picture from the studio (UI thread): shrunk on a worker, one at a
/// time, then kept by the studio view (ADR-0251 decisions 6 and 7). The frame is moved
/// to the worker, never copied on this thread.
pub(crate) fn arrived(scene: u32, frame: Arc<VideoFrame>) {
    if BUSY.with(Cell::get) {
        NEXT.with(|n| *n.borrow_mut() = Some((scene, frame)));
        return;
    }
    BUSY.with(|b| b.set(true));
    let spawned = std::thread::Builder::new()
        .name("rbs-scene-picture".into())
        .spawn(move || {
            let small = shrink(&frame);
            drop(frame);
            let _ = crate::entry::invoke(move || done(scene, small));
        });
    if spawned.is_err() {
        BUSY.with(|b| b.set(false));
        rbs_core::warn!(
            rbs_core::log::Area::Ui,
            "the scene picture worker could not start"
        );
    }
}

/// Back on the UI thread: keep the picture and start the next waiting frame.
fn done(scene: u32, small: Option<SharedPixelBuffer<Rgba8Pixel>>) {
    BUSY.with(|b| b.set(false));
    if let Some(buffer) = small
        && let Some(ctx) = crate::CTX.with(|c| c.borrow().clone())
    {
        ctx.update(move |app| {
            app.studio
                .scene_picture_ready(scene, Image::from_rgba8(buffer))
        });
    }
    if let Some((next, frame)) = NEXT.with(|n| n.borrow_mut().take()) {
        arrived(next, frame);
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
    fn the_longer_side_is_capped_and_the_shape_kept() {
        assert_eq!(shrunk_size(1920, 1080), (480, 270));
        assert_eq!(shrunk_size(1080, 1920), (270, 480));
        assert_eq!(shrunk_size(3840, 2160), (480, 270));
        // Never larger than it is.
        assert_eq!(shrunk_size(320, 180), (320, 180));
        assert_eq!(shrunk_size(0, 0), (0, 0));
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
