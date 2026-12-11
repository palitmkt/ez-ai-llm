use std::{collections::HashSet, ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};

use ash::vk;
use libloading::os::windows::{LOAD_LIBRARY_SEARCH_SYSTEM32, Library};
use windows::{
    Win32::{
        Graphics::{
            Direct3D::D3D_FEATURE_LEVEL_11_0,
            Direct3D12::{
                D3D12_FEATURE_ARCHITECTURE1, D3D12_FEATURE_DATA_ARCHITECTURE1, D3D12CreateDevice,
                ID3D12Device,
            },
            Dxgi::{
                CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_MEMORY_SEGMENT_GROUP_LOCAL,
                DXGI_QUERY_VIDEO_MEMORY_INFO, IDXGIAdapter1, IDXGIAdapter3, IDXGIFactory1,
            },
        },
        System::SystemInformation::{GetSystemDirectoryW, GlobalMemoryStatusEx, MEMORYSTATUSEX},
    },
    core::Interface,
};

use super::{CpuFeatures, Gpu, GpuMemory, GpuSupport, Hardware, HardwareError, Ram};

type AdapterId = [u8; 8];

pub(super) fn detect() -> Result<Hardware, HardwareError> {
    let mut mem = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: points to a writable MEMORYSTATUSEX with its size initialized.
    unsafe { GlobalMemoryStatusEx(&mut mem) }
        .map_err(|err| HardwareError::Memory(err.to_string()))?;
    let ram = Ram {
        total_bytes: mem.ullTotalPhys,
        available_bytes: mem.ullAvailPhys.min(mem.ullTotalPhys),
    };
    let cpu = CpuFeatures {
        sse42: std::is_x86_feature_detected!("sse4.2"),
        avx: std::is_x86_feature_detected!("avx"),
        avx2: std::is_x86_feature_detected!("avx2"),
        avx512f: std::is_x86_feature_detected!("avx512f"),
    };
    Ok(Hardware {
        ram,
        cpu,
        gpus: adapters(),
    })
}

fn adapters() -> Vec<Gpu> {
    // SAFETY: the bindings request the correct COM interface. Each returned
    // interface is owned and reference-counted by windows-rs.
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            return Vec::new();
        };
        let rows: Vec<_> = (0..)
            .map_while(|i| factory.EnumAdapters1(i).ok())
            .filter_map(|adapter| {
                let desc = adapter.GetDesc1().ok()?;
                (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0).then_some((adapter, desc))
            })
            .collect();
        if rows.is_empty() {
            return Vec::new();
        }
        let vulkan = vulkan_adapters().unwrap_or_default();
        let cuda = if rows.iter().any(|(_, desc)| desc.VendorId == 0x10de) {
            cuda_adapters().unwrap_or_default()
        } else {
            HashSet::new()
        };
        rows.into_iter()
            .map(|(adapter, desc)| {
                let id = ((desc.AdapterLuid.HighPart as u64) << 32
                    | u64::from(desc.AdapterLuid.LowPart))
                .to_le_bytes();
                let name = String::from_utf16_lossy(
                    desc.Description
                        .split(|c| *c == 0)
                        .next()
                        .unwrap_or_default(),
                );
                Gpu {
                    name,
                    memory: architecture(&adapter),
                    local_available_bytes: local_budget(&adapter),
                    dedicated_capacity_bytes: desc.DedicatedVideoMemory as u64,
                    shared_capacity_bytes: (desc.SharedSystemMemory != 0)
                        .then_some(desc.SharedSystemMemory as u64),
                    support: GpuSupport {
                        cuda: cuda.contains(&id),
                        vulkan: vulkan.contains(&id),
                    },
                }
            })
            .collect()
    }
}

fn local_budget(adapter: &IDXGIAdapter1) -> Option<u64> {
    let adapter: IDXGIAdapter3 = adapter.cast().ok()?;
    let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
    // SAFETY: node 0 on this adapter; the structure is valid writable output.
    unsafe { adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info) }.ok()?;
    Some(info.Budget.saturating_sub(info.CurrentUsage))
}

fn architecture(adapter: &IDXGIAdapter1) -> GpuMemory {
    unsafe {
        // SAFETY: real adapter, valid device output slot and the exact feature
        // structure for ARCHITECTURE1, with node 0 initialized.
        let mut device: Option<ID3D12Device> = None;
        if D3D12CreateDevice(adapter, D3D_FEATURE_LEVEL_11_0, &mut device).is_err() {
            return GpuMemory::Unknown;
        }
        let Some(device) = device else {
            return GpuMemory::Unknown;
        };
        let mut info = D3D12_FEATURE_DATA_ARCHITECTURE1::default();
        match device.CheckFeatureSupport(
            D3D12_FEATURE_ARCHITECTURE1,
            (&mut info as *mut D3D12_FEATURE_DATA_ARCHITECTURE1).cast(),
            size_of_val(&info) as u32,
        ) {
            Ok(()) if info.UMA.as_bool() => GpuMemory::Unified,
            Ok(()) => GpuMemory::Dedicated,
            Err(_) => GpuMemory::Unknown,
        }
    }
}

fn driver_library(name: &str) -> Option<Library> {
    let mut system = [0u16; 260];
    // SAFETY: writable UTF-16 buffer; DLL filename is a fixed caller literal,
    // and the absolute System32 path avoids searching the portable folder or PATH.
    unsafe {
        let len = GetSystemDirectoryW(Some(&mut system)) as usize;
        if len == 0 || len >= system.len() {
            return None;
        }
        let path = PathBuf::from(OsString::from_wide(&system[..len])).join(name);
        Library::load_with_flags(path, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()
    }
}

fn vulkan_adapters() -> Option<HashSet<AdapterId>> {
    let loader = driver_library("vulkan-1.dll")?;
    // SAFETY: System32 loader is kept alive throughout the instance's lifetime.
    // The symbol and Vulkan structs use the ash ABI definitions.
    unsafe {
        let get_instance_proc_addr = *loader
            .get::<vk::PFN_vkGetInstanceProcAddr>(b"vkGetInstanceProcAddr\0")
            .ok()?;
        let entry = ash::Entry::from_static_fn(ash::StaticFn {
            get_instance_proc_addr,
        });
        if entry.try_enumerate_instance_version().ok()?? < vk::API_VERSION_1_2 {
            return None;
        }
        let app = vk::ApplicationInfo::default().api_version(vk::API_VERSION_1_2);
        let instance = entry
            .create_instance(
                &vk::InstanceCreateInfo::default().application_info(&app),
                None,
            )
            .ok()?;
        let result = instance.enumerate_physical_devices().ok().map(|devices| {
            devices
                .into_iter()
                .filter_map(|device| {
                    let mut id = vk::PhysicalDeviceIDProperties::default();
                    let mut props = vk::PhysicalDeviceProperties2::default().push_next(&mut id);
                    instance.get_physical_device_properties2(device, &mut props);
                    if props.properties.api_version < vk::API_VERSION_1_2
                        || props.properties.device_type == vk::PhysicalDeviceType::CPU
                    {
                        return None;
                    }
                    let compute_queue = instance
                        .get_physical_device_queue_family_properties(device)
                        .iter()
                        .any(|q| {
                            q.queue_count > 0 && q.queue_flags.contains(vk::QueueFlags::COMPUTE)
                        });
                    (compute_queue && id.device_luid_valid != vk::FALSE).then_some(id.device_luid)
                })
                .collect()
        });
        instance.destroy_instance(None);
        result
    }
}

fn cuda_adapters() -> Option<HashSet<AdapterId>> {
    let driver = driver_library("nvcuda.dll")?;
    // SAFETY: use the NVIDIA CUDA Driver API's Windows calling convention and
    // output types. The driver remains loaded for all symbol calls.
    unsafe {
        let init = driver
            .get::<unsafe extern "system" fn(u32) -> i32>(b"cuInit\0")
            .ok()?;
        let version = driver
            .get::<unsafe extern "system" fn(*mut i32) -> i32>(b"cuDriverGetVersion\0")
            .ok()?;
        let count = driver
            .get::<unsafe extern "system" fn(*mut i32) -> i32>(b"cuDeviceGetCount\0")
            .ok()?;
        let get = driver
            .get::<unsafe extern "system" fn(*mut i32, i32) -> i32>(b"cuDeviceGet\0")
            .ok()?;
        let attribute = driver
            .get::<unsafe extern "system" fn(*mut i32, i32, i32) -> i32>(b"cuDeviceGetAttribute\0")
            .ok()?;
        let luid = driver
            .get::<unsafe extern "system" fn(*mut u8, *mut u32, i32) -> i32>(b"cuDeviceGetLuid\0")
            .ok()?;
        let mut api = 0;
        let mut count_value = 0;
        if init(0) != 0 || version(&mut api) != 0 || api < 13050 || count(&mut count_value) != 0 {
            return None;
        }
        Some(
            (0..count_value)
                .filter_map(|ordinal| {
                    let (mut device, mut major, mut minor, mut node) = (0, 0, 0, 0);
                    let mut id = [0; 8];
                    // Attribute values 75 and 76 are compute capability major/minor.
                    (get(&mut device, ordinal) == 0
                        && attribute(&mut major, 75, device) == 0
                        && attribute(&mut minor, 76, device) == 0
                        && (major, minor) >= (7, 5)
                        && luid(id.as_mut_ptr(), &mut node, device) == 0)
                        .then_some(id)
                })
                .collect(),
        )
    }
}
