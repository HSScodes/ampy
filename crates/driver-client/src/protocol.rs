//! Shared IOCTL protocol between the user-mode client and the KMDF driver.
//!
//! This module is the single source of truth for the device interface. The C
//! driver mirrors these exact constants in `driver/ampy-drv/protocol.h`; keep the
//! two in sync. The contract is deliberately tiny and **read-only**:
//!
//! - `IOCTL_CRTRM_READ_MSR` — read one whitelisted Intel MSR on a logical core.
//! - `IOCTL_CRTRM_READ_AMD_TCTL` — read AMD's fixed Tctl SMN register.
//! - `IOCTL_CRTRM_QUERY` — return driver version + capability flags.
//!
//! There is **no** write path and **no** arbitrary-address path. The driver
//! enforces the MSR whitelist again on its side; this list is duplicated here only
//! so the client never sends a request that would be rejected.

/// Win32 device type for our driver (`FILE_DEVICE_UNKNOWN`).
const FILE_DEVICE_UNKNOWN: u32 = 0x0000_0022;
/// `METHOD_BUFFERED` transfer type.
const METHOD_BUFFERED: u32 = 0;
/// `FILE_READ_ACCESS` — the driver only ever reads hardware.
const FILE_READ_ACCESS: u32 = 0x0001;

/// Equivalent of the Win32 `CTL_CODE` macro.
const fn ctl_code(device_type: u32, function: u32, method: u32, access: u32) -> u32 {
    (device_type << 16) | (access << 14) | (function << 2) | method
}

/// IOCTL: read one whitelisted MSR. Input [`ReadMsrRequest`], output [`ReadMsrResponse`].
pub const IOCTL_CRTRM_READ_MSR: u32 = ctl_code(
    FILE_DEVICE_UNKNOWN,
    0x801,
    METHOD_BUFFERED,
    FILE_READ_ACCESS,
);

/// IOCTL: read AMD's fixed Tctl SMN register. Output [`ReadAmdTctlResponse`].
pub const IOCTL_CRTRM_READ_AMD_TCTL: u32 = ctl_code(
    FILE_DEVICE_UNKNOWN,
    0x802,
    METHOD_BUFFERED,
    FILE_READ_ACCESS,
);

/// IOCTL: query driver version/capabilities. Output [`QueryResponse`].
pub const IOCTL_CRTRM_QUERY: u32 = ctl_code(
    FILE_DEVICE_UNKNOWN,
    0x800,
    METHOD_BUFFERED,
    FILE_READ_ACCESS,
);

/// User-mode device path (`\\.\CrtRmDrv`).
pub const DEVICE_PATH: &str = r"\\.\CrtRmDrv";

/// Current protocol version. Bumped if the struct layout changes.
pub const PROTOCOL_VERSION: u32 = 2;

/// Driver supports the whitelisted Intel thermal MSRs.
pub const CAP_INTEL_MSR: u32 = 0x0000_0001;
/// Driver supports AMD's fixed Tctl SMN register.
pub const CAP_AMD_TCTL: u32 = 0x0000_0002;

// --- Whitelisted MSRs (must match the driver's table) --------------------

/// `IA32_THERM_STATUS` — per-core digital thermal readout (bits 22:16).
pub const MSR_IA32_THERM_STATUS: u32 = 0x19C;
/// `IA32_TEMPERATURE_TARGET` — TjMax in bits 23:16.
pub const MSR_IA32_TEMPERATURE_TARGET: u32 = 0x1A2;
/// `IA32_PACKAGE_THERM_STATUS` — package digital thermal readout (bits 22:16).
pub const MSR_IA32_PACKAGE_THERM_STATUS: u32 = 0x1B1;

/// The complete set of MSRs the client is permitted to request.
pub const MSR_WHITELIST: [u32; 3] = [
    MSR_IA32_THERM_STATUS,
    MSR_IA32_TEMPERATURE_TARGET,
    MSR_IA32_PACKAGE_THERM_STATUS,
];

/// Returns `true` if `register` is in the whitelist.
#[must_use]
pub fn is_whitelisted(register: u32) -> bool {
    MSR_WHITELIST.contains(&register)
}

// --- Wire structs (C-compatible, fixed layout) ---------------------------

/// Input for [`IOCTL_CRTRM_READ_MSR`].
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ReadMsrRequest {
    /// MSR index to read (must be whitelisted).
    pub register: u32,
    /// Logical processor index to read it on.
    pub core: u32,
}

/// Output for [`IOCTL_CRTRM_READ_MSR`].
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct ReadMsrResponse {
    /// 64-bit MSR value.
    pub value: u64,
}

/// Output for [`IOCTL_CRTRM_READ_AMD_TCTL`].
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct ReadAmdTctlResponse {
    /// Raw AMD `THM_TCON_CUR_TMP` register value.
    pub value: u32,
}

/// Output for [`IOCTL_CRTRM_QUERY`].
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct QueryResponse {
    /// Driver protocol version.
    pub version: u32,
    /// Reserved capability bitflags.
    pub flags: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctl_codes_are_stable() {
        // Guards against accidental protocol drift.
        assert_eq!(IOCTL_CRTRM_READ_MSR, 0x0022_6004);
        assert_eq!(IOCTL_CRTRM_READ_AMD_TCTL, 0x0022_6008);
        assert_eq!(IOCTL_CRTRM_QUERY, 0x0022_6000);
        assert_eq!(PROTOCOL_VERSION, 2);
    }

    #[test]
    fn whitelist_membership() {
        assert!(is_whitelisted(MSR_IA32_THERM_STATUS));
        assert!(!is_whitelisted(0xDEAD));
    }
}
