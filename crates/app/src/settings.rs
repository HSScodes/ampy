//! Versioned persisted product settings and migrations.

use crate::config::{Config, Mode, Skin};
use anyhow::{Context, Result};
use ampy_ui::{FooterKind, ModuleKind};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

pub const CURRENT_SCHEMA_VERSION: u32 = 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EffectsQuality {
    Low,
    Balanced,
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Units {
    Metric,
    Imperial,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GpuSelection {
    Automatic,
    Manual,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Thresholds {
    pub cpu_usage_warn: f32,
    pub ram_usage_warn: f32,
    pub gpu_usage_warn: f32,
    pub vram_usage_warn: f32,
    pub temp_warn_c: f32,
    pub temp_critical_c: f32,
}

impl Default for Thresholds {
    fn default() -> Self {
        Self {
            cpu_usage_warn: 85.0,
            ram_usage_warn: 90.0,
            gpu_usage_warn: 85.0,
            vram_usage_warn: 90.0,
            temp_warn_c: 75.0,
            temp_critical_c: 85.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub schema_version: u32,
    pub skin: Skin,
    pub mode: Mode,
    pub display_index: usize,
    pub gpu_selection: GpuSelection,
    pub selected_gpu_id: Option<String>,
    pub allow_external_hardware_monitor: bool,
    /// Opt-in: use the Administrators-only kernel driver for CPU temperature.
    /// When enabled the app relaunches elevated (UAC) and starts the driver.
    pub cpu_temperature_driver: bool,
    pub polling_ms: u64,
    pub history_secs: u32,
    pub animation_fps: u32,
    pub effects_quality: EffectsQuality,
    pub scanlines: bool,
    pub reduced_motion: bool,
    pub low_power: bool,
    pub burn_in_mitigation: bool,
    pub dim_after_minutes: Option<u32>,
    pub start_with_system: bool,
    pub start_minimized: bool,
    pub update_feed_url: Option<String>,
    pub update_public_key: Option<String>,
    pub check_updates: bool,
    pub diagnostic_report_url: Option<String>,
    pub units: Units,
    pub visible_modules: Vec<ModuleKind>,
    pub footer_modules: Vec<FooterKind>,
    pub thresholds: Thresholds,
    pub first_run_complete: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            skin: Skin::Classic,
            // Graph is the preferred startup mode.
            mode: Mode::Graph,
            display_index: 0,
            gpu_selection: GpuSelection::Automatic,
            selected_gpu_id: None,
            allow_external_hardware_monitor: false,
            cpu_temperature_driver: true,
            polling_ms: 250,
            history_secs: 60,
            animation_fps: 60,
            effects_quality: EffectsQuality::Balanced,
            scanlines: true,
            reduced_motion: false,
            low_power: false,
            burn_in_mitigation: true,
            dim_after_minutes: None,
            start_with_system: false,
            start_minimized: false,
            update_feed_url: None,
            update_public_key: None,
            check_updates: true,
            diagnostic_report_url: None,
            units: Units::Metric,
            visible_modules: vec![
                ModuleKind::Cpu,
                ModuleKind::Ram,
                ModuleKind::Gpu,
                ModuleKind::Vram,
            ],
            footer_modules: vec![
                FooterKind::Polling,
                FooterKind::History,
                FooterKind::SensorHealth,
                FooterKind::ProcessCount,
            ],
            thresholds: Thresholds::default(),
            first_run_complete: false,
        }
    }
}

impl Settings {
    pub fn load() -> Self {
        let Some(path) = path() else {
            return Self::default();
        };
        migrate_legacy_dir(&path);
        let Some(mut settings) = fs::read_to_string(path)
            .ok()
            .and_then(|text| toml::from_str::<Self>(&text).ok())
        else {
            return Self::default();
        };
        settings.migrate();
        settings.sanitize();
        settings
    }

    pub fn apply_cli(&mut self, config: &Config) {
        if let Some(mode) = config.mode {
            self.mode = mode;
        }
        if let Some(skin) = config.skin {
            self.skin = skin;
        }
        if let Some(fps) = config.fps {
            self.animation_fps = fps;
        }
        if let Some(scanlines) = config.scanlines {
            self.scanlines = scanlines;
        }
        if let Some(screen) = config.screen {
            self.display_index = screen;
        }
        self.sanitize();
    }

    pub fn save(&self) -> Result<()> {
        let path = path().context("application data directory is unavailable")?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).context("create settings directory")?;
        }
        let text = toml::to_string_pretty(self).context("serialize settings")?;
        fs::write(&path, text).with_context(|| format!("write {}", path.display()))
    }

    pub fn migrate(&mut self) {
        // Schema 4 changed the default polling rate from 1000ms (and files stuck
        // at the old 10s ceiling) to the fast 250ms default. Earlier schemas
        // carry slow values that made the dashboard feel frozen, so reset them.
        if self.schema_version < 4 && self.polling_ms > 250 {
            self.polling_ms = 250;
        }
        // The Frutiger-glass Aero skin was cut entirely; any file still saying
        // "aero" (pre-schema-5 files meant the dark layered look) deserializes
        // straight to Light via a serde alias on the Skin enum.
        // Schema 7: the CPU temperature driver now works without elevation, so
        // re-enable it for files that carry the old default-off value (it was
        // never a deliberate user choice, and the driver no-ops if absent).
        if self.schema_version < 7 {
            self.cpu_temperature_driver = true;
        }
        if self.schema_version < CURRENT_SCHEMA_VERSION {
            self.schema_version = CURRENT_SCHEMA_VERSION;
        }
    }

    pub fn sanitize(&mut self) {
        self.schema_version = CURRENT_SCHEMA_VERSION;
        self.polling_ms = self.polling_ms.clamp(250, 10_000);
        self.history_secs = self.history_secs.clamp(10, 3_600);
        self.animation_fps = self.animation_fps.clamp(10, 60);
        self.thresholds.cpu_usage_warn = clamp_percent(self.thresholds.cpu_usage_warn);
        self.thresholds.ram_usage_warn = clamp_percent(self.thresholds.ram_usage_warn);
        self.thresholds.gpu_usage_warn = clamp_percent(self.thresholds.gpu_usage_warn);
        self.thresholds.vram_usage_warn = clamp_percent(self.thresholds.vram_usage_warn);
        self.thresholds.temp_warn_c = self.thresholds.temp_warn_c.clamp(30.0, 100.0);
        self.thresholds.temp_critical_c = self
            .thresholds
            .temp_critical_c
            .clamp(self.thresholds.temp_warn_c, 120.0);
        self.visible_modules.dedup();
        if self.visible_modules.is_empty() {
            self.visible_modules.push(ModuleKind::Cpu);
        }
        self.footer_modules.dedup();
        if self.footer_modules.is_empty() {
            self.footer_modules.push(FooterKind::SensorHealth);
        }
    }

    #[must_use]
    pub fn effective_fps(&self) -> u32 {
        if self.low_power {
            self.animation_fps.min(25)
        } else if self.reduced_motion {
            self.animation_fps.min(30)
        } else {
            self.animation_fps
        }
        .clamp(10, 60)
    }
}

fn clamp_percent(value: f32) -> f32 {
    value.clamp(1.0, 99.0)
}

pub fn path() -> Option<PathBuf> {
    dirs::config_dir().map(|dir| dir.join("Ampy").join("settings.toml"))
}

/// Last-run log file, next to the settings. Release builds have no console
/// (GUI subsystem), so this is the only place their logs can go.
// Only the release logging path calls this; debug builds log to stderr.
#[cfg_attr(debug_assertions, allow(dead_code))]
pub fn log_path() -> Option<PathBuf> {
    dirs::config_dir().map(|dir| dir.join("Ampy").join("ampy.log"))
}

/// One-time adoption of settings written before the Ampy rename: if the new
/// file does not exist yet but the old `ProductDashboard` one does, copy it
/// over so users keep their configuration. The old file is left in place
/// (cheap insurance against rolling back to an older build).
fn migrate_legacy_dir(new_path: &std::path::Path) {
    if new_path.exists() {
        return;
    }
    let Some(old_path) =
        dirs::config_dir().map(|dir| dir.join("ProductDashboard").join("settings.toml"))
    else {
        return;
    };
    if !old_path.exists() {
        return;
    }
    if let Some(parent) = new_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    match fs::copy(&old_path, new_path) {
        Ok(_) => log::info!("settings migrated from {}", old_path.display()),
        Err(error) => log::warn!("settings migration failed: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_or_partial_settings_migrate_and_receive_defaults() {
        let mut settings: Settings =
            toml::from_str("schema_version = 1\nskin = \"aero\"\n").expect("valid settings");
        settings.migrate();
        settings.sanitize();
        assert_eq!(settings.schema_version, CURRENT_SCHEMA_VERSION);
        // Pre-schema-5 "aero" meant the dark layered skin, renamed Light.
        assert_eq!(settings.skin, Skin::Light);
        assert_eq!(settings.polling_ms, 250);
        assert_eq!(settings.visible_modules.len(), 4);
    }

    #[test]
    fn legacy_aero_files_deserialize_to_light() {
        let settings: Settings = toml::from_str(&format!(
            "schema_version = {CURRENT_SCHEMA_VERSION}\nskin = \"aero\"\n"
        ))
        .expect("valid settings");
        assert_eq!(settings.skin, Skin::Light);
    }

    #[test]
    fn slow_pre_v4_polling_resets_to_fast_default() {
        let mut settings: Settings =
            toml::from_str("schema_version = 2\npolling_ms = 10000\n").expect("valid settings");
        settings.migrate();
        settings.sanitize();
        assert_eq!(settings.polling_ms, 250);
        // Post-migration files keep explicit slower choices.
        let mut current: Settings = toml::from_str(&format!(
            "schema_version = {CURRENT_SCHEMA_VERSION}\npolling_ms = 1000\n"
        ))
        .expect("valid settings");
        current.migrate();
        current.sanitize();
        assert_eq!(current.polling_ms, 1_000);
    }

    #[test]
    fn invalid_values_are_sanitized() {
        let mut settings = Settings {
            polling_ms: 1,
            animation_fps: 500,
            visible_modules: Vec::new(),
            footer_modules: Vec::new(),
            ..Settings::default()
        };
        settings.sanitize();
        assert_eq!(settings.polling_ms, 250);
        assert_eq!(settings.animation_fps, 60);
        assert_eq!(settings.visible_modules, vec![ModuleKind::Cpu]);
        assert_eq!(settings.footer_modules, vec![FooterKind::SensorHealth]);
    }

    #[test]
    fn low_power_caps_fps() {
        let settings = Settings {
            low_power: true,
            animation_fps: 60,
            ..Settings::default()
        };
        assert_eq!(settings.effective_fps(), 25);
    }
}
