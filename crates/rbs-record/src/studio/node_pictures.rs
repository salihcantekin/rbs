//! A picture of a node that is not a source of the collection (ADR-0206 decision 9):
//! the guest's Host view shows the host's return picture, decoded by a guest picture
//! node the caller made, in a projector-style window. The node, a normalisation pass
//! into the canvas format and a preview node join the render partition only while the
//! picture exists (P13); nothing is copied to the CPU.

use std::sync::Arc;

use rbs_filters::{FilterNode, FilterType, Normalise, Values};
use rbs_gpu::node::GpuRuntime;
use rbs_gpu::share::PreviewDesc;
use rbs_graph::description::NodeId;
use rbs_graph::runtime::Node;
use rbs_nodes::PreviewNode;
use rbs_scene::SceneCollection;
use rbs_sources::SourceTypes;

use super::{AddedPicture, PictureId, Studio, Updated, iso_video};
use crate::recording::{RENDER, RecordError, StartFailure, add_active};

impl Studio {
    /// Adds a picture of `producer`, a render node with one video output that belongs
    /// to no source of the collection, at `desc`'s size. Remove it with
    /// [`Studio::remove_picture`], which takes the producer out too. When it does not
    /// start, this fails and nothing is kept; a later fault shows in
    /// [`Studio::picture_failure`].
    pub fn add_node_picture(
        &mut self,
        collection: &SceneCollection,
        sources: &SourceTypes,
        producer: Box<dyn Node<GpuRuntime>>,
        desc: PreviewDesc,
    ) -> Result<(PictureId, Updated), RecordError> {
        let picture = PreviewNode::new(desc);
        let stats = picture.stats();
        let mut made: Vec<NodeId> = Vec::new();
        let added = (|| {
            let from = add_active(&mut self.graph, producer.descriptor(), RENDER)?;
            made.push(from);
            self.engine.adopt::<GpuRuntime>(RENDER, from, producer)?;
            let pin = iso_video::video_pin(&self.graph, from)?;
            let ty: Arc<dyn FilterType> = Arc::new(Normalise);
            let values = Values::defaults(ty.as_ref());
            let (pass, _, _) = FilterNode::new(ty, values, Some([desc.width, desc.height]));
            let norm = add_active(
                &mut self.graph,
                Node::<GpuRuntime>::descriptor(&pass),
                RENDER,
            )?;
            made.push(norm);
            self.graph.connect(from, &pin, norm, "in")?;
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
            Ok::<_, RecordError>((from, norm, id))
        })();
        let (from, norm, node) = match added {
            Ok(nodes) => nodes,
            Err(e) => {
                for n in made {
                    self.take_out(n);
                }
                return Err(e);
            }
        };
        let id = PictureId(self.canvases.next_picture);
        self.canvases.next_picture += 1;
        self.canvases.pictures.push(AddedPicture {
            id,
            canvas: None,
            source: None,
            node,
            normalise: Some(norm),
            producer: Some(from),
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
}
