//! Read-only live hardware telemetry, separate from inference fit estimates.

use super::GpuMemory;

#[derive(Debug, Clone, Default)]
pub struct Telemetry {
    /// Total physical memory in bytes.
    pub ram_total: Option<u64>,
    /// Available physical memory in bytes. Used RAM is total minus available.
    pub ram_available: Option<u64>,
    pub gpus: Vec<GpuTelemetry>,
}

#[derive(Debug, Clone)]
pub struct GpuTelemetry {
    pub name: String,
    pub memory: GpuMemory,
    /// Dedicated VRAM capacity, or the shared system-memory limit on UMA, in bytes.
    /// The UMA limit is neither reserved RAM nor additional physical memory.
    pub capacity: Option<u64>,
    /// Adapter-wide dedicated VRAM usage, or shared system-memory usage on UMA, in bytes.
    pub used: Option<u64>,
    /// Busiest GPU engine, 0–100%, or `None` until a rate can be calculated.
    pub utilization: Option<u32>,
    /// Driver-reported GPU temperature in whole degrees Celsius.
    pub temperature: Option<u32>,
}

/// Sample local hardware. Unsupported platforms and unavailable metrics return no data.
pub fn sample() -> Telemetry {
    #[cfg(all(windows, target_arch = "x86_64"))]
    return platform::sample();
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    Telemetry::default()
}

#[cfg(all(windows, target_arch = "x86_64"))]
mod platform {
    use super::*;
    use libloading::os::windows::{LOAD_LIBRARY_SEARCH_SYSTEM32, Library};
    use std::{
        collections::HashMap,
        ffi::{CStr, OsString, c_char, c_void},
        os::windows::ffi::OsStringExt,
        path::PathBuf,
        ptr,
        sync::{Mutex, OnceLock},
    };
    use windows::Win32::{
        Foundation::LUID,
        Graphics::{
            Direct3D::D3D_FEATURE_LEVEL_11_0,
            Direct3D12::{
                D3D12_FEATURE_ARCHITECTURE1, D3D12_FEATURE_DATA_ARCHITECTURE1, D3D12CreateDevice,
                ID3D12Device,
            },
            Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1, IDXGIFactory1},
        },
        System::SystemInformation::{GetSystemDirectoryW, GlobalMemoryStatusEx, MEMORYSTATUSEX},
    };

    pub(super) fn sample() -> Telemetry {
        static STATE: Mutex<Option<Sampler>> = Mutex::new(None);
        let mut snapshot = Telemetry::default();
        let mut mem = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        // SAFETY: initialized, writable structure of the specified size.
        if unsafe { GlobalMemoryStatusEx(&mut mem) }.is_ok() && mem.ullTotalPhys > 0 {
            snapshot.ram_total = Some(mem.ullTotalPhys);
            snapshot.ram_available = Some(mem.ullAvailPhys.min(mem.ullTotalPhys));
        }
        if let Ok(mut state) = STATE.lock() {
            // SAFETY: IsCurrent only reads the live DXGI factory's topology status.
            if state
                .as_ref()
                .is_none_or(|s| !unsafe { s.factory.IsCurrent() }.as_bool())
            {
                *state = Sampler::new();
            }
            if let Some(sampler) = state.as_mut() {
                snapshot.gpus = sampler.gpus();
            }
        }
        snapshot
    }

    struct Adapter {
        luid: LUID,
        name: String,
        memory: GpuMemory,
        capacity: Option<u64>,
    }

    struct Sampler {
        factory: IDXGIFactory1,
        adapters: Vec<Adapter>,
        counters: Option<Counters>,
    }

    impl Sampler {
        fn new() -> Option<Self> {
            // SAFETY: creates an owned factory and enumerates owned COM interfaces.
            let factory = unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }.ok()?;
            let adapters: Vec<_> = unsafe {
                (0..)
                    .map_while(|i| factory.EnumAdapters1(i).ok())
                    .filter_map(|adapter| {
                        let desc = adapter.GetDesc1().ok()?;
                        if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                            return None;
                        }
                        let memory = memory_class(&adapter);
                        let capacity = match memory {
                            GpuMemory::Dedicated => desc.DedicatedVideoMemory as u64,
                            GpuMemory::Unified => desc.SharedSystemMemory as u64,
                            GpuMemory::Unknown => 0,
                        };
                        Some(Adapter {
                            luid: desc.AdapterLuid,
                            name: String::from_utf16_lossy(
                                desc.Description
                                    .split(|&c| c == 0)
                                    .next()
                                    .unwrap_or_default(),
                            ),
                            memory,
                            capacity: (capacity != 0).then_some(capacity),
                        })
                    })
                    .collect()
            };
            let counters = if adapters.is_empty() {
                None
            } else {
                Counters::new(&adapters)
            };
            Some(Self {
                factory,
                adapters,
                counters,
            })
        }

        fn gpus(&mut self) -> Vec<GpuTelemetry> {
            let metrics = self
                .counters
                .as_mut()
                .map(Counters::sample)
                .unwrap_or_default();
            self.adapters
                .iter()
                .map(|a| {
                    let key = luid_key(a.luid.HighPart as u32, a.luid.LowPart);
                    let used = match a.memory {
                        GpuMemory::Dedicated => metrics.dedicated.get(&key).copied(),
                        GpuMemory::Unified => metrics.shared.get(&key).copied(),
                        GpuMemory::Unknown => None,
                    };
                    GpuTelemetry {
                        name: a.name.clone(),
                        memory: a.memory,
                        capacity: a.capacity,
                        used,
                        utilization: metrics.utilization.get(&key).copied(),
                        temperature: temperature(a.luid),
                    }
                })
                .collect()
        }
    }

    // Only called when the DXGI inventory changes; never probes CUDA or Vulkan.
    fn memory_class(adapter: &IDXGIAdapter1) -> GpuMemory {
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: real adapter and valid output slot for the requested interface.
        if unsafe { D3D12CreateDevice(adapter, D3D_FEATURE_LEVEL_11_0, &mut device) }.is_err() {
            return GpuMemory::Unknown;
        }
        let Some(device) = device else {
            return GpuMemory::Unknown;
        };
        let mut info = D3D12_FEATURE_DATA_ARCHITECTURE1::default();
        // SAFETY: feature, structure and size match, with NodeIndex initialized to zero.
        match unsafe {
            device.CheckFeatureSupport(
                D3D12_FEATURE_ARCHITECTURE1,
                ptr::from_mut(&mut info).cast(),
                size_of_val(&info) as u32,
            )
        } {
            Ok(()) if info.UMA.as_bool() => GpuMemory::Unified,
            Ok(()) => GpuMemory::Dedicated,
            Err(_) => GpuMemory::Unknown,
        }
    }

    fn system_library(name: &str) -> Option<Library> {
        let mut directory = [0u16; 260];
        // SAFETY: writable UTF-16 buffer; callers pass only fixed DLL names.
        let count = unsafe { GetSystemDirectoryW(Some(&mut directory)) } as usize;
        if count == 0 || count >= directory.len() {
            return None;
        }
        let path = PathBuf::from(OsString::from_wide(&directory[..count])).join(name);
        // SAFETY: absolute System32 path and System32 dependency search only.
        unsafe { Library::load_with_flags(path, LOAD_LIBRARY_SEARCH_SYSTEM32) }.ok()
    }

    // Minimal pdh.h bindings; dynamic loading keeps PDH an optional local source.
    type Handle = *mut c_void;
    type OpenQuery = unsafe extern "system" fn(*const c_char, usize, *mut Handle) -> u32;
    type AddCounter = unsafe extern "system" fn(Handle, *const c_char, usize, *mut Handle) -> u32;
    type QueryFn = unsafe extern "system" fn(Handle) -> u32;
    type ReadArray =
        unsafe extern "system" fn(Handle, u32, *mut u32, *mut u32, *mut CounterItem) -> u32;
    const PDH_MORE_DATA: u32 = 0x8000_07d2;
    const PDH_FMT_DOUBLE: u32 = 0x200;
    const PDH_FMT_LARGE: u32 = 0x400;
    const PDH_FMT_NOSCALE: u32 = 0x1000;
    const MAX_COUNTER_BYTES: u32 = 16 * 1024 * 1024;

    #[repr(C)]
    #[derive(Clone, Copy)]
    union CounterValue {
        large: i64,
        double: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CounterItem {
        name: *const c_char,
        status: u32,
        value: CounterValue,
    }

    struct Pdh {
        _library: Library,
        open: OpenQuery,
        add: AddCounter,
        close: QueryFn,
        collect: QueryFn,
        read: ReadArray,
    }

    impl Pdh {
        fn get() -> Option<&'static Self> {
            static API: OnceLock<Option<Pdh>> = OnceLock::new();
            API.get_or_init(|| {
                let library = system_library("pdh.dll")?;
                // SAFETY: the signatures above match the named pdh.h exports.
                unsafe {
                    Some(Self {
                        open: *library.get(b"PdhOpenQueryA\0").ok()?,
                        add: *library.get(b"PdhAddEnglishCounterA\0").ok()?,
                        close: *library.get(b"PdhCloseQuery\0").ok()?,
                        collect: *library.get(b"PdhCollectQueryData\0").ok()?,
                        read: *library.get(b"PdhGetFormattedCounterArrayA\0").ok()?,
                        _library: library,
                    })
                }
            })
            .as_ref()
        }
    }

    struct Counters {
        api: &'static Pdh,
        query: Handle,
        dedicated: Option<Handle>,
        shared: Option<Handle>,
        engines: Option<Handle>,
        // Aligned, adjustable buffer shared across arrays, with space for instance names.
        buffer: Vec<u64>,
        has_baseline: bool,
    }

    // SAFETY: PDH handles are process-scoped, and all collection/formatting and
    // teardown for a query are serialized by the sampler mutex.
    unsafe impl Send for Counters {}

    impl Drop for Counters {
        fn drop(&mut self) {
            // SAFETY: the query is owned and closes all its associated counter handles.
            unsafe { (self.api.close)(self.query) };
        }
    }

    impl Counters {
        fn new(adapters: &[Adapter]) -> Option<Self> {
            let api = Pdh::get()?;
            let mut query = ptr::null_mut();
            // SAFETY: null data source selects real-time local data; writable output handle.
            if unsafe { (api.open)(ptr::null(), 0, &mut query) } != 0 || query.is_null() {
                return None;
            }
            let add = |path: &CStr| {
                let mut handle: Handle = ptr::null_mut();
                // SAFETY: live query, NUL-terminated path, writable output handle.
                let status = unsafe { (api.add)(query, path.as_ptr(), 0, &mut handle) };
                (status == 0 && !handle.is_null()).then_some(handle)
            };
            let dedicated = adapters
                .iter()
                .any(|a| a.memory == GpuMemory::Dedicated)
                .then(|| add(c"\\GPU Adapter Memory(*)\\Dedicated Usage"))
                .flatten();
            let shared = adapters
                .iter()
                .any(|a| a.memory == GpuMemory::Unified)
                .then(|| add(c"\\GPU Adapter Memory(*)\\Shared Usage"))
                .flatten();
            Some(Self {
                api,
                query,
                dedicated,
                shared,
                engines: add(c"\\GPU Engine(*)\\Utilization Percentage"),
                buffer: Vec::new(),
                has_baseline: false,
            })
        }

        fn sample(&mut self) -> Metrics {
            let mut metrics = Metrics::default();
            // SAFETY: live query, serialized with all reads and closes.
            let collected = unsafe { (self.api.collect)(self.query) } == 0;
            let rate_ready = self.has_baseline && collected;
            self.has_baseline = collected;
            if !collected {
                return metrics;
            }
            for (handle, target) in [
                (self.dedicated, &mut metrics.dedicated),
                (self.shared, &mut metrics.shared),
            ] {
                self.for_each(handle, PDH_FMT_LARGE | PDH_FMT_NOSCALE, |name, value| {
                    // SAFETY: PDH_FMT_LARGE selects the signed 64-bit union member.
                    if let (Some(id), Ok(bytes)) =
                        (memory_instance(name), u64::try_from(unsafe { value.large }))
                    {
                        let total = target.entry(id).or_insert(0u64);
                        *total = total.saturating_add(bytes);
                    }
                });
            }
            if rate_ready {
                let mut engines = HashMap::new();
                self.for_each(self.engines, PDH_FMT_DOUBLE, |name, value| {
                    // SAFETY: PDH_FMT_DOUBLE selects the double union member.
                    add_engine_sample(&mut engines, name, unsafe { value.double });
                });
                metrics.utilization = utilization(engines);
            }
            metrics
        }

        fn for_each(
            &mut self,
            counter: Option<Handle>,
            format: u32,
            mut visit: impl FnMut(&str, CounterValue),
        ) {
            let Some(counter) = counter else { return };
            // Get the exact size if an existing buffer is too small. A nonempty
            // failed call does not necessarily return a usable required size.
            for _ in 0..2 {
                let mut size = (self.buffer.len() * size_of::<u64>()) as u32;
                let mut count = 0;
                let data = if size == 0 {
                    ptr::null_mut()
                } else {
                    self.buffer.as_mut_ptr().cast()
                };
                // SAFETY: data is null for the size probe, or points to a writable
                // aligned buffer of at least size bytes, retained during callbacks.
                match unsafe { (self.api.read)(counter, format, &mut size, &mut count, data) } {
                    PDH_MORE_DATA => {
                        if !self.buffer.is_empty() {
                            self.buffer.clear();
                            size = 0;
                            // SAFETY: same query; null data requests the required size.
                            if unsafe {
                                (self.api.read)(
                                    counter,
                                    format,
                                    &mut size,
                                    &mut count,
                                    ptr::null_mut(),
                                )
                            } != PDH_MORE_DATA
                            {
                                return;
                            }
                        }
                        if size == 0 || size > MAX_COUNTER_BYTES {
                            return;
                        }
                        self.buffer
                            .resize((size as usize).div_ceil(size_of::<u64>()), 0);
                    }
                    0 if !data.is_null()
                        && count as usize
                            <= self.buffer.len() * size_of::<u64>() / size_of::<CounterItem>() =>
                    {
                        // SAFETY: PDH returned count initialized items and puts their
                        // NUL-terminated ANSI names in the same retained buffer.
                        for item in unsafe { std::slice::from_raw_parts(data, count as usize) } {
                            if matches!(item.status, 0 | 1)
                                && !item.name.is_null()
                                && let Ok(name) = unsafe { CStr::from_ptr(item.name) }.to_str()
                            {
                                visit(name, item.value);
                            }
                        }
                        return;
                    }
                    _ => return,
                }
            }
        }
    }

    #[derive(Default)]
    struct Metrics {
        dedicated: HashMap<u64, u64>,
        shared: HashMap<u64, u64>,
        utilization: HashMap<u64, u32>,
    }

    fn luid_key(high: u32, low: u32) -> u64 {
        (u64::from(high) << 32) | u64::from(low)
    }

    fn instance_prefix(name: &str) -> Option<(u64, &str)> {
        let (high, rest) = name.strip_prefix("luid_")?.split_once('_')?;
        let (low, tail) = rest.split_once("_phys_")?;
        let hex = |s: &str| {
            let digits = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X"))?;
            if digits.len() != 8 || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return None;
            }
            u32::from_str_radix(digits, 16).ok()
        };
        Some((luid_key(hex(high)?, hex(low)?), tail))
    }

    fn memory_instance(name: &str) -> Option<u64> {
        let (id, physical) = instance_prefix(name)?;
        physical.parse::<u32>().ok()?;
        Some(id)
    }

    type Engine = (u64, u32, u32);

    fn add_engine_sample(engines: &mut HashMap<Engine, f64>, name: &str, busy: f64) {
        let parsed = || {
            let (pid, rest) = name.strip_prefix("pid_")?.split_once('_')?;
            pid.parse::<u32>().ok()?;
            let (id, physical) = instance_prefix(rest)?;
            let (physical, engine) = physical.split_once("_eng_")?;
            let (engine, _) = engine.split_once("_engtype_")?;
            Some((
                id,
                physical.parse::<u32>().ok()?,
                engine.parse::<u32>().ok()?,
            ))
        };
        if let Some(key) = parsed()
            && (0.0..=100.0).contains(&busy)
        {
            *engines.entry(key).or_default() += busy;
        }
    }

    fn utilization(engines: HashMap<Engine, f64>) -> HashMap<u64, u32> {
        // Sum process contributions for one engine, then select the busiest
        // engine of the adapter. Summing across engines would double-count work.
        let mut result = HashMap::<_, u32>::new();
        for ((id, _, _), busy) in engines {
            let pct = busy.min(100.0).round() as u32;
            let max = result.entry(id).or_default();
            *max = (*max).max(pct);
        }
        result
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn adapter_counters_match_full_luid_and_reject_malformed_names() {
            assert_eq!(
                memory_instance("luid_0xF1234567_0X000119c4_phys_0"),
                Some(0xf1234567_000119c4)
            );
            assert_eq!(memory_instance("luid_0x+0000001_0x000119c4_phys_0"), None);
            assert_eq!(
                memory_instance("luid_0xF1234567_0x000119c4_phys_missing"),
                None
            );
            assert_eq!(
                memory_instance("pid_1_luid_0xF1234567_0x000119c4_phys_0"),
                None
            );
        }

        #[test]
        fn sums_processes_on_each_engine_but_not_across_engines_or_adapters() {
            let mut engines = HashMap::new();
            for (instance, pct) in [
                (
                    "pid_3_luid_0x00000001_0x000119C4_phys_0_eng_0_engtype_3D",
                    17.4,
                ),
                (
                    "pid_4_luid_0x00000001_0x000119C4_phys_0_eng_0_engtype_3D",
                    27.4,
                ),
                (
                    "pid_4_luid_0x00000001_0x000119C4_phys_0_eng_1_engtype_Copy",
                    30.0,
                ),
                (
                    "pid_4_luid_0x00000001_0x000119C4_phys_1_eng_0_engtype_3D",
                    40.0,
                ),
                (
                    "pid_4_luid_0x00000002_0x000119C4_phys_0_eng_0_engtype_3D",
                    0.0,
                ),
                (
                    "pid_4_luid_0x00000003_0x000119C4_phys_0_eng_0_engtype_3D",
                    f64::NAN,
                ),
            ] {
                add_engine_sample(&mut engines, instance, pct);
            }
            assert_eq!(
                utilization(engines),
                HashMap::from([(0x00000001_000119c4, 45), (0x00000002_000119c4, 0),])
            );
        }
    }

    // x64 d3dkmthk.h ABI. D3DKMT_HANDLE is a UINT, not a Win32 HANDLE.
    #[repr(C)]
    struct OpenAdapter {
        luid: LUID,
        handle: u32,
    }
    #[repr(C)]
    struct CloseAdapter {
        handle: u32,
    }
    #[repr(C)]
    struct AdapterQuery {
        handle: u32,
        kind: u32,
        data: *mut c_void,
        size: u32,
    }
    #[repr(C)]
    #[derive(Default)]
    struct AdapterPerfData {
        physical_adapter_index: u32,
        memory_frequency: u64,
        max_memory_frequency: u64,
        max_memory_frequency_oc: u64,
        memory_bandwidth: u64,
        pcie_bandwidth: u64,
        fan_rpm: u32,
        power: u32,
        temperature: u32,
        power_state_override: u8,
    }
    const KMTQAITYPE_ADAPTERPERFDATA: u32 = 62;
    const _: () = assert!(
        size_of::<AdapterPerfData>() == 64
            && std::mem::offset_of!(AdapterPerfData, temperature) == 56
    );

    struct Kmt {
        _library: Library,
        open: unsafe extern "system" fn(*mut OpenAdapter) -> i32,
        close: unsafe extern "system" fn(*const CloseAdapter) -> i32,
        query: unsafe extern "system" fn(*const AdapterQuery) -> i32,
    }

    fn temperature(luid: LUID) -> Option<u32> {
        static API: OnceLock<Option<Kmt>> = OnceLock::new();
        let api = API
            .get_or_init(|| {
                let library = system_library("gdi32.dll")?;
                // SAFETY: exact d3dkmthk.h signatures; retain the loaded module.
                unsafe {
                    Some(Kmt {
                        open: *library.get(b"D3DKMTOpenAdapterFromLuid\0").ok()?,
                        close: *library.get(b"D3DKMTCloseAdapter\0").ok()?,
                        query: *library.get(b"D3DKMTQueryAdapterInfo\0").ok()?,
                        _library: library,
                    })
                }
            })
            .as_ref()?;
        let mut open = OpenAdapter { luid, handle: 0 };
        // SAFETY: real DXGI LUID and writable output structure.
        if unsafe { (api.open)(&mut open) } != 0 || open.handle == 0 {
            return None;
        }
        // Physical index zero is the primary device on a linked adapter.
        let mut data = AdapterPerfData::default();
        let query = AdapterQuery {
            handle: open.handle,
            kind: KMTQAITYPE_ADAPTERPERFDATA,
            data: ptr::from_mut(&mut data).cast(),
            size: size_of_val(&data) as u32,
        };
        // SAFETY: live handle and writable WDK structure of the specified kind/size.
        let status = unsafe { (api.query)(&query) };
        // SAFETY: closes the successfully opened handle exactly once.
        unsafe {
            (api.close)(&CloseAdapter {
                handle: open.handle,
            })
        };
        // WDDM reports tenths of a degree. Zero is also the unsupported sentinel.
        (status == 0 && (1..=1500).contains(&data.temperature))
            .then(|| data.temperature.div_ceil(10))
    }
}

#[cfg(all(test, windows, target_arch = "x86_64"))]
mod tests {
    use super::*;

    #[test]
    fn samples_live_physical_memory() {
        let snapshot = sample();
        assert!(snapshot.ram_total.is_some_and(|n| n > 0));
        assert!(snapshot.ram_available.unwrap() <= snapshot.ram_total.unwrap());
    }

    #[test]
    #[ignore = "manual inspection of live values; GPU metrics depend on the host driver"]
    fn inspect_two_live_samples() {
        for _ in 0..2 {
            let start = std::time::Instant::now();
            let snapshot = sample();
            println!("{:?}: {snapshot:#?}", start.elapsed());
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
    }
}
