//! Rendering and theming for the active product dashboard.
//!
//! - [`theme`]: the Classic, Light, and Ampy98 skins.
//! - [`font`]: anti-aliased TrueType text (Consolas Bold) for crisp CRT text.
//! - [`history`]: ring-buffer history for the equalizer/graph mode.
//! - [`scene`]: draws the INSTANT and GRAPH layouts into a `tiny_skia` pixmap.
//!
//! The app crate uploads the pixmap to the GPU and applies the CRT post-process
//! shader (scanlines, phosphor glow, vignette).

pub mod ampy;
pub mod assets;
pub mod font;
pub mod history;
pub mod model;
pub mod scene;
pub mod theme;

pub use ampy::AmpyMood;
pub use history::History;
pub use model::AnimatedSnapshot;
pub use scene::{DashboardOptions, FooterKind, Layout, ModuleKind, OverlayModel, Scene};
pub use theme::{Palette, SkinKind};

use ampy_sensors::HardwareSnapshot;

/// One streamed frame to the USB companion display: the live snapshot plus the
/// exact skin, layout, and dashboard options the PC is currently rendering, so
/// the companion mirrors the app's look rather than a fixed default. The viewer
/// recomputes the purely time-based option fields (`scroll_phase`,
/// `animation_phase`) locally so motion stays smooth regardless of stream rate.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct CompanionFrame {
    pub snapshot: HardwareSnapshot,
    pub skin: SkinKind,
    pub layout: Layout,
    pub options: DashboardOptions,
}

#[cfg(test)]
mod tests {
    use super::*;
    use ampy_sensors::HardwareSnapshot;

    #[test]
    fn renders_both_layouts_without_panic() {
        let palette = Palette::new(SkinKind::Classic);
        let mut scene = Scene::new(720, 576, palette);
        let mut hist = History::new(64);
        let m = HardwareSnapshot::demo();
        for _ in 0..64 {
            hist.push(&m);
        }
        scene.render(
            Layout::Graph,
            &m,
            &m,
            &hist,
            "12:00",
            &DashboardOptions::default(),
            None,
        );
        scene.render(
            Layout::Graph,
            &m,
            &m,
            &hist,
            "12:00",
            &DashboardOptions {
                equalizer_egg: true,
                ..DashboardOptions::default()
            },
            None,
        );
        scene.render(
            Layout::Instant,
            &m,
            &m,
            &hist,
            "16:48",
            &DashboardOptions::default(),
            Some(&OverlayModel {
                title: "SETTINGS".to_owned(),
                subtitle: "TEST".to_owned(),
                items: vec!["ITEM".to_owned()],
                ..OverlayModel::default()
            }),
        );
        assert_eq!(scene.width(), 720);
        assert_eq!(scene.data().len(), 720 * 576 * 4);
    }

    #[test]
    fn critical_color_switches() {
        let p = Palette::new(SkinKind::Classic);
        // 3-state usage logic: >=95 critical, >=warn warning, else fg.
        assert_eq!(p.usage_color(96.0, 90.0), p.critical);
        assert_eq!(p.usage_color(92.0, 90.0), p.warning);
        assert_eq!(p.usage_color(20.0, 90.0), p.fg);
        // Temp: >=85 critical, >=75 warning, else fg.
        assert_eq!(p.temp_color(86.0), p.critical);
        assert_eq!(p.temp_color(78.0), p.warning);
        assert_eq!(p.temp_color(40.0), p.fg);
    }
}
