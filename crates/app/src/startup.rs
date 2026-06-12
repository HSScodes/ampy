//! Start-with-system registration owned by this application.

use anyhow::{Context, Result};

#[cfg(windows)]
const APP_NAME: &str = "Ampy";
/// Pre-rename registration value; best-effort removed on every sync.
#[cfg(windows)]
const LEGACY_APP_NAME: &str = "ProductDashboard";

#[cfg(windows)]
pub fn sync(enabled: bool) -> Result<()> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    // The app has no console (GUI subsystem); without this flag every reg.exe
    // spawn flashes a console host window.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    let run = |args: &[&str]| {
        Command::new("reg.exe")
            .args(args)
            .creation_flags(CREATE_NO_WINDOW)
            .status()
    };
    let _ = run(&["delete", key, "/v", LEGACY_APP_NAME, "/f"]);
    let status = if enabled {
        let executable = std::env::current_exe().context("resolve executable for startup")?;
        // The flag scopes START MINIMIZED to autostart launches only; manual
        // launches always show the window.
        let command = format!("\"{}\" --autostart", executable.display());
        run(&[
            "add", key, "/v", APP_NAME, "/t", "REG_SZ", "/d", &command, "/f",
        ])
        .context("register start-with-system")?
    } else {
        run(&["delete", key, "/v", APP_NAME, "/f"]).context("remove start-with-system")?
    };
    if enabled && !status.success() {
        anyhow::bail!("startup registration command failed with {status}");
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn sync(enabled: bool) -> Result<()> {
    use std::fs;

    let directory = dirs::config_dir()
        .context("configuration directory is unavailable")?
        .join("autostart");
    let path = directory.join("product-dashboard.desktop");
    if enabled {
        fs::create_dir_all(&directory).context("create autostart directory")?;
        let executable = std::env::current_exe().context("resolve executable for startup")?;
        fs::write(
            path,
            format!(
                "[Desktop Entry]\nType=Application\nName=Ampy\nExec={}\nX-GNOME-Autostart-enabled=true\n",
                executable.display()
            ),
        )
        .context("write autostart entry")?;
    } else if path.exists() {
        fs::remove_file(path).context("remove autostart entry")?;
    }
    Ok(())
}
