//! Physical memory utilization via Win32 `GlobalMemoryStatusEx`.
//!
//! Mirrors the Python `psutil.virtual_memory().percent`. `dwMemoryLoad` already
//! reports the in-use percentage directly.

use crate::provider::HardwareProvider;
use crate::HardwareSnapshot;

#[cfg(windows)]
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

/// Polls physical RAM usage as a percentage.
#[derive(Debug, Default)]
pub struct MemoryProvider {
    last_percent: f32,
    identity: MemoryIdentity,
}

/// Static module identity ("32GB DDR5 6000") read once at construction.
#[derive(Debug, Default, Clone)]
struct MemoryIdentity {
    name: Option<String>,
    speed_mhz: Option<u32>,
}

#[cfg(windows)]
fn read_identity() -> MemoryIdentity {
    use serde::Deserialize;

    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct PhysicalMemory {
        capacity: Option<u64>,
        speed: Option<u32>,
        configured_clock_speed: Option<u32>,
        #[serde(rename = "SMBIOSMemoryType")]
        smbios_memory_type: Option<u32>,
    }

    let rows = crate::win_cim::query(
        "Win32_PhysicalMemory",
        &[
            "Capacity",
            "Speed",
            "ConfiguredClockSpeed",
            "SMBIOSMemoryType",
        ],
    );
    let mut total_bytes = 0u64;
    let mut speed = None;
    let mut memory_type = None;
    for row in rows {
        let Ok(module) = serde_json::from_value::<PhysicalMemory>(row) else {
            continue;
        };
        total_bytes += module.capacity.unwrap_or(0);
        // ConfiguredClockSpeed is what the modules actually run at (XMP/EXPO
        // applied); Speed is the SPD rated maximum. Show the running speed.
        speed = speed.max(module.configured_clock_speed.or(module.speed));
        memory_type = memory_type.or(module.smbios_memory_type);
    }
    if total_bytes == 0 {
        return MemoryIdentity::default();
    }
    let kind = match memory_type {
        Some(20) => "DDR",
        Some(21) => "DDR2",
        Some(24) => "DDR3",
        Some(26) => "DDR4",
        Some(34) => "DDR5",
        _ => "RAM",
    };
    let gb = (total_bytes as f64 / 1_073_741_824.0).round() as u64;
    let name = match speed {
        Some(speed) => format!("{gb}GB {kind} {speed}"),
        None => format!("{gb}GB {kind}"),
    };
    MemoryIdentity {
        name: Some(name),
        speed_mhz: speed,
    }
}

#[cfg(not(windows))]
fn read_identity() -> MemoryIdentity {
    MemoryIdentity::default()
}

impl MemoryProvider {
    /// Creates a new provider. Identity is read once here; construction runs on
    /// the sensor worker, never the render thread.
    #[must_use]
    pub fn new() -> Self {
        Self {
            identity: read_identity(),
            ..Self::default()
        }
    }

    #[cfg(windows)]
    fn read(&self) -> Option<(u64, u64, f32)> {
        let mut status = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        // SAFETY: `status.dwLength` is set to the struct size as the API requires.
        let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
        if ok.is_ok() {
            let total = status.ullTotalPhys;
            let used = total.saturating_sub(status.ullAvailPhys);
            Some((
                used,
                total,
                f32::from(status.dwMemoryLoad as u16).clamp(0.0, 100.0),
            ))
        } else {
            None
        }
    }

    #[cfg(not(windows))]
    fn read(&self) -> Option<(u64, u64, f32)> {
        let text = std::fs::read_to_string("/proc/meminfo").ok()?;
        let value = |key: &str| {
            text.lines()
                .find(|line| line.starts_with(key))
                .and_then(|line| line.split_whitespace().nth(1))
                .and_then(|value| value.parse::<u64>().ok())
                .map(|kb| kb * 1024)
        };
        let total = value("MemTotal:")?;
        let available = value("MemAvailable:")?;
        let used = total.saturating_sub(available);
        Some((used, total, (used as f64 / total as f64 * 100.0) as f32))
    }
}

impl HardwareProvider for MemoryProvider {
    fn name(&self) -> &str {
        "memory-globalstatus"
    }

    fn poll(&mut self, snapshot: &mut HardwareSnapshot) {
        if let Some(name) = self.identity.name.clone() {
            snapshot.memory.name = name;
        }
        snapshot.memory.speed_mhz = self.identity.speed_mhz;
        if let Some((used, total, p)) = self.read() {
            self.last_percent = p;
            snapshot.memory.used_bytes = Some(used);
            snapshot.memory.total_bytes = Some(total);
            snapshot.memory.health.mark_available(self.name());
        }
        snapshot.memory.utilization_percent = self.last_percent;
    }
}
