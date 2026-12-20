//! The picture of a browser panel's page (ADR-0278 decision 7): a render node that
//! reads a frame sink it is lent and starts no page. The studio host owns the page
//! (`BrowserControlSidecar::for_panel`); this node only turns its newest picture into
//! a texture, exactly as a browser source's node does, for the panel's preview. It
//! joins the render partition only while the panel is shown (P13).

use std::sync::Arc;

use rbs_core::media::{ColorSpace, FramePayload, PixelFormat, Size, VideoFormat};
use rbs_gpu::node::GpuRuntime;
use rbs_gpu::upload::SourceUpload;
use rbs_graph::node::{LinkKind, NodeDescriptor, NodeKind, NodeTypeId, Pin};
use rbs_graph::runtime::{Node, NodeError, PrepareCtx, ProcessCtx, WarmCtx};

use crate::browser::{BrowserFrameSink, VIDEO_PIN};

/// The node type of a panel page's picture. Not a source type: no scene holds it.
pub const BROWSER_PANEL_PICTURE_TYPE: &str = "org.rbs.panel.browser.picture";

/// A panel page's picture on the render thread.
pub struct BrowserPanelPictureNode {
    descriptor: NodeDescriptor,
    sink: Arc<BrowserFrameSink>,
    size: (u32, u32),
    upload: SourceUpload,
}

impl BrowserPanelPictureNode {
    /// A node that shows the pictures `sink` receives, made for a page of `size`.
    pub fn new(sink: Arc<BrowserFrameSink>, size: (u32, u32)) -> Self {
        Self {
            descriptor: NodeDescriptor::new(
                NodeTypeId::new_static(BROWSER_PANEL_PICTURE_TYPE),
                NodeKind::Source,
                Vec::new(),
                vec![Pin::one("video", LinkKind::Video)],
            ),
            sink,
            size,
            upload: SourceUpload::new(),
        }
    }
}

impl Node<GpuRuntime> for BrowserPanelPictureNode {
    fn descriptor(&self) -> &NodeDescriptor {
        &self.descriptor
    }

    fn prepare(&mut self, _ctx: &mut PrepareCtx<'_, GpuRuntime>) -> Result<(), NodeError> {
        Ok(())
    }

    fn warm(&mut self, ctx: &mut WarmCtx<'_, GpuRuntime>) -> Result<(), NodeError> {
        // Textures for the page size, so the first picture does not create them.
        let format = VideoFormat::new(
            Size::new(self.size.0, self.size.1),
            PixelFormat::Rgba8,
            ColorSpace::SRGB,
        );
        self.upload
            .prepare_for(ctx.shared, &mut ctx.local.pool, &format)
            .map_err(|_| NodeError::Backend("browser panel picture upload failed"))
    }

    fn process(&mut self, ctx: &mut ProcessCtx<'_, GpuRuntime>) -> Result<(), NodeError> {
        // As `BrowserSourceNode::process`: the newest due picture (never waits, never
        // allocates), imported when shared, uploaded from shared memory otherwise; the
        // output keeps the last picture until the next one.
        let Some(frame) = self.sink.take_due(ctx.tick().time) else {
            return Ok(());
        };
        let gpu = ctx.shared();
        let (_, outputs, local) = ctx.parts();
        let texture = match frame.payload() {
            FramePayload::Native { .. } => {
                let imported = local.importer.import(gpu, &mut local.pool, frame);
                self.sink.note_import(imported.is_ok());
                imported
            }
            FramePayload::System(_) => self.upload.upload(gpu, &mut local.pool, frame),
            _ => return Ok(()),
        };
        let Ok(texture) = texture else {
            return Ok(());
        };
        drop(outputs.set_video(VIDEO_PIN, Some(texture))?);
        Ok(())
    }

    fn cool(&mut self, ctx: &mut WarmCtx<'_, GpuRuntime>) {
        self.upload.release(&mut ctx.local.pool);
    }

    /// The page is the host's: nothing to stop here.
    fn release(&mut self, _ctx: &mut PrepareCtx<'_, GpuRuntime>) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_panel_picture_is_a_source_kind_node_with_one_video_output() {
        let sink = Arc::new(BrowserFrameSink::new());
        let node = BrowserPanelPictureNode::new(Arc::clone(&sink), (400, 600));
        let d = Node::<GpuRuntime>::descriptor(&node);
        assert_eq!(d.type_id.as_str(), BROWSER_PANEL_PICTURE_TYPE);
        assert!(d.inputs.is_empty());
        assert_eq!(d.outputs.len(), 1);
        // The node only borrows the host's sink.
        assert_eq!(Arc::strong_count(&sink), 2);
    }
}
