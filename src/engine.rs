//! Windows x64 llama.cpp release selection, installation and lifecycle.

mod install;
mod releases;
mod server;
pub use install::{EngineError, EngineManager, InstalledEngine};
pub use server::{
    ModelLaunch, MtpLaunch, Port, RunningServer, ServerError, ServiceTelemetry, short_model_id,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    Cpu,
    Vulkan,
    Cuda,
}

/// Compatibility results from hardware detection. Integrated Vulkan GPUs can
/// qualify: this selection deliberately does not require dedicated VRAM.
#[derive(Debug, Default, Clone, Copy)]
pub struct GpuSupport {
    /// The GPU and driver support the CUDA 13.5 build, not merely NVIDIA hardware.
    pub cuda: bool,
    pub vulkan: bool,
}

impl GpuSupport {
    pub fn backends(self) -> Vec<Backend> {
        let mut result = Vec::with_capacity(3);
        if self.cuda {
            result.push(Backend::Cuda);
        }
        if self.vulkan {
            result.push(Backend::Vulkan);
        }
        result.push(Backend::Cpu);
        result
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Build {
    B13070,
    B13069,
}

impl Build {
    pub const SUPPORTED: [Self; 2] = [Self::B13070, Self::B13069];

    pub const fn tag(self) -> &'static str {
        match self {
            Self::B13070 => "b13070",
            Self::B13069 => "b13069",
        }
    }

    pub const fn archives(self, backend: Backend) -> &'static [Archive] {
        use releases::*;
        match (self, backend) {
            (Self::B13070, Backend::Cpu) => CPU_B13070,
            (Self::B13070, Backend::Vulkan) => VULKAN_B13070,
            (Self::B13070, Backend::Cuda) => CUDA_B13070,
            (Self::B13069, Backend::Cpu) => CPU_B13069,
            (Self::B13069, Backend::Vulkan) => VULKAN_B13069,
            (Self::B13069, Backend::Cuda) => CUDA_B13069,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Archive {
    tag: &'static str,
    filename: &'static str,
    size: u64,
    sha256: &'static str,
}

impl Archive {
    const fn new(
        tag: &'static str,
        filename: &'static str,
        size: u64,
        sha256: &'static str,
    ) -> Self {
        Self {
            tag,
            filename,
            size,
            sha256,
        }
    }

    pub fn url(self) -> String {
        format!(
            "https://github.com/ggml-org/llama.cpp/releases/download/{}/{}",
            self.tag, self.filename
        )
    }

    pub const fn filename(self) -> &'static str {
        self.filename
    }
    pub const fn size_bytes(self) -> u64 {
        self.size
    }
    pub const fn sha256(self) -> &'static str {
        self.sha256
    }
}
