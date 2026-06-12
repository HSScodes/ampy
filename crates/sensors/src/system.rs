//! Cross-platform system metadata that does not require privileged access.

use crate::provider::HardwareProvider;
use crate::HardwareSnapshot;

#[derive(Debug, Default)]
pub struct SystemProvider;

impl SystemProvider {
    #[must_use]
    pub fn new() -> Self {
        Self
    }

    #[cfg(windows)]
    fn uptime_secs() -> Option<u64> {
        use windows::Win32::System::SystemInformation::GetTickCount64;
        // SAFETY: GetTickCount64 takes no pointers and has no preconditions.
        Some(unsafe { GetTickCount64() } / 1_000)
    }

    #[cfg(not(windows))]
    fn uptime_secs() -> Option<u64> {
        std::fs::read_to_string("/proc/uptime")
            .ok()?
            .split_whitespace()
            .next()?
            .parse::<f64>()
            .ok()
            .map(|seconds| seconds as u64)
    }

    #[cfg(windows)]
    fn process_count() -> Option<u32> {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
            TH32CS_SNAPPROCESS,
        };

        // SAFETY: snapshot flags and process id are valid; the returned handle is
        // closed before returning.
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.ok()?;
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        // SAFETY: `entry` has the required size and remains writable for enumeration.
        if unsafe { Process32FirstW(snapshot, &mut entry) }.is_err() {
            // SAFETY: snapshot is a valid owned handle.
            let _ = unsafe { CloseHandle(snapshot) };
            return None;
        }
        let mut count = 1u32;
        // SAFETY: same initialized snapshot and writable entry as above.
        while unsafe { Process32NextW(snapshot, &mut entry) }.is_ok() {
            count = count.saturating_add(1);
        }
        // SAFETY: snapshot is a valid owned handle and is closed exactly once.
        let _ = unsafe { CloseHandle(snapshot) };
        Some(count)
    }

    #[cfg(not(windows))]
    fn process_count() -> Option<u32> {
        let count = std::fs::read_dir("/proc")
            .ok()?
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .chars()
                    .all(|c| c.is_ascii_digit())
            })
            .count();
        u32::try_from(count).ok()
    }
}

impl HardwareProvider for SystemProvider {
    fn name(&self) -> &str {
        "system"
    }

    fn poll(&mut self, snapshot: &mut HardwareSnapshot) {
        snapshot.system.uptime_secs = Self::uptime_secs();
        snapshot.system.process_count = Self::process_count();
    }
}
