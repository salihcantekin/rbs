//! `system.info` (protocol 1.154, ADR-0262): a short description of the computer RBS
//! runs on, so a client (an AI agent over MCP) can suggest settings. Facts only: the
//! server never branches on them, and nothing here names the machine or its user.

use serde::{Deserialize, Serialize};

/// The answer of `system.info`. A member the platform cannot read is left out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SystemInfo {
    /// The operating system.
    pub os: SystemOs,
    /// The processor.
    pub cpu: SystemCpu,
    /// Physical memory; absent when unreadable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory: Option<SystemMemory>,
    /// The GPU adapter the studio renders on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu: Option<SystemGpu>,
}

/// The operating system.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SystemOs {
    /// Which operating system.
    pub family: OsFamily,
    /// Its own release (`10.0.26100`, `15.2`, a Linux kernel release); absent when
    /// unreadable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

/// An operating system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum OsFamily {
    /// Windows.
    Windows,
    /// macOS.
    Macos,
    /// Linux.
    Linux,
    /// Another one, or one this client does not know.
    #[serde(other)]
    Other,
}

impl OsFamily {
    /// The family of a `std::env::consts::OS` value.
    pub fn of(os: &str) -> Self {
        match os {
            "windows" => Self::Windows,
            "macos" => Self::Macos,
            "linux" => Self::Linux,
            _ => Self::Other,
        }
    }
}

/// The processor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SystemCpu {
    /// Logical cores (hardware threads) this process may use; absent when unreadable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logical_cores: Option<u32>,
    /// The instruction set (`x86_64`, `aarch64`).
    pub arch: String,
}

/// Physical memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SystemMemory {
    /// The physical memory the OS reports, in bytes (on Windows and Linux a little
    /// less than installed).
    pub total_bytes: u64,
}

/// A GPU adapter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SystemGpu {
    /// Its name: display text, never compared.
    pub name: String,
    /// The PCI vendor id, 0 where the platform reports none (always on macOS).
    pub vendor_id: u32,
    /// The PCI device id, 0 where the platform reports none (always on macOS).
    pub device_id: u32,
    /// Discrete, integrated, virtual or software.
    pub kind: GpuKind,
    /// The graphics API the studio draws through.
    pub backend: GpuBackend,
}

/// What kind of adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum GpuKind {
    /// A separate GPU.
    Discrete,
    /// A GPU that shares the CPU's memory.
    Integrated,
    /// A GPU of a virtual machine.
    Virtual,
    /// Drawn by the CPU.
    Software,
    /// The driver does not say.
    Unknown,
    /// A kind this client does not know (a later minor).
    #[serde(other)]
    Other,
}

/// A graphics API.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum GpuBackend {
    /// Direct3D 12.
    D3d12,
    /// Vulkan.
    Vulkan,
    /// Metal.
    Metal,
    /// Another one, or one this client does not know.
    #[serde(other)]
    Other,
}
