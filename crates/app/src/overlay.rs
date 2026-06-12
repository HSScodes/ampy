//! Guided first-run and settings-overlay state.

use crate::config::{Mode, Skin};
use crate::settings::{EffectsQuality, GpuSelection, Settings, Units};
use ampy_sensors::HardwareSnapshot;
use ampy_ui::{FooterKind, ModuleKind, OverlayModel};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayAction {
    None,
    Close,
    ExportDiagnostics,
    PreviewDiagnosticSubmission,
    SubmitDiagnostics,
    CheckUpdates,
    StageUpdate,
    InstallUpdate,
    ConfigureCpuTemperatureDriver,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Welcome,
    Appearance,
    Sensors,
    Performance,
    Startup,
    Diagnostics,
}

impl Page {
    const ALL: [Self; 6] = [
        Self::Welcome,
        Self::Appearance,
        Self::Sensors,
        Self::Performance,
        Self::Startup,
        Self::Diagnostics,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Welcome => "WELCOME",
            Self::Appearance => "APPEARANCE",
            Self::Sensors => "SENSORS",
            Self::Performance => "PERFORMANCE",
            Self::Startup => "STARTUP",
            Self::Diagnostics => "DIAGNOSTICS",
        }
    }
}

#[derive(Debug)]
pub struct OverlayController {
    pub open: bool,
    page: usize,
    selected: usize,
    status: String,
    diagnostic_preview_ready: bool,
}

impl OverlayController {
    #[must_use]
    pub fn new(first_run_complete: bool) -> Self {
        Self {
            open: !first_run_complete,
            page: 0,
            selected: 0,
            status: "NO UPDATE CHECK PERFORMED".to_owned(),
            diagnostic_preview_ready: false,
        }
    }

    pub fn toggle(&mut self) {
        self.open = !self.open;
        if !self.open {
            self.clear_diagnostic_preview();
        }
    }

    pub fn open(&mut self) {
        self.open = true;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.clear_diagnostic_preview();
    }

    pub fn set_status(&mut self, status: impl Into<String>) {
        self.status = status.into();
    }

    pub fn mark_diagnostic_preview_ready(&mut self) {
        self.diagnostic_preview_ready = true;
    }

    pub fn clear_diagnostic_preview(&mut self) {
        self.diagnostic_preview_ready = false;
    }

    pub fn next_item(&mut self, settings: &Settings, snapshot: &HardwareSnapshot) {
        let count = self.items(settings, snapshot).len().max(1);
        self.selected = (self.selected + 1) % count;
    }

    pub fn previous_item(&mut self, settings: &Settings, snapshot: &HardwareSnapshot) {
        let count = self.items(settings, snapshot).len().max(1);
        self.selected = (self.selected + count - 1) % count;
    }

    pub fn select_item(&mut self, index: usize, settings: &Settings, snapshot: &HardwareSnapshot) {
        self.selected = index.min(self.items(settings, snapshot).len().saturating_sub(1));
    }

    pub fn next_page(&mut self) {
        self.page = (self.page + 1) % Page::ALL.len();
        self.selected = 0;
    }

    pub fn previous_page(&mut self) {
        self.page = (self.page + Page::ALL.len() - 1) % Page::ALL.len();
        self.selected = 0;
    }

    pub fn adjust(&mut self, direction: i32, settings: &mut Settings, snapshot: &HardwareSnapshot) {
        match Page::ALL[self.page] {
            Page::Welcome => {
                self.next_page();
            }
            Page::Appearance => match self.selected {
                0 => settings.skin = toggle_skin(settings.skin),
                1 => settings.mode = toggle_mode(settings.mode),
                2 => settings.units = toggle_units(settings.units),
                3 => settings.scanlines = !settings.scanlines,
                4 => settings.burn_in_mitigation = !settings.burn_in_mitigation,
                5 => cycle_module_preset(settings),
                6 => cycle_module_order(settings, direction),
                7 => cycle_footer_preset(settings),
                _ => {}
            },
            Page::Sensors => match self.selected {
                // 0 is the CPU temperature driver action (toggled via activate).
                1 => settings.gpu_selection = toggle_gpu_mode(settings.gpu_selection),
                2 => cycle_gpu(direction, settings, snapshot),
                3 => {
                    settings.allow_external_hardware_monitor =
                        !settings.allow_external_hardware_monitor
                }
                4 => {
                    settings.polling_ms = step_u64(settings.polling_ms, direction, 250, 250, 10_000)
                }
                5 => {
                    settings.history_secs =
                        step_u32(settings.history_secs, direction, 10, 10, 3_600)
                }
                6 => {
                    settings.thresholds.cpu_usage_warn = step_f32(
                        settings.thresholds.cpu_usage_warn,
                        direction,
                        5.0,
                        50.0,
                        95.0,
                    )
                }
                7 => {
                    settings.thresholds.ram_usage_warn = step_f32(
                        settings.thresholds.ram_usage_warn,
                        direction,
                        5.0,
                        50.0,
                        95.0,
                    )
                }
                8 => {
                    settings.thresholds.gpu_usage_warn = step_f32(
                        settings.thresholds.gpu_usage_warn,
                        direction,
                        5.0,
                        50.0,
                        95.0,
                    )
                }
                9 => {
                    settings.thresholds.vram_usage_warn = step_f32(
                        settings.thresholds.vram_usage_warn,
                        direction,
                        5.0,
                        50.0,
                        95.0,
                    )
                }
                10 => {
                    settings.thresholds.temp_warn_c =
                        step_f32(settings.thresholds.temp_warn_c, direction, 5.0, 30.0, 100.0)
                }
                11 => {
                    settings.thresholds.temp_critical_c = step_f32(
                        settings.thresholds.temp_critical_c,
                        direction,
                        5.0,
                        settings.thresholds.temp_warn_c,
                        120.0,
                    )
                }
                _ => {}
            },
            Page::Performance => match self.selected {
                0 => {
                    settings.animation_fps = step_u32(settings.animation_fps, direction, 5, 10, 60)
                }
                1 => settings.effects_quality = cycle_quality(settings.effects_quality, direction),
                2 => settings.reduced_motion = !settings.reduced_motion,
                3 => settings.low_power = !settings.low_power,
                _ => {}
            },
            Page::Startup => match self.selected {
                0 => settings.display_index = step_usize(settings.display_index, direction, 0, 15),
                1 => settings.start_with_system = !settings.start_with_system,
                2 => settings.start_minimized = !settings.start_minimized,
                3 => {
                    settings.dim_after_minutes = match settings.dim_after_minutes {
                        None => Some(5),
                        Some(value) if direction >= 0 && value < 60 => Some(value + 5),
                        Some(value) if direction < 0 && value > 5 => Some(value - 5),
                        _ => None,
                    }
                }
                4 => settings.check_updates = !settings.check_updates,
                _ => {}
            },
            Page::Diagnostics => {}
        }
        settings.sanitize();
    }

    pub fn activate(
        &mut self,
        settings: &mut Settings,
        snapshot: &HardwareSnapshot,
    ) -> OverlayAction {
        match Page::ALL[self.page] {
            Page::Welcome => {
                self.next_page();
                OverlayAction::None
            }
            Page::Sensors if self.selected == 0 => OverlayAction::ConfigureCpuTemperatureDriver,
            Page::Diagnostics if self.selected == 6 => OverlayAction::ExportDiagnostics,
            Page::Diagnostics if self.selected == 7 => OverlayAction::PreviewDiagnosticSubmission,
            Page::Diagnostics if self.selected == 8 && self.diagnostic_preview_ready => {
                self.diagnostic_preview_ready = false;
                OverlayAction::SubmitDiagnostics
            }
            Page::Diagnostics if self.selected == 9 => OverlayAction::CheckUpdates,
            Page::Diagnostics if self.selected == 10 => OverlayAction::StageUpdate,
            Page::Diagnostics if self.selected == 11 => OverlayAction::InstallUpdate,
            Page::Diagnostics if self.selected == 12 => {
                settings.first_run_complete = true;
                OverlayAction::Close
            }
            _ => {
                self.adjust(1, settings, snapshot);
                OverlayAction::None
            }
        }
    }

    #[must_use]
    pub fn model(&self, settings: &Settings, snapshot: &HardwareSnapshot) -> Option<OverlayModel> {
        self.open.then(|| {
            let page = Page::ALL[self.page];
            OverlayModel {
                title: page.title().to_owned(),
                subtitle: format!(
                    "SETUP {}/{}  |  AMPY",
                    self.page + 1,
                    Page::ALL.len()
                ),
                items: self.items(settings, snapshot),
                help: self.help(),
                selected: self.selected,
                footer: "UP/DOWN SELECT  LEFT/RIGHT CHANGE  ENTER APPLY  PGUP/PGDN PAGE  O CLOSE"
                    .to_owned(),
            }
        })
    }

    /// Hover descriptions, parallel to `items` for the current page.
    fn help(&self) -> Vec<String> {
        let help: &[&str] = match Page::ALL[self.page] {
            Page::Welcome => &[
                "The dashboard is designed for a dedicated spare display.",
                "All settings live in a local file; nothing leaves this machine by default.",
                "ENTER walks through every setup page; O closes the overlay at any time.",
            ],
            Page::Appearance => &[
                "Visual theme: CLASSIC terminal, LIGHT layered dark glass, AMPY98 boxy retro beige. Hotkey: S.",
                "INSTANT shows segmented meters; GRAPH shows scrolling 60-second history charts. Hotkey: G.",
                "METRIC shows Celsius, IMPERIAL shows Fahrenheit.",
                "CRT scanline shader over the dashboard output.",
                "Shifts the image a few pixels each minute so static elements cannot burn into OLED/plasma panels.",
                "Chooses which metric cards are visible (all, compute-only, memory-only, ...).",
                "Cycles the on-screen order of the visible metric cards.",
                "Chooses which status entries appear in the bottom bar.",
            ],
            Page::Sensors => &[
                "Use the signed kernel driver for CPU temperature. The driver is read-only and its device is readable without elevation, so no admin prompt is needed; turn it off to avoid the driver entirely.",
                "AUTOMATIC follows the busiest GPU; MANUAL pins the GPU selected below. Hotkey: N.",
                "The GPU currently feeding the GPU and VRAM cards.",
                "Development-only fallback that reads temperatures from a running OpenHardwareMonitor/LibreHardwareMonitor. Keep OFF in production.",
                "How often sensors are sampled. 250 MS is the snappy default; higher values save power.",
                "How many seconds of history the graphs and session AVG/PEAK statistics retain.",
                "CPU usage percentage where the readout turns amber. 95% is always critical red.",
                "RAM usage percentage where the readout turns amber.",
                "GPU usage percentage where the readout turns amber.",
                "VRAM usage percentage where the readout turns amber.",
                "Temperature where readouts turn amber.",
                "Temperature where readouts turn critical red.",
            ],
            Page::Performance => &[
                "Upper bound for dashboard animation. Adaptive quality may lower it on slow frames and recover automatically.",
                "Shader effects level: LOW disables glow and reflections, HIGH enables everything.",
                "Disables easing, pulsing, and sliding animations; values snap instantly.",
                "Caps animation at 25 FPS to minimize energy use on always-on displays.",
            ],
            Page::Startup => &[
                "Which monitor the fullscreen dashboard occupies (0 = primary).",
                "Registers the dashboard to launch at Windows sign-in.",
                "Start-with-system launches begin hidden in the tray. Launching the app yourself always shows the window.",
                "Dims the display after this many minutes without keyboard/pointer interaction.",
                "Checks the configured signed update feed at startup. Updates are never installed silently.",
            ],
            Page::Diagnostics => &[
                "Source and health of the CPU temperature sensor. Requires the signed kernel driver or the development fallback.",
                "Source and health of the memory sensor.",
                "Source and health of the selected GPU sensor.",
                "Healthy versus degraded sensor count in the current snapshot.",
                "Result of the most recent update or report action.",
                "HTTPS endpoint that receives diagnostic reports. NOT CONFIGURED disables submission entirely.",
                "Writes a JSON snapshot of settings and sensor health to local disk. Nothing is transmitted.",
                "Builds and saves the exact JSON that would be submitted so it can be inspected first.",
                "Sends the previously previewed JSON to the configured destination. Preview is mandatory.",
                "Fetches the update manifest and verifies its Ed25519 signature.",
                "Downloads the update package and verifies its SHA-256 before staging it locally.",
                "Opens the staged installer through Windows Installer with its normal confirmation and UAC.",
                "Marks first-run setup complete and closes the overlay.",
            ],
        };
        help.iter().map(|text| (*text).to_owned()).collect()
    }

    fn items(&self, settings: &Settings, snapshot: &HardwareSnapshot) -> Vec<String> {
        match Page::ALL[self.page] {
            Page::Welcome => vec![
                "Turn a spare HDMI display into a dedicated hardware dashboard.".to_owned(),
                "Settings stay local. No account or default telemetry.".to_owned(),
                "Press ENTER to begin guided setup.".to_owned(),
            ],
            Page::Appearance => vec![
                format!("SKIN                 {:?}", settings.skin),
                format!("LAYOUT               {:?}", settings.mode),
                format!("UNITS                {:?}", settings.units),
                format!("SCANLINES            {}", on_off(settings.scanlines)),
                format!(
                    "BURN-IN MITIGATION   {}",
                    on_off(settings.burn_in_mitigation)
                ),
                format!("MODULE PRESET        {}", module_preset(settings)),
                format!("MODULE ORDER         {}", module_order(settings)),
                format!("FOOTER PRESET        {}", footer_preset(settings)),
            ],
            Page::Sensors => vec![
                format!(
                    "CPU TEMP DRIVER      {}",
                    cpu_temp_driver_state(settings, snapshot)
                ),
                format!("GPU SELECTION        {:?}", settings.gpu_selection),
                format!(
                    "SELECTED GPU          {}",
                    snapshot
                        .selected_gpu()
                        .map_or("UNAVAILABLE", |gpu| gpu.name.as_str())
                ),
                format!(
                    "EXTERNAL OHM/LHM      {} (DEV ONLY)",
                    on_off(settings.allow_external_hardware_monitor)
                ),
                format!("POLLING              {} MS", settings.polling_ms),
                format!("HISTORY WINDOW       {} SEC", settings.history_secs),
                format!(
                    "CPU WARN             {:.0}%",
                    settings.thresholds.cpu_usage_warn
                ),
                format!(
                    "RAM WARN             {:.0}%",
                    settings.thresholds.ram_usage_warn
                ),
                format!(
                    "GPU WARN             {:.0}%",
                    settings.thresholds.gpu_usage_warn
                ),
                format!(
                    "VRAM WARN            {:.0}%",
                    settings.thresholds.vram_usage_warn
                ),
                format!(
                    "TEMP WARN            {:.0}C",
                    settings.thresholds.temp_warn_c
                ),
                format!(
                    "TEMP CRITICAL        {:.0}C",
                    settings.thresholds.temp_critical_c
                ),
            ],
            Page::Performance => vec![
                format!("ANIMATION FPS        {}", settings.animation_fps),
                format!("EFFECTS QUALITY      {:?}", settings.effects_quality),
                format!("REDUCED MOTION       {}", on_off(settings.reduced_motion)),
                format!("LOW POWER            {}", on_off(settings.low_power)),
            ],
            Page::Startup => vec![
                format!("DISPLAY INDEX        {}", settings.display_index),
                format!(
                    "START WITH SYSTEM    {}",
                    on_off(settings.start_with_system)
                ),
                format!("START MINIMIZED      {}", on_off(settings.start_minimized)),
                format!(
                    "DIM AFTER             {}",
                    settings
                        .dim_after_minutes
                        .map_or_else(|| "OFF".to_owned(), |minutes| format!("{minutes} MIN"))
                ),
                format!("CHECK UPDATES        {}", on_off(settings.check_updates)),
            ],
            Page::Diagnostics => vec![
                format!(
                    "CPU TEMP  {:?}  {}",
                    snapshot.cpu.temperature_health.status, snapshot.cpu.temperature_health.source
                ),
                format!(
                    "RAM  {:?}  {}",
                    snapshot.memory.health.status, snapshot.memory.health.source
                ),
                format!(
                    "GPU  {:?}  {}",
                    snapshot
                        .selected_gpu()
                        .map_or(ampy_sensors::SensorStatus::Unavailable, |gpu| gpu
                            .health
                            .status),
                    snapshot
                        .selected_gpu()
                        .map_or("unavailable", |gpu| gpu.health.source.as_str())
                ),
                format!(
                    "SENSORS {} OK / {} DEGRADED",
                    snapshot.system.active_sensors, snapshot.system.degraded_sensors
                ),
                format!("UPDATE STATUS  {}", self.status),
                format!(
                    "REPORT DESTINATION  {}",
                    settings
                        .diagnostic_report_url
                        .as_deref()
                        .unwrap_or("NOT CONFIGURED")
                ),
                "EXPORT LOCAL DIAGNOSTICS".to_owned(),
                "PREVIEW REPORT BEFORE SUBMISSION".to_owned(),
                if self.diagnostic_preview_ready {
                    "SUBMIT PREVIEWED REPORT NOW".to_owned()
                } else {
                    "SUBMIT REPORT (PREVIEW REQUIRED)".to_owned()
                },
                "CHECK SIGNED UPDATE FEED".to_owned(),
                "STAGE VERIFIED UPDATE PACKAGE".to_owned(),
                "INSTALL STAGED UPDATE (CONFIRMATION FOLLOWS)".to_owned(),
                "FINISH SETUP AND CLOSE".to_owned(),
            ],
        }
    }
}

fn on_off(value: bool) -> &'static str {
    if value {
        "ON"
    } else {
        "OFF"
    }
}

/// Display state for the CPU temperature driver row, derived from the live
/// snapshot so it reflects whether the driver is actually feeding temperatures.
fn cpu_temp_driver_state(settings: &Settings, snapshot: &HardwareSnapshot) -> &'static str {
    let active = snapshot.cpu.temperature_health.source == "cpu-temp-driver"
        && snapshot.cpu.temperature_health.status == ampy_sensors::SensorStatus::Available;
    if active {
        "ACTIVE"
    } else if settings.cpu_temperature_driver {
        "ON (DRIVER NOT INSTALLED)"
    } else {
        "OFF (PRESS TO ENABLE)"
    }
}

fn toggle_skin(value: Skin) -> Skin {
    match value {
        Skin::Classic => Skin::Light,
        Skin::Light => Skin::Ampy98,
        Skin::Ampy98 => Skin::Classic,
    }
}

fn toggle_mode(value: Mode) -> Mode {
    match value {
        Mode::Instant => Mode::Graph,
        Mode::Graph => Mode::Instant,
    }
}

fn toggle_units(value: Units) -> Units {
    match value {
        Units::Metric => Units::Imperial,
        Units::Imperial => Units::Metric,
    }
}

fn toggle_gpu_mode(value: GpuSelection) -> GpuSelection {
    match value {
        GpuSelection::Automatic => GpuSelection::Manual,
        GpuSelection::Manual => GpuSelection::Automatic,
    }
}

fn module_preset(settings: &Settings) -> &'static str {
    match settings.visible_modules.as_slice() {
        [ModuleKind::Cpu, ModuleKind::Ram] => "CORE",
        [ModuleKind::Cpu, ModuleKind::Gpu] => "COMPUTE",
        _ => "ALL",
    }
}

fn cycle_module_preset(settings: &mut Settings) {
    settings.visible_modules = match module_preset(settings) {
        "ALL" => vec![ModuleKind::Cpu, ModuleKind::Ram],
        "CORE" => vec![ModuleKind::Cpu, ModuleKind::Gpu],
        _ => vec![
            ModuleKind::Cpu,
            ModuleKind::Ram,
            ModuleKind::Gpu,
            ModuleKind::Vram,
        ],
    };
}

fn module_order(settings: &Settings) -> String {
    settings
        .visible_modules
        .iter()
        .map(|module| format!("{module:?}").to_uppercase())
        .collect::<Vec<_>>()
        .join(" > ")
}

fn cycle_module_order(settings: &mut Settings, direction: i32) {
    if settings.visible_modules.len() < 2 {
        return;
    }
    if direction >= 0 {
        settings.visible_modules.rotate_left(1);
    } else {
        settings.visible_modules.rotate_right(1);
    }
}

fn footer_preset(settings: &Settings) -> &'static str {
    match settings.footer_modules.as_slice() {
        [FooterKind::SensorHealth, FooterKind::ProcessCount] => "ESSENTIAL",
        [FooterKind::Polling, FooterKind::History] => "TIMING",
        _ => "ALL",
    }
}

fn cycle_footer_preset(settings: &mut Settings) {
    settings.footer_modules = match footer_preset(settings) {
        "ALL" => vec![FooterKind::SensorHealth, FooterKind::ProcessCount],
        "ESSENTIAL" => vec![FooterKind::Polling, FooterKind::History],
        _ => vec![
            FooterKind::Polling,
            FooterKind::History,
            FooterKind::SensorHealth,
            FooterKind::ProcessCount,
        ],
    };
}

fn cycle_quality(value: EffectsQuality, direction: i32) -> EffectsQuality {
    let values = [
        EffectsQuality::Low,
        EffectsQuality::Balanced,
        EffectsQuality::High,
    ];
    let current = values
        .iter()
        .position(|candidate| *candidate == value)
        .unwrap_or(1);
    values[wrap(current, direction, values.len())]
}

fn cycle_gpu(direction: i32, settings: &mut Settings, snapshot: &HardwareSnapshot) {
    if snapshot.gpus.is_empty() {
        return;
    }
    settings.gpu_selection = GpuSelection::Manual;
    let current = settings
        .selected_gpu_id
        .as_deref()
        .and_then(|id| snapshot.gpu_index_by_id(id))
        .unwrap_or(snapshot.selected_gpu);
    settings.selected_gpu_id = Some(
        snapshot.gpus[wrap(current, direction, snapshot.gpus.len())]
            .id
            .clone(),
    );
}

fn wrap(current: usize, direction: i32, len: usize) -> usize {
    if direction >= 0 {
        (current + 1) % len
    } else {
        (current + len - 1) % len
    }
}

fn step_u64(value: u64, direction: i32, step: u64, min: u64, max: u64) -> u64 {
    if direction >= 0 {
        value.saturating_add(step).min(max)
    } else {
        value.saturating_sub(step).max(min)
    }
}

fn step_u32(value: u32, direction: i32, step: u32, min: u32, max: u32) -> u32 {
    if direction >= 0 {
        value.saturating_add(step).min(max)
    } else {
        value.saturating_sub(step).max(min)
    }
}

fn step_usize(value: usize, direction: i32, min: usize, max: usize) -> usize {
    if direction >= 0 {
        value.saturating_add(1).min(max)
    } else {
        value.saturating_sub(1).max(min)
    }
}

fn step_f32(value: f32, direction: i32, step: f32, min: f32, max: f32) -> f32 {
    if direction >= 0 {
        (value + step).min(max)
    } else {
        (value - step).max(min)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guided_setup_opens_before_completion() {
        assert!(OverlayController::new(false).open);
        assert!(!OverlayController::new(true).open);
    }

    #[test]
    fn settings_page_adjusts_values() {
        let snapshot = HardwareSnapshot::demo();
        let mut settings = Settings::default();
        let mut overlay = OverlayController::new(false);
        overlay.next_page();
        overlay.adjust(1, &mut settings, &snapshot);
        assert_eq!(settings.skin, Skin::Light);
    }

    #[test]
    fn appearance_page_rotates_curated_module_order() {
        let snapshot = HardwareSnapshot::demo();
        let mut settings = Settings::default();
        let mut overlay = OverlayController::new(false);
        overlay.next_page();
        overlay.selected = 6;
        overlay.adjust(1, &mut settings, &snapshot);
        assert_eq!(settings.visible_modules[0], ModuleKind::Ram);
    }
}
