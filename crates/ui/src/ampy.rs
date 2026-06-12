//! Ampy, the chip mascot — frame-strip sprite player and mood model.
//!
//! The art ships as horizontal strips of contiguous 128x128 frames on
//! transparency (one strip per animation, authored at 8 fps). Strips are
//! decoded once per [`crate::scene::Scene`] and split into individual frames so
//! the renderer can blit any frame with a plain pixmap draw.

use crate::theme::SkinKind;
use tiny_skia::{Pixmap, PixmapPaint, Transform};

/// Authored playback rate of every strip.
pub const FPS: f32 = 8.0;
/// Source frame edge in pixels (strips are N frames of 128x128).
pub const FRAME_PX: u32 = 128;

/// One full set of mood strips, embedded per theme. Ampy98 keeps the beige
/// chip; every other skin uses the cyan phosphor recolor.
struct StripSet {
    enter: &'static [u8],
    idle: &'static [u8],
    busy: &'static [u8],
    panic: &'static [u8],
    sleep: &'static [u8],
    greet: &'static [u8],
    disconnected: &'static [u8],
    walk_left: &'static [u8],
    walk_right: &'static [u8],
    knock: &'static [u8],
}

static AMPY98_SET: StripSet = StripSet {
    enter: include_bytes!("../assets/ampy/ampy98/enter.png"),
    idle: include_bytes!("../assets/ampy/ampy98/idle.png"),
    busy: include_bytes!("../assets/ampy/ampy98/busy.png"),
    panic: include_bytes!("../assets/ampy/ampy98/panic.png"),
    sleep: include_bytes!("../assets/ampy/ampy98/sleep.png"),
    greet: include_bytes!("../assets/ampy/ampy98/greet.png"),
    disconnected: include_bytes!("../assets/ampy/ampy98/disconnected.png"),
    walk_left: include_bytes!("../assets/ampy/ampy98/walk_left.png"),
    walk_right: include_bytes!("../assets/ampy/ampy98/walk_right.png"),
    knock: include_bytes!("../assets/ampy/ampy98/knock.png"),
};

static CYAN_SET: StripSet = StripSet {
    enter: include_bytes!("../assets/ampy/cyan/enter.png"),
    idle: include_bytes!("../assets/ampy/cyan/idle.png"),
    busy: include_bytes!("../assets/ampy/cyan/busy.png"),
    panic: include_bytes!("../assets/ampy/cyan/panic.png"),
    sleep: include_bytes!("../assets/ampy/cyan/sleep.png"),
    greet: include_bytes!("../assets/ampy/cyan/greet.png"),
    disconnected: include_bytes!("../assets/ampy/cyan/disconnected.png"),
    walk_left: include_bytes!("../assets/ampy/cyan/walk_left.png"),
    walk_right: include_bytes!("../assets/ampy/cyan/walk_right.png"),
    knock: include_bytes!("../assets/ampy/cyan/knock.png"),
};

/// What Ampy is feeling. His mood is the system summary: glance at the pet,
/// know your PC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AmpyMood {
    /// Boot/materialize animation; plays once, then hand over to `Idle`.
    Enter,
    Idle,
    /// Something is above its warn threshold — working hard, not in trouble.
    Busy,
    /// Critical usage or temperature.
    Panic,
    /// Everything is quiet.
    Sleep,
    /// Wave hello; plays once. Used when the companion link comes up.
    Greet,
    /// Sad and teary: the PC link is down and Ampy is homesick.
    Disconnected,
    /// Patrol gait heading left. (Current strips are placeholders derived
    /// from idle; drop real walk art into `walk_left.png` to replace.)
    WalkLeft,
    /// Patrol gait heading right (placeholder, see `WalkLeft`).
    WalkRight,
    /// Rapping on a troubled card on arrival; plays once, then panic takes
    /// over. (Placeholder strip reuses the greet wave.)
    Knock,
}

impl AmpyMood {
    /// One-shot animations clamp on their last frame; the rest loop.
    #[must_use]
    pub fn loops(self) -> bool {
        !matches!(self, Self::Enter | Self::Greet | Self::Knock)
    }

    /// Default speech-bubble line for the mood.
    #[must_use]
    pub fn bubble(self) -> &'static str {
        match self {
            Self::Enter => "AMPY STARTING",
            Self::Idle => "COMFY IN HERE",
            Self::Busy => "CRUNCHING...",
            Self::Panic => "RED LINES!",
            Self::Sleep => "ZZZ...",
            Self::Greet => "HELLO!",
            Self::Disconnected => "WHERE'S MY PC?",
            Self::WalkLeft | Self::WalkRight => "ON MY WAY",
            Self::Knock => "HEY IN THERE!",
        }
    }
}

/// All of Ampy's decoded animations.
pub struct AmpySprites {
    enter: Vec<Pixmap>,
    idle: Vec<Pixmap>,
    busy: Vec<Pixmap>,
    panic: Vec<Pixmap>,
    sleep: Vec<Pixmap>,
    greet: Vec<Pixmap>,
    disconnected: Vec<Pixmap>,
    walk_left: Vec<Pixmap>,
    walk_right: Vec<Pixmap>,
    knock: Vec<Pixmap>,
}

impl AmpySprites {
    #[must_use]
    pub fn load(skin: SkinKind) -> Self {
        let set = match skin {
            SkinKind::Ampy98 => &AMPY98_SET,
            _ => &CYAN_SET,
        };
        Self {
            enter: split_strip(set.enter),
            idle: split_strip(set.idle),
            busy: split_strip(set.busy),
            panic: split_strip(set.panic),
            sleep: split_strip(set.sleep),
            greet: split_strip(set.greet),
            disconnected: split_strip(set.disconnected),
            walk_left: split_strip(set.walk_left),
            walk_right: split_strip(set.walk_right),
            knock: split_strip(set.knock),
        }
    }

    /// The frame to show for `mood` at `secs` since the mood began. Returns
    /// `None` only if the strip failed to decode.
    #[must_use]
    pub fn frame(&self, mood: AmpyMood, secs: f32) -> Option<&Pixmap> {
        let frames = match mood {
            AmpyMood::Enter => &self.enter,
            AmpyMood::Idle => &self.idle,
            AmpyMood::Busy => &self.busy,
            AmpyMood::Panic => &self.panic,
            AmpyMood::Sleep => &self.sleep,
            AmpyMood::Greet => &self.greet,
            AmpyMood::Disconnected => &self.disconnected,
            AmpyMood::WalkLeft => &self.walk_left,
            AmpyMood::WalkRight => &self.walk_right,
            AmpyMood::Knock => &self.knock,
        };
        if frames.is_empty() {
            return None;
        }
        let index = (secs.max(0.0) * FPS) as usize;
        let index = if mood.loops() {
            index % frames.len()
        } else {
            index.min(frames.len() - 1)
        };
        frames.get(index)
    }

    /// Seconds a one-shot animation takes before the caller should fall back
    /// to a looping mood.
    #[must_use]
    pub fn duration(&self, mood: AmpyMood) -> f32 {
        let frames = match mood {
            AmpyMood::Enter => self.enter.len(),
            AmpyMood::Greet => self.greet.len(),
            AmpyMood::Knock => self.knock.len(),
            _ => return f32::INFINITY,
        };
        frames as f32 / FPS
    }
}

/// Decodes a strip and splits it into square frames.
fn split_strip(bytes: &[u8]) -> Vec<Pixmap> {
    let Ok(strip) = Pixmap::decode_png(bytes) else {
        return Vec::new();
    };
    let count = strip.width() / FRAME_PX;
    (0..count)
        .filter_map(|i| {
            let mut frame = Pixmap::new(FRAME_PX, FRAME_PX)?;
            frame.draw_pixmap(
                -((i * FRAME_PX) as i32),
                0,
                strip.as_ref(),
                &PixmapPaint::default(),
                Transform::identity(),
                None,
            );
            Some(frame)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_decode_with_expected_frame_counts() {
        for skin in [SkinKind::Ampy98, SkinKind::Classic] {
            let sprites = AmpySprites::load(skin);
            assert_eq!(sprites.enter.len(), 9);
            assert_eq!(sprites.idle.len(), 10);
            assert_eq!(sprites.busy.len(), 8);
            assert_eq!(sprites.panic.len(), 6);
            assert_eq!(sprites.sleep.len(), 5);
            assert_eq!(sprites.greet.len(), 8);
            assert_eq!(sprites.disconnected.len(), 8);
            assert_eq!(sprites.walk_left.len(), 8);
            assert_eq!(sprites.walk_right.len(), 8);
            assert_eq!(sprites.knock.len(), 8);
        }
    }

    #[test]
    fn one_shots_clamp_and_loops_wrap() {
        let sprites = AmpySprites::load(SkinKind::Classic);
        // Past the end: greet clamps to its last frame.
        let last = sprites.frame(AmpyMood::Greet, 100.0).unwrap();
        assert_eq!(
            last.data(),
            sprites.greet.last().unwrap().data(),
            "one-shot should clamp"
        );
        // Idle wraps: frame at one full loop equals frame zero.
        let loop_len = sprites.idle.len() as f32 / FPS;
        assert_eq!(
            sprites.frame(AmpyMood::Idle, loop_len).unwrap().data(),
            sprites.frame(AmpyMood::Idle, 0.0).unwrap().data()
        );
    }
}
