//! Read-only hardware snapshots and conservative inference budgets.

use crate::engine::GpuSupport;
use thiserror::Error;

mod fit;
pub mod telemetry;
pub use fit::{Estimate, Fit, FitReason, FitTarget, MemoryProfile, TextModel};

#[cfg(all(windows, target_arch = "x86_64"))]
mod windows_probe;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuMemory {
    Dedicated,
    Unified,
    Unknown,
}

#[derive(Debug, Clone, Copy)]
pub struct Ram {
    pub total_bytes: u64,
    pub available_bytes: u64,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct CpuFeatures {
    pub sse42: bool,
    pub avx: bool,
    pub avx2: bool,
    pub avx512f: bool,
}

#[derive(Debug, Clone)]
pub struct Gpu {
    pub name: String,
    pub memory: GpuMemory,
    /// Remaining WDDM local budget for the current process, not total VRAM.
    /// `None` means the budget was unavailable, not zero.
    pub local_available_bytes: Option<u64>,
    /// Driver-reported dedicated video memory. Do not add this to RAM on UMA.
    pub dedicated_capacity_bytes: u64,
    /// Windows' maximum shared system memory for the adapter; not reserved or free RAM.
    pub shared_capacity_bytes: Option<u64>,
    pub support: GpuSupport,
}

#[derive(Debug, Clone)]
pub struct Hardware {
    pub ram: Ram,
    pub cpu: CpuFeatures,
    pub gpus: Vec<Gpu>,
}

#[derive(Debug, Error)]
pub enum HardwareError {
    #[error("hardware detection is currently supported on Windows x64")]
    UnsupportedPlatform,
    #[error("could not read Windows physical memory: {0}")]
    Memory(String),
}

impl Hardware {
    /// Recheck before launching: the snapshot does not reserve memory.
    pub fn detect() -> Result<Self, HardwareError> {
        #[cfg(all(windows, target_arch = "x86_64"))]
        return windows_probe::detect();
        #[cfg(not(all(windows, target_arch = "x86_64")))]
        Err(HardwareError::UnsupportedPlatform)
    }

    /// Candidates for installation, not proof that a specific model can run.
    pub fn gpu_support(&self) -> GpuSupport {
        self.gpus
            .iter()
            .fold(GpuSupport::default(), |a, gpu| GpuSupport {
                cuda: a.cuda || gpu.support.cuda,
                vulkan: a.vulkan || gpu.support.vulkan,
            })
    }
}
