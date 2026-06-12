//! Platform-neutral hardware snapshot and provider composition for Ampy.

pub mod cpu;
pub mod cpu_temp;
pub mod cpu_temp_wmi;
pub mod gpu_generic;
pub mod gpu_nvml;
#[cfg(windows)]
pub mod gpu_winperf;
pub mod link;
pub mod mem;
pub mod provider;
pub mod system;
#[cfg(windows)]
pub(crate) mod win_cim;

use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

/// Availability state shown by diagnostics and used to count degraded sensors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SensorStatus {
    /// The provider returned a current reading.
    Available,
    /// A previous value is being retained because the latest poll failed.
    Stale,
    /// No value is currently available.
    #[default]
    Unavailable,
}

/// Source and health metadata for one logical hardware group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SensorHealth {
    pub source: String,
    pub status: SensorStatus,
    pub last_success_ms: Option<u64>,
    pub message: Option<String>,
}

impl SensorHealth {
    #[must_use]
    pub fn available(source: impl Into<String>) -> Self {
        let mut health = Self::unavailable(source);
        health.status = SensorStatus::Available;
        health.last_success_ms = Some(now_ms());
        health
    }

    #[must_use]
    pub fn unavailable(source: impl Into<String>) -> Self {
        Self {
            source: source.into(),
            status: SensorStatus::Unavailable,
            last_success_ms: None,
            message: None,
        }
    }

    pub fn mark_available(&mut self, source: impl Into<String>) {
        self.source = source.into();
        self.status = SensorStatus::Available;
        self.last_success_ms = Some(now_ms());
        self.message = None;
    }

    pub fn mark_stale(&mut self, message: impl Into<String>) {
        self.status = SensorStatus::Stale;
        self.message = Some(message.into());
    }
}

impl Default for SensorHealth {
    fn default() -> Self {
        Self::unavailable("unavailable")
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SystemSnapshot {
    pub timestamp_ms: u64,
    pub uptime_secs: Option<u64>,
    pub process_count: Option<u32>,
    pub active_sensors: u32,
    pub degraded_sensors: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CpuSnapshot {
    pub name: String,
    pub physical_cores: Option<u32>,
    pub logical_threads: Option<u32>,
    pub utilization_percent: f32,
    pub temperature_c: Option<f32>,
    pub clock_mhz: Option<u32>,
    pub health: SensorHealth,
    pub temperature_health: SensorHealth,
}

impl Default for CpuSnapshot {
    fn default() -> Self {
        Self {
            name: "CPU".to_owned(),
            physical_cores: None,
            logical_threads: std::thread::available_parallelism()
                .ok()
                .and_then(|n| u32::try_from(n.get()).ok()),
            utilization_percent: 0.0,
            temperature_c: None,
            clock_mhz: None,
            health: SensorHealth::unavailable("cpu"),
            temperature_health: SensorHealth::unavailable("cpu-temperature"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemorySnapshot {
    pub name: String,
    pub used_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
    pub utilization_percent: f32,
    pub speed_mhz: Option<u32>,
    pub health: SensorHealth,
}

impl Default for MemorySnapshot {
    fn default() -> Self {
        Self {
            name: "SYSTEM MEMORY".to_owned(),
            used_bytes: None,
            total_bytes: None,
            utilization_percent: 0.0,
            speed_mhz: None,
            health: SensorHealth::unavailable("memory"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GpuSnapshot {
    pub id: String,
    pub name: String,
    pub utilization_percent: Option<f32>,
    pub temperature_c: Option<f32>,
    /// Memory-junction temperature; only some boards expose it.
    pub vram_temperature_c: Option<f32>,
    pub clock_mhz: Option<u32>,
    pub vram_used_bytes: Option<u64>,
    pub vram_total_bytes: Option<u64>,
    pub health: SensorHealth,
}

impl GpuSnapshot {
    #[must_use]
    pub fn vram_percent(&self) -> Option<f32> {
        let used = self.vram_used_bytes?;
        let total = self.vram_total_bytes?;
        (total > 0).then_some((used as f64 / total as f64 * 100.0) as f32)
    }
}

/// A complete point-in-time product snapshot.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HardwareSnapshot {
    pub system: SystemSnapshot,
    pub cpu: CpuSnapshot,
    pub memory: MemorySnapshot,
    pub gpus: Vec<GpuSnapshot>,
    pub selected_gpu: usize,
}

impl HardwareSnapshot {
    #[must_use]
    pub fn selected_gpu(&self) -> Option<&GpuSnapshot> {
        self.gpus
            .get(self.selected_gpu)
            .or_else(|| self.gpus.first())
    }

    #[must_use]
    pub fn gpu_index_by_id(&self, id: &str) -> Option<usize> {
        self.gpus.iter().position(|gpu| gpu.id == id)
    }

    /// Picks the primary GPU for automatic selection. This is a *stable*
    /// capability ranking, not an instantaneous-utilization race: the latter
    /// flipped to a sensorless integrated GPU whenever the discrete card went
    /// idle (both then tied at 0% and `max_by` returns the last element). We
    /// instead prefer the GPU that actually reports telemetry and has the most
    /// dedicated VRAM — the discrete card — so the view never lands on an iGPU
    /// that shows only "--".
    #[must_use]
    pub fn active_gpu_index(&self) -> Option<usize> {
        self.gpus
            .iter()
            .enumerate()
            .max_by_key(|(_, gpu)| {
                let telemetry = u8::from(gpu.utilization_percent.is_some())
                    + u8::from(gpu.temperature_c.is_some())
                    + u8::from(gpu.clock_mhz.is_some())
                    + u8::from(gpu.vram_total_bytes.is_some());
                let available = u8::from(matches!(gpu.health.status, SensorStatus::Available));
                (telemetry + available, gpu.vram_total_bytes.unwrap_or(0))
            })
            .map(|(index, _)| index)
    }

    pub fn finalize(&mut self) {
        self.system.timestamp_ms = now_ms();
        let statuses = std::iter::once(self.cpu.health.status)
            .chain(std::iter::once(self.cpu.temperature_health.status))
            .chain(std::iter::once(self.memory.health.status))
            .chain(self.gpus.iter().map(|gpu| gpu.health.status));
        let (active, degraded) = statuses.fold((0, 0), |(active, degraded), status| match status {
            SensorStatus::Available => (active + 1, degraded),
            SensorStatus::Stale | SensorStatus::Unavailable => (active, degraded + 1),
        });
        self.system.active_sensors = active;
        self.system.degraded_sensors = degraded;
    }

    #[must_use]
    pub fn demo() -> Self {
        let mut snapshot = Self {
            system: SystemSnapshot {
                uptime_secs: Some(8_677),
                process_count: Some(174),
                ..Default::default()
            },
            cpu: CpuSnapshot {
                name: "AMD RYZEN 7 7800X3D".to_owned(),
                physical_cores: Some(8),
                logical_threads: Some(16),
                utilization_percent: 25.0,
                temperature_c: Some(36.0),
                clock_mhz: Some(4_720),
                health: SensorHealth::available("demo-cpu"),
                temperature_health: SensorHealth::available("demo-cpu-temperature"),
            },
            memory: MemorySnapshot {
                name: "32GB DDR5 6000".to_owned(),
                used_bytes: Some(12_200_000_000),
                total_bytes: Some(32_000_000_000),
                utilization_percent: 38.0,
                speed_mhz: Some(6_000),
                health: SensorHealth::available("demo-memory"),
            },
            gpus: vec![GpuSnapshot {
                id: "demo-gpu-0".to_owned(),
                name: "NVIDIA GEFORCE RTX 4070".to_owned(),
                utilization_percent: Some(3.0),
                temperature_c: Some(36.0),
                vram_temperature_c: None,
                clock_mhz: Some(210),
                vram_used_bytes: Some(1_470_000_000),
                vram_total_bytes: Some(12_000_000_000),
                health: SensorHealth::available("demo-gpu"),
            }],
            selected_gpu: 0,
        };
        snapshot.finalize();
        snapshot
    }
}

#[must_use]
pub fn default_aggregator(
    allow_external_hardware_monitor: bool,
    use_driver_temperature: bool,
) -> Aggregator {
    let mut aggregator = Aggregator::new()
        .with(Box::new(system::SystemProvider::new()))
        .with(Box::new(cpu::CpuProvider::new()))
        .with(Box::new(mem::MemoryProvider::new()))
        .with(Box::new(gpu_nvml::NvmlProvider::new()))
        .with(Box::new(gpu_generic::GenericGpuProvider::new()));
    // Vendor-agnostic Windows GPU telemetry (Intel iGPU, AMD): fills
    // utilization/VRAM that NVML did not already provide.
    #[cfg(windows)]
    {
        aggregator = aggregator.with(Box::new(gpu_winperf::WinGpuPerfProvider::new()));
    }
    // The kernel driver provides CPU temperature; its read-only device is
    // readable without elevation, so this works in the normal app. Users can
    // turn it off to avoid the driver entirely.
    if use_driver_temperature {
        aggregator = aggregator.with(Box::new(cpu_temp::DriverTempProvider::new()));
    }
    if allow_external_hardware_monitor {
        aggregator.with(Box::new(cpu_temp_wmi::OhmTempProvider::new()))
    } else {
        aggregator
    }
}

pub use provider::{Aggregator, HardwareProvider};

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_millis() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_gpu_prefers_the_card_with_real_telemetry() {
        // A discrete card reporting full telemetry, sitting idle at 0%.
        let mut discrete = HardwareSnapshot::demo().gpus[0].clone();
        discrete.id = "discrete".to_owned();
        discrete.utilization_percent = Some(0.0);
        discrete.vram_total_bytes = Some(12 * 1024 * 1024 * 1024);
        // An integrated GPU that exposes no usable sensors.
        let mut integrated = discrete.clone();
        integrated.id = "integrated".to_owned();
        integrated.utilization_percent = None;
        integrated.temperature_c = None;
        integrated.clock_mhz = None;
        integrated.vram_total_bytes = None;
        integrated.health = SensorHealth::unavailable("gpu");

        let mut snapshot = HardwareSnapshot::demo();
        snapshot.gpus = vec![discrete, integrated];
        // The idle discrete card must still win over the sensorless iGPU, even
        // though it comes first and both have 0%-equivalent utilization.
        assert_eq!(snapshot.active_gpu_index(), Some(0));

        // And ordering must not matter: swap them and the discrete card wins.
        snapshot.gpus.swap(0, 1);
        assert_eq!(snapshot.active_gpu_index(), Some(1));
        assert_eq!(snapshot.gpu_index_by_id("discrete"), Some(1));
    }
}
