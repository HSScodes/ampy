//! CPU utilization provider using Win32 `GetSystemTimes`.
//!
//! Mirrors the Python `psutil.cpu_percent()` call. `GetSystemTimes` returns idle,
//! kernel, and user tick counts (kernel time *includes* idle time); total busy
//! fraction over an interval is `1 - dIdle / (dKernel + dUser)`.

use crate::provider::HardwareProvider;
use crate::HardwareSnapshot;

#[cfg(windows)]
use windows::Win32::Foundation::FILETIME;
#[cfg(windows)]
use windows::Win32::System::Threading::GetSystemTimes;

/// Polls total CPU utilization as a percentage.
#[derive(Debug, Default)]
pub struct CpuProvider {
    last: Option<Sample>,
    last_percent: f32,
    identity: CpuIdentity,
    #[cfg(windows)]
    perf_clock: Option<PerfClock>,
}

/// Static identity read once at provider construction.
#[derive(Debug, Default, Clone)]
struct CpuIdentity {
    name: Option<String>,
    physical_cores: Option<u32>,
    logical_threads: Option<u32>,
    base_clock_mhz: Option<u32>,
}

#[cfg(windows)]
fn read_identity() -> CpuIdentity {
    use serde::Deserialize;

    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Processor {
        name: Option<String>,
        number_of_cores: Option<u32>,
        number_of_logical_processors: Option<u32>,
        max_clock_speed: Option<u32>,
    }

    let rows = crate::win_cim::query(
        "Win32_Processor",
        &[
            "Name",
            "NumberOfCores",
            "NumberOfLogicalProcessors",
            "MaxClockSpeed",
        ],
    );
    let mut identity = CpuIdentity::default();
    for row in rows {
        let Ok(processor) = serde_json::from_value::<Processor>(row) else {
            continue;
        };
        if identity.name.is_none() {
            identity.name = processor.name.map(|name| clean_name(&name));
        }
        // Multi-socket systems report one row per package; counts add up.
        if let Some(cores) = processor.number_of_cores {
            identity.physical_cores = Some(identity.physical_cores.unwrap_or(0) + cores);
        }
        if let Some(threads) = processor.number_of_logical_processors {
            identity.logical_threads = Some(identity.logical_threads.unwrap_or(0) + threads);
        }
        if identity.base_clock_mhz.is_none() {
            identity.base_clock_mhz = processor.max_clock_speed;
        }
    }
    identity
}

#[cfg(not(windows))]
fn read_identity() -> CpuIdentity {
    CpuIdentity::default()
}

fn clean_name(name: &str) -> String {
    name.replace("(R)", "")
        .replace("(TM)", "")
        .replace("(r)", "")
        .replace("(tm)", "")
        .split_whitespace()
        // Drop marketing filler like "8-Core Processor" that overflows cards.
        .filter(|token| {
            let upper = token.to_uppercase();
            upper != "PROCESSOR" && !upper.ends_with("-CORE")
        })
        .collect::<Vec<_>>()
        .join(" ")
        .to_uppercase()
}

#[cfg(test)]
mod name_tests {
    use super::clean_name;

    #[test]
    fn strips_core_count_marketing_suffix() {
        assert_eq!(
            clean_name("AMD Ryzen 7 7800X3D 8-Core Processor"),
            "AMD RYZEN 7 7800X3D"
        );
        assert_eq!(
            clean_name("13th Gen Intel(R) Core(TM) i7-13700K"),
            "13TH GEN INTEL CORE I7-13700K"
        );
    }
}

/// Active clock via PDH `% Processor Performance` (the Task Manager method):
/// effective speed = base clock x performance percentage. `CallNtPowerInformation`
/// was tried first but reports a constant rated frequency on modern Windows.
#[cfg(windows)]
#[derive(Debug)]
struct PerfClock {
    query: isize,
    counter: isize,
    primed: bool,
}

#[cfg(windows)]
impl PerfClock {
    fn new() -> Option<Self> {
        use windows::core::{w, PCWSTR};
        use windows::Win32::System::Performance::{
            PdhAddEnglishCounterW, PdhCloseQuery, PdhOpenQueryW,
        };

        let mut query = 0isize;
        // SAFETY: null data source opens a real-time query; out-param is valid.
        if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) } != 0 {
            return None;
        }
        let mut counter = 0isize;
        let path = w!("\\Processor Information(_Total)\\% Processor Performance");
        // SAFETY: query is the handle opened above; out-param is valid.
        if unsafe { PdhAddEnglishCounterW(query, path, 0, &mut counter) } != 0 {
            // SAFETY: query was successfully opened and is closed exactly once.
            unsafe { PdhCloseQuery(query) };
            return None;
        }
        Some(Self {
            query,
            counter,
            primed: false,
        })
    }

    /// Performance percentage relative to base clock (can exceed 100 under
    /// boost). Rate counters need two collections; the first poll primes.
    fn percent(&mut self) -> Option<f64> {
        use windows::Win32::System::Performance::{
            PdhCollectQueryData, PdhGetFormattedCounterValue, PDH_FMT_COUNTERVALUE, PDH_FMT_DOUBLE,
        };

        // SAFETY: query handle stays valid for the provider lifetime.
        if unsafe { PdhCollectQueryData(self.query) } != 0 {
            return None;
        }
        if !self.primed {
            self.primed = true;
            return None;
        }
        let mut value = PDH_FMT_COUNTERVALUE::default();
        // SAFETY: counter handle is valid; out-param is a writable struct.
        let status =
            unsafe { PdhGetFormattedCounterValue(self.counter, PDH_FMT_DOUBLE, None, &mut value) };
        if status != 0 {
            return None;
        }
        // SAFETY: PDH_FMT_DOUBLE selects the doubleValue union member.
        let percent = unsafe { value.Anonymous.doubleValue };
        (percent > 0.0).then_some(percent)
    }
}

#[cfg(windows)]
impl Drop for PerfClock {
    fn drop(&mut self) {
        use windows::Win32::System::Performance::PdhCloseQuery;
        // SAFETY: query was opened in `new` and is closed exactly once here.
        unsafe { PdhCloseQuery(self.query) };
    }
}

#[cfg(not(windows))]
fn live_clock_mhz() -> Option<u32> {
    // Linux: take the fastest core's current frequency from /proc/cpuinfo.
    let text = std::fs::read_to_string("/proc/cpuinfo").ok()?;
    text.lines()
        .filter(|line| line.starts_with("cpu MHz"))
        .filter_map(|line| line.split_once(':'))
        .filter_map(|(_, value)| value.trim().parse::<f32>().ok())
        .fold(None, |max: Option<f32>, value| {
            Some(max.map_or(value, |max| max.max(value)))
        })
        .map(|mhz| mhz as u32)
}

#[derive(Debug, Clone, Copy)]
struct Sample {
    idle: u64,
    kernel: u64,
    user: u64,
}

#[cfg(windows)]
#[inline]
fn filetime_to_u64(ft: FILETIME) -> u64 {
    (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime)
}

impl CpuProvider {
    /// Creates a new provider. Reads static identity once (construction runs on
    /// the sensor worker, never the render thread). The first poll establishes
    /// a utilization baseline and reports 0%.
    #[must_use]
    pub fn new() -> Self {
        Self {
            identity: read_identity(),
            #[cfg(windows)]
            perf_clock: PerfClock::new(),
            ..Self::default()
        }
    }

    fn cpu_name() -> String {
        #[cfg(windows)]
        {
            std::env::var("PROCESSOR_IDENTIFIER")
                .map(|name| clean_name(&name))
                .unwrap_or_else(|_| "CPU".to_owned())
        }
        #[cfg(not(windows))]
        {
            std::fs::read_to_string("/proc/cpuinfo")
                .ok()
                .and_then(|text| {
                    text.lines()
                        .find(|line| line.starts_with("model name"))
                        .and_then(|line| line.split_once(':'))
                        .map(|(_, value)| clean_name(value))
                })
                .unwrap_or_else(|| "CPU".to_owned())
        }
    }

    #[cfg(windows)]
    fn sample() -> Option<Sample> {
        let mut idle = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        // SAFETY: all three out-params are valid, writable FILETIME structs.
        let ok = unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) };
        if ok.is_ok() {
            Some(Sample {
                idle: filetime_to_u64(idle),
                kernel: filetime_to_u64(kernel),
                user: filetime_to_u64(user),
            })
        } else {
            None
        }
    }

    #[cfg(not(windows))]
    fn sample() -> Option<Sample> {
        let text = std::fs::read_to_string("/proc/stat").ok()?;
        let fields = text.lines().next()?.split_whitespace().collect::<Vec<_>>();
        if fields.first().copied() != Some("cpu") {
            return None;
        }
        let value = |index: usize| fields.get(index)?.parse::<u64>().ok();
        let user = value(1)? + value(2)?;
        let system = value(3)? + value(6).unwrap_or(0) + value(7).unwrap_or(0);
        let idle = value(4)? + value(5).unwrap_or(0);
        let steal = value(8).unwrap_or(0);
        Some(Sample {
            idle,
            kernel: system + idle + steal,
            user,
        })
    }

    fn compute(&mut self) -> Option<f32> {
        let now = Self::sample()?;
        let percent = match self.last {
            Some(prev) => {
                let d_idle = now.idle.saturating_sub(prev.idle);
                let d_kernel = now.kernel.saturating_sub(prev.kernel);
                let d_user = now.user.saturating_sub(prev.user);
                // kernel already includes idle; total = kernel + user.
                let total = d_kernel + d_user;
                if total == 0 {
                    self.last_percent
                } else {
                    let busy = total.saturating_sub(d_idle);
                    (busy as f64 / total as f64 * 100.0) as f32
                }
            }
            None => 0.0,
        };
        self.last = Some(now);
        self.last_percent = percent.clamp(0.0, 100.0);
        Some(self.last_percent)
    }
}

impl HardwareProvider for CpuProvider {
    fn name(&self) -> &str {
        "cpu-systemtimes"
    }

    fn poll(&mut self, snapshot: &mut HardwareSnapshot) {
        snapshot.cpu.name = self.identity.name.clone().unwrap_or_else(Self::cpu_name);
        snapshot.cpu.physical_cores = self.identity.physical_cores;
        if let Some(threads) = self.identity.logical_threads {
            snapshot.cpu.logical_threads = Some(threads);
        }
        #[cfg(windows)]
        let live = {
            let base = self.identity.base_clock_mhz;
            self.perf_clock
                .as_mut()
                .and_then(PerfClock::percent)
                .and_then(|percent| base.map(|base| (f64::from(base) * percent / 100.0) as u32))
        };
        #[cfg(not(windows))]
        let live = live_clock_mhz();
        snapshot.cpu.clock_mhz = live.or(self.identity.base_clock_mhz);
        if let Some(percent) = self.compute() {
            snapshot.cpu.utilization_percent = percent;
            snapshot.cpu.health.mark_available(self.name());
        }
    }
}
