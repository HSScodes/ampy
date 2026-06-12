//! Ampy companion display.
//!
//! Runs on a USB-tethered phone (or any second screen): receives live hardware
//! snapshots from the PC over the loopback tunnel and renders the exact same
//! dashboard as the desktop app by reusing [`ampy_ui::Scene`]. The same code
//! builds a desktop binary (for testing the pipeline) and an Android shared
//! library loaded by a native activity.

#[cfg(target_os = "android")]
mod android_ui;
mod net;
mod render;

use ampy_ui::{AmpyMood, History, Palette, Scene, SkinKind};
use net::SnapshotReceiver;
use render::Presenter;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

fn scene_size(win_w: u32, win_h: u32) -> (u32, u32) {
    // The dashboard renders in software (tiny-skia), so cost scales with pixel
    // count. Rendering a phone panel at full native resolution saturates a core
    // and starves the network thread (the mirror lags). Cap the render and let
    // the GPU blit upscale it — the dashboard is large text/bars, so the
    // softening is minor while the render gets ~2x cheaper.
    const MAX_SIDE: u32 = 1600;
    let (w, h) = (win_w.max(1), win_h.max(1));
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

/// UTC wall clock as `HH:MM`. The companion has no timezone database; the PC's
/// readouts are what matter, and the clock is a glance aid.
fn hh_mm() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{:02}:{:02}", (secs / 3600) % 24, (secs / 60) % 60)
}

/// UTC date as `WED - JUN 11` for the hero panel.
fn date_line() -> String {
    let days = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| (d.as_secs() / 86_400) as i64)
        .unwrap_or(0);
    // 1970-01-01 was a Thursday.
    const WEEKDAYS: [&str; 7] = ["THU", "FRI", "SAT", "SUN", "MON", "TUE", "WED"];
    const MONTHS: [&str; 12] = [
        "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
    ];
    let weekday = WEEKDAYS[(days.rem_euclid(7)) as usize];
    // Civil-from-days (Howard Hinnant's algorithm), UTC.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{weekday} - {} {day}", MONTHS[(month - 1) as usize])
}

struct Viewer {
    window: Option<Arc<Window>>,
    presenter: Option<Presenter>,
    scene: Scene,
    skin: SkinKind,
    history: History,
    receiver: SnapshotReceiver,
    last_timestamp: u64,
    last_sample_at: Instant,
    start: Instant,
    next_frame: Instant,
    was_connected: bool,
    greet_started: Option<Instant>,
    /// When the link last dropped (greet only replays after a real absence,
    /// so a flaky cable doesn't turn the wave into a tic).
    disconnected_at: Option<Instant>,
    /// Start of the current calm stretch (link down, or every load quiet).
    /// Long calm triggers the deep OLED dim.
    calm_since: Option<Instant>,
}

impl Viewer {
    fn new() -> Self {
        Self {
            window: None,
            presenter: None,
            scene: Scene::new(1280, 720, Palette::new(SkinKind::Classic)),
            skin: SkinKind::Classic,
            history: History::new(240),
            receiver: SnapshotReceiver::start(),
            last_timestamp: 0,
            last_sample_at: Instant::now(),
            next_frame: Instant::now(),
            start: Instant::now(),
            was_connected: false,
            greet_started: None,
            disconnected_at: None,
            calm_since: None,
        }
    }

    fn rescale(&mut self, win_w: u32, win_h: u32) {
        let (w, h) = scene_size(win_w, win_h);
        if w != self.scene.width() || h != self.scene.height() {
            self.scene = Scene::new(w, h, Palette::new(self.skin));
        }
    }

    fn render(&mut self) {
        let frame = self.receiver.latest();
        // Mirror the PC's skin: rebuild the scene's palette when it changes.
        if frame.skin != self.skin {
            self.skin = frame.skin;
            self.scene = Scene::new(
                self.scene.width(),
                self.scene.height(),
                Palette::new(self.skin),
            );
        }
        if frame.snapshot.system.timestamp_ms != self.last_timestamp {
            self.last_timestamp = frame.snapshot.system.timestamp_ms;
            self.history.push(&frame.snapshot);
            self.last_sample_at = Instant::now();
        }
        // The PC's options carry the look (thresholds, modules, units, footer);
        // recompute the time-based fields locally so motion stays smooth here.
        let mut options = frame.options.clone();
        let interval = options.polling_ms.max(1) as f32 / 1000.0;
        options.scroll_phase = if options.reduced_motion {
            1.0
        } else {
            (self.last_sample_at.elapsed().as_secs_f32() / interval).clamp(0.0, 1.0)
        };
        options.animation_phase = self.start.elapsed().as_secs_f32() * 4.0;
        let connected = self.receiver.is_connected();
        // Wave hello when the PC link appears — but only after a real absence
        // (first connect, or >=60 s offline), not on flaky-cable blips.
        if connected && !self.was_connected {
            let away = self
                .disconnected_at
                .map_or(f32::INFINITY, |at| at.elapsed().as_secs_f32());
            if away >= 60.0 {
                self.greet_started = Some(Instant::now());
            }
        }
        if !connected && self.was_connected {
            self.disconnected_at = Some(Instant::now());
        }
        self.was_connected = connected;
        let greeting = self
            .greet_started
            .map(|at| at.elapsed().as_secs_f32())
            .filter(|elapsed| *elapsed < 1.5);
        // While disconnected the scene draws its own "arrive by USB" curtain;
        // the only override needed here is the hello wave on link-up.
        let ampy: Option<(AmpyMood, f32)> =
            greeting.filter(|_| connected).map(|t| (AmpyMood::Greet, t));
        let clock = if connected { hh_mm() } else { "--:--".to_owned() };
        // OLED anti-burn-in: walk the whole scene around a +/-3 px ring,
        // one step per minute (a wider orbit than the desktop CRT shift —
        // this surface is an always-on AMOLED).
        const SHIFTS: [(f32, f32); 8] = [
            (0.0, 0.0),
            (3.0, 0.0),
            (3.0, 3.0),
            (0.0, 3.0),
            (-3.0, 3.0),
            (-3.0, 0.0),
            (-3.0, -3.0),
            (0.0, -3.0),
        ];
        let shift = SHIFTS[(self.start.elapsed().as_secs() / 60) as usize % SHIFTS.len()];
        self.scene.set_pixel_shift(shift.0, shift.1);
        self.scene.render_companion(
            frame.layout,
            &frame.snapshot,
            &frame.snapshot,
            &self.history,
            &clock,
            &date_line(),
            connected,
            ampy,
            None,
            &options,
        );
        // OLED luminance care: a constant, slow brightness breath (~17 s
        // cycle, <=4%) so static chrome never holds one level, plus a deep
        // dim that fades in after five quiet minutes (everything idle or the
        // link down) and lifts instantly on activity.
        let s = &frame.snapshot;
        let gpu = s.selected_gpu();
        let quiet = s.cpu.utilization_percent < 8.0
            && s.memory.utilization_percent < 8.0
            && gpu.and_then(|g| g.utilization_percent).unwrap_or(0.0) < 8.0;
        if !connected || quiet {
            self.calm_since.get_or_insert_with(Instant::now);
        } else {
            self.calm_since = None;
        }
        let calm_secs = self
            .calm_since
            .map_or(0.0, |at| at.elapsed().as_secs_f32());
        let deep = ((calm_secs - 300.0) / 10.0).clamp(0.0, 1.0) * 0.5;
        let t = self.start.elapsed().as_secs_f32();
        let breath = 0.02 + 0.02 * (t * std::f32::consts::TAU / 17.0).sin();
        self.scene.dim(breath + deep);
        if let Some(presenter) = self.presenter.as_mut() {
            presenter.present(self.scene.data(), self.scene.width(), self.scene.height());
        }
    }
}

impl ApplicationHandler for Viewer {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let attrs = Window::default_attributes().with_title("Ampy Companion");
        let Ok(window) = event_loop.create_window(attrs) else {
            return;
        };
        let window = Arc::new(window);
        let size = window.inner_size();
        self.presenter = Presenter::new(window.clone());
        self.rescale(size.width, size.height);
        self.window = Some(window);
    }

    fn suspended(&mut self, _event_loop: &ActiveEventLoop) {
        // Drop GPU resources when backgrounded (Android lifecycle).
        self.presenter = None;
        self.window = None;
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let Some(presenter) = self.presenter.as_mut() {
                    presenter.resize(size.width, size.height);
                }
                self.rescale(size.width, size.height);
            }
            WindowEvent::RedrawRequested => self.render(),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // Gate the redraw on a ~30 FPS deadline. Requesting a redraw every
        // iteration keeps one permanently pending, which (with vsync present)
        // renders at the panel's full refresh in software — saturating the CPU
        // and starving the network receiver so frames back up and the mirror
        // lags. Gating frees the core for the receiver and keeps latency low.
        let now = Instant::now();
        if now >= self.next_frame {
            self.next_frame = now + Duration::from_millis(33);
            if let Some(window) = self.window.as_ref() {
                window.request_redraw();
            }
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(self.next_frame));
    }
}

fn launch(event_loop: EventLoop<()>) {
    let mut viewer = Viewer::new();
    let _ = event_loop.run_app(&mut viewer);
}

/// Desktop entry point: connect to the local PC server and render.
#[cfg(not(target_os = "android"))]
pub fn run() {
    let event_loop = EventLoop::new().expect("create event loop");
    launch(event_loop);
}

/// Android entry point — the native activity calls this. Sets up logging and a
/// winit event loop bound to the Android app, then runs the same viewer.
#[cfg(target_os = "android")]
#[no_mangle]
#[allow(improper_ctypes_definitions)] // android-activity's documented entry signature
extern "C" fn android_main(app: android_activity::AndroidApp) {
    use winit::platform::android::EventLoopBuilderExtAndroid;
    android_logger::init_once(
        android_logger::Config::default().with_max_level(log::LevelFilter::Info),
    );
    // Keep the panel awake. Set BEFORE the surface exists so it never
    // invalidates a live surface (doing so mid-run blanks the view).
    android_ui::keep_screen_on(&app);
    let event_loop = match EventLoop::builder().with_android_app(app).build() {
        Ok(event_loop) => event_loop,
        Err(error) => {
            // The OS re-entered android_main in a reused process (activity
            // recreation); a second winit event loop is impossible. Exit so
            // the next launch starts a fresh process instead of crashing.
            log::warn!("event loop unavailable ({error}); recycling process");
            std::process::exit(0);
        }
    };
    launch(event_loop);
}
