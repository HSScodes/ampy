//! Active product dashboard entry point.
// GUI app: no console window on release builds. Debug builds keep the
// console so `cargo run` still shows logs.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod clock;
mod companion;
mod config;
mod diagnostics;
mod egui_overlay;
mod elevation;
mod gpu;
mod overlay;
mod sensor_worker;
mod settings;
mod startup;
mod tray;
mod update;

use std::path::PathBuf;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use clap::Parser;
use config::{Config, DebugResolution, Mode, Skin};
use ampy_sensors::HardwareSnapshot;
use ampy_ui::{AnimatedSnapshot, DashboardOptions, History, Layout, Palette, Scene, SkinKind};
use egui_overlay::EguiOverlay;
use gpu::Presenter;
use overlay::{OverlayAction, OverlayController};
use sensor_worker::SensorWorker;
use settings::{EffectsQuality, GpuSelection, Settings, Units};
use tray::{TrayAction, TrayController};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, MouseButton, TouchPhase, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Fullscreen, Window, WindowId};

fn skin_kind(skin: Skin) -> SkinKind {
    match skin {
        Skin::Classic => SkinKind::Classic,
        Skin::Light => SkinKind::Light,
        Skin::Ampy98 => SkinKind::Ampy98,
    }
}

/// Ampy98-skin Ampy (idle frame) as the runtime window/taskbar icon.
fn window_icon() -> Option<winit::window::Icon> {
    static ICON: &[u8] = include_bytes!("../assets/window-64.png");
    let pixmap = tiny_skia::Pixmap::decode_png(ICON).ok()?;
    let (w, h) = (pixmap.width(), pixmap.height());
    winit::window::Icon::from_rgba(pixmap.take(), w, h).ok()
}

fn render_size(config: &Config) -> (u32, u32) {
    match config.debug_window {
        Some(DebugResolution::Ntsc) => (720, 480),
        Some(DebugResolution::Pal) | None => (720, 576),
    }
}

fn scene_size(win_w: u32, win_h: u32) -> (u32, u32) {
    const MAX_SIDE: u32 = 2560;
    let w = win_w.max(1);
    let h = win_h.max(1);
    let longest = w.max(h);
    if longest <= MAX_SIDE {
        (w, h)
    } else {
        let scale = f64::from(MAX_SIDE) / f64::from(longest);
        (
            ((f64::from(w) * scale) as u32).max(1),
            ((f64::from(h) * scale) as u32).max(1),
        )
    }
}

struct App {
    config: Config,
    settings: Settings,
    window: Option<Arc<Window>>,
    presenter: Option<Presenter>,
    tray: Option<TrayController>,
    available_update: Option<update::UpdateManifest>,
    diagnostic_report: Option<diagnostics::PreparedReport>,
    update_rx: Option<mpsc::Receiver<Result<update::UpdateManifest, String>>>,
    operation_rx: Option<mpsc::Receiver<OperationResult>>,
    sensor_worker: SensorWorker,
    scene: Scene,
    history: History,
    snapshot: HardwareSnapshot,
    display_snapshot: AnimatedSnapshot,
    // Numeric readouts update at most twice per second for readability while
    // meters/charts keep animating at full frame rate.
    number_snapshot: HardwareSnapshot,
    last_numbers: Instant,
    last_sample: Instant,
    equalizer_egg: bool,
    fullscreen: bool,
    applied_display_index: usize,
    overlay: OverlayController,
    egui_overlay: Option<EguiOverlay>,
    render_skin: Skin,
    pointer: (f64, f64),
    frame_interval: Duration,
    sensor_interval: Duration,
    start: Instant,
    last_interaction: Instant,
    last_animation: Instant,
    adaptive_fps: u32,
    quality_penalty: u8,
    slow_frames: u32,
    fast_frames: u32,
    occluded: bool,
    working_set_trimmed: bool,
    /// Last observed "a phone is mirroring" state, for edge detection.
    companion_linked: bool,
    /// When the last companion frame went out (drives the stream heartbeat).
    last_publish: Instant,
    /// The window was hidden automatically because a companion took over as
    /// the display; it comes back when the phone leaves.
    auto_hidden: bool,
    /// Last start-with-system value synced to the registry, so settings saves
    /// skip the reg.exe spawn when nothing changed.
    synced_start_with_system: Option<bool>,
    /// Earliest time to retry building a presenter after a failure. A GPU
    /// device reset (Intel does one on fullscreen transitions) makes rebuild
    /// attempts fail for a while, and each attempt blocks the UI thread —
    /// unthrottled retries read as the app freezing.
    presenter_retry_at: Instant,
    companion: companion::CompanionServer,
    // Idle-render avoidance: skip repainting identical frames so an always-on
    // dashboard does not burn a CPU core. `dirty` forces one repaint after
    // input/settings changes; `rendering` tracks whether the last frame painted;
    // `last_signature` is a hash of the discrete visible state.
    last_signature: u64,
    dirty: bool,
    rendering: bool,
    next_frame: Instant,
}

impl App {
    fn new(config: Config, mut settings: Settings) -> Self {
        settings.apply_cli(&config);
        // Auto-attach a USB phone on a background thread (never the UI thread).
        companion::AdbBridge::start_auto();
        let update_rx = automatic_update_check(&settings);
        let (width, height) = render_size(&config);
        let fps = settings.effective_fps();
        Self {
            scene: Scene::new(width, height, Palette::new(skin_kind(settings.skin))),
            history: History::new(
                (u64::from(settings.history_secs) * 1_000 / settings.polling_ms) as usize,
            ),
            snapshot: HardwareSnapshot::default(),
            display_snapshot: AnimatedSnapshot::default(),
            number_snapshot: HardwareSnapshot::default(),
            last_numbers: Instant::now(),
            last_sample: Instant::now(),
            equalizer_egg: false,
            fullscreen: config.debug_window.is_none(),
            applied_display_index: settings.display_index,
            overlay: OverlayController::new(settings.first_run_complete),
            egui_overlay: None,
            render_skin: settings.skin,
            pointer: (0.0, 0.0),
            frame_interval: Duration::from_secs_f64(1.0 / f64::from(fps)),
            sensor_interval: Duration::from_millis(settings.polling_ms.clamp(250, 10_000)),
            start: Instant::now(),
            last_interaction: Instant::now(),
            last_animation: Instant::now(),
            adaptive_fps: fps,
            quality_penalty: 0,
            slow_frames: 0,
            fast_frames: 0,
            occluded: false,
            working_set_trimmed: false,
            companion_linked: false,
            last_publish: Instant::now(),
            auto_hidden: false,
            synced_start_with_system: None,
            presenter_retry_at: Instant::now(),
            companion: companion::CompanionServer::start(),
            last_signature: 0,
            dirty: true,
            rendering: true,
            next_frame: Instant::now(),
            sensor_worker: SensorWorker::new(
                Duration::from_millis(settings.polling_ms),
                settings.allow_external_hardware_monitor,
                settings.cpu_temperature_driver,
            ),
            window: None,
            presenter: None,
            tray: None,
            available_update: None,
            diagnostic_report: None,
            update_rx,
            operation_rx: None,
            config,
            settings,
        }
    }

    fn layout(&self) -> Layout {
        match self.settings.mode {
            Mode::Instant => Layout::Instant,
            Mode::Graph => Layout::Graph,
        }
    }

    fn build_window(&self, event_loop: &ActiveEventLoop) -> Arc<Window> {
        let (width, height) = render_size(&self.config);
        let mut attrs = Window::default_attributes()
            .with_title("Ampy")
            .with_window_icon(window_icon());
        // `--debug-window` is the explicit "show me the GUI in a window" test mode,
        // so it always starts visible. START MINIMIZED only applies to launches
        // made by the start-with-system registry entry (--autostart): a manual
        // double-click must always show the window, or starting the app looks
        // like nothing happened.
        let visible = self.config.debug_window.is_some()
            || !(self.settings.start_minimized && self.config.autostart)
            || !self.settings.first_run_complete;
        log::info!(
            "window created: visible={visible} (start_minimized={} autostart={} first_run_complete={})",
            self.settings.start_minimized,
            self.config.autostart,
            self.settings.first_run_complete
        );
        attrs = attrs.with_visible(visible);
        if self.config.debug_window.is_some() {
            attrs = attrs
                .with_inner_size(PhysicalSize::new(width * 2, height * 2))
                .with_min_inner_size(PhysicalSize::new(width, height))
                .with_resizable(true);
        } else {
            let monitor = event_loop
                .available_monitors()
                .nth(self.settings.display_index)
                .or_else(|| event_loop.primary_monitor());
            attrs = attrs.with_fullscreen(Some(Fullscreen::Borderless(monitor)));
        }
        Arc::new(
            event_loop
                .create_window(attrs)
                .expect("failed to create window"),
        )
    }

    /// Drains the sensor worker and mirrors the newest snapshot to any
    /// companion display. Runs from the wait loop — NOT the redraw path — so
    /// the phone keeps streaming while the window is hidden in the tray.
    ///
    /// Publishes are also heartbeated: the companion marks the link down after
    /// 2 s of silence, so a sensor-worker stall (WMI can block for seconds) or
    /// a window show/hide hiccup must never starve the stream — that reads as
    /// a disconnect/greet loop on the phone.
    fn ingest_sensors(&mut self) {
        let fresh = if let Some(mut snapshot) = self.sensor_worker.latest() {
            self.apply_gpu_selection(&mut snapshot);
            self.history.push(&snapshot);
            self.snapshot = snapshot.clone();
            self.display_snapshot.set_target(snapshot);
            self.last_sample = Instant::now();
            true
        } else {
            false
        };
        const HEARTBEAT: Duration = Duration::from_millis(500);
        if fresh || self.last_publish.elapsed() >= HEARTBEAT {
            self.last_publish = Instant::now();
            // Mirror the exact look to any companion display.
            self.companion.publish(ampy_ui::CompanionFrame {
                snapshot: self.snapshot.clone(),
                skin: skin_kind(self.settings.skin),
                layout: self.layout(),
                options: self.dashboard_options(),
            });
        }
    }

    fn redraw(&mut self) {
        let redraw_started = Instant::now();
        self.ingest_sensors();
        // Hidden in the tray: sensors and the companion stream stay live (see
        // about_to_wait), but there is nothing worth painting.
        if self
            .window
            .as_ref()
            .is_some_and(|window| !window.is_visible().unwrap_or(true))
        {
            return;
        }
        const NUMBER_REFRESH: Duration = Duration::from_millis(500);
        if self.last_numbers.elapsed() >= NUMBER_REFRESH
            || self.number_snapshot.system.timestamp_ms == 0
        {
            self.number_snapshot = self.snapshot.clone();
            self.last_numbers = Instant::now();
        }
        self.apply_runtime_settings();
        self.apply_burn_in_shift();
        let elapsed = self.last_animation.elapsed();
        self.last_animation = Instant::now();
        self.display_snapshot
            .advance(elapsed, self.settings.reduced_motion);

        // Skip repainting an identical frame. In instant mode everything visible
        // is discrete (segmented meters + integer text), so a hash of that
        // rendered state idles the loop whenever the picture would not change.
        // Graph mode scrolls continuously and the overlay is interactive, so both
        // always repaint; a warning state pulses and must keep animating too.
        let clock = clock::hh_mm();
        let signature = self.frame_signature(&clock);
        let signature_changed = signature != self.last_signature;
        self.last_signature = signature;
        let must_render = self.dirty
            || self.overlay.open
            || matches!(self.layout(), Layout::Graph)
            || (!self.settings.reduced_motion && self.any_warning())
            || signature_changed;
        self.rendering = must_render;
        if !must_render {
            self.update_adaptive_quality(redraw_started.elapsed());
            return;
        }
        self.dirty = false;
        let dashboard_options = self.dashboard_options();
        self.scene.render(
            self.layout(),
            self.display_snapshot.current(),
            &self.number_snapshot,
            &self.history,
            &clock,
            &dashboard_options,
            None,
        );
        if self.overlay.open && self.egui_overlay.is_none() {
            self.egui_overlay = self.window.as_ref().map(|window| EguiOverlay::new(window));
        } else if !self.overlay.open {
            self.egui_overlay = None;
        }
        let (egui_frame, actions) = match (self.egui_overlay.as_mut(), self.window.as_ref()) {
            (Some(egui), Some(window)) => egui.build(
                window,
                &mut self.overlay,
                &mut self.settings,
                &self.snapshot,
            ),
            _ => (None, Vec::new()),
        };
        for action in actions {
            self.handle_overlay_action(action);
        }
        if let Some(presenter) = self.presenter.as_mut() {
            let dimmed = self.settings.dim_after_minutes.is_some_and(|minutes| {
                self.last_interaction.elapsed() >= Duration::from_secs(u64::from(minutes) * 60)
            });
            presenter.set_brightness(if dimmed { 0.35 } else { 1.0 });
            let healthy = presenter.present(
                self.scene.data(),
                self.scene.width(),
                self.scene.height(),
                self.start.elapsed().as_secs_f32(),
                egui_frame,
            );
            if !healthy {
                self.presenter = None;
            }
        }
        self.update_adaptive_quality(redraw_started.elapsed());
    }

    /// A hash of everything visible in instant mode: meter segment fill levels
    /// (from the eased values), the throttled integer readouts and identities,
    /// the clock, and footer counts. Repainting only when this changes idles the
    /// loop without losing any visible motion, because the meters and text are
    /// discrete (graph mode bypasses this and always repaints).
    fn frame_signature(&self, clock: &str) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        clock.hash(&mut h);
        (self.settings.skin as u8).hash(&mut h);
        let segments: u32 = match self.settings.skin {
            Skin::Ampy98 => 20,
            _ => 24,
        };
        let lit = |v: f32| (v.clamp(0.0, 100.0) / 100.0 * segments as f32).round() as u32;
        let cur = self.display_snapshot.current();
        // Meter fill levels follow the eased values.
        lit(cur.cpu.utilization_percent).hash(&mut h);
        lit(cur.memory.utilization_percent).hash(&mut h);
        if let Some(gpu) = cur.selected_gpu() {
            lit(gpu.utilization_percent.unwrap_or(0.0)).hash(&mut h);
            lit(gpu.vram_percent().unwrap_or(0.0)).hash(&mut h);
        }
        // Textual readouts come from the throttled snapshot.
        let n = &self.number_snapshot;
        let pct = |v: f32| v.round() as i32;
        let temp = |t: Option<f32>| t.map(|v| v.round() as i32);
        pct(n.cpu.utilization_percent).hash(&mut h);
        temp(n.cpu.temperature_c).hash(&mut h);
        n.cpu.clock_mhz.hash(&mut h);
        n.cpu.name.hash(&mut h);
        pct(n.memory.utilization_percent).hash(&mut h);
        n.memory.used_bytes.hash(&mut h);
        n.memory.name.hash(&mut h);
        if let Some(gpu) = n.selected_gpu() {
            pct(gpu.utilization_percent.unwrap_or(0.0)).hash(&mut h);
            temp(gpu.temperature_c).hash(&mut h);
            gpu.clock_mhz.hash(&mut h);
            pct(gpu.vram_percent().unwrap_or(0.0)).hash(&mut h);
            gpu.vram_used_bytes.hash(&mut h);
            gpu.name.hash(&mut h);
        }
        n.system.process_count.hash(&mut h);
        // Uptime displays at minute granularity (HH:MM); avoid per-second churn.
        n.system.uptime_secs.map(|s| s / 60).hash(&mut h);
        (n.system.active_sensors, n.system.degraded_sensors).hash(&mut h);
        h.finish()
    }

    /// Whether any visible reading is in a warning/critical state, which drives
    /// the pulse animation and therefore forces continuous repaints.
    fn any_warning(&self) -> bool {
        let t = &self.settings.thresholds;
        let s = &self.snapshot;
        let temp_warn = |temp: Option<f32>| temp.is_some_and(|c| c >= t.temp_warn_c);
        if s.cpu.utilization_percent >= t.cpu_usage_warn
            || temp_warn(s.cpu.temperature_c)
            || s.memory.utilization_percent >= t.ram_usage_warn
        {
            return true;
        }
        s.selected_gpu().is_some_and(|gpu| {
            gpu.utilization_percent
                .is_some_and(|u| u >= t.gpu_usage_warn)
                || temp_warn(gpu.temperature_c)
                || gpu.vram_percent().is_some_and(|v| v >= t.vram_usage_warn)
        })
    }

    fn toggle_fullscreen(&mut self) {
        self.fullscreen = !self.fullscreen;
        if let Some(window) = self.window.as_ref() {
            window.set_fullscreen(self.fullscreen.then_some(Fullscreen::Borderless(None)));
        }
    }

    /// Closing (window X, ESC) retires the dashboard to the tray; the tray
    /// menu's Quit is the way out. Only when no tray exists (creation failed)
    /// does closing actually exit, so the user is never left with an
    /// unkillable invisible process.
    fn retire_to_tray(&mut self, event_loop: &ActiveEventLoop) {
        self.save_settings();
        if self.tray.is_some() {
            if let Some(window) = self.window.as_ref() {
                window.set_visible(false);
                // The user took control of visibility; don't fight them when
                // the companion link changes later.
                self.auto_hidden = false;
            }
        } else {
            event_loop.exit();
        }
    }

    fn rescale_scene(&mut self, win_w: u32, win_h: u32) {
        let (width, height) = scene_size(win_w, win_h);
        if width != self.scene.width() || height != self.scene.height() {
            self.scene = Scene::new(width, height, Palette::new(skin_kind(self.settings.skin)));
        }
    }

    fn toggle_skin(&mut self) {
        self.settings.skin = match self.settings.skin {
            Skin::Classic => Skin::Light,
            Skin::Light => Skin::Ampy98,
            Skin::Ampy98 => Skin::Classic,
        };
        self.apply_runtime_settings();
    }

    fn select_next_gpu(&mut self) {
        if !self.snapshot.gpus.is_empty() {
            let next = (self.snapshot.selected_gpu + 1) % self.snapshot.gpus.len();
            self.settings.gpu_selection = GpuSelection::Manual;
            self.settings.selected_gpu_id = Some(self.snapshot.gpus[next].id.clone());
            self.snapshot.selected_gpu = next;
        }
    }

    fn apply_gpu_selection(&self, snapshot: &mut HardwareSnapshot) {
        snapshot.selected_gpu = match self.settings.gpu_selection {
            GpuSelection::Automatic => snapshot.active_gpu_index().unwrap_or(0),
            GpuSelection::Manual => self
                .settings
                .selected_gpu_id
                .as_deref()
                .and_then(|id| snapshot.gpu_index_by_id(id))
                .or_else(|| snapshot.active_gpu_index())
                .unwrap_or(0),
        };
    }

    fn apply_runtime_settings(&mut self) {
        if self.render_skin != self.settings.skin {
            self.render_skin = self.settings.skin;
            self.scene = Scene::new(
                self.scene.width(),
                self.scene.height(),
                Palette::new(skin_kind(self.settings.skin)),
            );
        }
        self.adaptive_fps = self.adaptive_fps.min(self.settings.effective_fps()).max(10);
        self.frame_interval = Duration::from_secs_f64(1.0 / f64::from(self.adaptive_fps));
        self.sensor_interval = Duration::from_millis(self.settings.polling_ms.clamp(250, 10_000));
        self.sensor_worker.configure(
            self.sensor_interval,
            self.settings.allow_external_hardware_monitor,
            self.settings.cpu_temperature_driver,
        );
        let history_capacity =
            (u64::from(self.settings.history_secs) * 1_000 / self.settings.polling_ms) as usize;
        self.history.resize(history_capacity);
        if let Some(presenter) = self.presenter.as_mut() {
            presenter.set_scanlines(self.settings.scanlines);
            let quality = match self.settings.effects_quality {
                EffectsQuality::Low => 0.0,
                EffectsQuality::Balanced => 1.0,
                EffectsQuality::High => 2.0,
            };
            presenter.set_quality((quality - f32::from(self.quality_penalty)).max(0.0));
        }
    }

    fn update_adaptive_quality(&mut self, elapsed: Duration) {
        let target = Duration::from_secs_f64(1.0 / f64::from(self.adaptive_fps));
        if elapsed > target.mul_f32(1.25) {
            self.slow_frames += 1;
            self.fast_frames = 0;
            if self.slow_frames >= 30 {
                self.adaptive_fps = self.adaptive_fps.saturating_sub(5).max(20);
                self.quality_penalty = (self.quality_penalty + 1).min(2);
                self.slow_frames = 0;
                log::info!(
                    "adaptive quality reduced: {} FPS, quality penalty {}",
                    self.adaptive_fps,
                    self.quality_penalty
                );
            }
        } else {
            self.fast_frames += 1;
            self.slow_frames = 0;
            if self.fast_frames >= 600 {
                self.adaptive_fps = (self.adaptive_fps + 5).min(self.settings.effective_fps());
                self.quality_penalty = self.quality_penalty.saturating_sub(1);
                self.fast_frames = 0;
            }
        }
    }

    fn apply_burn_in_shift(&mut self) {
        if !self.settings.burn_in_mitigation || self.settings.reduced_motion {
            self.scene.set_pixel_shift(0.0, 0.0);
            return;
        }
        const SHIFTS: [(f32, f32); 8] = [
            (0.0, 0.0),
            (2.0, 0.0),
            (2.0, 2.0),
            (0.0, 2.0),
            (-2.0, 2.0),
            (-2.0, 0.0),
            (-2.0, -2.0),
            (0.0, -2.0),
        ];
        let index = (self.start.elapsed().as_secs() / 60) as usize % SHIFTS.len();
        self.scene.set_pixel_shift(SHIFTS[index].0, SHIFTS[index].1);
    }

    fn dashboard_options(&self) -> DashboardOptions {
        let scroll_phase = if self.settings.reduced_motion {
            1.0
        } else {
            (self.last_sample.elapsed().as_secs_f32()
                / self.sensor_interval.as_secs_f32().max(0.001))
            .clamp(0.0, 1.0)
        };
        DashboardOptions {
            scroll_phase,
            equalizer_egg: self.equalizer_egg,
            modules: self.settings.visible_modules.clone(),
            cpu_warn: self.settings.thresholds.cpu_usage_warn,
            ram_warn: self.settings.thresholds.ram_usage_warn,
            gpu_warn: self.settings.thresholds.gpu_usage_warn,
            vram_warn: self.settings.thresholds.vram_usage_warn,
            temp_warn_c: self.settings.thresholds.temp_warn_c,
            temp_critical_c: self.settings.thresholds.temp_critical_c,
            imperial_units: self.settings.units == Units::Imperial,
            animation_phase: self.start.elapsed().as_secs_f32() * 4.0,
            reduced_motion: self.settings.reduced_motion,
            polling_ms: self.settings.polling_ms,
            history_secs: self.settings.history_secs,
            footer_modules: self.settings.footer_modules.clone(),
            companion_link: self.companion.client_count() > 0,
        }
    }

    /// Closes the settings overlay. Any deliberate dismissal counts as
    /// completing first-run setup — leaving `first_run_complete` false forever
    /// (it used to be set only by the O key) silently disabled start-minimized
    /// and the companion auto-hide on installs where the user closed the
    /// guided setup some other way (ESC, click-outside, the CLOSE button).
    fn close_overlay(&mut self) {
        self.overlay.close();
        self.settings.first_run_complete = true;
        self.save_settings();
    }

    fn handle_overlay_action(&mut self, action: OverlayAction) {
        match action {
            OverlayAction::None => {}
            OverlayAction::Close => self.close_overlay(),
            OverlayAction::ConfigureCpuTemperatureDriver => {
                self.settings.cpu_temperature_driver = !self.settings.cpu_temperature_driver;
                self.save_settings();
                // The driver's read-only device is readable without elevation, so
                // toggling just reconfigures the polling worker; no UAC needed.
                self.apply_runtime_settings();
                if self.settings.cpu_temperature_driver {
                    self.overlay.set_status("CPU TEMPERATURE DRIVER ENABLED");
                } else {
                    self.overlay.set_status("CPU TEMPERATURE DRIVER DISABLED");
                }
            }
            OverlayAction::ExportDiagnostics => {
                match diagnostics::export(&self.settings, &self.snapshot) {
                    Ok(path) => {
                        self.overlay
                            .set_status(format!("DIAGNOSTICS: {}", path.display()));
                        log::info!("diagnostics exported to {}", path.display());
                    }
                    Err(error) => {
                        self.overlay.set_status(format!("EXPORT FAILED: {error}"));
                        log::warn!("diagnostics export failed: {error:#}");
                    }
                }
            }
            OverlayAction::PreviewDiagnosticSubmission => {
                self.diagnostic_report = None;
                self.overlay.clear_diagnostic_preview();
                let Some(destination) = self.settings.diagnostic_report_url.as_deref() else {
                    self.overlay
                        .set_status("REPORT DESTINATION IS NOT CONFIGURED");
                    return;
                };
                match diagnostics::prepare(destination, &self.settings, &self.snapshot) {
                    Ok(report) => {
                        self.overlay.mark_diagnostic_preview_ready();
                        self.overlay.set_status(format!(
                            "PREVIEW: {}  DESTINATION: {}",
                            report.path().display(),
                            report.destination()
                        ));
                        self.diagnostic_report = Some(report);
                    }
                    Err(error) => self.overlay.set_status(format!("PREVIEW FAILED: {error}")),
                }
            }
            OverlayAction::SubmitDiagnostics => {
                let Some(report) = self.diagnostic_report.take() else {
                    self.overlay
                        .set_status("PREVIEW THE REPORT BEFORE SUBMITTING");
                    return;
                };
                self.overlay.set_status("SUBMITTING PREVIEWED REPORT...");
                self.start_operation(move || {
                    OperationResult::DiagnosticsSubmitted(
                        diagnostics::submit(report).map_err(|error| format!("{error:#}")),
                    )
                });
            }
            OverlayAction::CheckUpdates => {
                match (
                    self.settings.update_feed_url.clone(),
                    self.settings.update_public_key.clone(),
                ) {
                    (Some(feed), Some(key)) => {
                        self.overlay.set_status("CHECKING SIGNED UPDATE FEED...");
                        self.start_operation(move || {
                            OperationResult::UpdateChecked(
                                update::check(&feed, &key).map_err(|error| format!("{error:#}")),
                            )
                        });
                    }
                    _ => self.overlay.set_status("UPDATE FEED NOT CONFIGURED"),
                }
            }
            OverlayAction::StageUpdate => {
                if let Some(manifest) = self.available_update.clone() {
                    self.overlay.set_status("DOWNLOADING VERIFIED UPDATE...");
                    self.start_operation(move || {
                        OperationResult::UpdateStaged(
                            update::stage(&manifest).map_err(|error| format!("{error:#}")),
                        )
                    });
                } else {
                    self.overlay
                        .set_status("CHECK FOR AN UPDATE BEFORE STAGING");
                }
            }
            OverlayAction::InstallUpdate => {
                if let Some(manifest) = self.available_update.as_ref() {
                    match update::install_staged(manifest) {
                        Ok(()) => self
                            .overlay
                            .set_status("INSTALLER OPENED; FOLLOW SYSTEM CONFIRMATION"),
                        Err(error) => {
                            self.overlay.set_status(format!("INSTALL FAILED: {error}"));
                            log::warn!("update installation handoff failed: {error:#}");
                        }
                    }
                } else {
                    self.overlay.set_status("CHECK AND STAGE AN UPDATE FIRST");
                }
            }
        }
    }

    fn handle_pointer_press(&mut self, x: f64, y: f64) {
        self.last_interaction = Instant::now();
        let Some(window) = self.window.as_ref() else {
            return;
        };
        let size = window.inner_size();
        let width = f64::from(size.width);
        let height = f64::from(size.height);
        if !self.overlay.open {
            let corner = width.min(height) * 0.16;
            if x >= width - corner && y <= corner {
                self.overlay.toggle();
            }
            return;
        }

        let panel_w = width * 0.72;
        let panel_h = height * 0.72;
        let panel_left = (width - panel_w) / 2.0;
        let panel_top = (height - panel_h) / 2.0;
        if x < panel_left || x > panel_left + panel_w || y < panel_top || y > panel_top + panel_h {
            self.close_overlay();
            return;
        }
        let item_top = panel_top + panel_h * 0.20;
        let row_height = panel_h * 0.0756;
        if y >= item_top {
            let index = ((y - item_top) / row_height) as usize;
            self.overlay
                .select_item(index, &self.settings, &self.snapshot);
            let action = self.overlay.activate(&mut self.settings, &self.snapshot);
            self.handle_overlay_action(action);
        }
    }

    fn save_settings(&mut self) {
        // Registry sync spawns reg.exe; only pay that when the registration
        // actually changed, not on every settings save (saves happen on every
        // close/ESC and must stay instant — the UI thread waits on this).
        if self.synced_start_with_system != Some(self.settings.start_with_system) {
            match startup::sync(self.settings.start_with_system) {
                Ok(()) => self.synced_start_with_system = Some(self.settings.start_with_system),
                Err(error) => {
                    log::warn!("could not update start-with-system registration: {error:#}");
                }
            }
        }
        if let Err(error) = self.settings.save() {
            log::warn!("could not save settings: {error:#}");
        }
    }

    fn poll_automatic_update(&mut self) {
        let Some(receiver) = self.update_rx.as_ref() else {
            return;
        };
        match receiver.try_recv() {
            Ok(Ok(manifest)) => {
                self.overlay.set_status(format!(
                    "UPDATE {}: {}",
                    manifest.version, manifest.release_notes
                ));
                log::info!("verified update {} is available", manifest.version);
                self.available_update = Some(manifest);
                self.update_rx = None;
            }
            Ok(Err(error)) => {
                self.overlay
                    .set_status(format!("UPDATE CHECK FAILED: {error}"));
                log::warn!("automatic update check failed: {error}");
                self.update_rx = None;
            }
            Err(mpsc::TryRecvError::Disconnected) => self.update_rx = None,
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }

    fn start_operation(&mut self, operation: impl FnOnce() -> OperationResult + Send + 'static) {
        if self.operation_rx.is_some() {
            self.overlay
                .set_status("WAIT FOR THE CURRENT BACKGROUND OPERATION");
            return;
        }
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = sender.send(operation());
        });
        self.operation_rx = Some(receiver);
    }

    fn poll_operation(&mut self) {
        let Some(receiver) = self.operation_rx.as_ref() else {
            return;
        };
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.overlay.set_status("BACKGROUND OPERATION DISCONNECTED");
                self.operation_rx = None;
                return;
            }
        };
        self.operation_rx = None;
        match result {
            OperationResult::UpdateChecked(Ok(manifest)) => {
                self.overlay
                    .set_status(format!("VERIFIED UPDATE {}", manifest.version));
                self.available_update = Some(manifest);
            }
            OperationResult::UpdateChecked(Err(error)) => {
                self.overlay.set_status(format!("CHECK FAILED: {error}"));
            }
            OperationResult::UpdateStaged(Ok(path)) => {
                self.overlay
                    .set_status(format!("STAGED: {}", path.display()));
            }
            OperationResult::UpdateStaged(Err(error)) => {
                self.overlay.set_status(format!("STAGE FAILED: {error}"));
            }
            OperationResult::DiagnosticsSubmitted(Ok(())) => {
                self.overlay.set_status("DIAGNOSTIC REPORT SUBMITTED");
            }
            OperationResult::DiagnosticsSubmitted(Err(error)) => {
                self.overlay
                    .set_status(format!("REPORT SUBMISSION FAILED: {error}"));
            }
        }
    }
}

/// Releases pages that were only touched during GPU/driver initialization.
/// DX12 user-mode driver setup commits tens of megabytes that the steady-state
/// dashboard never touches again; Windows pages back in anything still needed.
#[cfg(windows)]
fn release_startup_working_set() {
    use windows::Win32::System::ProcessStatus::K32EmptyWorkingSet;
    use windows::Win32::System::Threading::GetCurrentProcess;
    unsafe {
        let _ = K32EmptyWorkingSet(GetCurrentProcess());
    }
}

#[cfg(not(windows))]
fn release_startup_working_set() {}

enum OperationResult {
    UpdateChecked(Result<update::UpdateManifest, String>),
    UpdateStaged(Result<PathBuf, String>),
    DiagnosticsSubmitted(Result<(), String>),
}

fn automatic_update_check(
    settings: &Settings,
) -> Option<mpsc::Receiver<Result<update::UpdateManifest, String>>> {
    if !settings.check_updates {
        return None;
    }
    let feed = settings.update_feed_url.clone()?;
    let key = settings.update_public_key.clone()?;
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let result = update::check(&feed, &key).map_err(|error| format!("{error:#}"));
        let _ = sender.send(result);
    });
    Some(receiver)
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(window) = self.window.as_ref() {
            if self.presenter.is_none() {
                match Presenter::new(window.clone(), self.settings.scanlines) {
                    Ok(presenter) => self.presenter = Some(presenter),
                    Err(error) => log::warn!("GPU recovery failed: {error}"),
                }
            }
            return;
        }
        let window = self.build_window(event_loop);
        match Presenter::new(window.clone(), self.settings.scanlines) {
            Ok(presenter) => self.presenter = Some(presenter),
            Err(error) => {
                log::error!("GPU init failed: {error}");
                event_loop.exit();
                return;
            }
        }
        let size = window.inner_size();
        self.window = Some(window);
        if self.overlay.open {
            self.egui_overlay = self.window.as_ref().map(|window| EguiOverlay::new(window));
        }
        if self.tray.is_none() {
            match TrayController::new() {
                Ok(tray) => self.tray = Some(tray),
                Err(error) => log::warn!("system tray unavailable: {error:#}"),
            }
        }
        self.rescale_scene(size.width, size.height);
    }

    fn suspended(&mut self, _event_loop: &ActiveEventLoop) {
        self.presenter = None;
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let egui_consumed = match (self.egui_overlay.as_mut(), self.window.as_ref()) {
            (Some(egui), Some(window)) => egui.on_window_event(window, &event),
            _ => false,
        };
        // Any real event (not a paint or bare cursor move) should force one
        // repaint so interaction stays responsive under the idle-skip.
        if !matches!(
            event,
            WindowEvent::RedrawRequested | WindowEvent::CursorMoved { .. }
        ) {
            self.dirty = true;
        }
        match event {
            WindowEvent::CloseRequested => self.retire_to_tray(event_loop),
            WindowEvent::Resized(size) => {
                if let Some(presenter) = self.presenter.as_mut() {
                    presenter.resize(size.width, size.height);
                }
                self.rescale_scene(size.width, size.height);
            }
            WindowEvent::RedrawRequested => self.redraw(),
            WindowEvent::Occluded(occluded) => self.occluded = occluded,
            WindowEvent::CursorMoved { position, .. } => {
                self.last_interaction = Instant::now();
                self.pointer = (position.x, position.y);
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } if !egui_consumed => {
                self.handle_pointer_press(self.pointer.0, self.pointer.1);
            }
            WindowEvent::Touch(touch) if touch.phase == TouchPhase::Started && !egui_consumed => {
                self.handle_pointer_press(touch.location.x, touch.location.y);
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                self.last_interaction = Instant::now();
                match event.logical_key {
                    Key::Named(NamedKey::Escape) => {
                        // ESC backs out one level: overlay -> fullscreen ->
                        // tray. It never exits the app; Quit lives in the tray.
                        if self.overlay.open {
                            self.close_overlay();
                        } else if self.fullscreen {
                            self.toggle_fullscreen();
                        } else {
                            self.retire_to_tray(event_loop);
                        }
                    }
                    Key::Named(NamedKey::F11) => self.toggle_fullscreen(),
                    Key::Named(NamedKey::Tab) => self.overlay.toggle(),
                    Key::Named(NamedKey::ArrowDown) if self.overlay.open => {
                        self.overlay.next_item(&self.settings, &self.snapshot);
                    }
                    Key::Named(NamedKey::ArrowUp) if self.overlay.open => {
                        self.overlay.previous_item(&self.settings, &self.snapshot);
                    }
                    Key::Named(NamedKey::ArrowRight) if self.overlay.open => {
                        self.overlay.adjust(1, &mut self.settings, &self.snapshot);
                    }
                    Key::Named(NamedKey::ArrowLeft) if self.overlay.open => {
                        self.overlay.adjust(-1, &mut self.settings, &self.snapshot);
                    }
                    Key::Named(NamedKey::PageDown) if self.overlay.open => {
                        self.overlay.next_page();
                    }
                    Key::Named(NamedKey::PageUp) if self.overlay.open => {
                        self.overlay.previous_page();
                    }
                    Key::Named(NamedKey::Enter) if self.overlay.open => {
                        let action = self.overlay.activate(&mut self.settings, &self.snapshot);
                        self.handle_overlay_action(action);
                    }
                    Key::Character(ref value) if value.eq_ignore_ascii_case("o") => {
                        if self.overlay.open {
                            self.close_overlay();
                        } else {
                            self.overlay.toggle();
                        }
                    }
                    Key::Character(ref value) if value.eq_ignore_ascii_case("g") => {
                        self.settings.mode = match self.settings.mode {
                            Mode::Instant => Mode::Graph,
                            Mode::Graph => Mode::Instant,
                        };
                    }
                    Key::Character(ref value) if value.eq_ignore_ascii_case("s") => {
                        self.toggle_skin();
                    }
                    // Hidden easter egg: segmented equalizer rows in Graph mode.
                    Key::Character(ref value) if value.eq_ignore_ascii_case("e") => {
                        self.equalizer_egg = !self.equalizer_egg;
                    }
                    Key::Character(ref value) if value.eq_ignore_ascii_case("n") => {
                        self.select_next_gpu();
                    }
                    Key::Character(ref value) if value.eq_ignore_ascii_case("f") => {
                        self.toggle_fullscreen();
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.poll_automatic_update();
        self.poll_operation();
        // Keep sensors and the companion stream alive even when the window is
        // hidden in the tray (hidden windows stop receiving redraws).
        self.ingest_sensors();
        // When a phone takes over as the display, the dashboard retires to the
        // background: window hides, tray stays clickable, stream keeps going.
        // It comes back on its own when the phone leaves.
        let linked = self.companion.client_count() > 0;
        if linked != self.companion_linked {
            log::info!(
                "companion edge: linked={linked} overlay={} visible={:?}",
                self.overlay.open,
                self.window.as_ref().map(|w| w.is_visible())
            );
            self.companion_linked = linked;
            if let Some(window) = self.window.as_ref() {
                if linked {
                    // A phone that was already attached links within the first
                    // second of launch — hiding then makes starting the app
                    // look like nothing happened. The user launched it to see
                    // it: keep the dashboard up and only retire on links that
                    // arrive after the launch grace.
                    const LAUNCH_GRACE: Duration = Duration::from_secs(10);
                    if self.start.elapsed() < LAUNCH_GRACE {
                        log::info!("companion linked during launch: dashboard stays up");
                    }
                    // Retire whenever the settings overlay isn't open. (The
                    // guided first-run setup opens the overlay automatically,
                    // so that case is covered — gating on first_run_complete
                    // here would dead-lock auto-hide on fresh installs where
                    // the user never toggles the overlay at all.)
                    else if !self.overlay.open && window.is_visible().unwrap_or(true) {
                        log::info!("companion linked: dashboard retires to the tray");
                        window.set_visible(false);
                        self.auto_hidden = true;
                    }
                } else if self.auto_hidden {
                    log::info!("companion left: dashboard returns to the screen");
                    window.set_visible(true);
                    self.auto_hidden = false;
                    self.dirty = true;
                }
            }
        }
        // USB companion auto-attach runs on a dedicated background thread (see
        // AdbBridge::start_auto); it must never touch the UI thread because adb
        // calls can block. Nothing adb-related happens here.
        if !self.working_set_trimmed && self.start.elapsed() >= Duration::from_secs(15) {
            self.working_set_trimmed = true;
            release_startup_working_set();
        }
        let monitor_count = event_loop.available_monitors().count().max(1);
        if self.settings.display_index >= monitor_count {
            self.settings.display_index = 0;
        }
        // Skip display placement while the window is hidden (tray): a hidden
        // window has no current monitor, which reads as "wrong display", and
        // set_fullscreen would SHOW it — un-hiding tray-minimized launches.
        // The next tick after the window is shown places it correctly.
        if self.config.debug_window.is_none()
            && self
                .window
                .as_ref()
                .is_some_and(|window| window.is_visible().unwrap_or(true))
            && (self.applied_display_index != self.settings.display_index
                || self
                    .window
                    .as_ref()
                    .is_some_and(|window| match window.current_monitor() {
                        Some(monitor) => event_loop
                            .available_monitors()
                            .nth(self.settings.display_index)
                            .is_some_and(|selected| selected.name() != monitor.name()),
                        None => true,
                    }))
        {
            if let (Some(window), Some(monitor)) = (
                self.window.as_ref(),
                event_loop
                    .available_monitors()
                    .nth(self.settings.display_index)
                    .or_else(|| event_loop.primary_monitor()),
            ) {
                window.set_fullscreen(Some(Fullscreen::Borderless(Some(monitor))));
                self.applied_display_index = self.settings.display_index;
            }
        }
        if let Some(action) = self.tray.as_ref().and_then(TrayController::poll) {
            match action {
                TrayAction::ToggleDashboard => {
                    if let Some(window) = self.window.as_ref() {
                        let show = !window.is_visible().unwrap_or(true);
                        window.set_visible(show);
                        if show {
                            self.dirty = true;
                        }
                        // The user took control of visibility; don't fight them
                        // when the companion link changes later.
                        self.auto_hidden = false;
                    }
                }
                TrayAction::OpenSettings => {
                    self.overlay.open();
                    if let Some(window) = self.window.as_ref() {
                        window.set_visible(true);
                        window.focus_window();
                        self.auto_hidden = false;
                        self.dirty = true;
                    }
                }
                TrayAction::Quit => {
                    self.save_settings();
                    event_loop.exit();
                }
            }
        }
        if self.presenter.is_none() && Instant::now() >= self.presenter_retry_at {
            if let Some(window) = self.window.as_ref() {
                // Presenter::new blocks the UI thread (adapter/device requests).
                // While a reset driver keeps refusing, back-to-back retries
                // would freeze the app — space them out instead.
                match Presenter::new(window.clone(), self.settings.scanlines) {
                    Ok(presenter) => {
                        self.presenter = Some(presenter);
                        // A fresh swapchain must be painted, not idle-skipped.
                        self.dirty = true;
                        log::info!("GPU presenter rebuilt");
                    }
                    Err(error) => {
                        log::warn!("GPU presenter not ready (retrying in 2s): {error}");
                        self.presenter_retry_at = Instant::now() + Duration::from_secs(2);
                    }
                }
            }
        }
        // Request a redraw only when the frame deadline passes — calling it every
        // iteration keeps a redraw permanently pending and defeats WaitUntil,
        // busy-spinning the loop (the old code was throttled only by present()'s
        // vsync, which the idle-skip removes). When the last frame was skipped
        // (idle), poll at ~15 FPS to catch the next change; otherwise run at the
        // frame rate.
        let now = Instant::now();
        if now >= self.next_frame {
            let interval = if self.occluded {
                Duration::from_millis(200)
            } else if self.rendering {
                // Graph mode repaints every frame for the scrolling trace; cap it
                // at ~30 FPS so an always-on graph view is not a full core.
                if matches!(self.layout(), Layout::Graph) {
                    self.frame_interval.max(Duration::from_millis(33))
                } else {
                    self.frame_interval
                }
            } else {
                Duration::from_millis(66)
            };
            self.next_frame = now + interval;
            if let Some(window) = self.window.as_ref() {
                window.request_redraw();
            }
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(self.next_frame));
    }
}

fn init_logging() {
    let mut builder =
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"));
    // Release builds hide the console (GUI subsystem), so stderr goes nowhere;
    // write the log to %APPDATA%\Ampy\ampy.log instead (truncated each run).
    // Debug builds keep stderr for `cargo run`.
    #[cfg(not(debug_assertions))]
    if let Some(path) = settings::log_path() {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(file) = std::fs::File::create(&path) {
            builder.target(env_logger::Target::Pipe(Box::new(file)));
        }
    }
    builder.init();
}

fn main() -> anyhow::Result<()> {
    init_logging();
    let config = Config::parse();
    let settings = Settings::load();

    // The driver's read-only device is readable without elevation, so the app
    // reads CPU temperature unprivileged. When the app does happen to run
    // elevated, make sure the installed driver service is running (helps
    // demand-start installs); the device-ACL relaxation means no UAC otherwise.
    if elevation::is_elevated() {
        elevation::ensure_driver_service_running();
    }

    let event_loop = EventLoop::new()?;
    event_loop.set_control_flow(ControlFlow::Poll);
    event_loop.run_app(&mut App::new(config, settings))?;
    Ok(())
}
