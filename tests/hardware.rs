use ez_ai_llm_core::{
    engine::{Backend, GpuSupport},
    hardware::*,
};
const G: u64 = 1 << 30;

fn gpu(memory: GpuMemory, budget: Option<u64>) -> Gpu {
    Gpu {
        name: format!("{memory:?}"),
        memory,
        local_available_bytes: budget,
        shared_capacity_bytes: None,
        dedicated_capacity_bytes: if memory == GpuMemory::Dedicated {
            24 * G
        } else {
            0
        },
        support: GpuSupport {
            cuda: memory == GpuMemory::Dedicated,
            vulkan: true,
        },
    }
}

#[test]
fn hybrid_machine_keeps_distinct_pools_and_backend_candidates() {
    let snapshot = Hardware {
        ram: Ram {
            total_bytes: 64 * G,
            available_bytes: 32 * G,
        },
        cpu: CpuFeatures::default(),
        gpus: vec![
            gpu(GpuMemory::Unified, Some(24 * G)),
            gpu(GpuMemory::Dedicated, Some(18 * G)),
        ],
    };
    assert_eq!(
        snapshot.gpu_support().backends(),
        [Backend::Cuda, Backend::Vulkan, Backend::Cpu]
    );
    assert_eq!(snapshot.gpus[0].memory, GpuMemory::Unified);
}

#[cfg(all(windows, target_arch = "x86_64"))]
#[test]
fn reads_live_windows_inventory() {
    let hardware = Hardware::detect().unwrap();
    println!("{hardware:#?}");
    assert!(hardware.ram.total_bytes > 0);
    assert!(hardware.ram.available_bytes <= hardware.ram.total_bytes);
    assert!(hardware.gpu_support().backends().contains(&Backend::Cpu));
}
