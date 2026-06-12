//! Generic user-mode GPU identity and Linux sysfs metrics.

use crate::provider::HardwareProvider;
use crate::{GpuSnapshot, HardwareSnapshot, SensorHealth};

#[derive(Debug, Default)]
pub struct GenericGpuProvider {
    discovered: Vec<GpuSnapshot>,
}

impl GenericGpuProvider {
    #[must_use]
    pub fn new() -> Self {
        Self {
            discovered: discover(),
        }
    }
}

impl HardwareProvider for GenericGpuProvider {
    fn name(&self) -> &str {
        "gpu-generic"
    }

    fn poll(&mut self, snapshot: &mut HardwareSnapshot) {
        #[cfg(not(windows))]
        {
            self.discovered = discover();
        }
        for gpu in &self.discovered {
            if !snapshot.gpus.iter().any(|existing| {
                existing.id == gpu.id || names_equivalent(&existing.name, &gpu.name)
            }) {
                snapshot.gpus.push(gpu.clone());
            }
        }
    }
}

pub(crate) fn names_equivalent(left: &str, right: &str) -> bool {
    let normalize = |value: &str| {
        value
            .to_ascii_lowercase()
            .replace("nvidia", "")
            .replace("amd", "")
            .replace("advanced micro devices, inc.", "")
            .replace("(r)", "")
            .replace("(tm)", "")
            .split_whitespace()
            .collect::<String>()
    };
    let left = normalize(left);
    let right = normalize(right);
    left == right || left.contains(&right) || right.contains(&left)
}

#[cfg(windows)]
fn discover() -> Vec<GpuSnapshot> {
    use serde::Deserialize;

    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct VideoController {
        name: String,
        #[serde(rename = "PNPDeviceID")]
        pnp_device_id: Option<String>,
    }

    crate::win_cim::query("Win32_VideoController", &["Name", "PNPDeviceID"])
    .into_iter()
    .filter_map(|value| serde_json::from_value::<VideoController>(value).ok())
    // Only physical PCI adapters: virtual/streaming display drivers (e.g.
    // remote-desktop or tablet-as-monitor adapters) are not GPUs.
    .filter(|gpu| {
        gpu.pnp_device_id
            .as_deref()
            .is_some_and(|id| id.starts_with("PCI\\"))
    })
    .map(|gpu| GpuSnapshot {
        id: gpu
            .pnp_device_id
            .unwrap_or_else(|| format!("wmi:{}", gpu.name)),
        name: gpu.name,
        utilization_percent: None,
        temperature_c: None,
        vram_temperature_c: None,
        clock_mhz: None,
        vram_used_bytes: None,
        // Deliberately no AdapterRAM total: it is a u32 capped at 4 GB and
        // bogus for integrated GPUs; gpu_winperf fills the real figure.
        vram_total_bytes: None,
        health: SensorHealth::available("gpu-wmi-identity"),
    })
    .collect()
}

#[cfg(not(windows))]
fn discover() -> Vec<GpuSnapshot> {
    use std::fs;
    use std::path::{Path, PathBuf};

    let Ok(entries) = fs::read_dir("/sys/class/drm") else {
        return Vec::new();
    };
    let gpus = entries
        .filter_map(Result::ok)
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.starts_with("card") && !name.contains('-')
        })
        .filter_map(|entry| {
            let device = entry.path().join("device");
            let vendor = read_trimmed(device.join("vendor"))?;
            let device_id = read_trimmed(device.join("device")).unwrap_or_default();
            let id = format!("pci:{vendor}:{device_id}");
            let name = match vendor.as_str() {
                "0x1002" => format!("AMD GPU {device_id}"),
                "0x10de" => format!("NVIDIA GPU {device_id}"),
                "0x8086" => format!("INTEL GPU {device_id}"),
                _ => format!("GPU {device_id}"),
            };
            let utilization_percent = read_number(device.join("gpu_busy_percent"));
            let vram_total_bytes = read_number_u64(device.join("mem_info_vram_total"));
            let vram_used_bytes = read_number_u64(device.join("mem_info_vram_used"));
            let temperature_c = find_hwmon_temp(&device);
            Some(GpuSnapshot {
                id,
                name,
                utilization_percent,
                temperature_c,
                vram_temperature_c: None,
                clock_mhz: None,
                vram_used_bytes,
                vram_total_bytes,
                health: SensorHealth::available("gpu-sysfs"),
            })
        })
        .collect();

    fn read_trimmed(path: PathBuf) -> Option<String> {
        fs::read_to_string(path)
            .ok()
            .map(|value| value.trim().to_owned())
    }

    fn read_number(path: PathBuf) -> Option<f32> {
        read_trimmed(path)?.parse().ok()
    }

    fn read_number_u64(path: PathBuf) -> Option<u64> {
        read_trimmed(path)?.parse().ok()
    }

    fn find_hwmon_temp(device: &Path) -> Option<f32> {
        let entries = fs::read_dir(device.join("hwmon")).ok()?;
        for hwmon in entries.filter_map(Result::ok) {
            let temp = read_number(hwmon.path().join("temp1_input"));
            if let Some(temp) = temp {
                return Some(temp / 1_000.0);
            }
        }
        None
    }

    gpus
}

#[cfg(test)]
mod tests {
    use super::names_equivalent;

    #[test]
    fn matches_vendor_decorated_names() {
        assert!(names_equivalent(
            "NVIDIA GeForce RTX 4070",
            "GeForce RTX 4070"
        ));
        assert!(names_equivalent(
            "AMD Radeon (TM) Graphics",
            "Radeon Graphics"
        ));
    }
}
