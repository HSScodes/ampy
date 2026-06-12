//! Local wall-clock time as a short "HH:MM" string for the header.

/// Returns the current local time formatted as `HH:MM`.
#[cfg(windows)]
#[must_use]
pub fn hh_mm() -> String {
    use windows::Win32::System::SystemInformation::GetLocalTime;
    // SAFETY: GetLocalTime writes a fully-initialized SYSTEMTIME.
    let st = unsafe { GetLocalTime() };
    format!("{:02}:{:02}", st.wHour, st.wMinute)
}

/// Non-Windows fallback (development only).
#[cfg(not(windows))]
#[must_use]
pub fn hh_mm() -> String {
    "00:00".to_owned()
}
