//! CPU temperature fallback via OpenHardwareMonitor / LibreHardwareMonitor WMI.
//!
//! This mirrors the Python prototype's `get_cpu_temp()` fallback chain: when no
//! kernel temperature driver is present, read the CPU package temperature that
//! OpenHardwareMonitor (OHM) publishes to the WMI namespace `root\OpenHardwareMonitor`
//! (and the LibreHardwareMonitor equivalent), with a final fallback to the ACPI
//! `MSAcpi_ThermalZoneTemperature` sensor in `root\WMI`.
//!
//! It is a **temporary, explicitly opt-in development source** used until the clean
//! signed KMDF driver ([`super::cpu_temp::DriverTempProvider`]) is installed.
//!
//! ## Threading
//! WMI uses COM, whose objects are not `Send` and whose apartment must not clash
//! with winit/wgpu on the main thread. So all WMI work happens on a dedicated
//! background thread that owns its own COM apartment and publishes the latest
//! reading through an atomic. The provider itself just reads that atomic, keeping
//! `poll()` allocation-free and never blocking the render loop.

use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
#[cfg(all(windows, feature = "ohm"))]
use std::time::Duration;

use crate::provider::{fill_if_empty, HardwareProvider};
use crate::HardwareSnapshot;

/// Sentinel stored in the shared atomic meaning "no reading yet".
const NONE_SENTINEL: i32 = i32::MIN;

/// Reads CPU temperature from OHM/LHM via WMI on a background thread.
pub struct OhmTempProvider {
    /// Latest temperature in tenths of a degree Celsius, or [`NONE_SENTINEL`].
    temp_decic: Arc<AtomicI32>,
    running: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for OhmTempProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OhmTempProvider")
            .field("temp_c", &self.current())
            .finish()
    }
}

impl Default for OhmTempProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl OhmTempProvider {
    /// Spawns the background WMI poller.
    #[must_use]
    pub fn new() -> Self {
        let temp_decic = Arc::new(AtomicI32::new(NONE_SENTINEL));
        let running = Arc::new(AtomicBool::new(true));

        let worker = {
            let temp_decic = Arc::clone(&temp_decic);
            let running = Arc::clone(&running);
            std::thread::Builder::new()
                .name("ohm-wmi-temp".to_owned())
                .spawn(move || worker::run(&temp_decic, &running))
                .ok()
        };

        Self {
            temp_decic,
            running,
            worker,
        }
    }

    /// The latest temperature reading, if any.
    #[must_use]
    pub fn current(&self) -> Option<f32> {
        match self.temp_decic.load(Ordering::Relaxed) {
            NONE_SENTINEL => None,
            v => Some(v as f32 / 10.0),
        }
    }
}

impl Drop for OhmTempProvider {
    fn drop(&mut self) {
        self.running.store(false, Ordering::Relaxed);
        if let Some(handle) = self.worker.take() {
            // The worker checks `running` between short sleeps, so this returns
            // promptly; joining avoids leaking the thread in tests.
            let _ = handle.join();
        }
    }
}

impl HardwareProvider for OhmTempProvider {
    fn name(&self) -> &str {
        "cpu-temp-ohm-wmi"
    }

    fn poll(&mut self, snapshot: &mut HardwareSnapshot) {
        // Only fills when the driver provider (registered earlier) left it empty.
        let before = snapshot.cpu.temperature_c;
        fill_if_empty(&mut snapshot.cpu.temperature_c, self.current());
        if before.is_none() && snapshot.cpu.temperature_c.is_some() {
            snapshot.cpu.temperature_health.mark_available(self.name());
        }
    }
}

#[cfg(all(windows, feature = "ohm"))]
mod worker {
    use super::{AtomicBool, AtomicI32, Duration, Ordering, NONE_SENTINEL};
    use serde::Deserialize;
    use wmi::{COMLibrary, WMIConnection};

    /// Poll cadence; CPU temperature does not need sub-second resolution.
    const POLL_INTERVAL: Duration = Duration::from_secs(2);
    /// Sleep granularity so `Drop` can stop the thread quickly.
    const TICK: Duration = Duration::from_millis(100);

    /// A `Sensor` row from the OHM/LHM WMI namespace.
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct OhmSensor {
        name: String,
        value: f32,
        sensor_type: String,
    }

    /// An ACPI thermal-zone reading from `root\WMI`.
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct ThermalZone {
        current_temperature: u32,
    }

    pub fn run(out: &AtomicI32, running: &AtomicBool) {
        // Initialize a COM apartment owned solely by this thread.
        let com = match COMLibrary::new() {
            Ok(c) => c,
            Err(e) => {
                log::debug!("OHM temp: COM init failed: {e}");
                return;
            }
        };

        let elevated = super::launch::is_elevated();
        let mut launched_ohm = false;
        let mut logged_hint = false;
        let mut logged_ok = false;
        while running.load(Ordering::Relaxed) {
            // Prefer OHM's HTTP JSON server (works regardless of integrity and is
            // reliable where the WMI provider is broken); then WMI; then ACPI.
            let reading = read_http_json()
                .or_else(|| read_ohm(com, r"root\OpenHardwareMonitor"))
                .or_else(|| read_ohm(com, r"root\LibreHardwareMonitor"))
                .or_else(|| read_thermal_zone(com));

            match reading {
                Some(t) => {
                    out.store((t * 10.0).round() as i32, Ordering::Relaxed);
                    if !logged_ok {
                        logged_ok = true;
                        log::info!("CPU temperature source online: {t:.0} °C");
                    }
                }
                None => {
                    out.store(NONE_SENTINEL, Ordering::Relaxed);
                    if elevated {
                        // We can talk to OHM at matching integrity; start it once if
                        // its namespace isn't up yet.
                        if !launched_ohm {
                            launched_ohm = true;
                            if let Err(e) = super::launch::try_start_ohm() {
                                log::debug!("OHM temp: could not auto-start OHM: {e}");
                            }
                        }
                    } else if !logged_hint {
                        // OHM runs elevated and its WMI provider rejects queries from
                        // a lower-integrity process, so CPU temp needs elevation.
                        logged_hint = true;
                        log::warn!(
                            "CPU temperature unavailable: run ampy as Administrator \
                             (and OpenHardwareMonitor) — reading CPU temps is privileged. \
                             The clean signed driver will remove this requirement."
                        );
                    }
                }
            }

            // Sleep in small ticks so Drop can stop us within ~TICK.
            let mut waited = Duration::ZERO;
            while waited < POLL_INTERVAL && running.load(Ordering::Relaxed) {
                std::thread::sleep(TICK);
                waited += TICK;
            }
        }
    }

    /// Reads the best CPU package/core temperature from an OHM-style namespace.
    fn read_ohm(com: COMLibrary, namespace: &str) -> Option<f32> {
        let conn = WMIConnection::with_namespace_path(namespace, com).ok()?;
        let sensors: Vec<OhmSensor> = conn
            .raw_query(
                "SELECT Name, Value, SensorType FROM Sensor WHERE SensorType = 'Temperature'",
            )
            .ok()?;

        let mut best: Option<(u8, f32)> = None; // (priority, value)
        for s in sensors {
            if !s.sensor_type.eq_ignore_ascii_case("Temperature") {
                continue;
            }
            if !(20.0..=120.0).contains(&s.value) {
                continue;
            }
            let lname = s.name.to_ascii_lowercase();
            // Prefer the package reading, then a core reading, then any CPU sensor.
            let priority = if lname.contains("cpu") && lname.contains("package") {
                3
            } else if lname.contains("cpu") && lname.contains("core") {
                2
            } else if lname.contains("cpu") {
                1
            } else {
                continue;
            };
            if best.map_or(true, |(p, _)| priority > p) {
                best = Some((priority, s.value));
            }
        }
        best.map(|(_, v)| v)
    }

    /// ACPI thermal zone fallback (tenths of a Kelvin → Celsius).
    fn read_thermal_zone(com: COMLibrary) -> Option<f32> {
        let conn = WMIConnection::with_namespace_path(r"root\WMI", com).ok()?;
        let zones: Vec<ThermalZone> = conn
            .raw_query("SELECT CurrentTemperature FROM MSAcpi_ThermalZoneTemperature")
            .ok()?;
        for z in zones {
            let celsius = z.current_temperature as f32 / 10.0 - 273.15;
            if (20.0..=120.0).contains(&celsius) {
                return Some(celsius);
            }
        }
        None
    }

    /// OHM/LHM HTTP JSON endpoint (`/data.json`, default port 8085). This is the
    /// most reliable interface: it works across process integrity levels and on
    /// builds whose WMI provider is broken. Returns the best CPU temperature.
    fn read_http_json() -> Option<f32> {
        let body = ureq::get("http://localhost:8085/data.json")
            .timeout(std::time::Duration::from_millis(800))
            .call()
            .map_err(|e| log::debug!("OHM temp: http error: {e}"))
            .ok()?
            .into_string()
            .ok()?;
        let root: serde_json::Value = serde_json::from_str(&body).ok()?;
        best_cpu_temp_from_ohm_json(&root)
    }

    /// Walks the OHM `data.json` tree and returns the best CPU temperature in °C.
    ///
    /// The tree nests hardware → sensor-group ("Temperatures") → sensor nodes whose
    /// `Text` is the sensor name (e.g. "CPU Package", "CPU Core #1", "Core (Tctl)")
    /// and whose `Value` is a string like "45.6 °C". We only consider nodes under a
    /// CPU hardware branch, preferring a package/Tctl reading.
    pub(super) fn best_cpu_temp_from_ohm_json(root: &serde_json::Value) -> Option<f32> {
        fn parse_celsius(value: &serde_json::Value) -> Option<f32> {
            let s = value.as_str()?;
            // "45.6 °C" / "45,6 °C" → 45.6
            let num: String = s
                .chars()
                .map(|c| if c == ',' { '.' } else { c })
                .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-')
                .collect();
            num.parse::<f32>()
                .ok()
                .filter(|t| (20.0..=120.0).contains(t))
        }

        // Depth-first search tracking whether we are inside a CPU hardware branch.
        fn walk(node: &serde_json::Value, in_cpu: bool, best: &mut Option<(u8, f32)>) {
            let text = node
                .get("Text")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            let lt = text.to_ascii_lowercase();
            // A hardware node names the component; detect CPU branches by name.
            let here_cpu = in_cpu
                || lt.contains("cpu")
                || lt.contains("ryzen")
                || lt.contains("core i")
                || lt.contains("intel")
                || lt.contains("amd");

            if in_cpu {
                if let Some(t) = node.get("Value").and_then(parse_celsius) {
                    let priority = if lt.contains("package") || lt.contains("tctl") {
                        3
                    } else if lt.contains("core") {
                        2
                    } else {
                        1
                    };
                    if best.map_or(true, |(p, _)| priority > p) {
                        *best = Some((priority, t));
                    }
                }
            }

            if let Some(children) = node.get("Children").and_then(serde_json::Value::as_array) {
                for child in children {
                    walk(child, here_cpu, best);
                }
            }
        }

        let mut best = None;
        walk(root, false, &mut best);
        best.map(|(_, t)| t)
    }
}

/// Non-Windows / feature-disabled stub: the worker does nothing.
#[cfg(not(all(windows, feature = "ohm")))]
mod worker {
    use super::{AtomicBool, AtomicI32};

    pub fn run(_out: &AtomicI32, _running: &AtomicBool) {}
}

/// Best-effort auto-start of the bundled OpenHardwareMonitor, mirroring the Python
/// prototype. OHM must be running (and elevated, to read CPU MSRs) for its WMI
/// sensors to appear.
#[cfg(all(windows, feature = "ohm"))]
mod launch {
    use std::os::windows::process::CommandExt;
    use std::path::PathBuf;
    use std::process::Command;

    /// `CREATE_NO_WINDOW` — launch OHM without a console/visible window.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    /// Returns `true` if the current process token is elevated (running as admin).
    pub fn is_elevated() -> bool {
        use windows::Win32::Foundation::{CloseHandle, HANDLE};
        use windows::Win32::Security::{
            GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
        };
        use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

        // SAFETY: standard token-elevation query; the handle is closed below and the
        // out-param is sized exactly to TOKEN_ELEVATION.
        unsafe {
            let mut token = HANDLE::default();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
                return false;
            }
            let mut elevation = TOKEN_ELEVATION::default();
            let mut ret_len = 0u32;
            let ok = GetTokenInformation(
                token,
                TokenElevation,
                Some(std::ptr::addr_of_mut!(elevation).cast()),
                u32::try_from(std::mem::size_of::<TOKEN_ELEVATION>()).unwrap_or(0),
                &mut ret_len,
            )
            .is_ok();
            let _ = CloseHandle(token);
            ok && elevation.TokenIsElevated != 0
        }
    }

    /// Locates `OpenHardwareMonitor/OpenHardwareMonitor.exe` next to the current
    /// working directory or executable (covers `run.ps1` from the repo root and a
    /// packaged layout).
    fn find_ohm_exe() -> Option<PathBuf> {
        let mut roots: Vec<PathBuf> = Vec::new();
        if let Ok(cwd) = std::env::current_dir() {
            roots.push(cwd);
        }
        if let Ok(exe) = std::env::current_exe() {
            // exe dir, and two levels up (target/debug -> repo root).
            if let Some(dir) = exe.parent() {
                roots.push(dir.to_path_buf());
                if let Some(up2) = dir.parent().and_then(|p| p.parent()) {
                    roots.push(up2.to_path_buf());
                }
            }
        }
        for root in roots {
            let candidate = root
                .join("OpenHardwareMonitor")
                .join("OpenHardwareMonitor.exe");
            if candidate.exists() {
                return Some(candidate);
            }
        }
        None
    }

    /// Starts OHM minimized/hidden if it can be found. Returns an error string when
    /// the executable is not present so the caller can log it.
    pub fn try_start_ohm() -> Result<(), String> {
        let exe = find_ohm_exe().ok_or_else(|| "OpenHardwareMonitor.exe not found".to_owned())?;
        let dir = exe
            .parent()
            .ok_or_else(|| "invalid OHM path".to_owned())?
            .to_path_buf();
        log::info!("auto-starting OpenHardwareMonitor for CPU temperature: {exe:?}");
        Command::new(&exe)
            .current_dir(&dir)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

#[cfg(all(test, windows, feature = "ohm"))]
mod tests {
    use super::worker::best_cpu_temp_from_ohm_json;

    #[test]
    fn parses_cpu_package_from_ohm_json() {
        // Minimal OHM data.json shape: PC -> CPU hardware -> Temperatures -> sensors.
        let json = serde_json::json!({
            "Text": "Sensor",
            "Children": [{
                "Text": "MyPC",
                "Children": [{
                    "Text": "AMD Ryzen 7 5800X",
                    "Children": [{
                        "Text": "Temperatures",
                        "Children": [
                            { "Text": "Core (Tctl)", "Value": "52.4 °C" },
                            { "Text": "CPU Package", "Value": "58.9 °C" },
                            { "Text": "CPU Core #1", "Value": "49.0 °C" }
                        ]
                    }]
                }]
            }]
        });
        let t = best_cpu_temp_from_ohm_json(&json).expect("cpu temp");
        // "Package"/"Tctl" win priority; both are priority 3 → first seen (Tctl) kept.
        assert!((52.0..=59.0).contains(&t), "got {t}");
    }

    #[test]
    fn ignores_non_cpu_and_out_of_range() {
        let json = serde_json::json!({
            "Text": "Sensor",
            "Children": [{
                "Text": "MyPC",
                "Children": [
                    { "Text": "NVIDIA GPU", "Children": [{
                        "Text": "Temperatures",
                        "Children": [{ "Text": "GPU Core", "Value": "40.0 °C" }]
                    }]},
                    { "Text": "Intel Core i7", "Children": [{
                        "Text": "Temperatures",
                        "Children": [{ "Text": "CPU Package", "Value": "5.0 °C" }]
                    }]}
                ]
            }]
        });
        // GPU temp must be ignored; the CPU value is out of range → None.
        assert_eq!(best_cpu_temp_from_ohm_json(&json), None);
    }
}
