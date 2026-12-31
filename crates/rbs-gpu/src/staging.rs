//! The staging buffers a source keeps for its uploads (spec
//! `docs/specs/gpu-compositor/conversion-and-transfer.md`, "System-memory upload").
//!
//! `Queue::write_texture` makes a new staging buffer for every call. With the small
//! memory blocks of the device (`context::MEMORY_BLOCK`) such a buffer can need a block of
//! its own, which the driver then allocates and frees every frame. A source that keeps
//! its buffers allocates none after its first frames.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use crate::context::GpuContext;
use crate::upload::PlaneCopy;

/// Frames of one source that can be on their way to the GPU at once. The third is only
/// made when the GPU falls behind.
const MAX_BUFFERS: usize = 3;

/// Pictures of at most this many bytes gain nothing from kept buffers: wgpu's fit several
/// to a memory block, and the extra submission costs more (hot-paths.md, 2026-12-31).
const KEEP_ABOVE: u64 = 8 << 20;

/// D3D12 wants the start of a texture's bytes in a buffer at this alignment.
const PLANE_ALIGNMENT: u64 = 512;

const MAPPED: u8 = 0;
const IN_FLIGHT: u8 = 1;
const FAILED: u8 = 2;

struct Staging {
    buffer: wgpu::Buffer,
    /// `MAPPED` when the next frame can be written, set by the map callback.
    state: Arc<AtomicU8>,
}

/// Up to [`MAX_BUFFERS`] mapped buffers of one size, written in turn. Empty until the
/// second picture of a size above [`KEEP_ABOVE`].
pub(crate) struct StagingRing {
    buffers: Vec<Staging>,
    size: u64,
    /// [`KEEP_ABOVE`], or less in a test with small pictures.
    pub(crate) keep_above: u64,
}

impl Default for StagingRing {
    fn default() -> Self {
        Self {
            buffers: Vec::new(),
            size: 0,
            keep_above: KEEP_ABOVE,
        }
    }
}

/// Bytes per row of a plane in the staging buffer.
fn pitch(row: usize) -> usize {
    row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize)
}

/// Where a plane that starts at `offset` or later begins, and where it ends.
fn place(offset: u64, plane: &PlaneCopy<'_>) -> (u64, u64) {
    let start = offset.next_multiple_of(PLANE_ALIGNMENT);
    (
        start,
        start + pitch(plane.row) as u64 * u64::from(plane.rows),
    )
}

impl StagingRing {
    /// Copies `planes` into a free buffer and submits their copies to the textures.
    /// `false`, with nothing written, for a small picture, the first one of a size, when every
    /// buffer is still in use, and on a device that gains nothing from them. Hot path: never
    /// waits.
    pub(crate) fn write(&mut self, ctx: &GpuContext, planes: &[PlaneCopy<'_>]) -> bool {
        if !ctx.keeps_staging() {
            return false;
        }
        let size = planes.iter().fold(0, |at, plane| place(at, plane).1);
        if self.size != size {
            // Maybe the only picture of this size (a still, a window being resized).
            self.buffers.clear();
            self.size = size;
            return false;
        }
        if size <= self.keep_above {
            return false;
        }
        let Some(staging) = self.free(ctx) else {
            return false;
        };
        if !fill(&staging.buffer, planes) {
            return false;
        }
        staging.buffer.unmap();
        let mut encoder = ctx
            .device()
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("source upload"),
            });
        let mut at = 0;
        for plane in planes {
            let (offset, end) = place(at, plane);
            at = end;
            encoder.copy_buffer_to_texture(
                wgpu::TexelCopyBufferInfo {
                    buffer: &staging.buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset,
                        // The row length came from a `u32` width: it fits.
                        bytes_per_row: u32::try_from(pitch(plane.row)).ok(),
                        rows_per_image: Some(plane.rows),
                    },
                },
                plane.target.as_image_copy(),
                plane.target.size(),
            );
        }
        ctx.queue().submit([encoder.finish()]);
        staging.state.store(IN_FLIGHT, Ordering::Release);
        let state = Arc::clone(&staging.state);
        staging
            .buffer
            .slice(..)
            .map_async(wgpu::MapMode::Write, move |result| {
                let next = if result.is_ok() { MAPPED } else { FAILED };
                state.store(next, Ordering::Release);
            });
        true
    }

    /// A buffer that can be written now; a new one while fewer than [`MAX_BUFFERS`] exist.
    fn free(&mut self, ctx: &GpuContext) -> Option<&Staging> {
        self.buffers
            .retain(|b| b.state.load(Ordering::Acquire) != FAILED);
        let ready = self
            .buffers
            .iter()
            .position(|b| b.state.load(Ordering::Acquire) == MAPPED);
        let index = match ready {
            Some(index) => index,
            None if self.buffers.len() < MAX_BUFFERS => {
                self.buffers.push(Staging {
                    buffer: ctx.device().create_buffer(&wgpu::BufferDescriptor {
                        label: Some("source upload staging"),
                        size: self.size,
                        usage: wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC,
                        mapped_at_creation: true,
                    }),
                    state: Arc::new(AtomicU8::new(MAPPED)),
                });
                self.buffers.len() - 1
            }
            None => return None,
        };
        self.buffers.get(index)
    }

    /// Drops the buffers.
    pub(crate) fn clear(&mut self) {
        self.buffers.clear();
        self.size = 0;
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.buffers.len()
    }
}

/// Writes the rows of `planes` into the mapped `buffer`; `false` when it is not mapped.
fn fill(buffer: &wgpu::Buffer, planes: &[PlaneCopy<'_>]) -> bool {
    let mut at = 0;
    for plane in planes {
        let (start, end) = place(at, plane);
        at = end;
        let Ok(mut mapped) = buffer.slice(start..end).get_mapped_range_mut() else {
            return false;
        };
        let pitch = pitch(plane.row);
        if plane.stride as usize == pitch {
            // The last row may end before its padding.
            mapped.slice(..plane.data.len()).copy_from_slice(plane.data);
            continue;
        }
        for (y, row) in plane.data.chunks(plane.stride as usize).enumerate() {
            let to = y * pitch;
            mapped
                .slice(to..to + plane.row)
                .copy_from_slice(&row[..plane.row]);
        }
    }
    true
}
