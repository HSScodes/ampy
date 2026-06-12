//! Responsive dashboard rendering shared by every Ampy skin.

use crate::ampy::{AmpyMood, AmpySprites};
use crate::font;
use crate::history::History;
use crate::theme::{Palette, SkinKind};
use ampy_sensors::{HardwareSnapshot, SensorStatus};
use tiny_skia::{
    Color, GradientStop, LinearGradient, Paint, PathBuilder, Pixmap, PixmapPaint, Point, Rect,
    SpreadMode, Stroke, Transform,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    Instant,
    /// The preferred startup mode: live traces over instant meters.
    #[default]
    Graph,
}

#[derive(Debug, Clone, Default)]
pub struct OverlayModel {
    pub title: String,
    pub subtitle: String,
    pub items: Vec<String>,
    /// Hover help, parallel to `items` (may be shorter; missing entries show
    /// no tooltip).
    pub help: Vec<String>,
    pub selected: usize,
    pub footer: String,
}

#[derive(Clone, Copy)]
enum Align {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModuleKind {
    Cpu,
    Ram,
    Gpu,
    Vram,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FooterKind {
    Polling,
    History,
    SensorHealth,
    ProcessCount,
}

/// 9x9 pixel glyphs for the footer bar, extracted from the Ampy glyph sheet.
/// `#` cells take the item's text color; `o` cells take the accent color.
type Glyph = [&'static str; 9];

const GLYPH_VIEW: Glyph = [
    "         ",
    "       ##",
    "       ##",
    "    ## ##",
    "    ## ##",
    " ## ## ##",
    " ## ## ##",
    " ## ## ##",
    "#########",
];

const GLYPH_POLL: Glyph = [
    "  #####  ",
    " #    ###",
    "#      # ",
    "#       #",
    "#       #",
    "#       #",
    " #     # ",
    "###    # ",
    "  #####  ",
];

const GLYPH_HISTORY: Glyph = [
    "  #####  ",
    " #     # ",
    "#   #   #",
    "#   #   #",
    "#   ### #",
    "#       #",
    "#       #",
    " #     # ",
    "  #####  ",
];

const GLYPH_SENSORS: Glyph = [
    "#########",
    "#ooooooo#",
    "#oo oooo#",
    "#ooooooo#",
    "#ooooooo#",
    "#########",
    "    #    ",
    "  #####  ",
    "         ",
];

const GLYPH_PROCESSES: Glyph = [
    "#########",
    "#       #",
    "# # ### #",
    "#       #",
    "# # ### #",
    "#       #",
    "# # ### #",
    "#       #",
    "#########",
];

const GLYPH_OVERLAY: Glyph = [
    "  ###### ",
    "  #    # ",
    "###### # ",
    "#    # # ",
    "#    ### ",
    "#    #   ",
    "#    #   ",
    "######   ",
    "         ",
];

/// USB-C link indicator: companion header, and the desktop footer while a
/// companion is mirroring.
const GLYPH_USBC: Glyph = [
    "    #    ",
    "   ###   ",
    "    #    ",
    "#   #   #",
    "##  #  ##",
    " ## # ## ",
    "   ###   ",
    "    #    ",
    "   ###   ",
];

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DashboardOptions {
    pub modules: Vec<ModuleKind>,
    pub cpu_warn: f32,
    pub ram_warn: f32,
    pub gpu_warn: f32,
    pub vram_warn: f32,
    pub temp_warn_c: f32,
    pub temp_critical_c: f32,
    pub imperial_units: bool,
    pub animation_phase: f32,
    pub reduced_motion: bool,
    pub polling_ms: u64,
    pub history_secs: u32,
    pub footer_modules: Vec<FooterKind>,
    /// Fraction (0..=1) of the polling interval elapsed since the newest sample,
    /// used to slide graph traces continuously between samples.
    pub scroll_phase: f32,
    /// Hidden equalizer easter egg: render Graph mode as segmented equalizer
    /// rows instead of area-chart cards.
    pub equalizer_egg: bool,
    /// A companion display is currently mirroring this PC (shows the USB-C
    /// glyph in the desktop footer). Defaults off for older streamed frames.
    #[serde(default)]
    pub companion_link: bool,
}

impl Default for DashboardOptions {
    fn default() -> Self {
        Self {
            modules: vec![
                ModuleKind::Cpu,
                ModuleKind::Ram,
                ModuleKind::Gpu,
                ModuleKind::Vram,
            ],
            cpu_warn: 85.0,
            ram_warn: 90.0,
            gpu_warn: 85.0,
            vram_warn: 90.0,
            temp_warn_c: 75.0,
            temp_critical_c: 85.0,
            imperial_units: false,
            animation_phase: 0.0,
            reduced_motion: false,
            polling_ms: 1_000,
            history_secs: 60,
            footer_modules: vec![
                FooterKind::Polling,
                FooterKind::History,
                FooterKind::SensorHealth,
                FooterKind::ProcessCount,
            ],
            scroll_phase: 1.0,
            equalizer_egg: false,
            companion_link: false,
        }
    }
}

/// Ampy's patrol state, persisted across frames. Scene-local: a resize or
/// skin change rebuilds the scene and simply teleports him home.
struct Patrol {
    pos: (f32, f32),
    last_t: f32,
    seeded: bool,
    /// Horizontal facing from the last walk segment (drives the gait strip).
    facing_left: bool,
    /// When Ampy started knocking on the currently alerted card.
    knock_started: Option<f32>,
    /// Which module card the active alert belongs to.
    alert_index: Option<usize>,
}

pub struct Scene {
    pixmap: Pixmap,
    background_strip: Pixmap,
    palette: Palette,
    pixel_shift: (f32, f32),
    icons: Option<crate::assets::ComponentIcons>,
    ampy: AmpySprites,
    patrol: Patrol,
}

impl Scene {
    #[must_use]
    pub fn new(width: u32, height: u32, palette: Palette) -> Self {
        let pixmap = Pixmap::new(width.max(1), height.max(1)).expect("valid pixmap size");
        let background_strip = background_strip(palette);
        let icons = Some(crate::assets::ComponentIcons::load(palette.skin));
        Self {
            pixmap,
            background_strip,
            palette,
            pixel_shift: (0.0, 0.0),
            icons,
            ampy: AmpySprites::load(palette.skin),
            patrol: Patrol {
                pos: (0.0, 0.0),
                last_t: 0.0,
                seeded: false,
                facing_left: false,
                knock_started: None,
                alert_index: None,
            },
        }
    }

    #[must_use]
    pub fn width(&self) -> u32 {
        self.pixmap.width()
    }

    #[must_use]
    pub fn height(&self) -> u32 {
        self.pixmap.height()
    }

    #[must_use]
    pub fn data(&self) -> &[u8] {
        self.pixmap.data()
    }

    pub fn set_pixel_shift(&mut self, x: f32, y: f32) {
        self.pixel_shift = (x.clamp(-4.0, 4.0), y.clamp(-4.0, 4.0));
    }

    /// Darkens the finished frame by `amount` (0..=1). OLED care on the
    /// companion: a slow luminance breath runs constantly and a deep dim kicks
    /// in after long calm, so static chrome never holds one brightness.
    pub fn dim(&mut self, amount: f32) {
        let amount = amount.clamp(0.0, 1.0);
        if amount <= 0.0 {
            return;
        }
        if let Some(full) =
            Rect::from_xywh(0.0, 0.0, self.width() as f32, self.height() as f32)
        {
            let Some(shade) = Color::from_rgba(0.0, 0.0, 0.0, amount) else {
                return;
            };
            self.fill(full, shade);
        }
    }

    /// Renders one frame. `motion` is the eased full-frame-rate snapshot that
    /// drives meters and graph traces; `numbers` is the readability-throttled
    /// snapshot that drives every textual value.
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        layout: Layout,
        motion: &HardwareSnapshot,
        numbers: &HardwareSnapshot,
        history: &History,
        clock: &str,
        options: &DashboardOptions,
        overlay: Option<&OverlayModel>,
    ) {
        self.pixmap.fill(self.palette.bg);
        let w = self.width() as f32;
        let h = self.height() as f32;
        if self.palette.skin != SkinKind::Classic {
            self.pixmap.draw_pixmap(
                0,
                0,
                self.background_strip.as_ref(),
                &PixmapPaint::default(),
                Transform::from_scale(w, h / self.background_strip.height() as f32),
                None,
            );
            self.skin_horizon(w, h);
        }
        let margin = (w.min(h) * 0.035).clamp(12.0, 52.0);
        // Ampy98 reserves a strip at the top for its window title bar.
        let chrome_top = if self.palette.skin == SkinKind::Ampy98 {
            (h * 0.05).clamp(18.0, 46.0)
        } else {
            0.0
        };
        let area = Rect::from_xywh(
            margin + self.pixel_shift.0,
            margin + chrome_top + self.pixel_shift.1,
            w - margin * 2.0,
            h - margin * 2.0 - chrome_top,
        )
        .expect("positive dashboard area");

        self.header(area, numbers, clock, options);
        let header_h = area.height() * 0.115;
        let footer_h = area.height() * 0.075;
        let content = Rect::from_xywh(
            area.left(),
            area.top() + header_h,
            area.width(),
            area.height() - header_h - footer_h,
        )
        .expect("positive content area");
        match layout {
            Layout::Instant => self.instant(content, motion, numbers, history, options),
            Layout::Graph => self.graph(content, motion, numbers, history, options),
        }
        let mode = match layout {
            Layout::Instant => "INSTANT",
            Layout::Graph => "GRAPH",
        };
        self.footer(area, numbers, mode, options);
        self.patrol_ampy(area, content, numbers, history, options);
        if let Some(overlay) = overlay {
            self.overlay(area, overlay);
        }
    }

    /// Ampy's patrol pass, drawn over the finished dashboard. He docks at the
    /// left of the title; when a module goes critical he hurries to that card,
    /// panics with an alert bubble, and the card gets outlined. Otherwise he
    /// ambles out to inspect a card every half minute.
    fn patrol_ampy(
        &mut self,
        area: Rect,
        content: Rect,
        numbers: &HardwareSnapshot,
        history: &History,
        options: &DashboardOptions,
    ) {
        let header_px = (area.height() * 0.09 * 0.62).max(15.0);
        let size = header_px * 1.5;
        let dock = (area.left(), area.top() - header_px * 0.18);
        let modules = select_modules(
            &build_modules(numbers, numbers, history, options),
            &options.modules,
        );
        let cols = grid_columns(content.width(), content.height());
        let card_anchor = |index: usize| {
            let card = grid_rect(content, cols, modules.len(), index);
            (
                card.left() + (card.width() - size) / 2.0,
                card.top() + card.height() * 0.58 - size / 2.0,
            )
        };
        let alert = modules.iter().enumerate().find_map(|(index, module)| {
            if module.status == SensorStatus::Unavailable {
                return None;
            }
            if module.temp.is_some_and(|t| t >= options.temp_critical_c) {
                Some((index, format!("{} OVERHEATING!", module.label)))
            } else if module.value >= 95.0 {
                Some((index, format!("{} OVERLOAD!", module.label)))
            } else {
                None
            }
        });
        let t = options.animation_phase / 4.0;
        let (target, base_mood, bubble) = if let Some((index, text)) = alert {
            let card = grid_rect(content, cols, modules.len(), index);
            self.stroke(
                card,
                self.palette.critical,
                (self.height() as f32 / 240.0).max(2.0),
            );
            (card_anchor(index), AmpyMood::Panic, Some((index, text)))
        } else if !options.reduced_motion
            && !options.equalizer_egg
            && !modules.is_empty()
            && t % 30.0 < 5.0
        {
            // Routine rounds: every 30 s spend a few seconds on the next card.
            // Skipped in the equalizer easter egg, whose row layout doesn't
            // match the card grid Ampy navigates by.
            (
                card_anchor((t / 30.0) as usize % modules.len()),
                AmpyMood::Idle,
                None,
            )
        } else {
            (dock, self.ampy_mood(numbers, options), None)
        };
        // Walk toward the target (snap with reduced motion or on first frame):
        // constant speed, one axis at a time — across first, then up/down —
        // like pacing the card edges rather than flying point-to-point.
        let dt = (t - self.patrol.last_t).clamp(0.0, 0.25);
        self.patrol.last_t = t;
        if !self.patrol.seeded || options.reduced_motion {
            self.patrol.pos = target;
            self.patrol.seeded = true;
        } else {
            let step = content.width().max(content.height()) * 0.55 * dt;
            let dx = target.0 - self.patrol.pos.0;
            let dy = target.1 - self.patrol.pos.1;
            if dx.abs() > 0.5 {
                self.patrol.pos.0 += dx.signum() * step.min(dx.abs());
                self.patrol.facing_left = dx < 0.0;
            } else if dy.abs() > 0.5 {
                self.patrol.pos.1 += dy.signum() * step.min(dy.abs());
            }
        }
        let (x, y) = self.patrol.pos;
        let walking = (target.0 - x).abs() > 0.5 || (target.1 - y).abs() > 0.5;
        // Mood while underway is the directional gait; on arriving at a
        // troubled card he knocks on it once, then settles into panic.
        let alert_index = bubble.as_ref().map(|(index, _)| *index);
        if alert_index != self.patrol.alert_index {
            self.patrol.alert_index = alert_index;
            self.patrol.knock_started = None;
        }
        let (mood, mood_secs) = if walking && !options.reduced_motion {
            let gait = if self.patrol.facing_left {
                AmpyMood::WalkLeft
            } else {
                AmpyMood::WalkRight
            };
            (gait, t)
        } else if alert_index.is_some() && !options.reduced_motion {
            let started = *self.patrol.knock_started.get_or_insert(t);
            let knocking = t - started < self.ampy.duration(AmpyMood::Knock);
            if knocking {
                (AmpyMood::Knock, t - started)
            } else {
                (base_mood, t)
            }
        } else {
            (base_mood, t)
        };
        // Little footstep hop while underway, synced to the 8 fps gait.
        let bob = if walking && !options.reduced_motion {
            (t * core::f32::consts::PI * 8.0).sin().abs() * size * 0.06
        } else {
            0.0
        };
        self.draw_ampy(x, y - bob, size, mood, mood_secs, options.reduced_motion);
        if let Some((index, text)) = bubble {
            let bpx = (header_px * 0.55).clamp(10.0, 22.0);
            let bw = font::measure(&text, bpx) + bpx * 1.1;
            let bx = (x + size * 0.55).min(area.right() - bw).max(area.left());
            // Top-row cards have no headroom above Ampy: flip the bubble below
            // him with the tail pointing up.
            if index < cols {
                self.speech_bubble(bx, y + size + bpx * 0.9, &text, bpx, true);
            } else {
                self.speech_bubble(bx, (y - bpx * 2.3).max(area.top()), &text, bpx, false);
            }
        }
    }

    /// Renders the companion "living dashboard" (desk-pet) layout, landscape
    /// only by design: the 2x2 card grid parts around Ampy's block-sized
    /// centerpiece column, with the glyph footer below.
    ///
    /// `ampy` overrides the mood/animation clock (e.g. greet on link-up,
    /// sleep while waiting); `None` derives the mood from the snapshot.
    /// `bubble` overrides the speech-bubble line; `None` uses the mood's own.
    #[allow(clippy::too_many_arguments)]
    pub fn render_companion(
        &mut self,
        layout: Layout,
        motion: &HardwareSnapshot,
        numbers: &HardwareSnapshot,
        history: &History,
        clock: &str,
        date: &str,
        link_active: bool,
        ampy: Option<(AmpyMood, f32)>,
        bubble: Option<&str>,
        options: &DashboardOptions,
    ) {
        self.pixmap.fill(self.palette.bg);
        let w = self.width() as f32;
        let h = self.height() as f32;
        if self.palette.skin != SkinKind::Classic {
            self.pixmap.draw_pixmap(
                0,
                0,
                self.background_strip.as_ref(),
                &PixmapPaint::default(),
                Transform::from_scale(w, h / self.background_strip.height() as f32),
                None,
            );
            self.skin_horizon(w, h);
        }
        let margin = (w.min(h) * 0.035).clamp(12.0, 52.0);
        let chrome_top = if self.palette.skin == SkinKind::Ampy98 {
            (h * 0.05).clamp(18.0, 46.0)
        } else {
            0.0
        };
        let area = Rect::from_xywh(
            margin + self.pixel_shift.0,
            margin + chrome_top + self.pixel_shift.1,
            w - margin * 2.0,
            h - margin * 2.0 - chrome_top,
        )
        .expect("positive companion area");

        let (mood, mood_secs) = ampy.unwrap_or_else(|| {
            (
                self.ampy_mood(numbers, options),
                options.animation_phase / 4.0,
            )
        });
        let header_h = self.companion_header(area, numbers, link_active);
        let footer_h = area.height() * 0.075;
        let content = Rect::from_xywh(
            area.left(),
            area.top() + header_h,
            area.width(),
            area.height() - header_h - footer_h,
        )
        .expect("positive companion content");
        let gap = (content.width().min(content.height()) * 0.025).max(8.0);
        let modules = select_modules(
            &build_modules(motion, numbers, history, options),
            &options.modules,
        );
        let all_series = [history.cpu(), history.ram(), history.gpu(), history.vram()];
        let series: Vec<&[f32]> = options
            .modules
            .iter()
            .map(|kind| all_series[module_index(*kind)])
            .collect();
        let graphing = layout == Layout::Graph;
        let line = bubble.unwrap_or_else(|| mood.bubble());
        // While unplugged the curtain owns the spotlight: Ampy's home block
        // keeps its chrome and clock but skips the sprite and bubble.
        let ampy_visible = link_active;
        // Centerpiece: the 2x2 grid parts around Ampy's block-sized column.
        let mid_w = content.width() * 0.24;
        let card_w = (content.width() - mid_w - gap * 2.0) / 2.0;
        let rows = modules.len().div_ceil(2).max(1);
        let card_h = (content.height() - gap * (rows - 1) as f32) / rows as f32;
        for (index, module) in modules.iter().enumerate() {
            let x = if index % 2 == 0 {
                content.left()
            } else {
                content.left() + card_w + gap + mid_w + gap
            };
            let y = content.top() + (index / 2) as f32 * (card_h + gap);
            if let Some(card) = Rect::from_xywh(x, y, card_w, card_h) {
                self.module(card, module, graphing.then(|| series[index]), options);
            }
        }
        if let Some(mid) = Rect::from_xywh(
            content.left() + card_w + gap,
            content.top(),
            mid_w,
            content.height(),
        ) {
            self.companion_center(mid, clock, date, mood, mood_secs, line, ampy_visible, options);
        }
        // The mode label already says COMPANION here; the desktop's USB-C
        // link item would just repeat it on this screen.
        let footer_options = DashboardOptions {
            companion_link: false,
            ..options.clone()
        };
        self.footer(area, numbers, "COMPANION", &footer_options);
        if !link_active {
            self.disconnected_curtain(area, options);
        }
    }

    /// Link-down takeover: the dashboard stays visible but softened under a
    /// wash, with the teary disconnected Ampy and a nudge to plug the phone
    /// into the PC.
    fn disconnected_curtain(&mut self, area: Rect, options: &DashboardOptions) {
        // Soften everything rendered so far with a near-opaque wash of the
        // skin background.
        if let Some(wash) = Rect::from_xywh(0.0, 0.0, self.width() as f32, self.height() as f32) {
            let bg = self.palette.bg;
            let soft = Color::from_rgba(bg.red(), bg.green(), bg.blue(), 0.88).unwrap_or(bg);
            self.fill(wash, soft);
        }
        let cx = area.left() + area.width() / 2.0;
        let cy = area.top() + area.height() * 0.42;
        // Pixel-snapped sprite, centered above the message block.
        let target = (area.width().min(area.height()) * 0.42).max(64.0);
        let size = ((target / 32.0).floor().max(1.0)) * 32.0;
        self.draw_ampy(
            cx - size / 2.0,
            cy - size / 2.0,
            size,
            AmpyMood::Disconnected,
            options.animation_phase / 4.0,
            options.reduced_motion,
        );
        let headline = "AMPY NEEDS TO ARRIVE BY USB";
        let sub = "PLUG THIS PHONE INTO YOUR PC TO BRING HIM HOME";
        let px = font::fit_px(headline, area.width() * 0.86, area.height() * 0.045);
        let headline_fg = if self.palette.skin == SkinKind::Ampy98 {
            self.palette.fg
        } else {
            self.palette.fg_bright
        };
        let y = cy + size / 2.0 + px * 0.9;
        let w = font::measure(headline, px);
        self.text(cx - w / 2.0, y, headline, px, headline_fg, Align::Left);
        let sub_px = px * 0.45;
        let sub_w = font::measure(sub, sub_px);
        self.text(
            cx - sub_w / 2.0,
            y + px * 1.35,
            sub,
            sub_px,
            self.palette.fg_dim,
            Align::Left,
        );
    }

    /// Companion header: AMPY lockup with the link/uptime line and the
    /// USB-C glyph on the right. Returns the height consumed.
    fn companion_header(
        &mut self,
        area: Rect,
        snapshot: &HardwareSnapshot,
        link_active: bool,
    ) -> f32 {
        let px = (area.height() * 0.056).min(area.width() * 0.062).max(15.0);
        let header_fg = if self.palette.skin == SkinKind::Ampy98 {
            self.palette.fg
        } else {
            self.palette.fg_bright
        };
        self.text(
            area.left(),
            area.top(),
            "AMPY",
            px,
            header_fg,
            Align::Left,
        );
        let uptime = snapshot
            .system
            .uptime_secs
            .map(format_duration)
            .unwrap_or_else(|| "--".to_owned());
        let sub = format!("PC COMPANION  |  UPTIME {uptime}");
        let sub_px = px * 0.38;
        self.text(
            area.left(),
            area.top() + px * 1.06,
            &sub,
            sub_px,
            self.palette.fg_dim,
            Align::Left,
        );
        // Right side: USB-C glyph centered on the lockup with the link state
        // captioned beneath it, dimmed while the link is down.
        let lockup_h = px * 1.06 + sub_px * font::CAP_RATIO;
        let cell = (px * 0.85 / 9.0).round().max(1.0);
        let color = if link_active {
            self.palette.fg
        } else {
            self.palette.fg_dim
        };
        let caption = if link_active {
            "LINK ACTIVE"
        } else {
            "NO LINK"
        };
        let caption_px = sub_px * 0.85;
        let block_h = cell * 9.0 + caption_px * 1.3;
        let glyph_y = area.top() + ((lockup_h - block_h) / 2.0).max(0.0);
        self.draw_glyph(
            area.right()
                - cell * 9.0
                - (font::measure(caption, caption_px) - cell * 9.0).max(0.0) / 2.0,
            glyph_y,
            cell,
            &GLYPH_USBC,
            color,
            self.palette.accent,
        );
        self.text(
            area.right(),
            glyph_y + cell * 9.0 + caption_px * 0.4,
            caption,
            caption_px,
            color,
            Align::Right,
        );
        let line_y = area.top() + px * 1.06 + sub_px * 1.25;
        if let Some(line) = Rect::from_xywh(area.left(), line_y, area.width(), 2.0) {
            self.fill(line, self.palette.fg);
        }
        line_y - area.top() + (area.height() * 0.014).max(8.0)
    }

    /// Per-skin chrome for Ampy's companion home block.
    fn companion_chrome(&mut self, panel: Rect) {
        match self.palette.skin {
            SkinKind::Ampy98 => {
                self.fill(panel, self.palette.bg);
                self.bevel_sunken(panel);
            }
            _ => {
                self.fill(panel, self.palette.bg_card);
                self.stroke(panel, self.palette.fg, 2.0);
            }
        }
    }

    /// Landscape centerpiece: Ampy's block-sized column between the cards,
    /// with the clock and date up top and his bubble fitted to the width.
    #[allow(clippy::too_many_arguments)]
    fn companion_center(
        &mut self,
        panel: Rect,
        clock: &str,
        date: &str,
        mood: AmpyMood,
        mood_secs: f32,
        bubble: &str,
        ampy_visible: bool,
        options: &DashboardOptions,
    ) {
        self.companion_chrome(panel);
        let pad = (panel.width() * 0.09).max(8.0);
        let header_fg = if self.palette.skin == SkinKind::Ampy98 {
            self.palette.fg
        } else {
            self.palette.fg_bright
        };
        let clock_px = font::fit_px(clock, panel.width() - pad * 2.0, panel.height() * 0.14);
        let cx = panel.left() + panel.width() / 2.0;
        let cw = font::measure(clock, clock_px);
        self.text(
            cx - cw / 2.0,
            panel.top() + pad,
            clock,
            clock_px,
            header_fg,
            Align::Left,
        );
        let date_px = clock_px * 0.38;
        let dw = font::measure(date, date_px);
        self.text(
            cx - dw / 2.0,
            panel.top() + pad + clock_px * 0.95,
            date,
            date_px,
            self.palette.fg_dim,
            Align::Left,
        );
        if !ampy_visible {
            return;
        }
        let target = (panel.width() * 0.72).min(panel.height() * 0.42);
        let size = ((target / 32.0).floor().max(1.0)) * 32.0;
        let cy = panel.top() + panel.height() * 0.62;
        self.draw_ampy(
            cx - size / 2.0,
            cy - size / 2.0,
            size,
            mood,
            mood_secs,
            options.reduced_motion,
        );
        // Bubble above him, type-fitted so it stays inside the column.
        let bpx = font::fit_px(bubble, panel.width() - pad * 2.6, panel.height() * 0.035)
            .clamp(8.0, 20.0);
        let bw = font::measure(bubble, bpx) + bpx * 1.1;
        self.speech_bubble(
            (cx - bw / 2.0).max(panel.left() + pad * 0.5),
            cy - size / 2.0 - bpx * 2.4,
            bubble,
            bpx,
            false,
        );
    }


    /// A retro tooltip-style speech bubble with a stepped tail, anchored at
    /// its top-left corner. The tail points down by default; `tail_up` points
    /// it up instead (for bubbles placed below the speaker).
    fn speech_bubble(&mut self, x: f32, y: f32, text: &str, px: f32, tail_up: bool) {
        if text.is_empty() {
            return;
        }
        let pad = px * 0.55;
        let w = font::measure(text, px) + pad * 2.0;
        let h = px * 1.55;
        let (bg, border, ink) = match self.palette.skin {
            // Classic Ampy98 tooltip: pale yellow, hard black border and text.
            SkinKind::Ampy98 => (
                Color::from_rgba8(255, 255, 200, 255),
                Color::from_rgba8(0, 0, 0, 255),
                Color::from_rgba8(0, 0, 0, 255),
            ),
            _ => (
                self.palette.bg_card,
                self.palette.accent,
                self.palette.fg_bright,
            ),
        };
        let Some(rect) = Rect::from_xywh(x, y, w, h) else {
            return;
        };
        self.fill(rect, bg);
        self.stroke(rect, border, 2.0);
        self.text(
            x + pad,
            y + (h - px * font::CAP_RATIO) / 2.0,
            text,
            px,
            ink,
            Align::Left,
        );
        // Stepped pixel tail pointing toward the speaker.
        let t = (px * 0.18).max(2.0);
        for step in 0..3 {
            let ty = if tail_up {
                rect.top() - t * (step + 1) as f32
            } else {
                rect.bottom() + t * step as f32
            };
            self.fill_line(
                x + pad + t * step as f32,
                ty,
                t * (3 - step) as f32,
                t,
                border,
            );
        }
    }

    fn fill(&mut self, rect: Rect, color: Color) {
        let mut paint = Paint::default();
        paint.set_color(color);
        paint.anti_alias = false;
        self.pixmap
            .fill_rect(rect, &paint, Transform::identity(), None);
    }

    fn stroke(&mut self, rect: Rect, color: Color, width: f32) {
        let mut paint = Paint::default();
        paint.set_color(color);
        paint.anti_alias = false;
        self.pixmap.stroke_path(
            &PathBuilder::from_rect(rect),
            &paint,
            &Stroke {
                width,
                ..Default::default()
            },
            Transform::identity(),
            None,
        );
    }

    fn text(&mut self, x: f32, y: f32, s: &str, px: f32, color: Color, align: Align) -> f32 {
        let width = font::measure(s, px);
        let x = match align {
            Align::Left => x,
            Align::Right => x - width,
        };
        font::draw(&mut self.pixmap, x, y, s, px, color);
        width
    }

    /// Ampy98 bevel thickness in scene pixels (scales with resolution).
    fn bevel(&self) -> f32 {
        (self.height() as f32 / 540.0).round().max(1.0)
    }

    /// Draws a Windows-98 raised 3D border just inside `rect` (white highlight
    /// top/left, gray+black shadow bottom/right). Does not fill the interior.
    fn bevel_raised(&mut self, rect: Rect) {
        let t = self.bevel();
        let (l, top, r, b) = (rect.left(), rect.top(), rect.right(), rect.bottom());
        let white = Color::from_rgba8(255, 255, 255, 255);
        let light = Color::from_rgba8(223, 223, 223, 255);
        let gray = Color::from_rgba8(128, 128, 128, 255);
        let dark = Color::from_rgba8(64, 64, 64, 255);
        // Outer highlight (top/left) and shadow (bottom/right).
        self.fill_line(l, top, rect.width(), t, white);
        self.fill_line(l, top, t, rect.height(), white);
        self.fill_line(l, b - t, rect.width(), t, dark);
        self.fill_line(r - t, top, t, rect.height(), dark);
        // Inner step.
        self.fill_line(l + t, top + t, rect.width() - 2.0 * t, t, light);
        self.fill_line(l + t, top + t, t, rect.height() - 2.0 * t, light);
        self.fill_line(l + t, b - 2.0 * t, rect.width() - 2.0 * t, t, gray);
        self.fill_line(r - 2.0 * t, top + t, t, rect.height() - 2.0 * t, gray);
    }

    /// Draws a Windows-98 sunken 3D border just inside `rect` (gray+black
    /// top/left, white bottom/right). Does not fill the interior.
    fn bevel_sunken(&mut self, rect: Rect) {
        let t = self.bevel();
        let (l, top, r, b) = (rect.left(), rect.top(), rect.right(), rect.bottom());
        let white = Color::from_rgba8(255, 255, 255, 255);
        let gray = Color::from_rgba8(128, 128, 128, 255);
        let dark = Color::from_rgba8(64, 64, 64, 255);
        self.fill_line(l, top, rect.width(), t, gray);
        self.fill_line(l, top, t, rect.height(), gray);
        self.fill_line(l + t, top + t, rect.width() - 2.0 * t, t, dark);
        self.fill_line(l + t, top + t, t, rect.height() - 2.0 * t, dark);
        self.fill_line(l, b - t, rect.width(), t, white);
        self.fill_line(r - t, top, t, rect.height(), white);
    }

    fn fill_line(&mut self, x: f32, y: f32, w: f32, h: f32, color: Color) {
        if let Some(rect) = Rect::from_xywh(x, y, w.max(1.0), h.max(1.0)) {
            self.fill(rect, color);
        }
    }

    fn skin_horizon(&mut self, width: f32, height: f32) {
        match self.palette.skin {
            SkinKind::Ampy98 => {
                // Outer raised window frame around the whole surface.
                if let Some(window) = Rect::from_xywh(0.0, 0.0, width, height) {
                    self.bevel_raised(window);
                }
                let t = self.bevel();
                let inset = t * 3.0;
                let title_h = (height * 0.038).clamp(16.0, 40.0);
                if let Some(title) = Rect::from_xywh(inset, inset, width - inset * 2.0, title_h) {
                    // Active title bar: flat classic navy (no gradient/shine).
                    self.fill(title, Color::from_rgba8(0, 0, 132, 255));
                    let pad = title_h * 0.28;
                    self.text(
                        title.left() + pad,
                        title.top() + title_h * 0.16,
                        "AMPY",
                        title_h * 0.62,
                        Color::from_rgba8(255, 255, 255, 255),
                        Align::Left,
                    );
                    // Min / max / close control buttons (raised beige squares).
                    let btn = title_h * 0.72;
                    let gap = btn * 0.16;
                    for i in 0..3 {
                        let bx = title.right() - (btn + gap) * (i as f32 + 1.0);
                        let by = title.top() + (title_h - btn) / 2.0;
                        if let Some(b) = Rect::from_xywh(bx, by, btn, btn) {
                            self.fill(b, self.palette.bg);
                            self.bevel_raised(b);
                            // Glyph: underscore (min), box (max), X (close).
                            let g = Color::from_rgba8(0, 0, 0, 255);
                            match i {
                                2 => self.fill_line(
                                    bx + btn * 0.24,
                                    by + btn * 0.66,
                                    btn * 0.5,
                                    btn * 0.12,
                                    g,
                                ),
                                1 => {
                                    self.stroke(
                                        Rect::from_xywh(
                                            bx + btn * 0.24,
                                            by + btn * 0.22,
                                            btn * 0.5,
                                            btn * 0.5,
                                        )
                                        .unwrap(),
                                        g,
                                        self.bevel(),
                                    );
                                }
                                _ => {
                                    self.text(
                                        bx + btn * 0.28,
                                        by + btn * 0.16,
                                        "X",
                                        btn * 0.6,
                                        g,
                                        Align::Left,
                                    );
                                }
                            }
                        }
                    }
                }
            }
            SkinKind::Light => {
                if let Some(horizon) = Rect::from_xywh(0.0, height * 0.13, width, height * 0.22) {
                    self.fill(horizon, Color::from_rgba8(18, 105, 145, 18));
                }
            }
            SkinKind::Classic => {}
        }
    }


    fn panel(&mut self, rect: Rect, state: Color, pulse: f32) {
        match self.palette.skin {
            SkinKind::Classic => {
                self.fill_gradient(rect, Color::from_rgba8(0, 9, 14, 255), self.palette.bg_card);
                self.stroke(rect, state, 1.5);
                if let Some(inner) = Rect::from_xywh(
                    rect.left() + 3.0,
                    rect.top() + 3.0,
                    rect.width() - 6.0,
                    rect.height() - 6.0,
                ) {
                    self.stroke(inner, Color::from_rgba8(0, 105, 150, 45), 1.0);
                }
            }
            SkinKind::Ampy98 => {
                // Flat beige card raised out of the window with a hard 3D bevel.
                self.fill(rect, self.palette.bg_card);
                self.bevel_raised(rect);
                // Warning/critical state shows as a colored inner frame (the
                // beige face has no other room for a status tint).
                if pulse > 0.0 {
                    let t = self.bevel();
                    if let Some(inner) = Rect::from_xywh(
                        rect.left() + t * 2.0,
                        rect.top() + t * 2.0,
                        rect.width() - t * 4.0,
                        rect.height() - t * 4.0,
                    ) {
                        self.stroke(inner, state, t);
                    }
                }
            }
            SkinKind::Light => {
                let radius = (rect.height() * 0.05).clamp(5.0, 10.0);
                if let Some(shadow) = Rect::from_xywh(
                    rect.left() + 5.0,
                    rect.top() + 7.0,
                    rect.width(),
                    rect.height(),
                ) {
                    self.fill_rounded(shadow, radius, Color::from_rgba8(0, 0, 0, 145));
                }
                self.pulse_ring(rect, state, pulse);
                self.fill_rounded_gradient(
                    rect,
                    radius,
                    Color::from_rgba8(5, 35, 54, 255),
                    self.palette.bg_card,
                );
                self.stroke_rounded(rect, radius, state, 1.5);
                if let Some(highlight) =
                    Rect::from_xywh(rect.left() + 3.0, rect.top() + 2.0, rect.width() - 6.0, 3.0)
                {
                    self.fill(highlight, self.palette.panel_highlight);
                }
                if let Some(inner) = Rect::from_xywh(
                    rect.left() + 5.0,
                    rect.top() + 6.0,
                    rect.width() - 10.0,
                    rect.height() - 11.0,
                ) {
                    self.stroke_rounded(
                        inner,
                        (radius - 2.0).max(3.0),
                        Color::from_rgba8(80, 205, 255, 70),
                        1.0,
                    );
                }
                if let Some(glass) = Rect::from_xywh(
                    rect.left() + 6.0,
                    rect.top() + 7.0,
                    rect.width() - 12.0,
                    rect.height() * 0.26,
                ) {
                    self.fill_rounded(glass, radius * 0.7, Color::from_rgba8(110, 225, 255, 12));
                }
            }
        }
    }

    fn pulse_ring(&mut self, rect: Rect, state: Color, pulse: f32) {
        if pulse > 0.0 {
            self.stroke(
                rect,
                Color::from_rgba(
                    state.red(),
                    state.green(),
                    state.blue(),
                    pulse.clamp(0.0, 0.8),
                )
                .unwrap_or(state),
                5.0,
            );
        }
    }

    fn rounded_path(rect: Rect, radius: f32) -> Option<tiny_skia::Path> {
        let r = radius.min(rect.width() / 2.0).min(rect.height() / 2.0);
        let (l, t, rt, b) = (rect.left(), rect.top(), rect.right(), rect.bottom());
        let mut path = PathBuilder::new();
        path.move_to(l + r, t);
        path.line_to(rt - r, t);
        path.quad_to(rt, t, rt, t + r);
        path.line_to(rt, b - r);
        path.quad_to(rt, b, rt - r, b);
        path.line_to(l + r, b);
        path.quad_to(l, b, l, b - r);
        path.line_to(l, t + r);
        path.quad_to(l, t, l + r, t);
        path.close();
        path.finish()
    }

    fn fill_rounded(&mut self, rect: Rect, radius: f32, color: Color) {
        let Some(path) = Self::rounded_path(rect, radius) else {
            return;
        };
        let mut paint = Paint::default();
        paint.set_color(color);
        paint.anti_alias = true;
        self.pixmap.fill_path(
            &path,
            &paint,
            tiny_skia::FillRule::Winding,
            Transform::identity(),
            None,
        );
    }

    fn fill_rounded_gradient(&mut self, rect: Rect, radius: f32, top: Color, bottom: Color) {
        let Some(path) = Self::rounded_path(rect, radius) else {
            return;
        };
        let paint = Paint {
            anti_alias: true,
            shader: LinearGradient::new(
                Point::from_xy(rect.left(), rect.top()),
                Point::from_xy(rect.left(), rect.bottom()),
                vec![GradientStop::new(0.0, top), GradientStop::new(1.0, bottom)],
                SpreadMode::Pad,
                Transform::identity(),
            )
            .expect("valid rounded gradient"),
            ..Default::default()
        };
        self.pixmap.fill_path(
            &path,
            &paint,
            tiny_skia::FillRule::Winding,
            Transform::identity(),
            None,
        );
    }

    fn stroke_rounded(&mut self, rect: Rect, radius: f32, color: Color, width: f32) {
        let Some(path) = Self::rounded_path(rect, radius) else {
            return;
        };
        let mut paint = Paint::default();
        paint.set_color(color);
        paint.anti_alias = true;
        self.pixmap.stroke_path(
            &path,
            &paint,
            &Stroke {
                width,
                ..Default::default()
            },
            Transform::identity(),
            None,
        );
    }

    fn fill_gradient(&mut self, rect: Rect, top: Color, bottom: Color) {
        let paint = Paint {
            anti_alias: false,
            shader: LinearGradient::new(
                Point::from_xy(rect.left(), rect.top()),
                Point::from_xy(rect.left(), rect.bottom()),
                vec![GradientStop::new(0.0, top), GradientStop::new(1.0, bottom)],
                SpreadMode::Pad,
                Transform::identity(),
            )
            .expect("valid vertical gradient"),
            ..Default::default()
        };
        self.pixmap
            .fill_rect(rect, &paint, Transform::identity(), None);
    }

    fn header(
        &mut self,
        area: Rect,
        snapshot: &HardwareSnapshot,
        clock: &str,
        options: &DashboardOptions,
    ) {
        let h = area.height() * 0.09;
        let px = (h * 0.62).max(15.0);
        // Ampy98 renders the header in brand navy on the gray body; the
        // CRT skins use their bright foreground.
        let header_fg = if self.palette.skin == SkinKind::Ampy98 {
            self.palette.fg
        } else {
            self.palette.fg_bright
        };
        // The title lockup leaves a dock for Ampy at its left; the patrol pass
        // (after the cards render) draws him there or wherever he's walked to.
        let title_x = area.left() + px * 1.8;
        self.text(title_x, area.top(), "AMPY", px, header_fg, Align::Left);
        self.text(area.right(), area.top(), clock, px, header_fg, Align::Right);
        let mode = if area.width() / area.height() > 1.45 {
            "WIDE"
        } else {
            "COMPACT"
        };
        let uptime = snapshot
            .system
            .uptime_secs
            .map(format_duration)
            .unwrap_or_else(|| "--".to_owned());
        let info = format!(
            "SYS MONITOR  |  {mode}  |  REFRESH {:.1}S  |  UPTIME {uptime}",
            options.polling_ms as f32 / 1_000.0
        );
        self.text(
            title_x,
            area.top() + px * 0.82,
            &info,
            px * 0.34,
            self.palette.fg_dim,
            Align::Left,
        );
        if let Some(line) = Rect::from_xywh(
            area.left(),
            area.top() + area.height() * 0.105,
            area.width(),
            2.0,
        ) {
            self.fill(line, self.palette.fg);
        }
    }

    fn instant(
        &mut self,
        area: Rect,
        motion: &HardwareSnapshot,
        numbers: &HardwareSnapshot,
        history: &History,
        options: &DashboardOptions,
    ) {
        let cards = select_modules(
            &build_modules(motion, numbers, history, options),
            &options.modules,
        );
        self.module_grid(area, &cards, None, options);
    }

    fn graph(
        &mut self,
        area: Rect,
        motion: &HardwareSnapshot,
        numbers: &HardwareSnapshot,
        history: &History,
        options: &DashboardOptions,
    ) {
        let all_series = [history.cpu(), history.ram(), history.gpu(), history.vram()];
        let cards = select_modules(
            &build_modules(motion, numbers, history, options),
            &options.modules,
        );
        let series: Vec<&[f32]> = options
            .modules
            .iter()
            .map(|kind| all_series[module_index(*kind)])
            .collect();
        if options.equalizer_egg {
            self.graph_rows(area, &cards, &series, options);
        } else {
            self.module_grid(area, &cards, Some(&series), options);
        }
    }

    fn module_grid(
        &mut self,
        area: Rect,
        modules: &[Module<'_>],
        series: Option<&[&[f32]]>,
        options: &DashboardOptions,
    ) {
        let cols = grid_columns(area.width(), area.height());
        for (index, module) in modules.iter().enumerate() {
            let card = grid_rect(area, cols, modules.len(), index);
            self.module(card, module, series.map(|all| all[index]), options);
        }
    }

    fn graph_rows(
        &mut self,
        area: Rect,
        modules: &[Module<'_>],
        series: &[&[f32]],
        options: &DashboardOptions,
    ) {
        let rows = modules.len().max(1);
        let gap = (area.height() * 0.022).max(6.0);
        let row_h = (area.height() - gap * (rows - 1) as f32) / rows as f32;
        for (index, module) in modules.iter().enumerate() {
            let row = Rect::from_xywh(
                area.left(),
                area.top() + index as f32 * (row_h + gap),
                area.width(),
                row_h,
            )
            .expect("positive graph row");
            self.graph_row(row, module, series[index], options);
        }
    }

    /// One full-width graph row: label/value/identity left, segmented equalizer
    /// center (newest sample entering at the right), session stats right.
    fn graph_row(
        &mut self,
        row: Rect,
        module: &Module<'_>,
        series: &[f32],
        options: &DashboardOptions,
    ) {
        let (state, pulse) = self.module_state(module, options);
        self.panel(row, state, pulse);
        let pad = (row.height() * 0.12).min(row.width() * 0.02);
        let label_px = (row.height() * 0.26).max(14.0);
        let left = Rect::from_xywh(
            row.left() + pad,
            row.top() + pad,
            row.width() * 0.21,
            row.height() - pad * 2.0,
        )
        .expect("positive graph row label block");

        let label_w = self.text(
            left.left(),
            left.top(),
            module.label,
            label_px,
            self.palette.fg_bright,
            Align::Left,
        );
        self.text(
            left.left() + label_w + label_px * 0.45,
            left.top(),
            &format_value(module),
            label_px,
            state,
            Align::Left,
        );
        let identity = truncate(module.identity, 26);
        let identity_px = font::fit_px(&identity, left.width(), label_px * 0.34);
        self.text(
            left.left(),
            left.top() + label_px * 1.22,
            &identity,
            identity_px,
            self.palette.fg_dim,
            Align::Left,
        );
        let is_capacity = module.label == "RAM" || module.label == "VRAM";
        // RAM/VRAM rows carry no temperature sensor and their capacity is shown
        // in the stats block; a clock/temp detail line only applies to CPU/GPU.
        if !is_capacity {
            let detail = detail_line(&[&module.detail, &temp_segment(module, options)]);
            let detail_px = font::fit_px(&detail, left.width(), label_px * 0.30);
            self.text(
                left.left(),
                left.bottom() - detail_px * 1.2,
                &detail,
                detail_px,
                self.palette.fg_dim,
                Align::Left,
            );
        }

        let stats_w = row.width() * 0.16;
        let stats_px = (label_px * 0.40).max(10.0);
        let (line1, line2) = if is_capacity {
            (
                format!("USED {}", module.detail),
                format!("PEAK {:.0}%", module.stats.1),
            )
        } else {
            (
                format!("PEAK {:.0}%", module.stats.1),
                format!("AVG {:.0}%", module.stats.0),
            )
        };
        let line1 = truncate(&line1, 20);
        let stats_x = row.right() - pad;
        self.text(
            stats_x,
            row.top() + pad,
            &line1,
            font::fit_px(&line1, stats_w, stats_px),
            self.palette.fg,
            Align::Right,
        );
        self.text(
            stats_x,
            row.top() + pad + stats_px * 1.45,
            &line2,
            stats_px,
            self.palette.fg_dim,
            Align::Right,
        );

        let axis_px = (label_px * 0.26).max(8.0);
        let eq_left = row.left() + pad + left.width() + pad;
        let eq_right = row.right() - pad - stats_w - pad;
        let eq = Rect::from_xywh(
            eq_left,
            row.top() + pad,
            (eq_right - eq_left).max(40.0),
            row.height() - pad * 2.0 - axis_px * 1.45,
        )
        .expect("positive equalizer area");
        let current = (module.status != SensorStatus::Unavailable).then_some(module.value);
        self.equalizer(eq, current, module.warn, series, options);
        self.text(
            eq.left(),
            eq.bottom() + axis_px * 0.35,
            &format!("{}S", options.history_secs),
            axis_px,
            self.palette.fg_dim,
            Align::Left,
        );
        self.text(
            eq.right(),
            eq.bottom() + axis_px * 0.35,
            "NOW",
            axis_px,
            self.palette.fg_dim,
            Align::Right,
        );
    }

    /// Ampy's mood, read straight off the live system state: enter animation
    /// at boot, panic on critical usage/temperature, busy above a warn
    /// threshold, asleep when everything is quiet, otherwise idle.
    fn ampy_mood(&self, snapshot: &HardwareSnapshot, options: &DashboardOptions) -> AmpyMood {
        // Reduced motion freezes animations on frame 0, and Enter's first
        // frame is nearly blank — skip the boot animation in that mode.
        if !options.reduced_motion
            && options.animation_phase / 4.0 < self.ampy.duration(AmpyMood::Enter)
        {
            return AmpyMood::Enter;
        }
        let gpu = snapshot.selected_gpu();
        let loads = [
            (snapshot.cpu.utilization_percent, options.cpu_warn),
            (snapshot.memory.utilization_percent, options.ram_warn),
            (
                gpu.and_then(|g| g.utilization_percent).unwrap_or(0.0),
                options.gpu_warn,
            ),
            (
                gpu.and_then(|g| g.vram_percent()).unwrap_or(0.0),
                options.vram_warn,
            ),
        ];
        let hot = [
            snapshot.cpu.temperature_c,
            gpu.and_then(|g| g.temperature_c),
        ]
        .into_iter()
        .flatten()
        .any(|t| t >= options.temp_critical_c);
        if hot || loads.iter().any(|&(v, _)| v >= 95.0) {
            AmpyMood::Panic
        } else if loads.iter().any(|&(v, warn)| v >= warn) {
            AmpyMood::Busy
        } else if loads.iter().all(|&(v, _)| v < 8.0) {
            AmpyMood::Sleep
        } else {
            AmpyMood::Idle
        }
    }

    /// Blits Ampy's current frame with its top-left at `(x, y)`, scaled to
    /// `size`. `secs` selects the frame (`reduced_motion` freezes on frame 0).
    /// Returns `true` when a frame was drawn.
    fn draw_ampy(
        &mut self,
        x: f32,
        y: f32,
        size: f32,
        mood: AmpyMood,
        secs: f32,
        reduced_motion: bool,
    ) -> bool {
        let secs = if reduced_motion { 0.0 } else { secs };
        let Some(frame) = self.ampy.frame(mood, secs) else {
            return false;
        };
        let scale = size / crate::ampy::FRAME_PX as f32;
        self.pixmap.draw_pixmap(
            0,
            0,
            frame.as_ref(),
            &PixmapPaint::default(),
            Transform::from_translate(x.round(), y.round()).pre_scale(scale, scale),
            None,
        );
        true
    }

    /// Blits the per-theme pixel-art component icon for a card at `(x, y)` of
    /// `size`. Returns `true` when an icon was drawn.
    fn draw_card_icon(&mut self, x: f32, y: f32, size: f32, module: &Module<'_>) -> bool {
        let Some(icon) = self.icons.as_ref().and_then(|set| set.icon(module.label)) else {
            return false;
        };
        let scale = size / icon.width().max(1) as f32;
        self.pixmap.draw_pixmap(
            0,
            0,
            icon.as_ref(),
            &PixmapPaint::default(),
            Transform::from_translate(x, y).pre_scale(scale, scale),
            None,
        );
        true
    }

    fn module_state(&self, module: &Module<'_>, options: &DashboardOptions) -> (Color, f32) {
        let mut state = if module.status != SensorStatus::Unavailable {
            self.palette.usage_color(module.value, module.warn)
        } else {
            self.palette.fg_dim
        };
        if let Some(temp) = module.temp {
            state = if temp >= options.temp_critical_c {
                self.palette.critical
            } else if temp >= options.temp_warn_c {
                self.palette.warning
            } else {
                state
            };
        }
        let warning = state == self.palette.warning || state == self.palette.critical;
        let pulse = if warning && !options.reduced_motion {
            0.25 + (options.animation_phase.sin() * 0.5 + 0.5) * 0.35
        } else {
            0.0
        };
        (state, pulse)
    }

    fn module(
        &mut self,
        card: Rect,
        module: &Module<'_>,
        series: Option<&[f32]>,
        options: &DashboardOptions,
    ) {
        let (state, pulse) = self.module_state(module, options);
        self.panel(card, state, pulse);
        // Type and icon scale with card height but are clamped by width so
        // narrow cards (companion centerpiece, phone portrait) keep the title
        // row — icon, label, value — from colliding.
        let pad = (card.height() * 0.11).min(card.width() * 0.07);
        let title_px = (card.height() * 0.22).min(card.width() * 0.12).max(13.0);
        // The component icon sits to the left of the title.
        let icon_size = title_px * 1.5;
        let text_left = card.left()
            + pad
            + if self.draw_card_icon(
                card.left() + pad,
                card.top() + pad * 0.35,
                icon_size,
                module,
            ) {
                icon_size + pad * 0.5
            } else {
                0.0
            };
        self.text(
            text_left,
            card.top() + pad * 0.55,
            module.label,
            title_px,
            self.palette.fg_bright,
            Align::Left,
        );
        self.text(
            card.right() - pad,
            card.top() + pad * 0.55,
            &format_value(module),
            title_px,
            state,
            Align::Right,
        );

        let identity = truncate(module.identity, 38);
        let identity_px = font::fit_px(&identity, card.right() - pad - text_left, title_px * 0.36);
        self.text(
            text_left,
            card.top() + title_px + pad * 0.75,
            &identity,
            identity_px,
            self.palette.fg_dim,
            Align::Left,
        );

        // Only CPU and GPU have a temperature sensor; RAM/VRAM omit the field.
        let stale_suffix = if module.status == SensorStatus::Stale {
            "  STALE"
        } else {
            ""
        };
        let stats = format!(
            "AVG {:.0}%  PEAK {:.0}%{}",
            module.stats.0, module.stats.1, stale_suffix
        );
        let details = if matches!(module.label, "CPU" | "GPU") {
            detail_line(&[&module.detail, &temp_segment(module, options), &stats])
        } else {
            detail_line(&[&module.detail, &stats])
        };
        let detail = truncate(&details, 56);
        let detail_px = font::fit_px(&detail, card.width() - pad * 2.0, title_px * 0.31);
        self.text(
            card.left() + pad,
            card.bottom() - pad * 0.95,
            &detail,
            detail_px,
            self.palette.fg_dim,
            Align::Left,
        );

        if let Some(series) = series {
            let chart = Rect::from_xywh(
                card.left() + pad,
                card.top() + card.height() * 0.46,
                card.width() - pad * 2.0,
                card.height() * 0.36,
            )
            .expect("positive chart");
            self.chart_well(chart, pad * 0.45);
            let current = (module.status != SensorStatus::Unavailable).then_some(module.value);
            self.area_chart(chart, current, module.warn, series, options);
        } else {
            let meter = Rect::from_xywh(
                card.left() + pad,
                card.top() + card.height() * 0.56,
                card.width() - pad * 2.0,
                card.height() * 0.17,
            )
            .expect("positive meter");
            self.segmented_meter(meter, module.value, module.warn);
        }
    }

    /// Well behind a graph trace: Ampy98 draws its black System-Monitor scope
    /// inside a sunken bevel; the dark skins draw nothing.
    fn chart_well(&mut self, content: Rect, inset: f32) {
        if self.palette.skin == SkinKind::Ampy98 {
            if let Some(panel) = Rect::from_xywh(
                content.left() - inset,
                content.top() - inset,
                content.width() + inset * 2.0,
                content.height() + inset * 2.0,
            ) {
                // Classic Ampy98 System Monitor: a black recessed scope.
                self.fill(panel, Color::from_rgba8(0, 0, 0, 255));
                self.bevel_sunken(panel);
            }
        }
    }

    fn segmented_meter(&mut self, meter: Rect, value: f32, warn: f32) {
        // Ampy98 traces a row of distinct LED bars; the dark skins keep the
        // dense CRT-style stripes.
        let segments = match self.palette.skin {
            SkinKind::Ampy98 => 20,
            _ => 24,
        };
        let pitch = meter.width() / segments as f32;
        let fill_fraction = match self.palette.skin {
            SkinKind::Ampy98 => 0.8,
            _ => 0.78,
        };
        let lit = (value.clamp(0.0, 100.0) / 100.0 * segments as f32).round() as usize;
        let on = self.palette.eq_color(value, warn);
        for index in 0..segments {
            if let Some(segment) = Rect::from_xywh(
                meter.left() + index as f32 * pitch,
                meter.top(),
                (pitch * fill_fraction).max(1.0),
                meter.height(),
            ) {
                if index < lit {
                    self.lit_segment(segment, on);
                } else {
                    self.off_segment(segment);
                }
            }
        }
    }

    /// One lit meter/equalizer segment.
    fn lit_segment(&mut self, segment: Rect, color: Color) {
        if self.palette.skin == SkinKind::Ampy98 {
            // Sunken LED cell: green body with a bright cap, dark top/left edge.
            self.fill_gradient(
                segment,
                Palette::lighten(color, 0.18),
                Palette::darken(color, 0.28),
            );
            if let Some(cap) = Rect::from_xywh(
                segment.left(),
                segment.top(),
                segment.width(),
                (segment.height() * 0.16).max(1.0),
            ) {
                self.fill(cap, Palette::lighten(color, 0.6));
            }
            self.bevel_sunken(segment);
            return;
        }
        self.fill(segment, color);
    }

    /// One empty meter slot.
    fn off_segment(&mut self, segment: Rect) {
        if self.palette.skin == SkinKind::Ampy98 {
            // Empty sunken cell: white interior (matches the graph wells) inside
            // a sunken bevel, like the concept's unlit LED slots.
            self.fill(segment, Color::from_rgba8(244, 244, 244, 255));
            self.bevel_sunken(segment);
            return;
        }
        self.fill(segment, self.palette.seg_off());
    }

    /// Smooth scrolling area chart over the session history window. The newest
    /// sample drifts left as `options.scroll_phase` advances and the live eased
    /// value stays pinned to the right edge, so the trace slides continuously
    /// instead of stepping once per poll.
    fn area_chart(
        &mut self,
        chart: Rect,
        current: Option<f32>,
        warn: f32,
        series: &[f32],
        options: &DashboardOptions,
    ) {
        // Faint gridlines at 25/50/75% plus a baseline. Ampy98 draws the classic
        // System-Monitor dark-green grid on its black scope; other skins use
        // their dim foreground.
        let ampy98 = self.palette.skin == SkinKind::Ampy98;
        let grid = if ampy98 {
            Color::from_rgba8(0, 72, 0, 255)
        } else {
            self.palette.seg_off()
        };
        let base_color = if ampy98 {
            Color::from_rgba8(0, 116, 0, 255)
        } else {
            self.palette.fg_dim
        };
        for fraction in [0.25f32, 0.5, 0.75] {
            if let Some(line) = Rect::from_xywh(
                chart.left(),
                chart.top() + chart.height() * fraction - 0.5,
                chart.width(),
                1.0,
            ) {
                self.fill(line, grid);
            }
        }
        if let Some(base) = Rect::from_xywh(chart.left(), chart.bottom() - 1.0, chart.width(), 1.0)
        {
            self.fill(base, base_color);
        }
        let Some(current) = current else {
            return;
        };

        let capacity =
            ((u64::from(options.history_secs) * 1_000 / options.polling_ms.max(1)) as usize).max(2);
        let x_step = chart.width() / (capacity - 1) as f32;
        let phase = options.scroll_phase.clamp(0.0, 1.0);
        let y_for = |value: f32| {
            chart.bottom() - chart.height() * (value.clamp(0.0, 100.0) / 100.0).max(0.01)
        };

        // Live value pinned at the right edge, then history sliding left.
        let mut points = vec![(chart.right(), y_for(current))];
        for (back, value) in series.iter().rev().enumerate() {
            let x = chart.right() - x_step * (back as f32 + phase);
            if x <= chart.left() {
                break;
            }
            points.push((x, y_for(*value)));
        }

        let color = self.palette.graph_color(current, warn);

        if points.len() >= 2 {
            let mut area = PathBuilder::new();
            area.move_to(points[0].0, chart.bottom());
            for (x, y) in &points {
                area.line_to(*x, *y);
            }
            let last = points[points.len() - 1];
            area.line_to(last.0, chart.bottom());
            area.close();
            if let Some(path) = area.finish() {
                // Glassy fill: strongest under the trace, fading to the baseline.
                let mut top = color;
                top.set_alpha(0.30);
                let mut bottom = color;
                bottom.set_alpha(0.03);
                let paint = Paint {
                    anti_alias: false,
                    shader: LinearGradient::new(
                        Point::from_xy(chart.left(), chart.top()),
                        Point::from_xy(chart.left(), chart.bottom()),
                        vec![GradientStop::new(0.0, top), GradientStop::new(1.0, bottom)],
                        SpreadMode::Pad,
                        Transform::identity(),
                    )
                    .expect("valid chart fill gradient"),
                    ..Default::default()
                };
                self.pixmap.fill_path(
                    &path,
                    &paint,
                    tiny_skia::FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }

            let mut line = PathBuilder::new();
            line.move_to(points[0].0, points[0].1);
            for (x, y) in points.iter().skip(1) {
                line.line_to(*x, *y);
            }
            if let Some(path) = line.finish() {
                let mut paint = Paint::default();
                paint.set_color(color);
                paint.anti_alias = true;
                let width = if ampy98 {
                    (chart.height() * 0.045).clamp(2.0, 4.0)
                } else {
                    (chart.height() * 0.035).clamp(1.5, 3.0)
                };
                self.pixmap.stroke_path(
                    &path,
                    &paint,
                    &Stroke {
                        width,
                        ..Default::default()
                    },
                    Transform::identity(),
                    None,
                );
            }
        }
    }

    /// Segmented equalizer: each column is a fixed time bucket of the session
    /// history window, newest at the right edge, so samples enter from the right
    /// and march left. The final column shows the live value. Buckets without
    /// data render only the dim off-segment grid — never a fabricated zero bar.
    fn equalizer(
        &mut self,
        meter: Rect,
        current: Option<f32>,
        warn: f32,
        series: &[f32],
        options: &DashboardOptions,
    ) {
        let levels = ((meter.height() / 7.0) as usize).clamp(5, 14);
        let seg_h = meter.height() / levels as f32;
        let columns = ((meter.width() / (seg_h * 2.2).max(7.0)) as usize).clamp(8, 96);
        let capacity =
            ((u64::from(options.history_secs) * 1_000 / options.polling_ms.max(1)) as usize).max(1);
        let stride = capacity.div_ceil(columns.saturating_sub(1).max(1)).max(1);
        // Snap the column count to the buckets the window can actually fill so
        // resizing never leaves permanently empty columns on the left.
        let columns = (capacity.div_ceil(stride) + 1).min(columns);
        let pitch = meter.width() / columns as f32;
        for column in 0..columns {
            let from_right = columns - 1 - column;
            let value = if from_right == 0 {
                current
            } else {
                bucket_max(series, from_right, stride)
            };
            let lit = value.map_or(0, |value| {
                ((value.clamp(0.0, 100.0) / 100.0 * levels as f32).ceil() as usize).min(levels)
            });
            let color = match value {
                Some(value) if from_right == 0 => {
                    let base = self.palette.eq_color(value, warn);
                    if base == self.palette.warning || base == self.palette.critical {
                        base
                    } else {
                        self.palette.fg_bright
                    }
                }
                Some(value) => self.palette.eq_color(value, warn),
                None => self.palette.seg_off(),
            };
            for level in 0..levels {
                let Some(segment) = Rect::from_xywh(
                    meter.left() + column as f32 * pitch,
                    meter.bottom() - (level + 1) as f32 * seg_h + seg_h * 0.14,
                    (pitch * 0.74).max(1.0),
                    (seg_h * 0.72).max(1.0),
                ) else {
                    continue;
                };
                if level < lit {
                    self.lit_segment(segment, color);
                } else {
                    self.fill(segment, self.palette.seg_off());
                }
            }
        }
    }

    fn footer(
        &mut self,
        area: Rect,
        snapshot: &HardwareSnapshot,
        mode: &str,
        options: &DashboardOptions,
    ) {
        let y = area.bottom() - area.height() * 0.052;
        if self.palette.skin == SkinKind::Ampy98 {
            // Classic sunken status bar strip along the bottom of the window.
            if let Some(strip) = Rect::from_xywh(
                area.left(),
                y - area.height() * 0.012,
                area.width(),
                area.height() * 0.062,
            ) {
                self.fill(strip, self.palette.bg);
                self.bevel_sunken(strip);
            }
        } else if let Some(line) = Rect::from_xywh(area.left(), y - 8.0, area.width(), 2.0) {
            self.fill(line, self.palette.fg);
        }
        let degraded = snapshot.system.degraded_sensors;
        let mut items: Vec<(&Glyph, String)> = vec![(&GLYPH_VIEW, mode.to_owned())];
        for module in &options.footer_modules {
            items.push(match module {
                FooterKind::Polling => (
                    &GLYPH_POLL,
                    format!("POLL {:.1}S", options.polling_ms as f32 / 1_000.0),
                ),
                FooterKind::History => {
                    (&GLYPH_HISTORY, format!("HISTORY {}S", options.history_secs))
                }
                FooterKind::SensorHealth => (
                    &GLYPH_SENSORS,
                    if degraded > 0 {
                        format!(
                            "SENSORS {} OK / {degraded} DEGRADED",
                            snapshot.system.active_sensors
                        )
                    } else {
                        format!("SENSORS {} OK", snapshot.system.active_sensors)
                    },
                ),
                FooterKind::ProcessCount => (
                    &GLYPH_PROCESSES,
                    format!(
                        "PROCESSES {}",
                        snapshot
                            .system
                            .process_count
                            .map_or_else(|| "--".to_owned(), |v| v.to_string())
                    ),
                ),
            });
        }
        if options.companion_link {
            items.push((&GLYPH_USBC, "COMPANION".to_owned()));
        }
        items.push((&GLYPH_OVERLAY, "O: OVERLAY".to_owned()));
        let (inset, color) = match self.palette.skin {
            // Navy text and glyphs inside the sunken Ampy98 status bar.
            SkinKind::Ampy98 => (area.width() * 0.012, self.palette.fg),
            _ => (0.0, self.palette.fg),
        };
        // Fit the type size against a probe string that reserves two characters
        // per item for its glyph; the real layout always needs less, and the
        // leftover width becomes even slack between the items.
        let avail = area.width() - inset * 2.0;
        let fit = |items: &[(&Glyph, String)]| {
            let probe = items
                .iter()
                .map(|(_, text)| format!("XX {text}"))
                .collect::<Vec<_>>()
                .join("  |  ");
            font::fit_px(&probe, avail, area.height() * 0.025)
        };
        // Narrow surfaces (phone portrait) can't fit every item at a readable
        // size; shed the least essential ones until the type recovers. Mode,
        // sensor health, and the overlay hint always stay.
        let min_px = 10.0;
        let mut px = fit(&items);
        for shed in [&GLYPH_HISTORY, &GLYPH_PROCESSES, &GLYPH_POLL] {
            if px >= min_px {
                break;
            }
            if let Some(index) = items.iter().position(|(glyph, _)| *glyph == shed) {
                items.remove(index);
                px = fit(&items);
            }
        }
        let cap = px * font::CAP_RATIO;
        let cell = (cap / 9.0).round().max(1.0);
        let glyph_w = cell * 9.0;
        let gap = (px * 0.35).max(3.0);
        let widths: Vec<f32> = items
            .iter()
            .map(|(_, text)| glyph_w + gap + font::measure(text, px))
            .collect();
        let used: f32 = widths.iter().sum();
        let slack = ((avail - used) / items.len() as f32).max(px * 0.6);
        let glyph_y = (y + (cap - glyph_w) / 2.0).round();
        let mut x = area.left() + inset;
        for (index, ((glyph, text), width)) in items.iter().zip(&widths).enumerate() {
            if index > 0 {
                // Thin divider centered in the slack before this item.
                if let Some(sep) =
                    Rect::from_xywh((x - slack / 2.0).round(), y - cap * 0.25, cell, cap * 1.5)
                {
                    self.fill(sep, self.palette.fg_dim);
                }
            }
            // The sensor glyph turns critical-red when any sensor is degraded;
            // otherwise its screen lights up in the skin accent.
            let (primary, screen) = if **glyph == GLYPH_SENSORS && degraded > 0 {
                (
                    self.palette.critical,
                    Palette::lighten(self.palette.critical, 0.5),
                )
            } else {
                (color, self.palette.accent)
            };
            self.draw_glyph(x.round(), glyph_y, cell, glyph, primary, screen);
            self.text(x + glyph_w + gap, y, text, px, color, Align::Left);
            x += width + slack;
        }
    }

    /// Blits a 9x9 footer glyph as crisp `cell`-sized squares with its top-left
    /// at `(x, y)`. `#` cells use `primary`, `o` cells use `accent`.
    fn draw_glyph(
        &mut self,
        x: f32,
        y: f32,
        cell: f32,
        glyph: &Glyph,
        primary: Color,
        accent: Color,
    ) {
        for (gy, row) in glyph.iter().enumerate() {
            for (gx, ch) in row.chars().enumerate() {
                let color = match ch {
                    '#' => primary,
                    'o' => accent,
                    _ => continue,
                };
                if let Some(dot) =
                    Rect::from_xywh(x + gx as f32 * cell, y + gy as f32 * cell, cell, cell)
                {
                    self.fill(dot, color);
                }
            }
        }
    }

    fn overlay(&mut self, area: Rect, overlay: &OverlayModel) {
        let width = (area.width() * 0.72).min(820.0);
        let height = (area.height() * 0.72).min(620.0);
        let panel = Rect::from_xywh(
            area.left() + (area.width() - width) / 2.0,
            area.top() + (area.height() - height) / 2.0,
            width,
            height,
        )
        .expect("positive overlay");
        self.fill(panel, self.palette.bg);
        self.stroke(panel, self.palette.accent, 3.0);
        let pad = panel.height() * 0.08;
        let px = (panel.height() * 0.07).max(15.0);
        self.text(
            panel.left() + pad,
            panel.top() + pad,
            &overlay.title,
            px,
            self.palette.fg_bright,
            Align::Left,
        );
        self.text(
            panel.left() + pad,
            panel.top() + pad * 1.75,
            &overlay.subtitle,
            px * 0.38,
            self.palette.fg_dim,
            Align::Left,
        );
        for (index, item) in overlay.items.iter().enumerate() {
            let selected = index == overlay.selected;
            let line = if selected {
                format!("> {item}")
            } else {
                format!("  {item}")
            };
            self.text(
                panel.left() + pad,
                panel.top() + pad * 2.5 + index as f32 * px * 1.08,
                &line,
                px * 0.48,
                if selected {
                    self.palette.accent
                } else {
                    self.palette.fg
                },
                Align::Left,
            );
        }
        self.text(
            panel.left() + pad,
            panel.bottom() - pad,
            &overlay.footer,
            px * 0.34,
            self.palette.fg_dim,
            Align::Left,
        );
    }

    #[cfg(feature = "png")]
    pub fn save_png(&self, path: &str) -> std::io::Result<()> {
        self.pixmap
            .save_png(path)
            .map_err(|e| std::io::Error::other(e.to_string()))
    }
}

#[derive(Clone)]
struct Module<'a> {
    label: &'a str,
    identity: &'a str,
    /// Eased full-frame-rate value driving meters and charts.
    value: f32,
    /// Readability-throttled value driving the big percentage text.
    display_value: f32,
    temp: Option<f32>,
    detail: String,
    stats: (f32, f32),
    warn: f32,
    status: SensorStatus,
    temp_stale: bool,
}

fn module_index(kind: ModuleKind) -> usize {
    match kind {
        ModuleKind::Cpu => 0,
        ModuleKind::Ram => 1,
        ModuleKind::Gpu => 2,
        ModuleKind::Vram => 3,
    }
}

fn select_modules<'a>(all: &[Module<'a>; 4], order: &[ModuleKind]) -> Vec<Module<'a>> {
    order
        .iter()
        .map(|kind| all[module_index(*kind)].clone())
        .collect()
}

fn build_modules<'a>(
    motion: &'a HardwareSnapshot,
    numbers: &'a HardwareSnapshot,
    history: &History,
    options: &DashboardOptions,
) -> [Module<'a>; 4] {
    let gpu = motion.selected_gpu();
    let gpu_numbers = numbers.selected_gpu();
    [
        Module {
            label: "CPU",
            identity: &numbers.cpu.name,
            value: motion.cpu.utilization_percent,
            display_value: numbers.cpu.utilization_percent,
            temp: numbers.cpu.temperature_c,
            detail: optional_clock(numbers.cpu.clock_mhz),
            stats: history.cpu_stats(),
            warn: options.cpu_warn,
            status: motion.cpu.health.status,
            temp_stale: numbers.cpu.temperature_health.status == SensorStatus::Stale,
        },
        Module {
            label: "RAM",
            identity: &numbers.memory.name,
            value: motion.memory.utilization_percent,
            display_value: numbers.memory.utilization_percent,
            temp: None,
            detail: bytes_pair(numbers.memory.used_bytes, numbers.memory.total_bytes),
            stats: history.ram_stats(),
            warn: options.ram_warn,
            status: motion.memory.health.status,
            temp_stale: false,
        },
        Module {
            label: "GPU",
            identity: gpu_numbers.map_or("NO GPU DETECTED", |g| g.name.as_str()),
            value: gpu.and_then(|g| g.utilization_percent).unwrap_or(0.0),
            display_value: gpu_numbers
                .and_then(|g| g.utilization_percent)
                .unwrap_or(0.0),
            temp: gpu_numbers.and_then(|g| g.temperature_c),
            detail: optional_clock(gpu_numbers.and_then(|g| g.clock_mhz)),
            stats: history.gpu_stats(),
            warn: options.gpu_warn,
            status: gpu.map_or(SensorStatus::Unavailable, |g| {
                if g.utilization_percent.is_some() {
                    g.health.status
                } else {
                    SensorStatus::Unavailable
                }
            }),
            temp_stale: gpu.is_some_and(|g| g.health.status == SensorStatus::Stale),
        },
        Module {
            label: "VRAM",
            identity: gpu_numbers.map_or("NO GPU MEMORY", |g| g.name.as_str()),
            value: gpu.and_then(|g| g.vram_percent()).unwrap_or(0.0),
            display_value: gpu_numbers.and_then(|g| g.vram_percent()).unwrap_or(0.0),
            // RAM and VRAM have no temperature sensor surfaced in the UI.
            temp: None,
            detail: gpu_numbers.map_or_else(
                || "--".to_owned(),
                |g| bytes_pair(g.vram_used_bytes, g.vram_total_bytes),
            ),
            stats: history.vram_stats(),
            warn: options.vram_warn,
            status: gpu.map_or(SensorStatus::Unavailable, |g| {
                if g.vram_percent().is_some() {
                    g.health.status
                } else {
                    SensorStatus::Unavailable
                }
            }),
            temp_stale: false,
        },
    ]
}

/// Max value inside the `n`-th history bucket counted back from the newest
/// sample, or `None` when the bucket lies before recorded history.
fn bucket_max(series: &[f32], buckets_back: usize, stride: usize) -> Option<f32> {
    let len = series.len();
    let end = len.checked_sub((buckets_back - 1) * stride)?;
    if end == 0 {
        return None;
    }
    let start = end.saturating_sub(stride);
    series[start..end]
        .iter()
        .copied()
        .fold(None, |max: Option<f32>, value| {
            Some(max.map_or(value, |max| max.max(value)))
        })
}

fn format_value(module: &Module<'_>) -> String {
    match module.status {
        SensorStatus::Available => format!("{:.0}%", module.display_value),
        SensorStatus::Stale => format!("{:.0}%*", module.display_value),
        SensorStatus::Unavailable => "--".to_owned(),
    }
}

fn format_temp(celsius: f32, imperial: bool) -> String {
    if imperial {
        format!("{:.0}F", celsius * 1.8 + 32.0)
    } else {
        format!("{celsius:.0}C")
    }
}

/// The "TEMP 47C" detail segment, or nothing when there is no reading.
/// CPU temperature requires the signed kernel driver (and GPU temperature the
/// vendor library); without one there will never be a value, and a permanent
/// "TEMP --" placeholder reads as a defect, so the field is hidden entirely.
fn temp_segment(module: &Module<'_>, options: &DashboardOptions) -> String {
    module.temp.map_or_else(String::new, |t| {
        format!(
            "TEMP {}{}",
            format_temp(t, options.imperial_units),
            if module.temp_stale { "*" } else { "" },
        )
    })
}

/// Joins the non-empty detail segments with the card separator, so fields
/// without a reading (clock, temperature) vanish instead of showing "--".
fn detail_line(parts: &[&str]) -> String {
    parts
        .iter()
        .copied()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("  |  ")
}

/// "CLOCK 4200MHz", or nothing when no source reports one (there is no
/// vendor-neutral clock API on Windows, so Intel/AMD GPUs have none).
fn optional_clock(clock_mhz: Option<u32>) -> String {
    clock_mhz.map_or_else(String::new, |v| format!("CLOCK {v}MHz"))
}

fn bytes_pair(used: Option<u64>, total: Option<u64>) -> String {
    match (used, total) {
        (Some(used), Some(total)) => format!("{:.1}/{:.1}GB", gib(used), gib(total)),
        _ => "CAPACITY --".to_owned(),
    }
}

fn gib(bytes: u64) -> f64 {
    bytes as f64 / 1_073_741_824.0
}

fn background_strip(palette: Palette) -> Pixmap {
    let mut strip = Pixmap::new(1, 256).expect("valid cached background strip");
    strip.fill(palette.bg);
    let stops = match palette.skin {
        // Classic and Ampy98 use a flat fill (Ampy98 chrome is drawn separately).
        SkinKind::Classic | SkinKind::Ampy98 => None,
        SkinKind::Light => Some(vec![
            GradientStop::new(0.0, Color::from_rgba8(3, 25, 41, 255)),
            GradientStop::new(0.42, Color::from_rgba8(0, 8, 16, 255)),
            GradientStop::new(1.0, palette.bg),
        ]),
    };
    if let Some(stops) = stops {
        let rect = Rect::from_xywh(0.0, 0.0, 1.0, 256.0).expect("valid background strip rect");
        let paint = Paint {
            shader: LinearGradient::new(
                Point::from_xy(0.0, 0.0),
                Point::from_xy(0.0, 256.0),
                stops,
                SpreadMode::Pad,
                Transform::identity(),
            )
            .expect("valid cached background gradient"),
            ..Default::default()
        };
        strip.fill_rect(rect, &paint, Transform::identity(), None);
    }
    strip
}

fn format_duration(seconds: u64) -> String {
    let days = seconds / 86_400;
    let hours = (seconds % 86_400) / 3_600;
    let minutes = (seconds % 3_600) / 60;
    if days > 0 {
        format!("{days}D {hours:02}H")
    } else {
        format!("{hours:02}:{minutes:02}")
    }
}

fn truncate(value: &str, max_chars: usize) -> String {
    let mut chars = value.chars();
    let result: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{result}...")
    } else {
        result
    }
}

/// The `index`-th card rect of a `count`-module grid laid out in `cols`
/// columns. Shared by the grid renderer and Ampy's patrol targeting so they
/// can never disagree about where a card sits.
fn grid_rect(area: Rect, cols: usize, count: usize, index: usize) -> Rect {
    let rows = count.div_ceil(cols).max(1);
    let gap = (area.width().min(area.height()) * 0.018).max(7.0);
    let card_w = (area.width() - gap * (cols - 1) as f32) / cols as f32;
    let card_h = (area.height() - gap * (rows - 1) as f32) / rows as f32;
    let col = index % cols;
    let row = index / cols;
    Rect::from_xywh(
        area.left() + col as f32 * (card_w + gap),
        area.top() + row as f32 * (card_h + gap),
        card_w,
        card_h,
    )
    .expect("positive module card")
}

fn grid_columns(width: f32, height: f32) -> usize {
    if width / height >= 1.45 {
        2
    } else {
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_capacity_and_uptime() {
        assert_eq!(
            bytes_pair(Some(1_073_741_824), Some(2_147_483_648)),
            "1.0/2.0GB"
        );
        assert_eq!(format_duration(90_000), "1D 01H");
    }

    #[test]
    fn truncates_long_identity() {
        assert_eq!(truncate("abcdef", 3), "abc...");
        assert_eq!(truncate("abc", 3), "abc");
    }

    #[test]
    fn selects_compact_and_wide_breakpoints() {
        assert_eq!(grid_columns(720.0, 576.0), 1);
        assert_eq!(grid_columns(1_024.0, 600.0), 2);
    }

    #[test]
    fn missing_readings_are_hidden_not_dashed() {
        // Without the signed driver there is never a CPU temperature, and
        // non-NVIDIA GPUs never report a clock; the cards must drop those
        // fields instead of showing a permanent "TEMP --" / "CLOCK --".
        let mut module = Module {
            label: "CPU",
            identity: "TEST CPU",
            value: 50.0,
            display_value: 50.0,
            temp: None,
            detail: optional_clock(None),
            stats: (40.0, 60.0),
            warn: 85.0,
            status: SensorStatus::Available,
            temp_stale: false,
        };
        let options = DashboardOptions::default();
        assert_eq!(
            detail_line(&[&module.detail, &temp_segment(&module, &options), "AVG 40%"]),
            "AVG 40%"
        );

        module.temp = Some(47.2);
        module.detail = optional_clock(Some(4200));
        assert_eq!(temp_segment(&module, &options), "TEMP 47C");
        module.temp_stale = true;
        assert_eq!(
            detail_line(&[&module.detail, &temp_segment(&module, &options), "AVG 40%"]),
            "CLOCK 4200MHz  |  TEMP 47C*  |  AVG 40%"
        );
    }
}
