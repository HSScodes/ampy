//! Embedded pixel-art component icons (20x20 grid).
//!
//! Two sets share the same silhouettes: a Ampy98 palette (gray/navy/gold) and a
//! Classic terminal palette (cyan phosphor) that Light reuses. Decoded once
//! into `tiny_skia` pixmaps and cached for the lifetime of a
//! [`crate::scene::Scene`]. The icons have transparent backgrounds, so they
//! blit straight onto the cards.

use crate::theme::SkinKind;
use tiny_skia::Pixmap;

static AMPY98_CPU: &[u8] = include_bytes!("../assets/ampy98/cpu.png");
static AMPY98_RAM: &[u8] = include_bytes!("../assets/ampy98/ram.png");
static AMPY98_GPU: &[u8] = include_bytes!("../assets/ampy98/gpu.png");
static AMPY98_VRAM: &[u8] = include_bytes!("../assets/ampy98/vram.png");

static CLASSIC_CPU: &[u8] = include_bytes!("../assets/classic/cpu.png");
static CLASSIC_RAM: &[u8] = include_bytes!("../assets/classic/ram.png");
static CLASSIC_GPU: &[u8] = include_bytes!("../assets/classic/gpu.png");
static CLASSIC_VRAM: &[u8] = include_bytes!("../assets/classic/vram.png");

/// Decoded component icons, looked up by module label.
pub struct ComponentIcons {
    cpu: Option<Pixmap>,
    ram: Option<Pixmap>,
    gpu: Option<Pixmap>,
    vram: Option<Pixmap>,
}

impl ComponentIcons {
    #[must_use]
    pub fn load(skin: SkinKind) -> Self {
        let (cpu, ram, gpu, vram) = match skin {
            SkinKind::Ampy98 => (AMPY98_CPU, AMPY98_RAM, AMPY98_GPU, AMPY98_VRAM),
            _ => (CLASSIC_CPU, CLASSIC_RAM, CLASSIC_GPU, CLASSIC_VRAM),
        };
        Self {
            cpu: Pixmap::decode_png(cpu).ok(),
            ram: Pixmap::decode_png(ram).ok(),
            gpu: Pixmap::decode_png(gpu).ok(),
            vram: Pixmap::decode_png(vram).ok(),
        }
    }

    /// The icon for a module label, if it decoded successfully.
    #[must_use]
    pub fn icon(&self, label: &str) -> Option<&Pixmap> {
        match label {
            "CPU" => self.cpu.as_ref(),
            "RAM" => self.ram.as_ref(),
            "GPU" => self.gpu.as_ref(),
            "VRAM" => self.vram.as_ref(),
            _ => None,
        }
    }
}
