//! Pinned official GitHub release sizes and asset digests.

use super::Archive;

pub(super) const CPU_B13070: &[Archive] = &[Archive::new(
    "b13070",
    "llama-b13070-bin-win-cpu-x64.zip",
    25642368,
    "e8d11c4aa52db98957a50bcae9bcfd9599252d333ac5c0e0259b2810927c2bab",
)];

pub(super) const VULKAN_B13070: &[Archive] = &[Archive::new(
    "b13070",
    "llama-b13070-bin-win-vulkan-x64.zip",
    38723224,
    "7bc6f9d767629cdd1a30917bf3bcb01de9509b59e3d13f714410f1eff87068f7",
)];

pub(super) const CUDA_B13070: &[Archive] = &[
    Archive::new(
        "b13070",
        "llama-b13070-bin-win-cuda-13.5-x64.zip",
        235323468,
        "6fc92b7ddaaaa391b8db24b631a6c9772516ea6086ba732440f488e9f20c6deb",
    ),
    Archive::new(
        "b13070",
        "cudart-llama-bin-win-cuda-13.5-x64.zip",
        426314199,
        "c2bf4cc202bfbaaa7a0b75f5082457c3811326947bb216059b72839d844e9cba",
    ),
];

pub(super) const CPU_B13069: &[Archive] = &[Archive::new(
    "b13069",
    "llama-b13069-bin-win-cpu-x64.zip",
    25641809,
    "19c88376235e807a482052c277ada9cd87c10f060fc60fd9b552f94bd1dd44eb",
)];

pub(super) const VULKAN_B13069: &[Archive] = &[Archive::new(
    "b13069",
    "llama-b13069-bin-win-vulkan-x64.zip",
    38723715,
    "67724379e874514823ec3c6a501fba40f6e2ecea2d4624e7d49550096cec466a",
)];

pub(super) const CUDA_B13069: &[Archive] = &[
    Archive::new(
        "b13069",
        "llama-b13069-bin-win-cuda-13.5-x64.zip",
        235323959,
        "8ca7b5ce0904ad606305a4d28317b8c6babda0da2dedc7b322dca39e44aa34eb",
    ),
    Archive::new(
        "b13069",
        "cudart-llama-bin-win-cuda-13.5-x64.zip",
        426314199,
        "c2bf4cc202bfbaaa7a0b75f5082457c3811326947bb216059b72839d844e9cba",
    ),
];
