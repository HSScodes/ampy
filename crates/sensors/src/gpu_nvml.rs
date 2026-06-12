//! NVIDIA GPU metrics via NVML (`nvml-wrapper`).
//!
//! Mirrors the Python NVML path in `get_gpu_metrics()`: GPU utilization, VRAM
//! used/total → percent, and GPU core temperature. If NVML is unavailable (no
//! NVIDIA GPU / driver), the provider contributes nothing and a later DXGI-based
//! provider can fill in.

use crate::provider::HardwareProvider;
use crate::{GpuSnapshot, HardwareSnapshot, SensorHealth};

#[cfg(feature = "nvidia")]
use nvml_wrapper::{enum_wrappers::device::TemperatureSensor, Nvml};

/// Polls the first NVIDIA device for utilization, VRAM %, and temperature.
pub struct NvmlProvider {
    #[cfg(feature = "nvidia")]
    nvml: Option<Nvml>,
}

impl std::fmt::Debug for NvmlProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NvmlProvider").finish_non_exhaustive()
    }
}

impl Default for NvmlProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl NvmlProvider {
    /// Initializes NVML. Failure is non-fatal — the provider simply yields nothing.
    #[must_use]
    pub fn new() -> Self {
        #[cfg(feature = "nvidia")]
        {
            let nvml = Nvml::init()
                .map_err(|e| log::debug!("NVML unavailable: {e}"))
                .ok();
            Self { nvml }
        }
        #[cfg(not(feature = "nvidia"))]
        {
            Self {}
        }
    }
}

impl HardwareProvider for NvmlProvider {
    fn name(&self) -> &str {
        "gpu-nvml"
    }

    #[cfg(feature = "nvidia")]
    fn poll(&mut self, snapshot: &mut HardwareSnapshot) {
        let Some(nvml) = self.nvml.as_ref() else {
            return;
        };
        let Ok(count) = nvml.device_count() else {
            return;
        };
        for index in 0..count {
            let Ok(device) = nvml.device_by_index(index) else {
                continue;
            };
            let name = device
                .name()
                .unwrap_or_else(|_| format!("NVIDIA GPU {index}"));
            let utilization_percent = device
                .utilization_rates()
                .ok()
                .map(|rates| rates.gpu as f32);
            let (vram_used_bytes, vram_total_bytes) =
                device.memory_info().ok().map_or((None, None), |memory| {
                    (Some(memory.used), Some(memory.total))
                });
            let temperature_c = device
                .temperature(TemperatureSensor::Gpu)
                .ok()
                .map(|value| value as f32);
            let vram_temperature_c = memory_temperature(&device);
            let clock_mhz = device
                .clock_info(nvml_wrapper::enum_wrappers::device::Clock::Graphics)
                .ok();
            snapshot.gpus.push(GpuSnapshot {
                id: device.uuid().unwrap_or_else(|_| format!("nvml:{index}")),
                name,
                utilization_percent,
                temperature_c,
                vram_temperature_c,
                clock_mhz,
                vram_used_bytes,
                vram_total_bytes,
                health: SensorHealth::available(self.name()),
            });
            if snapshot.gpus.len() == 1 {
                snapshot.selected_gpu = 0;
            }
        }
    }

    #[cfg(not(feature = "nvidia"))]
    fn poll(&mut self, _snapshot: &mut HardwareSnapshot) {}
}

/// Memory-junction temperature via NVML field values. Consumer boards that do
/// not expose the sensor return an error sample, which maps to `None`.
#[cfg(feature = "nvidia")]
fn memory_temperature(device: &nvml_wrapper::Device<'_>) -> Option<f32> {
    use nvml_wrapper::enums::device::SampleValue;
    use nvml_wrapper::structs::device::FieldId;

    // NVML_FI_DEV_MEMORY_TEMP from nvml.h; stable NVML ABI constant.
    const NVML_FI_DEV_MEMORY_TEMP: u32 = 82;

    let samples = device
        .field_values_for(&[FieldId(NVML_FI_DEV_MEMORY_TEMP)])
        .ok()?;
    let value = samples.into_iter().next()?.ok()?.value.ok()?;
    let temp = match value {
        SampleValue::F64(v) => v as f32,
        SampleValue::U32(v) => v as f32,
        SampleValue::U64(v) => v as f32,
        SampleValue::I64(v) => v as f32,
    };
    (5.0..=130.0).contains(&temp).then_some(temp)
}
