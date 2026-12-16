//! What the selected adapter is, for people and AI agents choosing settings
//! (`system.info`, ADR-0262). Facts only: RBS never branches on them (P3).

use crate::GpuContext;

/// The adapter's kind, from wgpu's device type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdapterKind {
    /// A separate GPU.
    Discrete,
    /// A GPU that shares the CPU's memory.
    Integrated,
    /// A GPU of a virtual machine.
    Virtual,
    /// Drawn by the CPU (WARP, lavapipe, llvmpipe).
    Software,
    /// The driver does not say.
    Unknown,
}

/// The graphics API the studio draws through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdapterBackend {
    /// Direct3D 12.
    D3d12,
    /// Vulkan.
    Vulkan,
    /// Metal.
    Metal,
    /// Any other backend wgpu offers (GL, WebGPU, none).
    Other,
}

/// The adapter a context draws on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterFacts {
    /// Its name, display text only (never compare it).
    pub name: String,
    /// The PCI vendor id, 0 where the platform reports none (Metal).
    pub vendor_id: u32,
    /// The PCI device id, 0 where the platform reports none (Metal).
    pub device_id: u32,
    /// Discrete, integrated, virtual or software.
    pub kind: AdapterKind,
    /// The graphics API.
    pub backend: AdapterBackend,
}

impl AdapterFacts {
    /// The facts of `info`; no driver string is copied (ADR-0262 decision 3).
    pub fn of(info: &wgpu::AdapterInfo) -> Self {
        Self {
            name: info.name.clone(),
            vendor_id: info.vendor,
            device_id: info.device,
            kind: match info.device_type {
                wgpu::DeviceType::DiscreteGpu => AdapterKind::Discrete,
                wgpu::DeviceType::IntegratedGpu => AdapterKind::Integrated,
                wgpu::DeviceType::VirtualGpu => AdapterKind::Virtual,
                wgpu::DeviceType::Cpu => AdapterKind::Software,
                wgpu::DeviceType::Other => AdapterKind::Unknown,
            },
            backend: match info.backend {
                wgpu::Backend::Dx12 => AdapterBackend::D3d12,
                wgpu::Backend::Vulkan => AdapterBackend::Vulkan,
                wgpu::Backend::Metal => AdapterBackend::Metal,
                _ => AdapterBackend::Other,
            },
        }
    }
}

impl GpuContext {
    /// The facts of the adapter this context draws on, read now (ADR-0262).
    pub fn adapter_facts(&self) -> AdapterFacts {
        AdapterFacts::of(&self.adapter().get_info())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn facts_copy_ids_kind_and_backend_and_no_driver() {
        let info = wgpu::AdapterInfo {
            name: "Some GPU".into(),
            vendor: 0x10de,
            device: 0x2684,
            device_type: wgpu::DeviceType::DiscreteGpu,
            driver: "driver".into(),
            driver_info: "565.90".into(),
            backend: wgpu::Backend::Dx12,
            ..wgpu::AdapterInfo::new(wgpu::DeviceType::Cpu, wgpu::Backend::Noop)
        };
        let facts = AdapterFacts::of(&info);
        assert_eq!(facts.name, "Some GPU");
        assert_eq!((facts.vendor_id, facts.device_id), (0x10de, 0x2684));
        assert_eq!(facts.kind, AdapterKind::Discrete);
        assert_eq!(facts.backend, AdapterBackend::D3d12);
        let gl = AdapterFacts::of(&wgpu::AdapterInfo {
            backend: wgpu::Backend::Gl,
            device_type: wgpu::DeviceType::Cpu,
            ..info
        });
        assert_eq!(gl.backend, AdapterBackend::Other);
        assert_eq!(gl.kind, AdapterKind::Software);
    }
}
