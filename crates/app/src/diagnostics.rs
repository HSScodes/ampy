//! Privacy-preserving local diagnostic export.

use crate::settings::{path as settings_path, Settings};
use anyhow::{Context, Result};
use ampy_sensors::HardwareSnapshot;
use serde::Serialize;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

pub struct PreparedReport {
    destination: String,
    json: String,
    path: PathBuf,
}

impl PreparedReport {
    #[must_use]
    pub fn destination(&self) -> &str {
        &self.destination
    }

    #[must_use]
    pub fn path(&self) -> &PathBuf {
        &self.path
    }
}

#[derive(Serialize)]
struct DiagnosticReport<'a> {
    format_version: u32,
    generated_timestamp_ms: u64,
    app_version: &'static str,
    settings_path: Option<String>,
    settings: &'a Settings,
    snapshot: &'a HardwareSnapshot,
}

pub fn export(settings: &Settings, snapshot: &HardwareSnapshot) -> Result<PathBuf> {
    write(render(settings, snapshot)?, snapshot)
}

pub fn prepare(
    destination: &str,
    settings: &Settings,
    snapshot: &HardwareSnapshot,
) -> Result<PreparedReport> {
    validate_destination(destination)?;
    let json = render(settings, snapshot)?;
    let path = write(json.clone(), snapshot)?;
    Ok(PreparedReport {
        destination: destination.to_owned(),
        json,
        path,
    })
}

pub fn submit(report: PreparedReport) -> Result<()> {
    validate_destination(&report.destination)?;
    ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(30))
        .build()
        .post(&report.destination)
        .set("Content-Type", "application/json")
        .send_string(&report.json)
        .with_context(|| format!("submit diagnostic report to {}", report.destination))?;
    Ok(())
}

fn write(json: String, snapshot: &HardwareSnapshot) -> Result<PathBuf> {
    let directory = dirs::data_local_dir()
        .context("local application-data directory is unavailable")?
        .join("ProductDashboard")
        .join("diagnostics");
    fs::create_dir_all(&directory).context("create diagnostics directory")?;
    let path = directory.join(format!("diagnostics-{}.json", snapshot.system.timestamp_ms));
    fs::write(&path, json).with_context(|| format!("write {}", path.display()))?;
    Ok(path)
}

fn validate_destination(destination: &str) -> Result<()> {
    if !destination.starts_with("https://") {
        anyhow::bail!("diagnostic report destination must use HTTPS");
    }
    Ok(())
}

fn render(settings: &Settings, snapshot: &HardwareSnapshot) -> Result<String> {
    let report = DiagnosticReport {
        format_version: 1,
        generated_timestamp_ms: snapshot.system.timestamp_ms,
        app_version: env!("CARGO_PKG_VERSION"),
        settings_path: settings_path().map(|path| path.display().to_string()),
        settings,
        snapshot,
    };
    serde_json::to_string_pretty(&report).context("serialize diagnostics")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_https_submission_destination() {
        assert!(prepare(
            "http://example.invalid/report",
            &Settings::default(),
            &HardwareSnapshot::demo()
        )
        .is_err());
    }

    #[test]
    fn prepared_report_keeps_exact_previewed_payload() {
        let mut snapshot = HardwareSnapshot::demo();
        snapshot.cpu.name = "PREVIEWED CPU".to_owned();
        let report = prepare(
            "https://example.invalid/report",
            &Settings::default(),
            &snapshot,
        )
        .expect("prepare report");
        snapshot.cpu.name = "CHANGED AFTER PREVIEW".to_owned();
        assert!(report.json.contains("PREVIEWED CPU"));
        assert!(!report.json.contains("CHANGED AFTER PREVIEW"));
    }
}
