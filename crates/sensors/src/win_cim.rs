//! One-shot Windows CIM identity queries via PowerShell.
//!
//! Static hardware identity (CPU model, RAM modules, video controllers) only
//! needs to be read once per provider lifetime. A short-lived PowerShell child
//! avoids holding a COM apartment on the polling thread; providers must call
//! this from construction (the sensor worker), never per poll.

#![cfg(windows)]

use std::os::windows::process::CommandExt;
use std::process::Command;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Runs `Get-CimInstance <class> | Select-Object <fields> | ConvertTo-Json` and
/// returns the parsed rows. Returns an empty vector on any failure.
pub fn query(class: &str, fields: &[&str]) -> Vec<serde_json::Value> {
    let command = format!(
        "Get-CimInstance {class} | Select-Object {} | ConvertTo-Json -Compress",
        fields.join(",")
    );
    let Ok(output) = Command::new("powershell.exe")
        .args(["-NoProfile", "-Command", &command])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    match serde_json::from_slice::<serde_json::Value>(&output.stdout) {
        Ok(serde_json::Value::Array(values)) => values,
        Ok(serde_json::Value::Null) | Err(_) => Vec::new(),
        Ok(value) => vec![value],
    }
}
