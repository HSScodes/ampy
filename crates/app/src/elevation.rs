//! Administrator elevation and kernel-driver service coupling.
//!
//! The CPU temperature driver exposes an Administrators-only device, so reading
//! it requires the dashboard to run elevated. The product never forces this: the
//! user opts in (`Settings::cpu_temperature_driver`), the app relaunches itself
//! through the standard UAC consent prompt, and the elevated instance starts the
//! already-installed `CrtRmDrv` service. Installation of the driver itself stays
//! a separate, explicitly gated step — the app only ever *starts* it.

/// Service name created during driver bring-up (`driver/windows/bringup.ps1`).
pub const DRIVER_SERVICE: &str = "CrtRmDrv";

/// Whether the current process holds an elevated (administrator) token.
#[cfg(windows)]
#[must_use]
pub fn is_elevated() -> bool {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{
        GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    // SAFETY: GetCurrentProcess is a pseudo-handle; the token handle is closed
    // before returning and the elevation struct matches the requested class.
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut returned = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some(std::ptr::addr_of_mut!(elevation).cast()),
            u32::try_from(std::mem::size_of::<TOKEN_ELEVATION>()).unwrap_or(0),
            &mut returned,
        )
        .is_ok();
        let _ = CloseHandle(token);
        ok && elevation.TokenIsElevated != 0
    }
}

/// Best-effort start of the installed `CrtRmDrv` kernel service. Silent no-op
/// when the service is absent (driver never installed) or already running.
/// Requires elevation; call only after [`is_elevated`] returns true.
#[cfg(windows)]
pub fn ensure_driver_service_running() {
    use windows::core::HSTRING;
    use windows::Win32::System::Services::{
        CloseServiceHandle, OpenSCManagerW, OpenServiceW, QueryServiceStatus, StartServiceW,
        SC_MANAGER_CONNECT, SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_START, SERVICE_STATUS,
    };

    let name = HSTRING::from(DRIVER_SERVICE);
    // SAFETY: handles are closed on every path; the status struct is the size
    // QueryServiceStatus expects.
    unsafe {
        let Ok(manager) = OpenSCManagerW(None, None, SC_MANAGER_CONNECT) else {
            return;
        };
        if let Ok(service) = OpenServiceW(manager, &name, SERVICE_QUERY_STATUS | SERVICE_START) {
            let mut status = SERVICE_STATUS::default();
            let running = QueryServiceStatus(service, &mut status).is_ok()
                && status.dwCurrentState == SERVICE_RUNNING;
            if !running {
                match StartServiceW(service, None) {
                    Ok(()) => log::info!("started {DRIVER_SERVICE} kernel service"),
                    Err(error) => log::warn!("could not start {DRIVER_SERVICE}: {error}"),
                }
            }
            let _ = CloseServiceHandle(service);
        } else {
            log::debug!("{DRIVER_SERVICE} service is not installed");
        }
        let _ = CloseServiceHandle(manager);
    }
}

#[cfg(not(windows))]
#[must_use]
pub fn is_elevated() -> bool {
    false
}

#[cfg(not(windows))]
pub fn ensure_driver_service_running() {}
