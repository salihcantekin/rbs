//! D3D12 backend of the importer: NT shared handles with shared timeline fences.
//!
//! Marked low-level module (P11). Every `unsafe` block states its invariant.

use std::ffi::c_void;

use rbs_core::media::SurfaceSync;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_RESOURCE_DIMENSION_TEXTURE2D, ID3D12Fence, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_B8G8R8A8_UNORM_SRGB, DXGI_FORMAT_NV12,
    DXGI_FORMAT_P010, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM_SRGB,
    DXGI_FORMAT_R10G10B10A2_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT,
};

use super::{Opened, USAGE};
use crate::context::{CAP_P010, GpuContext};
use crate::error::GpuError;
use crate::pool::TextureDesc;

type Dx12 = wgpu::hal::api::Dx12;

struct Fence {
    handle: u64,
    fence: ID3D12Fence,
}

/// Shared fences opened so far. Empty until the first fenced import (P13).
#[derive(Default)]
pub(super) struct Fences {
    fences: Vec<Fence>,
}

pub(crate) fn adapter_luid(device: &wgpu::Device) -> Option<u64> {
    // SAFETY: the HAL device is only borrowed to read its adapter LUID; no wgpu state is
    // changed and the guard is dropped before returning.
    let hal = unsafe { device.as_hal::<Dx12>() }?;
    // SAFETY: `raw_device` is a live ID3D12Device for the guard's lifetime.
    let luid = unsafe { hal.raw_device().GetAdapterLuid() };
    Some((u64::from(luid.HighPart as u32) << 32) | u64::from(luid.LowPart))
}

/// The LUIDs of every DXGI adapter in `EnumAdapters1` order, as
/// `HighPart << 32 | LowPart`. Empty when DXGI cannot be reached.
pub(super) fn dxgi_adapter_luids() -> Vec<u64> {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
    // SAFETY: creates a new factory object; no pointers are passed in.
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        return Vec::new();
    };
    let mut luids = Vec::new();
    // DXGI ends the list with DXGI_ERROR_NOT_FOUND; a machine has a handful of adapters,
    // the bound only guards a broken driver.
    for index in 0..64u32 {
        // SAFETY: `factory` is a live IDXGIFactory1; an index past the end returns an error.
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(index) }) else {
            break;
        };
        // SAFETY: `adapter` is a live IDXGIAdapter1 returned just above.
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
            break;
        };
        let luid = desc.AdapterLuid;
        luids.push((u64::from(luid.HighPart as u32) << 32) | u64::from(luid.LowPart));
    }
    luids
}

/// Checks that the surface can be opened on the render device.
pub(super) fn validate(ctx: &GpuContext, nt: bool, adapter_luid: u64) -> Result<(), GpuError> {
    if !nt {
        return Err(GpuError::Unsupported("legacy (non-NT) shared handles"));
    }
    if ctx.adapter_luid() != Some(adapter_luid) {
        return Err(GpuError::WrongAdapter);
    }
    Ok(())
}

impl Fences {
    /// Makes the next submission on the render queue wait for the producer's fence.
    pub(super) fn wait(&mut self, ctx: &GpuContext, sync: SurfaceSync) -> Result<(), GpuError> {
        let (handle, value) = match sync {
            SurfaceSync::Ready => return Ok(()),
            SurfaceSync::TimelineFence { handle, value, .. } => (handle, value),
            SurfaceSync::KeyedMutex { .. } => {
                return Err(GpuError::Unsupported(
                    "keyed mutex on D3D12; use a shared fence",
                ));
            }
            _ => return Err(GpuError::Unsupported("sync kind on D3D12")),
        };
        let fence = match self.fences.iter().find(|f| f.handle == handle) {
            Some(f) => f.fence.clone(),
            None => {
                let fence: ID3D12Fence = open_shared(ctx, handle)?;
                self.fences.push(Fence {
                    handle,
                    fence: fence.clone(),
                });
                fence
            }
        };
        // SAFETY: the HAL queue is only used to stage a GPU-side wait that the next wgpu
        // submission executes first; the fence is a live COM object we hold a reference to.
        let queue = unsafe { ctx.queue().as_hal::<Dx12>() }
            .ok_or(GpuError::Unsupported("render queue is not D3D12"))?;
        queue.add_wait_fence(fence, value);
        Ok(())
    }
}

/// Opens an NT shared texture handle on the render device and wraps it without a copy.
pub(super) fn open(ctx: &GpuContext, handle: u64) -> Result<Opened, GpuError> {
    open_with_usage(ctx, handle, USAGE)
}

/// As [`open`] with the wrapper's usage chosen by the caller (the cross-process preview
/// also renders into or presents the texture).
pub(crate) fn open_with_usage(
    ctx: &GpuContext,
    handle: u64,
    usage: wgpu::TextureUsages,
) -> Result<Opened, GpuError> {
    let resource: ID3D12Resource = open_shared(ctx, handle)?;
    // SAFETY: `resource` is a live ID3D12Resource; GetDesc only reads it.
    let desc = unsafe { resource.GetDesc() };
    if desc.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D
        || desc.MipLevels != 1
        || desc.DepthOrArraySize != 1
        || desc.SampleDesc.Count != 1
    {
        return Err(GpuError::Unsupported("surface is not a single 2D texture"));
    }
    if matches!(desc.Format, DXGI_FORMAT_NV12 | DXGI_FORMAT_P010) {
        return open_planar(ctx, resource, desc, usage);
    }
    let format = map_format(desc.Format)?;
    let width = u32::try_from(desc.Width).map_err(|_| GpuError::InvalidSize {
        width: u32::MAX,
        height: desc.Height,
    })?;
    let size = wgpu::Extent3d {
        width,
        height: desc.Height,
        depth_or_array_layers: 1,
    };
    // SAFETY: `resource` was opened on this device (same adapter, checked by LUID), is a
    // single-mip, single-sample 2D texture of `format` and `size` (checked above), and
    // the wrapper keeps its own COM reference.
    let hal_texture = unsafe {
        wgpu::hal::dx12::Device::texture_from_raw(
            resource,
            format,
            wgpu::TextureDimension::D2,
            size,
            1,
            1,
        )
    };
    // SAFETY: the HAL texture belongs to this device and matches the descriptor;
    // a texture shared from another API starts in COMMON, which wgpu calls PRESENT.
    let texture = unsafe {
        ctx.device().create_texture_from_hal::<Dx12>(
            hal_texture,
            &wgpu::TextureDescriptor {
                label: Some("rbs-gpu imported"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            },
            wgpu::TextureUses::PRESENT,
        )
    };
    Ok(Opened {
        texture,
        chroma: None,
        desc: TextureDesc {
            width,
            height: desc.Height,
            format,
            usage,
        },
    })
}

fn open_planar(
    ctx: &GpuContext,
    resource: ID3D12Resource,
    desc: windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_DESC,
    usage: wgpu::TextureUsages,
) -> Result<Opened, GpuError> {
    let ten_bit = desc.Format == DXGI_FORMAT_P010;
    if ten_bit && !ctx.has(&CAP_P010) {
        return Err(GpuError::Unsupported("P010 surface without gpu.p010"));
    }
    let width = u32::try_from(desc.Width).map_err(|_| GpuError::InvalidSize {
        width: u32::MAX,
        height: desc.Height,
    })?;
    if !width.is_multiple_of(2) || !desc.Height.is_multiple_of(2) || desc.Height == 0 {
        return Err(GpuError::InvalidSize {
            width,
            height: desc.Height,
        });
    }
    let (luma_format, chroma_format) = if ten_bit {
        (
            wgpu::TextureFormat::R16Unorm,
            wgpu::TextureFormat::Rg16Unorm,
        )
    } else {
        (wgpu::TextureFormat::R8Unorm, wgpu::TextureFormat::Rg8Unorm)
    };
    let luma_size = wgpu::Extent3d {
        width,
        height: desc.Height,
        depth_or_array_layers: 1,
    };
    let chroma_size = wgpu::Extent3d {
        width: width / 2,
        height: desc.Height / 2,
        depth_or_array_layers: 1,
    };
    // Two wrappers of one NV12 or P010 resource, one plane each. The state tracker
    // treats them as separate textures; both are only sampled, never written.
    //
    // wgpu-hal emits every whole-texture barrier with `ALL_SUBRESOURCES`, ignoring the
    // plane slice, so a barrier on either wrapper moves both planes. Two wrappers that
    // both transitioned would issue the same transition twice, the second with a stale
    // "before" state (D3D12 error #527, RESOURCE_BARRIER_BEFORE_AFTER_MISMATCH). So only
    // the Y' wrapper ever transitions: it starts in COMMON (wgpu `PRESENT`) and the
    // importer's hand-back returns only it to COMMON. The CbCr wrapper is tracked as
    // `RESOURCE` from the start and never changes state; the Y' wrapper's barrier before
    // the pass that samples both puts the whole resource there (gpu-compositor spec,
    // "Native import", rule 6).
    let wrap = |plane: u32, format, size, initial| {
        // SAFETY: `resource` was opened on this device. Cloning adds a COM reference
        // the wrapper keeps. The format is the single-plane view of that DXGI plane.
        let hal = unsafe {
            wgpu::hal::dx12::Device::texture_from_raw(
                resource.clone(),
                format,
                wgpu::TextureDimension::D2,
                size,
                1,
                1,
            )
            .with_plane_slice(plane)
        };
        // SAFETY: the wrapper matches this device. A shared resource starts in COMMON
        // (wgpu `PRESENT`); the CbCr wrapper's `RESOURCE` is the state the Y' wrapper's
        // whole-resource barrier sets before any pass that samples both, the only way
        // the planes are used (comment above, pool `plane_texture`). The
        // plane slice is pinned by `with_plane_slice`.
        unsafe {
            ctx.device().create_texture_from_hal::<Dx12>(
                hal,
                &wgpu::TextureDescriptor {
                    label: Some("rbs-gpu imported plane"),
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage,
                    view_formats: &[],
                },
                initial,
            )
        }
    };
    let luma = wrap(0, luma_format, luma_size, wgpu::TextureUses::PRESENT);
    let chroma = wrap(1, chroma_format, chroma_size, wgpu::TextureUses::RESOURCE);
    let plane = |format, width, height| TextureDesc {
        width,
        height,
        format,
        usage,
    };
    Ok(Opened {
        texture: luma,
        chroma: Some((
            chroma,
            plane(chroma_format, chroma_size.width, chroma_size.height),
        )),
        desc: plane(luma_format, width, desc.Height),
    })
}

fn open_shared<T: windows::core::Interface>(ctx: &GpuContext, handle: u64) -> Result<T, GpuError> {
    // SAFETY: the HAL device is borrowed only to open a shared object; wgpu state is not
    // touched.
    let hal = unsafe { ctx.device().as_hal::<Dx12>() }
        .ok_or(GpuError::Unsupported("render device is not D3D12"))?;
    let mut out: Option<T> = None;
    // SAFETY: `handle` is an NT handle the producer keeps open while its lease is held
    // (VideoFrame::native contract); OpenSharedHandle adds its own reference and does not
    // take ownership of the handle.
    unsafe {
        hal.raw_device()
            .OpenSharedHandle(HANDLE(handle as usize as *mut c_void), &mut out)
    }
    .map_err(|e| GpuError::Import(e.to_string()))?;
    out.ok_or_else(|| GpuError::Import("OpenSharedHandle returned no object".into()))
}

fn map_format(format: DXGI_FORMAT) -> Result<wgpu::TextureFormat, GpuError> {
    Ok(match format {
        DXGI_FORMAT_B8G8R8A8_UNORM => wgpu::TextureFormat::Bgra8Unorm,
        DXGI_FORMAT_B8G8R8A8_UNORM_SRGB => wgpu::TextureFormat::Bgra8UnormSrgb,
        DXGI_FORMAT_R8G8B8A8_UNORM => wgpu::TextureFormat::Rgba8Unorm,
        DXGI_FORMAT_R8G8B8A8_UNORM_SRGB => wgpu::TextureFormat::Rgba8UnormSrgb,
        DXGI_FORMAT_R10G10B10A2_UNORM => wgpu::TextureFormat::Rgb10a2Unorm,
        DXGI_FORMAT_R16G16B16A16_FLOAT => wgpu::TextureFormat::Rgba16Float,
        _ => return Err(GpuError::Unsupported("surface format")),
    })
}
