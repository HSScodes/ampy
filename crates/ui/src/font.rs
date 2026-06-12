//! Anti-aliased TrueType text rendering for the CRT UI.
//!
//! The original PyQt app rendered with **Consolas (Black weight)** — a real
//! anti-aliased font — which is what gives it its crisp, heavy, terminal look.
//! We reproduce that here: a bold monospace face is loaded from the system
//! (Consolas first, then common fallbacks) and rasterized with `fontdue`, then
//! its coverage is composited into the `tiny_skia` pixmap. Glyphs are cached per
//! `(char, pixel-size)` so re-rendering each frame stays cheap.

use std::cell::RefCell;
use std::collections::HashMap;

use fontdue::{Font, FontSettings, Metrics};
use tiny_skia::{Color, Pixmap};

/// Cap-height as a fraction of the em size. The UI text is uppercase-only, so
/// this drives vertical centering and `fit_px` sizing.
pub const CAP_RATIO: f32 = 0.72;

struct Renderer {
    font: Font,
    cache: HashMap<(char, u32), (Metrics, Vec<u8>)>,
}

impl Renderer {
    fn new() -> Self {
        Self {
            font: load_font(),
            cache: HashMap::new(),
        }
    }

    /// Rasterized glyph (metrics + coverage bitmap) for `ch` at `px`, cached.
    fn glyph(&mut self, ch: char, px: u32) -> &(Metrics, Vec<u8>) {
        let font = &self.font;
        self.cache
            .entry((ch, px))
            .or_insert_with(|| font.rasterize(ch, px as f32))
    }
}

thread_local! {
    static RENDERER: RefCell<Renderer> = RefCell::new(Renderer::new());
}

fn load_font() -> Font {
    // Bold monospace faces, best-first. Consolas Bold matches the original app.
    const CANDIDATES: &[&str] = &[
        r"C:\Windows\Fonts\consolab.ttf", // Consolas Bold
        r"C:\Windows\Fonts\consola.ttf",  // Consolas
        r"C:\Windows\Fonts\lucon.ttf",    // Lucida Console
        r"C:\Windows\Fonts\cour.ttf",     // Courier New
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
        "/usr/share/fonts/truetype/liberation2/LiberationMono-Bold.ttf",
        "/usr/share/fonts/truetype/liberation2/LiberationMono-Regular.ttf",
        // Android system monospace faces (companion display).
        "/system/fonts/RobotoMono-Bold.ttf",
        "/system/fonts/RobotoMono-Regular.ttf",
        "/system/fonts/DroidSansMono.ttf",
        "/system/fonts/CutiveMono.ttf",
    ];
    for path in CANDIDATES {
        if let Ok(bytes) = std::fs::read(path) {
            if let Ok(font) = Font::from_bytes(bytes, FontSettings::default()) {
                return font;
            }
        }
    }
    panic!("no supported system monospace font found");
}

/// Advance width in pixels of `text` rendered at `px` em size.
#[must_use]
pub fn measure(text: &str, px: f32) -> f32 {
    let p = px.round().max(1.0) as u32;
    RENDERER.with(|r| {
        let mut r = r.borrow_mut();
        text.chars().map(|c| r.glyph(c, p).0.advance_width).sum()
    })
}

/// Largest em size at which `text` fits within `max_w` x `max_h` pixels.
#[must_use]
pub fn fit_px(text: &str, max_w: f32, max_h: f32) -> f32 {
    let w_ref = measure(text, 100.0).max(1.0);
    let by_w = max_w / w_ref * 100.0;
    let by_h = max_h / CAP_RATIO;
    by_w.min(by_h).max(8.0)
}

/// Draws `text` into `pixmap` with its cap-top at `(x, y_top)` and returns the
/// advance width consumed. Coverage is alpha-composited (SrcOver) in
/// premultiplied space.
pub fn draw(pixmap: &mut Pixmap, x: f32, y_top: f32, text: &str, px: f32, color: Color) -> f32 {
    let p = px.round().max(1.0) as u32;
    let baseline = y_top + px * CAP_RATIO;
    let pw = pixmap.width() as i32;
    let ph = pixmap.height() as i32;
    let stride = pixmap.width() as usize;
    let (cr, cg, cb, ca) = (color.red(), color.green(), color.blue(), color.alpha());
    let data = pixmap.data_mut();

    let mut pen = x;
    RENDERER.with(|r| {
        let mut r = r.borrow_mut();
        for ch in text.chars() {
            let (m, bm) = r.glyph(ch, p);
            let gx = (pen + m.xmin as f32).round() as i32;
            let gy = (baseline - (m.ymin as f32 + m.height as f32)).round() as i32;
            for row in 0..m.height {
                let py = gy + row as i32;
                if py < 0 || py >= ph {
                    continue;
                }
                for col in 0..m.width {
                    let cov = bm[row * m.width + col];
                    if cov == 0 {
                        continue;
                    }
                    let pxc = gx + col as i32;
                    if pxc < 0 || pxc >= pw {
                        continue;
                    }
                    let a = (cov as f32 / 255.0) * ca;
                    if a <= 0.0 {
                        continue;
                    }
                    let idx = (py as usize * stride + pxc as usize) * 4;
                    let inv = 1.0 - a;
                    // Premultiplied source over premultiplied destination.
                    let dr = data[idx] as f32 / 255.0;
                    let dg = data[idx + 1] as f32 / 255.0;
                    let db = data[idx + 2] as f32 / 255.0;
                    let da = data[idx + 3] as f32 / 255.0;
                    data[idx] = (((cr * a + dr * inv) * 255.0).round()).clamp(0.0, 255.0) as u8;
                    data[idx + 1] = (((cg * a + dg * inv) * 255.0).round()).clamp(0.0, 255.0) as u8;
                    data[idx + 2] = (((cb * a + db * inv) * 255.0).round()).clamp(0.0, 255.0) as u8;
                    data[idx + 3] = (((a + da * inv) * 255.0).round()).clamp(0.0, 255.0) as u8;
                }
            }
            pen += m.advance_width;
        }
    });
    pen - x
}
