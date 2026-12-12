//! Additional UI preview pictures (projectors and source Interact windows).

use super::*;

impl Studio {
    /// Adds a picture of `canvas` for a UI (a projector window, ADR-0125): a preview
    /// node on [`RENDER`] fed by the canvas's program compositor. When it does not
    /// start, this fails and nothing is kept; a later fault shows in
    /// [`Studio::picture_failure`] and the studio runs on.
    /// Fails with `UnknownCanvas` when the canvas does not run.
    pub fn add_picture(
        &mut self,
        collection: &SceneCollection,
        sources: &SourceTypes,
        canvas: CanvasId,
        desc: PreviewDesc,
    ) -> Result<(PictureId, Updated), RecordError> {
        let compositor = self.program_compositor(canvas)?;
        let followed = with_followers(collection, &mut self.canvases.last_follow.clone());
        self.check_collection_shape(&followed)?;
        let (node, stats) = add_picture(&mut self.engine, &mut self.graph, compositor, desc)?;
        let id = PictureId(self.canvases.next_picture);
        self.canvases.next_picture += 1;
        self.canvases.pictures.push(AddedPicture {
            id,
            canvas: Some(canvas),
            source: None,
            node,
            normalise: None,
            producer: None,
            holds: false,
            stats,
            failure: None,
        });
        let updated = self.update_with(collection, sources, None);
        let failure = self
            .canvases
            .pictures
            .iter()
            .find(|p| p.id == id)
            .and_then(|p| p.failure.clone());
        match (updated, failure) {
            (Ok(updated), None) => Ok((id, updated)),
            (Ok(_), Some(why)) => {
                self.drop_picture(id);
                Err(RecordError::Start(vec![StartFailure {
                    node: "picture".to_owned(),
                    reason: why,
                }]))
            }
            (Err(e), _) => {
                self.drop_picture(id);
                Err(e)
            }
        }
    }

    /// Removes a picture of [`Studio::add_picture`]: its node and link leave the engine
    /// after the update. A picture that is not there (already removed, or gone with its
    /// canvas) changes nothing.
    pub fn remove_picture(
        &mut self,
        collection: &SceneCollection,
        sources: &SourceTypes,
        id: PictureId,
    ) -> Result<Updated, RecordError> {
        let Some(at) = self.canvases.pictures.iter().position(|p| p.id == id) else {
            return Ok(Updated::default());
        };
        let picture = self.canvases.pictures.remove(at);
        if self.graph.node(picture.node).is_some() {
            let _ = self.graph.set_state(picture.node, Lifecycle::Standby);
            let _ = self.graph.remove_node(picture.node);
        }
        for n in picture.normalise.into_iter().chain(picture.producer) {
            if self.graph.node(n).is_some() {
                let _ = self.graph.set_state(n, Lifecycle::Standby);
                let _ = self.graph.remove_node(n);
            }
        }
        self.release_shown_by(picture.source);
        let updated = self.update_with(collection, sources, None);
        for node in std::iter::once(picture.node)
            .chain(picture.normalise)
            .chain(picture.producer)
        {
            let leaving = Added {
                node,
                partition: RENDER,
                gpu: true,
            };
            if !take(&mut self.engine, leaving) {
                self.pending_takes.push((leaving, None));
            }
        }
        updated
    }

    /// Adds a picture of one source for a UI: the Interact window of a browser page
    /// (ADR-0132 decision 6). The source is held at Shown while the picture exists
    /// (ADR-0152 decision 2), so it runs and its page takes a preview slot even when
    /// no shown scene draws it, and a preview node at `desc`'s size is fed from the
    /// source's own node (page pixels, before its filters). Nothing is copied to the
    /// CPU. When it does not start, this fails and nothing is kept; a later fault
    /// shows in [`Studio::picture_failure`]. `NotBound` when the collection has no
    /// such source or it does not run (a source in standby).
    pub fn add_source_picture(
        &mut self,
        collection: &SceneCollection,
        sources: &SourceTypes,
        source: SourceId,
        desc: PreviewDesc,
    ) -> Result<(PictureId, Updated), RecordError> {
        if collection.source(source).is_none() {
            return Err(RecordError::NotBound("source"));
        }
        let fresh = self.shown_by.insert(source);
        // Bind the source first: its node is the picture's producer.
        let bound = self.update_with(collection, sources, None);
        let node = match bound.map(|_| self.binder.source_node(source)) {
            Ok(Some(node)) => node,
            Ok(None) => {
                self.forget_shown_by(fresh, source, collection, sources);
                return Err(RecordError::NotBound("source"));
            }
            Err(e) => {
                self.forget_shown_by(fresh, source, collection, sources);
                return Err(e);
            }
        };
        let picture = PreviewNode::new(desc);
        let stats = picture.stats();
        let mut made: Vec<NodeId> = Vec::new();
        let added = (|| {
            let pin = iso_video::video_pin(&self.graph, node)?;
            // The source's picture into the canvas format first (the preview takes
            // only that), at the picture's size.
            let ty: Arc<dyn FilterType> = Arc::new(Normalise);
            let values = Values::defaults(ty.as_ref());
            let (pass, _, _) = FilterNode::new(ty, values, Some([desc.width, desc.height]));
            let norm = add_active(
                &mut self.graph,
                Node::<GpuRuntime>::descriptor(&pass),
                RENDER,
            )?;
            made.push(norm);
            self.graph.connect(node, &pin, norm, "in")?;
            self.engine
                .adopt::<GpuRuntime>(RENDER, norm, Box::new(pass))?;
            let id = add_active(
                &mut self.graph,
                Node::<GpuRuntime>::descriptor(&picture),
                RENDER,
            )?;
            made.push(id);
            self.graph.connect(norm, "out", id, "canvas")?;
            self.engine
                .adopt::<GpuRuntime>(RENDER, id, Box::new(picture))?;
            Ok::<_, RecordError>((id, norm))
        })();
        let (node, normalise) = match added {
            Ok(nodes) => nodes,
            Err(e) => {
                for n in made {
                    self.take_out(n);
                }
                self.forget_shown_by(fresh, source, collection, sources);
                return Err(e);
            }
        };
        let id = PictureId(self.canvases.next_picture);
        self.canvases.next_picture += 1;
        self.canvases.pictures.push(AddedPicture {
            id,
            canvas: None,
            source: Some(source),
            node,
            normalise: Some(normalise),
            producer: None,
            holds: true,
            stats,
            failure: None,
        });
        let updated = self.update_with(collection, sources, None);
        let failure = self
            .canvases
            .pictures
            .iter()
            .find(|p| p.id == id)
            .and_then(|p| p.failure.clone());
        match (updated, failure) {
            (Ok(updated), None) => Ok((id, updated)),
            (Ok(_), Some(why)) => {
                self.drop_picture(id);
                let _ = self.update_with(collection, sources, None);
                Err(RecordError::Start(vec![StartFailure {
                    node: "picture".to_owned(),
                    reason: why,
                }]))
            }
            (Err(e), _) => {
                self.drop_picture(id);
                Err(e)
            }
        }
    }

    /// Takes a picture out of the graph and the engine without an update (it never
    /// joined a plan, or the update that added it failed).
    pub(super) fn drop_picture(&mut self, id: PictureId) {
        let Some(at) = self.canvases.pictures.iter().position(|p| p.id == id) else {
            return;
        };
        let picture = self.canvases.pictures.remove(at);
        self.release_shown_by(picture.source);
        self.take_out(picture.node);
        for n in picture.normalise.into_iter().chain(picture.producer) {
            self.take_out(n);
        }
    }

    /// Takes one node of a picture out of the graph and the engine, without an update.
    pub(super) fn take_out(&mut self, node: NodeId) {
        if self.graph.node(node).is_some() {
            let _ = self.graph.set_state(node, Lifecycle::Standby);
            let _ = self.graph.remove_node(node);
        }
        let leaving = Added {
            node,
            partition: RENDER,
            gpu: true,
        };
        if !take(&mut self.engine, leaving) {
            self.pending_takes.push((leaving, None));
        }
    }

    /// Where a UI connects to a picture of [`Studio::add_picture`], once it runs.
    pub fn picture(&self, id: PictureId) -> Option<PreviewEndpoint> {
        self.canvases
            .pictures
            .iter()
            .find(|p| p.id == id)
            .and_then(|p| p.stats.endpoint())
    }

    /// The counters of a picture of [`Studio::add_picture`].
    pub fn picture_stats(&self, id: PictureId) -> Option<&Arc<PreviewNodeStats>> {
        self.canvases
            .pictures
            .iter()
            .find(|p| p.id == id)
            .map(|p| &p.stats)
    }

    /// Why a picture of [`Studio::add_picture`] stopped for good, if it did; the owner
    /// removes it with [`Studio::remove_picture`].
    pub fn picture_failure(&self, id: PictureId) -> Option<&str> {
        self.canvases
            .pictures
            .iter()
            .find(|p| p.id == id)
            .and_then(|p| p.failure.as_deref())
    }

    /// The pictures of [`Studio::add_picture`] that exist, in the order they were added.
    pub fn pictures(&self) -> Vec<PictureId> {
        self.canvases.pictures.iter().map(|p| p.id).collect()
    }
}
