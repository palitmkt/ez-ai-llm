use super::{Gpu, GpuMemory, Ram};
use crate::catalog::{FileRole, Model};

const GIB: u64 = 1 << 30;
const KV_ALIGNMENT: u64 = 256;
const MIN_STARTER: u32 = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    Likely,
    Caution,
    Insufficient,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FitReason {
    FitsStarter,
    LowerContext,
    PartialOffloadUnverified,
    MissingProfile,
    MissingGpuBudget,
    UnsupportedGpu,
    OverBudget,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Estimate {
    pub fit: Fit,
    pub reason: FitReason,
    pub suggested_context: Option<u32>,
    pub requested_kv_bytes: Option<u64>,
}

#[derive(Debug, Clone, Copy)]
pub enum FitTarget<'a> {
    Cpu,
    Gpu(&'a Gpu),
}

/// Caller-supplied bounds for the chosen runtime, backend and starter settings.
/// Fixed bounds must cover compute buffers, staging/host copies and any
/// recurrent state; this estimator counts text weights and the KV cache separately.
#[derive(Debug, Clone, Copy)]
pub struct MemoryProfile {
    pub kv_bytes_per_token: u64,
    pub cpu_runtime_bytes: u64,
    pub gpu_host_runtime_bytes: u64,
    pub gpu_runtime_bytes: u64,
}

impl MemoryProfile {
    /// Uniform FP16 cache geometry: count only layers with this attention KV
    /// cache. Key/value widths are elements per layer (KV heads × head width).
    /// For mixed widths or other cache types, supply a verified per-token sum.
    pub fn uniform_f16_kv_bytes(
        attention_layers: u32,
        key_width: u32,
        value_width: u32,
    ) -> Option<u64> {
        if attention_layers == 0 || key_width == 0 || value_width == 0 {
            return None;
        }
        (u64::from(key_width) + u64::from(value_width))
            .checked_mul(u64::from(attention_layers))?
            .checked_mul(2)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct TextModel {
    pub weights_bytes: u64,
    pub starter_context: u32,
    pub profile: Option<MemoryProfile>,
}

impl TextModel {
    /// Intentionally excludes vision and draft/MTP files and their runtime costs.
    /// No inferred profile: catalog VRAM suggestions are not memory measurements.
    pub fn from_catalog(
        model: &Model,
        variant_id: &str,
        profile: Option<MemoryProfile>,
    ) -> Option<Self> {
        let variant = model.variant(variant_id)?;
        let weights_bytes = variant
            .files
            .iter()
            .filter(|file| file.role == FileRole::Model)
            .try_fold(0u64, |sum, file| sum.checked_add(file.size_bytes))?;
        if weights_bytes == 0 {
            return None;
        }
        let starter_context = model
            .default_context
            .filter(|&n| n > 0)
            .unwrap_or(2048)
            .min(model.max_context.filter(|&n| n > 0).unwrap_or(u32::MAX));
        Some(Self {
            weights_bytes,
            starter_context,
            profile,
        })
    }

    pub fn estimate(self, ram: Ram, target: FitTarget<'_>) -> Estimate {
        let cpu_budget = ram
            .available_bytes
            .min(ram.total_bytes)
            .saturating_sub((ram.total_bytes / 10).max(2 * GIB));
        let starter = self.starter_context.max(1);
        let requested_kv_bytes = self
            .profile
            .and_then(|p| kv_bytes(starter, p.kv_bytes_per_token));
        let report = |fit, reason, suggested_context| Estimate {
            fit,
            reason,
            suggested_context,
            requested_kv_bytes,
        };
        let gpu_budget = match target {
            FitTarget::Cpu => None,
            FitTarget::Gpu(gpu) if !gpu.support.cuda && !gpu.support.vulkan => {
                return report(Fit::Caution, FitReason::UnsupportedGpu, None);
            }
            FitTarget::Gpu(gpu) => match (gpu.memory, gpu.local_available_bytes) {
                (GpuMemory::Unified | GpuMemory::Dedicated, Some(bytes)) => {
                    let capacity = match gpu.memory {
                        GpuMemory::Dedicated if gpu.dedicated_capacity_bytes != 0 => {
                            Some(gpu.dedicated_capacity_bytes)
                        }
                        GpuMemory::Unified => gpu.shared_capacity_bytes,
                        _ => None,
                    };
                    let raw = bytes.min(capacity.unwrap_or(u64::MAX));
                    Some((gpu.memory, raw.saturating_sub((raw / 10).max(GIB / 2))))
                }
                _ => return report(Fit::Caution, FitReason::MissingGpuBudget, None),
            },
        };
        // None is unknown, not a zero-cost KV or compute buffer.
        let p = self.profile.unwrap_or(MemoryProfile {
            kv_bytes_per_token: 0,
            cpu_runtime_bytes: 0,
            gpu_host_runtime_bytes: 0,
            gpu_runtime_bytes: 0,
        });
        let (full_cap, combined_cap) = match gpu_budget {
            None => (cpu_budget.checked_sub(p.cpu_runtime_bytes), None),
            Some((GpuMemory::Unified, gpu)) => {
                let cap = cpu_budget
                    .checked_sub(p.gpu_host_runtime_bytes)
                    .map(|ram| ram.min(gpu));
                (cap.and_then(|c| c.checked_sub(p.gpu_runtime_bytes)), None)
            }
            Some((_, gpu)) => {
                let host = cpu_budget.checked_sub(p.gpu_host_runtime_bytes);
                (
                    host.and_then(|_| gpu.checked_sub(p.gpu_runtime_bytes)),
                    host.and_then(|ram| {
                        gpu.checked_sub(p.gpu_runtime_bytes)
                            .map(|gpu| ram.saturating_add(gpu))
                    }),
                )
            }
        };
        let fit_at = |cap, ctx| {
            self.required(ctx, p.kv_bytes_per_token)
                .zip(cap)
                .is_some_and(|(bytes, cap)| bytes <= cap)
        };
        if self.profile.is_none() {
            let reason = if fit_at(full_cap, 1) || fit_at(combined_cap, 1) {
                FitReason::MissingProfile
            } else {
                FitReason::OverBudget
            };
            return report(
                if reason == FitReason::OverBudget {
                    Fit::Insufficient
                } else {
                    Fit::Caution
                },
                reason,
                None,
            );
        }
        if fit_at(full_cap, starter) {
            return report(Fit::Likely, FitReason::FitsStarter, Some(starter));
        }
        let min = starter.min(MIN_STARTER);
        if fit_at(full_cap, min) {
            // Fit is monotonic; return the largest context up to the starter
            // whose padded KV allocation and weights fit this target.
            let (mut lo, mut hi) = (min, starter - 1);
            while lo < hi {
                let mid = lo + (hi - lo).div_ceil(2);
                if fit_at(full_cap, mid) {
                    lo = mid;
                } else {
                    hi = mid - 1;
                }
            }
            return report(Fit::Caution, FitReason::LowerContext, Some(lo));
        }
        if fit_at(combined_cap, min) {
            return report(Fit::Caution, FitReason::PartialOffloadUnverified, None);
        }
        report(Fit::Insufficient, FitReason::OverBudget, None)
    }

    fn required(self, context: u32, per_token: u64) -> Option<u64> {
        self.weights_bytes
            .checked_add(kv_bytes(context, per_token)?)
    }
}

fn kv_bytes(context: u32, per_token: u64) -> Option<u64> {
    (u64::from(context).div_ceil(KV_ALIGNMENT) * KV_ALIGNMENT).checked_mul(per_token)
}
