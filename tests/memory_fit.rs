use ez_ai_llm_core::{catalog::Catalog, engine::GpuSupport, hardware::*};
const G: u64 = 1 << 30;
const M: u64 = 1 << 20;

#[test]
fn f16_kv_geometry_counts_only_layers_that_keep_attention_state() {
    assert_eq!(
        MemoryProfile::uniform_f16_kv_bytes(10, 512, 256),
        Some(15_360)
    );
    assert_eq!(MemoryProfile::uniform_f16_kv_bytes(0, 512, 256), None);
    assert_eq!(
        MemoryProfile::uniform_f16_kv_bytes(u32::MAX, u32::MAX, u32::MAX),
        None
    );
}

#[test]
fn unified_gpu_can_also_be_limited_by_its_own_driver_budget() {
    let model = TextModel {
        weights_bytes: 12 * G,
        starter_context: 1024,
        profile: Some(profile()),
    };
    let device = gpu(GpuMemory::Unified, Some(8 * G));
    assert_eq!(model.estimate(ram(27 * G), FitTarget::Cpu).fit, Fit::Likely);
    assert_eq!(
        model.estimate(ram(27 * G), FitTarget::Gpu(&device)).fit,
        Fit::Insufficient
    );
}

#[test]
fn unified_gpu_does_not_confuse_wddm_budget_with_reported_capacity() {
    let model = TextModel {
        weights_bytes: 12 * G,
        starter_context: 1024,
        profile: Some(profile()),
    };
    let mut device = gpu(GpuMemory::Unified, Some(24 * G));
    device.shared_capacity_bytes = Some(8 * G);
    assert_eq!(
        model.estimate(ram(27 * G), FitTarget::Gpu(&device)).fit,
        Fit::Insufficient
    );
    device.shared_capacity_bytes = None;
    assert_eq!(
        model.estimate(ram(27 * G), FitTarget::Gpu(&device)).fit,
        Fit::Likely
    );
}

fn ram(available_bytes: u64) -> Ram {
    Ram {
        total_bytes: 32 * G,
        available_bytes,
    }
}
fn gpu(memory: GpuMemory, local_available_bytes: Option<u64>) -> Gpu {
    Gpu {
        name: "test adapter".into(),
        memory,
        local_available_bytes,
        shared_capacity_bytes: None,
        dedicated_capacity_bytes: 24 * G,
        support: GpuSupport {
            cuda: false,
            vulkan: true,
        },
    }
}
fn profile() -> MemoryProfile {
    MemoryProfile {
        kv_bytes_per_token: M,
        cpu_runtime_bytes: G,
        gpu_host_runtime_bytes: G,
        gpu_runtime_bytes: G,
    }
}

#[test]
fn unified_gpu_does_not_add_its_budget_to_system_ram() {
    let model = TextModel {
        weights_bytes: 20 * G,
        starter_context: 2048,
        profile: Some(profile()),
    };
    let unified = gpu(GpuMemory::Unified, Some(24 * G));
    let result = model.estimate(ram(18 * G), FitTarget::Gpu(&unified));
    assert_eq!(
        (result.fit, result.reason, result.suggested_context),
        (Fit::Insufficient, FitReason::OverBudget, None)
    );
}

#[test]
fn dedicated_gpu_keeps_its_vram_separate_from_host_ram() {
    let model = TextModel {
        weights_bytes: 14 * G,
        starter_context: 2048,
        profile: Some(profile()),
    };
    let dedicated = gpu(GpuMemory::Dedicated, Some(24 * G));
    let result = model.estimate(ram(8 * G), FitTarget::Gpu(&dedicated));
    assert_eq!(
        (result.fit, result.suggested_context),
        (Fit::Likely, Some(2048))
    );
    assert_eq!(
        model.estimate(ram(8 * G), FitTarget::Cpu).fit,
        Fit::Insufficient
    );
}

#[test]
fn context_is_reduced_to_a_kv_allocation_boundary() {
    let model = TextModel {
        weights_bytes: 5 * G,
        starter_context: 8192,
        profile: Some(profile()),
    };
    let ram = ram(12 * G);
    let result = model.estimate(ram, FitTarget::Cpu);
    assert_eq!(
        (result.fit, result.reason, result.suggested_context),
        (Fit::Caution, FitReason::LowerContext, Some(2816))
    );
}

#[test]
fn mixed_offload_is_only_a_candidate_not_a_fit_guarantee() {
    let model = TextModel {
        weights_bytes: 14 * G,
        starter_context: 1024,
        profile: Some(profile()),
    };
    let device = gpu(GpuMemory::Dedicated, Some(12 * G));
    let result = model.estimate(ram(12 * G), FitTarget::Gpu(&device));
    assert_eq!(
        (result.fit, result.reason, result.suggested_context),
        (Fit::Caution, FitReason::PartialOffloadUnverified, None)
    );
}

#[test]
fn missing_profile_or_missing_driver_budget_does_not_get_green() {
    let mut model = TextModel {
        weights_bytes: G,
        starter_context: 4096,
        profile: None,
    };
    assert_eq!(
        model.estimate(ram(18 * G), FitTarget::Cpu).reason,
        FitReason::MissingProfile
    );
    model.profile = Some(profile());
    let device = gpu(GpuMemory::Dedicated, None);
    let result = model.estimate(ram(18 * G), FitTarget::Gpu(&device));
    assert_eq!(
        (result.fit, result.reason),
        (Fit::Caution, FitReason::MissingGpuBudget)
    );
}

#[test]
fn catalog_estimate_uses_model_shards_only_and_does_not_guess_qwen_profile() {
    let catalog = Catalog::parse(include_str!("../config/models-qwen4-35b.json")).unwrap();
    let model = &catalog.models()[0];
    let variant = model
        .variants
        .iter()
        .find(|v| {
            v.files
                .iter()
                .any(|f| matches!(f.role, ez_ai_llm_core::catalog::FileRole::Mtp))
        })
        .unwrap();
    let text = TextModel::from_catalog(model, &variant.id, None).unwrap();
    assert!(text.weights_bytes < variant.total_size_bytes);
    assert_eq!(
        text.estimate(
            Ram {
                total_bytes: 256 * G,
                available_bytes: 256 * G
            },
            FitTarget::Cpu
        )
        .reason,
        FitReason::MissingProfile
    );
}
