//! The picture of the open browser panel's page (ADR-0278 decision 7): a free node
//! picture ([`rbs_record::Studio::add_node_picture`]) fed by the page's frame sink,
//! made while the page exists and its panel is shown, at the page's size. The window
//! draws it with the picture layer the Preview panel uses. Hidden, the picture leaves
//! the render partition (decision 8; the page paints once a second meanwhile).

use rbs_gpu::share::{PreviewDesc, PreviewEndpoint};
use rbs_record::PictureId;
use rbs_sources::BrowserPanelPictureNode;

use super::{Host, Update, preview_surfaces};

/// The panel picture in the running studio.
pub(super) struct PanelPicture {
    /// The panel it shows.
    id: String,
    picture: PictureId,
    /// The page size it was made at.
    size: (u32, u32),
}

/// What the host keeps of the panel picture.
#[derive(Default)]
pub(super) struct PanelPictureState {
    /// The picture, when one exists in the running studio.
    picture: Option<PanelPicture>,
    /// What was last sent to the window: the panel and where to connect.
    sent: Option<(String, Option<PreviewEndpoint>)>,
}

impl PanelPictureState {
    /// The old studio's picture ids name nothing in a new one (a restart).
    pub(super) fn restarted(&mut self) {
        self.picture = None;
    }
}

impl Host {
    /// Brings the panel picture in line with the page: removed when the page is gone,
    /// hidden, restarted at another size or failed; added when a shown page has none.
    /// Tells the window where to connect when that changed. Nothing runs while no
    /// panel page exists and none was shown (P13).
    pub(super) fn sync_browser_panel_picture(&mut self, notify: &dyn Fn(Update)) {
        let pictures = &self.browser_panels.pictures;
        if self.browser_panels.page.is_none()
            && pictures.picture.is_none()
            && pictures.sent.is_none()
        {
            return;
        }
        // The page that should be drawn: its panel, size and frame sink.
        let want = self.browser_panels.page.as_ref().and_then(|page| {
            let shown = self
                .browser_panels
                .open
                .iter()
                .any(|v| v.id == page.id && v.shown);
            shown.then(|| (page.id.clone(), page.size(), page.sink()))
        });
        let present = self.studio.pictures();
        let stale = self
            .browser_panels
            .pictures
            .picture
            .as_ref()
            .is_some_and(|p| {
                want.as_ref()
                    .is_none_or(|(id, size, _)| *id != p.id || *size != p.size)
                    || !present.contains(&p.picture)
                    || self.studio.picture_failure(p.picture).is_some()
            });
        if stale && !self.remove_browser_panel_picture() {
            return;
        }
        if let Some((id, size, sink)) = want
            && self.browser_panels.pictures.picture.is_none()
        {
            let desc = PreviewDesc {
                width: size.0,
                height: size.1,
                surfaces: preview_surfaces(rbs_core::timing::FrameRate::FPS_30),
            };
            let Ok(col) = self.auxiliary_run_collection() else {
                return;
            };
            let running = col.as_ref().unwrap_or(&self.collection);
            let node = Box::new(BrowserPanelPictureNode::new(sink, size));
            match self
                .studio
                .add_node_picture(running, &self.adapters.sources, node, desc)
            {
                Ok((picture, _)) => {
                    self.browser_panels.pictures.picture = Some(PanelPicture { id, picture, size });
                    // A page that painted once before this picture existed (a restart
                    // at a new size) and is still paints nothing more: hidden and
                    // shown again, its last picture is published once more and the
                    // engine paints the view (SC-PC, 2026-12-21: 3 of 8 resizes
                    // stayed blank until the tab was switched away and back).
                    if let Some(page) = self.browser_panels.page.as_ref() {
                        page.repaint();
                    }
                }
                Err(e) => rbs_core::warn!(
                    rbs_core::log::Area::Browser,
                    "the browser panel picture could not be made: {e}"
                ),
            }
            self.waiting = self.studio.waiting();
        }
        let now = self
            .browser_panels
            .pictures
            .picture
            .as_ref()
            .map(|p| (p.id.clone(), self.studio.picture(p.picture)));
        let sent = &mut self.browser_panels.pictures.sent;
        if *sent != now {
            // A panel that lost its picture hears `None` first.
            if let Some((old, Some(_))) = sent.as_ref()
                && now.as_ref().is_none_or(|(id, _)| id != old)
            {
                notify(Update::BrowserPanel {
                    id: old.clone(),
                    picture: None,
                });
            }
            if let Some((id, picture)) = &now {
                notify(Update::BrowserPanel {
                    id: id.clone(),
                    picture: picture.clone(),
                });
            }
            *sent = now;
        }
    }

    /// Takes the panel picture out of the studio; false when the studio kept it (try
    /// again at the next round).
    fn remove_browser_panel_picture(&mut self) -> bool {
        let Some(p) = self.browser_panels.pictures.picture.take() else {
            return true;
        };
        let Ok(col) = self.auxiliary_run_collection() else {
            self.browser_panels.pictures.picture = Some(p);
            return false;
        };
        let running = col.as_ref().unwrap_or(&self.collection);
        let result = self
            .studio
            .remove_picture(running, &self.adapters.sources, p.picture);
        self.waiting = self.studio.waiting();
        if result.is_err() && self.studio.pictures().contains(&p.picture) {
            self.browser_panels.pictures.picture = Some(p);
            return false;
        }
        true
    }
}
