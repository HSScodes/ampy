//! Shared design tokens for the Ampy production skins.

use tiny_skia::Color;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkinKind {
    #[default]
    Classic,
    /// Layered dark-blue premium treatment (formerly named Aero; streams from
    /// pre-cut PCs may still say "aero").
    #[serde(alias = "aero")]
    Light,
    /// Windows-98-style boxy beige with hard 3D bevels, navy title bar,
    /// green LED meters, and pixel-art icons (streamed as "win98" before the
    /// Ampy98 rebrand).
    #[serde(alias = "win98")]
    Ampy98,
}

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub skin: SkinKind,
    pub bg: Color,
    pub bg_card: Color,
    pub panel_highlight: Color,
    pub fg: Color,
    pub fg_bright: Color,
    pub fg_dim: Color,
    pub accent: Color,
    pub warning: Color,
    pub critical: Color,
}

#[inline]
fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgba8(r, g, b, 255)
}

impl Palette {
    #[must_use]
    pub fn new(kind: SkinKind) -> Self {
        match kind {
            SkinKind::Classic => Self {
                skin: kind,
                bg: rgb(0, 0, 0),
                bg_card: rgb(0, 5, 8),
                panel_highlight: rgb(0, 35, 48),
                fg: rgb(0, 174, 244),
                fg_bright: rgb(95, 222, 255),
                fg_dim: rgb(0, 105, 150),
                accent: rgb(0, 248, 220),
                warning: rgb(255, 196, 0),
                critical: rgb(255, 70, 86),
            },
            SkinKind::Light => Self {
                skin: kind,
                bg: rgb(0, 5, 11),
                bg_card: rgb(2, 18, 30),
                panel_highlight: rgb(20, 80, 112),
                fg: rgb(36, 184, 255),
                fg_bright: rgb(132, 235, 255),
                fg_dim: rgb(20, 105, 152),
                accent: rgb(65, 255, 236),
                warning: rgb(255, 195, 0),
                critical: rgb(255, 75, 100),
            },
            // Windows 98: classic #C0C0C0 3D-face gray (exact stock window
            // color, matches the icon/sprite silver), navy title/value text,
            // dark gray detail text, bright LED green meters.
            SkinKind::Ampy98 => Self {
                skin: kind,
                bg: rgb(192, 192, 192),
                bg_card: rgb(192, 192, 192),
                panel_highlight: rgb(255, 255, 255),
                fg: rgb(0, 0, 132),
                fg_bright: rgb(0, 0, 132),
                fg_dim: rgb(64, 64, 64),
                accent: rgb(0, 184, 0),
                warning: rgb(196, 112, 0),
                critical: rgb(200, 0, 0),
            },
        }
    }

    #[must_use]
    pub fn usage_color(&self, value: f32, warn: f32) -> Color {
        if value >= 95.0 {
            self.critical
        } else if value >= warn {
            self.warning
        } else {
            self.fg
        }
    }

    #[must_use]
    pub fn temp_color(&self, temp: f32) -> Color {
        if temp >= 85.0 {
            self.critical
        } else if temp >= 75.0 {
            self.warning
        } else {
            self.fg
        }
    }

    /// Shared meter/equalizer usage scheme: critical at 95%, warning at the
    /// per-metric threshold, then the skin's healthy tiers. Ampy98 stays LED
    /// green for every healthy value; the dark skins brighten above 50%.
    #[must_use]
    pub fn eq_color(&self, value: f32, warn: f32) -> Color {
        if value >= 95.0 {
            self.critical
        } else if value >= warn {
            self.warning
        } else if self.skin == SkinKind::Ampy98 || value >= 50.0 {
            self.accent
        } else {
            self.fg_dim
        }
    }

    /// Trace color for graph cards. Dark skins keep the bright phosphor line;
    /// Ampy98 draws the classic System-Monitor LED-green line on its black
    /// chart well.
    #[must_use]
    pub fn graph_color(&self, value: f32, warn: f32) -> Color {
        if self.skin == SkinKind::Ampy98 {
            self.eq_color(value, warn)
        } else {
            self.usage_color(value, warn)
        }
    }

    /// Mixes a color toward black; used for Vista-style glass segment edges.
    #[must_use]
    pub fn darken(color: Color, amount: f32) -> Color {
        let keep = 1.0 - amount.clamp(0.0, 1.0);
        Color::from_rgba(
            color.red() * keep,
            color.green() * keep,
            color.blue() * keep,
            color.alpha(),
        )
        .unwrap_or(color)
    }

    /// Mixes a color toward white; used for Vista-style specular gradients.
    #[must_use]
    pub fn lighten(color: Color, amount: f32) -> Color {
        let amount = amount.clamp(0.0, 1.0);
        Color::from_rgba(
            color.red() + (1.0 - color.red()) * amount,
            color.green() + (1.0 - color.green()) * amount,
            color.blue() + (1.0 - color.blue()) * amount,
            color.alpha(),
        )
        .unwrap_or(color)
    }

    #[must_use]
    pub fn seg_off(&self) -> Color {
        let d = self.fg_dim;
        Color::from_rgba(d.red() * 0.22, d.green() * 0.22, d.blue() * 0.22, 1.0)
            .unwrap_or(self.bg_card)
    }
}
