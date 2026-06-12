//! Vendor-agnostic GPU telemetry for Windows: utilization and VRAM usage
//! from the `GPU Engine` / `GPU Adapter Memory` performance counters, with
//! adapter identity and memory totals from DXGI — the same sources Task
//! Manager uses. This is what gives Intel iGPUs (and AMD cards without a
//! vendor library) live numbers instead of identity-only dashes; on NVIDIA
//! it only fills what NVML left empty.
//!
//! Clock speed has no generic Windows API and stays `None` here.

use crate::gpu_generic::names_equivalent;
use crate::provider::{fill_if_empty, HardwareProvider};
use crate::{HardwareSnapshot, SensorHealth};

/// A GPU adapter LUID as it appears in both DXGI descriptors and the
/// performance-counter instance names: (HighPart, LowPart).
type Luid = (u32, u32);

pub struct WinGpuPerfProvider {
    counters: Option<pdh::GpuCounters>,
    adapters: Vec<dxgi::AdapterDesc>,
}

impl std::fmt::Debug for WinGpuPerfProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WinGpuPerfProvider")
            .field("counters", &self.counters.is_some())
            .field("adapters", &self.adapters.len())
            .finish()
    }
}

impl Default for WinGpuPerfProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl WinGpuPerfProvider {
    #[must_use]
    pub fn new() -> Self {
        Self {
            counters: pdh::GpuCounters::open()
                .map_err(|e| log::debug!("GPU performance counters unavailable: {e}"))
                .ok(),
            adapters: dxgi::enumerate().unwrap_or_else(|e| {
                log::debug!("DXGI adapter query unavailable: {e}");
                Vec::new()
            }),
        }
    }
}

impl HardwareProvider for WinGpuPerfProvider {
    fn name(&self) -> &str {
        "gpu-winperf"
    }

    fn poll(&mut self, snapshot: &mut HardwareSnapshot) {
        let Some(counters) = self.counters.as_mut() else {
            return;
        };
        let samples = counters.collect();
        for adapter in &self.adapters {
            let Some(sample) = samples.get(&adapter.luid) else {
                continue;
            };
            let Some(gpu) = snapshot
                .gpus
                .iter_mut()
                .find(|gpu| names_equivalent(&gpu.name, &adapter.name))
            else {
                continue;
            };
            if gpu.utilization_percent.is_none() {
                if let Some(value) = sample.utilization {
                    gpu.utilization_percent = Some(value);
                    gpu.health = SensorHealth::available(self.name());
                }
            }
            // Discrete cards report their dedicated pool; integrated GPUs
            // carve out of system RAM, so they report the shared figures.
            const GIB: u64 = 1024 * 1024 * 1024;
            let (used, total) = if adapter.dedicated_total >= GIB {
                (sample.dedicated_used, adapter.dedicated_total)
            } else {
                (sample.shared_used, adapter.shared_total)
            };
            if total > 0 {
                fill_if_empty(&mut gpu.vram_used_bytes, used);
                fill_if_empty(&mut gpu.vram_total_bytes, Some(total));
            }
        }
    }
}

/// System-wide GPU counters via PDH: `GPU Engine(*)\Utilization Percentage`
/// (a rate, aggregated Task Manager style: sum each engine type across
/// processes, busiest engine type wins) plus `GPU Adapter Memory(*)`
/// dedicated/shared usage (instantaneous, system-wide — unlike DXGI's
/// QueryVideoMemoryInfo, which only sees the calling process).
mod pdh {
    use super::Luid;
    use std::collections::HashMap;
    use windows::core::{w, PCWSTR};
    use windows::Win32::System::Performance::{
        PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
        PdhGetFormattedCounterArrayW, PdhOpenQueryW, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE,
        PDH_MORE_DATA,
    };

    #[derive(Default)]
    pub struct AdapterSample {
        pub utilization: Option<f32>,
        pub dedicated_used: Option<u64>,
        pub shared_used: Option<u64>,
    }

    pub struct GpuCounters {
        query: isize,
        utilization: isize,
        dedicated: isize,
        shared: isize,
    }

    // SAFETY: PDH query/counter handles are plain kernel handles usable from
    // any thread; this struct is only ever used from the sensor worker.
    unsafe impl Send for GpuCounters {}

    impl GpuCounters {
        pub fn open() -> Result<Self, String> {
            let mut query = 0isize;
            // SAFETY: out-params point at locals; PDH copies the handle out.
            let status = unsafe { PdhOpenQueryW(None, 0, &mut query) };
            if status != 0 {
                return Err(format!("PdhOpenQuery: 0x{status:08X}"));
            }
            let add = |path: PCWSTR| {
                let mut counter = 0isize;
                // SAFETY: query is valid; counter is an out-param local.
                let status = unsafe { PdhAddEnglishCounterW(query, path, 0, &mut counter) };
                (status == 0).then_some(counter).ok_or(status)
            };
            let utilization = add(w!("\\GPU Engine(*)\\Utilization Percentage"));
            let dedicated = add(w!("\\GPU Adapter Memory(*)\\Dedicated Usage"));
            let shared = add(w!("\\GPU Adapter Memory(*)\\Shared Usage"));
            let (Ok(utilization), Ok(dedicated), Ok(shared)) = (utilization, dedicated, shared)
            else {
                // SAFETY: closing the query frees any counters added so far.
                unsafe { PdhCloseQuery(query) };
                return Err("GPU counter set not present".to_owned());
            };
            // Prime the rate counter; the first real read happens next poll.
            // SAFETY: query is valid.
            unsafe { PdhCollectQueryData(query) };
            Ok(Self {
                query,
                utilization,
                dedicated,
                shared,
            })
        }

        /// One sample of per-adapter utilization and memory usage.
        pub fn collect(&mut self) -> HashMap<Luid, AdapterSample> {
            let mut samples: HashMap<Luid, AdapterSample> = HashMap::new();
            // SAFETY: the query handle is valid for the life of self.
            if unsafe { PdhCollectQueryData(self.query) } != 0 {
                return samples;
            }
            // Utilization: sum per (adapter, engine type), busiest type wins.
            let mut by_engine: HashMap<(Luid, String), f64> = HashMap::new();
            for (instance, value) in read_counter_array(self.utilization) {
                let Some((luid, Some(engine))) = parse_instance(&instance) else {
                    continue;
                };
                *by_engine.entry((luid, engine)).or_insert(0.0) += value;
            }
            for ((luid, _engine), total) in by_engine {
                let value = total.clamp(0.0, 100.0) as f32;
                let entry = samples.entry(luid).or_default();
                entry.utilization = Some(entry.utilization.unwrap_or(0.0).max(value));
            }
            // Memory usage counters are bytes, one instance per adapter.
            for (instance, value) in read_counter_array(self.dedicated) {
                if let Some((luid, _)) = parse_instance(&instance) {
                    samples.entry(luid).or_default().dedicated_used = Some(value as u64);
                }
            }
            for (instance, value) in read_counter_array(self.shared) {
                if let Some((luid, _)) = parse_instance(&instance) {
                    samples.entry(luid).or_default().shared_used = Some(value as u64);
                }
            }
            samples
        }
    }

    impl Drop for GpuCounters {
        fn drop(&mut self) {
            // SAFETY: closing the query also frees its counters.
            unsafe { PdhCloseQuery(self.query) };
        }
    }

    /// Reads a wildcard counter's formatted (instance, value) pairs.
    fn read_counter_array(counter: isize) -> Vec<(String, f64)> {
        let mut buffer_size = 0u32;
        let mut item_count = 0u32;
        // SAFETY: sizing call with a null buffer; PDH_MORE_DATA expected.
        let status = unsafe {
            PdhGetFormattedCounterArrayW(
                counter,
                PDH_FMT_DOUBLE,
                &mut buffer_size,
                &mut item_count,
                None,
            )
        };
        if status != PDH_MORE_DATA || buffer_size == 0 {
            return Vec::new();
        }
        let mut buffer = vec![0u8; buffer_size as usize];
        // SAFETY: the buffer is exactly the size PDH asked for; items and
        // the strings they point into both live inside it.
        let status = unsafe {
            PdhGetFormattedCounterArrayW(
                counter,
                PDH_FMT_DOUBLE,
                &mut buffer_size,
                &mut item_count,
                Some(buffer.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>()),
            )
        };
        if status != 0 {
            return Vec::new();
        }
        // SAFETY: PDH wrote `item_count` items at the buffer start.
        let items = unsafe {
            std::slice::from_raw_parts(
                buffer.as_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>(),
                item_count as usize,
            )
        };
        items
            .iter()
            .filter_map(|item| {
                // SAFETY: szName points at a NUL-terminated string in buffer;
                // with PDH_FMT_DOUBLE the union holds doubleValue.
                let name = unsafe { item.szName.to_string() }.ok()?;
                let value = unsafe { item.FmtValue.Anonymous.doubleValue };
                (item.FmtValue.CStatus <= 1 && value.is_finite()).then_some((name, value))
            })
            .collect()
    }

    /// Parses `pid_1234_luid_0x00000000_0x0000C8D2_phys_0_engtype_3D` (GPU
    /// Engine) or `luid_0x00000000_0x0000C8D2_phys_0` (GPU Adapter Memory)
    /// into the adapter LUID and the engine type, when present.
    fn parse_instance(name: &str) -> Option<(Luid, Option<String>)> {
        let luid_at = name.find("luid_")?;
        let mut parts = name[luid_at + 5..].split('_');
        let high = u32::from_str_radix(parts.next()?.trim_start_matches("0x"), 16).ok()?;
        let low = u32::from_str_radix(parts.next()?.trim_start_matches("0x"), 16).ok()?;
        let engine = name
            .find("engtype_")
            .map(|at| name[at + 8..].to_owned());
        Some(((high, low), engine))
    }

    #[cfg(test)]
    mod tests {
        use super::parse_instance;

        #[test]
        fn parses_gpu_counter_instance_names() {
            let (luid, engine) =
                parse_instance("pid_2900_luid_0x00000000_0x0000C8D2_phys_0_engtype_3D").unwrap();
            assert_eq!(luid, (0, 0xC8D2));
            assert_eq!(engine.as_deref(), Some("3D"));
            let (luid, engine) =
                parse_instance("luid_0x00000000_0x0000C8D2_phys_0").unwrap();
            assert_eq!(luid, (0, 0xC8D2));
            assert_eq!(engine, None);
            assert!(parse_instance("not_a_gpu_instance").is_none());
        }
    }
}

/// One-shot DXGI adapter enumeration: name, LUID, and memory pool totals.
mod dxgi {
    use super::Luid;
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE};

    pub struct AdapterDesc {
        pub luid: Luid,
        pub name: String,
        pub dedicated_total: u64,
        pub shared_total: u64,
    }

    pub fn enumerate() -> windows::core::Result<Vec<AdapterDesc>> {
        // SAFETY: standard DXGI factory creation.
        let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }?;
        let mut list = Vec::new();
        for index in 0.. {
            // SAFETY: EnumAdapters1 fails with NOT_FOUND past the end.
            let Ok(adapter) = (unsafe { factory.EnumAdapters1(index) }) else {
                break;
            };
            // SAFETY: descriptor query on a live adapter.
            let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
                continue;
            };
            if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                continue; // WARP / software rasterizers are not GPUs.
            }
            let len = desc
                .Description
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(desc.Description.len());
            list.push(AdapterDesc {
                luid: (desc.AdapterLuid.HighPart as u32, desc.AdapterLuid.LowPart),
                name: String::from_utf16_lossy(&desc.Description[..len]),
                dedicated_total: desc.DedicatedVideoMemory as u64,
                shared_total: desc.SharedSystemMemory as u64,
            });
        }
        Ok(list)
    }
}
