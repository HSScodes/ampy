//! Safe user-mode client for the clean KMDF temperature driver.
//!
//! Opens `\\.\CrtRmDrv` and issues the whitelisted, read-only IOCTLs defined in
//! [`protocol`]. If the device cannot be opened (driver not installed, or the
//! process is not elevated), [`DriverClient::connect`] returns
//! [`DriverError::Unavailable`] so callers can transparently fall back to "no
//! temperature" — exactly the Python behavior where `get_cpu_temp()` returns `None`.
//!
//! The public API never exposes a write or arbitrary-read primitive. Only the three
//! whitelisted Intel thermal MSRs and AMD's fixed Tctl register can be requested.

pub mod protocol;

use protocol::QueryResponse;
#[cfg(windows)]
use protocol::{
    is_whitelisted, ReadAmdTctlResponse, ReadMsrRequest, ReadMsrResponse, DEVICE_PATH,
    IOCTL_CRTRM_QUERY, IOCTL_CRTRM_READ_AMD_TCTL, IOCTL_CRTRM_READ_MSR,
};

/// Errors talking to the driver.
#[derive(Debug, thiserror::Error)]
pub enum DriverError {
    /// The driver device could not be opened (not installed / not elevated).
    #[error("driver device unavailable: {0}")]
    Unavailable(String),
    /// An IOCTL call failed.
    #[error("driver io error: {0}")]
    Io(String),
    /// The requested MSR is not in the whitelist (rejected before the kernel call).
    #[error("MSR {0:#x} is not whitelisted")]
    NotWhitelisted(u32),
}

#[cfg(windows)]
mod imp {
    use super::{
        is_whitelisted, DriverError, QueryResponse, ReadAmdTctlResponse, ReadMsrRequest,
        ReadMsrResponse, DEVICE_PATH, IOCTL_CRTRM_QUERY, IOCTL_CRTRM_READ_AMD_TCTL,
        IOCTL_CRTRM_READ_MSR,
    };
    use std::ffi::c_void;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, HANDLE};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::System::IO::DeviceIoControl;

    /// An open handle to the temperature driver.
    #[derive(Debug)]
    pub struct DriverClient {
        handle: HANDLE,
    }

    // SAFETY: the HANDLE is owned exclusively by this struct and only used behind
    // `&mut self` / `&self`; no aliasing across threads without external sync.
    unsafe impl Send for DriverClient {}

    impl DriverClient {
        /// Opens the driver device, or returns [`DriverError::Unavailable`].
        pub fn connect() -> Result<Self, DriverError> {
            let wide: Vec<u16> = DEVICE_PATH
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            // SAFETY: `wide` is a valid, NUL-terminated UTF-16 string for the call.
            let handle = unsafe {
                CreateFileW(
                    PCWSTR(wide.as_ptr()),
                    GENERIC_READ.0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    None,
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    None,
                )
            }
            .map_err(|e| DriverError::Unavailable(e.message()))?;
            Ok(Self { handle })
        }

        fn ioctl(
            &self,
            code: u32,
            input: Option<&[u8]>,
            output: &mut [u8],
        ) -> Result<u32, DriverError> {
            let mut returned: u32 = 0;
            let (in_ptr, in_len) = match input {
                Some(b) => (b.as_ptr() as *const c_void, b.len() as u32),
                None => (std::ptr::null(), 0),
            };
            // SAFETY: pointers/lengths describe valid buffers for the duration of
            // the synchronous call; `returned` receives the byte count.
            unsafe {
                DeviceIoControl(
                    self.handle,
                    code,
                    Some(in_ptr),
                    in_len,
                    Some(output.as_mut_ptr() as *mut c_void),
                    output.len() as u32,
                    Some(&mut returned),
                    None,
                )
            }
            .map_err(|e| DriverError::Io(e.message()))?;
            Ok(returned)
        }

        /// Reads a whitelisted MSR on `core`. Returns the raw 64-bit value.
        pub fn read_msr(&self, register: u32, core: u32) -> Result<u64, DriverError> {
            if !is_whitelisted(register) {
                return Err(DriverError::NotWhitelisted(register));
            }
            let req = ReadMsrRequest { register, core };
            // SAFETY: reinterpreting a packed POD struct as its byte representation.
            let in_bytes = unsafe {
                std::slice::from_raw_parts(
                    std::ptr::addr_of!(req).cast::<u8>(),
                    std::mem::size_of::<ReadMsrRequest>(),
                )
            };
            let mut out = [0u8; std::mem::size_of::<ReadMsrResponse>()];
            self.ioctl(IOCTL_CRTRM_READ_MSR, Some(in_bytes), &mut out)?;
            // SAFETY: `out` is exactly the size of ReadMsrResponse and was filled.
            let resp = unsafe { std::ptr::read_unaligned(out.as_ptr().cast::<ReadMsrResponse>()) };
            Ok(resp.value)
        }

        /// Reads the raw value of AMD's fixed Tctl SMN register.
        pub fn read_amd_tctl(&self) -> Result<u32, DriverError> {
            let mut out = [0u8; std::mem::size_of::<ReadAmdTctlResponse>()];
            self.ioctl(IOCTL_CRTRM_READ_AMD_TCTL, None, &mut out)?;
            // SAFETY: `out` is exactly ReadAmdTctlResponse-sized and was filled.
            let resp =
                unsafe { std::ptr::read_unaligned(out.as_ptr().cast::<ReadAmdTctlResponse>()) };
            Ok(resp.value)
        }

        /// Queries the driver version/capabilities.
        pub fn query(&self) -> Result<QueryResponse, DriverError> {
            let mut out = [0u8; std::mem::size_of::<QueryResponse>()];
            self.ioctl(IOCTL_CRTRM_QUERY, None, &mut out)?;
            // SAFETY: `out` is exactly QueryResponse-sized and was filled.
            let resp = unsafe { std::ptr::read_unaligned(out.as_ptr().cast::<QueryResponse>()) };
            Ok(resp)
        }
    }

    impl Drop for DriverClient {
        fn drop(&mut self) {
            // SAFETY: handle was produced by CreateFileW and not yet closed.
            unsafe {
                let _ = CloseHandle(self.handle);
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::{DriverError, QueryResponse};

    /// Non-Windows stub so the workspace builds on other platforms.
    #[derive(Debug)]
    pub struct DriverClient;

    impl DriverClient {
        pub fn connect() -> Result<Self, DriverError> {
            Err(DriverError::Unavailable(
                "driver is Windows-only".to_owned(),
            ))
        }
        pub fn read_msr(&self, register: u32, _core: u32) -> Result<u64, DriverError> {
            Err(DriverError::NotWhitelisted(register))
        }
        pub fn read_amd_tctl(&self) -> Result<u32, DriverError> {
            Err(DriverError::Unavailable(
                "driver is Windows-only".to_owned(),
            ))
        }
        pub fn query(&self) -> Result<QueryResponse, DriverError> {
            Err(DriverError::Unavailable(
                "driver is Windows-only".to_owned(),
            ))
        }
    }
}

pub use imp::DriverClient;
