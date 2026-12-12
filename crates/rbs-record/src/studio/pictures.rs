//! The studio's pictures for a UI: a further canvas's picture (ADR-0093 decision 7)
//! and the main pictures' rest while no window shows them (ADR-0223).

use super::*;

impl Studio {
    /// Where a UI connects to the preview, once the preview runs.
    pub fn preview(&self) -> Option<PreviewEndpoint> {
        self.preview.as_ref().and_then(|(_, p)| p.endpoint())
    }

    /// Where a UI connects to the picture of a further canvas (ADR-0093). `None` for the
    /// main canvas (see [`Studio::preview`]) and for a canvas the studio does not run.
    pub fn canvas_preview(&self, canvas: CanvasId) -> Option<PreviewEndpoint> {
        self.canvases
            .extras
            .iter()
            .find(|e| e.canvas == canvas)
            .and_then(|e| e.view.picture.as_ref()?.1.endpoint())
    }

    /// The counters of a further canvas's picture.
    pub fn canvas_preview_stats(&self, canvas: CanvasId) -> Option<&Arc<PreviewNodeStats>> {
        self.canvases
            .extras
            .iter()
            .find(|e| e.canvas == canvas)
            .and_then(|e| e.view.picture.as_ref().map(|p| &p.1))
    }

    /// The preview's counters, if there is a preview.
    pub fn preview_stats(&self) -> Option<&Arc<PreviewNodeStats>> {
        self.preview.as_ref().map(|(_, p)| p)
    }

    /// Gives a running further canvas a picture for a UI (`Some`) or takes it away
    /// (`None`), while the studio runs and whatever outputs take the canvas (ADR-0093
    /// decision 7: a closed panel costs nothing). Without a picture and without an
    /// output the canvas is not composed (P13). A picture the canvas already has, or
    /// already lacks, is left as it is. Fails with `UnknownCanvas` when the canvas does
    /// not run; the checks of an update run before anything changes. When the update
    /// itself then fails, the change is kept and applies with the next update, as for
    /// any other change; asking for the opposite takes it back.
    pub fn set_canvas_picture(
        &mut self,
        collection: &SceneCollection,
        sources: &SourceTypes,
        canvas: CanvasId,
        desc: Option<PreviewDesc>,
    ) -> Result<Updated, RecordError> {
        let Some(at) = self.canvases.extras.iter().position(|e| e.canvas == canvas) else {
            return Err(RecordError::UnknownCanvas(canvas));
        };
        if self.canvases.extras[at].view.picture.is_some() == desc.is_some() {
            return Ok(Updated::default());
        }
        let followed = with_followers(collection, &mut self.canvases.last_follow.clone());
        self.check_collection_shape(&followed)?;
        let mut leaving = None;
        match desc {
            Some(desc) => {
                let compositor = self.canvases.extras[at].view.compositor;
                let picture = add_picture(&mut self.engine, &mut self.graph, compositor, desc)?;
                self.essential
                    .insert(picture.0, "preview of a further canvas");
                self.canvases.extras[at].view.picture = Some(picture);
            }
            None => {
                if let Some((picture, _)) = self.canvases.extras[at].view.picture.take() {
                    if self.graph.node(picture).is_some() {
                        let _ = self.graph.set_state(picture, Lifecycle::Standby);
                        let _ = self.graph.remove_node(picture);
                    }
                    self.essential.remove(&picture);
                    leaving = Some(Added {
                        node: picture,
                        partition: RENDER,
                        gpu: true,
                    });
                }
            }
        }
        if let Some(e) = self
            .settings
            .extra_canvases
            .iter_mut()
            .find(|e| e.canvas == canvas)
        {
            e.preview = desc;
        }
        let updated = self.update_with(collection, sources, None);
        if let Some(a) = leaving
            && !take(&mut self.engine, a)
        {
            self.pending_takes.push((a, None));
        }
        updated
    }

    /// Lets the main canvas's picture and the preview scene's picture rest, or wakes
    /// them (ADR-0223 decision 2): both preview nodes leave or join the engine's graph,
    /// which a plain apply sends. With no other output on a compositor the plan then
    /// leaves out the compositor and the video sources that only feed it, and the
    /// render worker stops; their instances stay. The studio's own graph keeps the
    /// pictures, so sources added while resting are opened and reported as usual.
    /// While resting, every browser page a picture would show is kept as a background
    /// page (decision 7). A repeat of the current state applies nothing. Returns the
    /// apply's failures; a picture that does not start is one of them and never stops
    /// the studio (decision 5).
    pub fn set_picture_awake(&mut self, awake: bool) -> Vec<StartFailure> {
        if self.picture_awake == awake {
            return Vec::new();
        }
        self.picture_awake = awake;
        self.refresh_browser_background();
        self.browser_budget.grant(&browser_claims(
            &self.collection,
            &self.shown_by,
            &self.browser_background,
        ));
        self.drive_background_pages();
        let mut failed = Vec::new();
        match self.send_raw(None, false) {
            Ok(applied) => self.record_failures(&applied, &mut failed),
            Err(e) => failed.push(StartFailure {
                node: "engine".to_owned(),
                reason: e.to_string(),
            }),
        }
        self.note_wake_failures(&failed);
        failed
    }

    /// A wake's failures (ADR-0223 decision 5): the main picture's is kept for the
    /// window ([`Studio::main_picture_failure`]); an essential node's (the compositor) ends
    /// the studio as it would at start. A picture that woke clears an earlier failure.
    fn note_wake_failures(&mut self, failed: &[StartFailure]) {
        if !self.picture_awake {
            return;
        }
        self.picture_failure = failed
            .iter()
            .find(|f| f.node == "preview")
            .map(|f| f.reason.clone());
        let roles: BTreeSet<&str> = self.essential.values().copied().collect();
        if self.failure.is_none()
            && let Some(f) = failed.iter().find(|f| roles.contains(f.node.as_str()))
        {
            self.failure = Some(format!("{}: {}", f.node, f.reason));
        }
    }

    /// Why the main picture does not run, after it failed for good while running or
    /// on a wake; `None` once a wake started it (ADR-0223 decision 5).
    pub fn main_picture_failure(&self) -> Option<&str> {
        self.picture_failure.as_deref()
    }

    /// True while the UI pictures are in the engine's graph (ADR-0223).
    pub fn picture_awake(&self) -> bool {
        self.picture_awake
    }

    /// The pictures left out of the engine's graph while they rest (ADR-0223 decision
    /// 1): the main preview node and the preview scene's.
    pub(super) fn resting_pictures(&self) -> impl Iterator<Item = NodeId> + '_ {
        let resting = !self.picture_awake;
        self.preview
            .iter()
            .map(|(node, _)| *node)
            .chain(self.scene_preview.iter().map(|sp| sp.picture.0))
            .filter(move |_| resting)
    }

    /// The background pages (ADR-0149 decision 5), and while the pictures rest also
    /// every page a scene shows, so a rest never ends a page's session (ADR-0223
    /// decision 7).
    pub(super) fn refresh_browser_background(&mut self) {
        let mut background = browser_background(&self.collection, &self.binder);
        if !self.picture_awake {
            let shown = pages(&self.collection).map(|s| s.id).filter(|id| {
                self.binder.level_of(*id).0 >= Level::Shown || self.shown_by.contains(id)
            });
            background.extend(shown.collect::<Vec<_>>());
        }
        self.browser_background = background;
    }

    /// True when `node` is the main canvas's preview node.
    pub(super) fn is_main_picture(&self, node: NodeId) -> bool {
        self.preview.as_ref().is_some_and(|(n, _)| *n == node)
    }
}

/// The browser sources with an address: the pages a helper can run.
pub(super) fn pages(
    collection: &SceneCollection,
) -> impl Iterator<Item = &rbs_scene::model::Source> {
    collection
        .sources()
        .filter(|s| s.type_id.as_str() == rbs_sources::types::BROWSER_SOURCE)
        .filter(|s| s.settings.contains_key(rbs_sources::types::keys::URL))
}
