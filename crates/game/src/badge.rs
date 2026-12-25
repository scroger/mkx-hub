//! Small replay notifications, drawn at 200% and downsampled once per change.
pub(crate) const WIDTH: usize = 248;
pub(crate) const HEIGHT: usize = 96;

// Match the launcher theme. Playback uses no game fonts or textures.
const PANEL: [u8; 4] = [0x10, 0x11, 0x14, 255];
const BORDER: [u8; 4] = [0x38, 0x36, 0x34, 255];
const GOLD: [u8; 4] = [0xf2, 0xc5, 0x6b, 255];
const TEXT: [u8; 4] = [0xec, 0xed, 0xed, 255];
const STRIDE: usize = 1 + 32 * 40;
const MASKS: &[u8; 24 * STRIDE] = include_bytes!(concat!(env!("OUT_DIR"), "/replay-glyphs.bin"));
pub(crate) const SPEEDS: [&str; 5] = ["×0.25", "×0.5", "×1", "×2", "×4"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Indicator {
    Speed(u8),
    Pause,
    Frame(u32),
}

impl Indicator {
    /// Low 33 bits of the notification. High bits hold the display generation.
    pub fn code(self) -> u64 {
        match self {
            Self::Speed(i @ 0..=4) => u64::from(i),
            Self::Speed(_) => (1 << 33) - 1,
            Self::Pause => 5,
            Self::Frame(n) => 6 + u64::from(n),
        }
    }

    pub fn from_code(code: u64) -> Option<Self> {
        match code {
            0..=4 => Some(Self::Speed(code as u8)),
            5 => Some(Self::Pause),
            _ => Some(Self::Frame(u32::try_from(code - 6).ok()?)),
        }
    }
}

#[derive(Debug)]
pub struct Badge {
    full: Vec<u8>,
    half: Vec<u8>,
}

impl Badge {
    pub fn rgba(&self) -> &[u8] {
        &self.full
    }

    pub fn half_rgba(&self) -> &[u8] {
        &self.half
    }

    pub fn render(indicator: Indicator) -> Option<Self> {
        let mut pixels = vec![BORDER; WIDTH * HEIGHT];
        let mut rect = |x: usize, y: usize, w: usize, h: usize, color| {
            for row in pixels.as_chunks_mut::<WIDTH>().0.iter_mut().skip(y).take(h) {
                row[x..x + w].fill(color);
            }
        };
        rect(2, 2, WIDTH - 4, HEIGHT - 4, PANEL);
        if indicator == Indicator::Pause {
            rect(108, 29, 10, 38, GOLD);
            rect(130, 29, 10, 38, GOLD);
        } else {
            // Play triangle and the extra stroke for single-step.
            let step = matches!(indicator, Indicator::Frame(_));
            let x = if step { 21 } else { 28 };
            for y in 0usize..28 {
                // Fractional edge coverage keeps the diagonal smooth at both sizes.
                let span = (2 * y.min(27 - y) + 1) * 20;
                let width = span / 28;
                rect(x, 34 + y, width, 1, GOLD);
                let edge = mix(PANEL, GOLD, ((span % 28) * 255 / 28) as u8);
                rect(x + width, 34 + y, 1, 1, edge);
            }
            if step {
                rect(45, 34, 5, 28, GOLD);
            }
            rect(72, 26, 2, 44, BORDER);
            match indicator {
                Indicator::Speed(i) => {
                    let speed = SPEEDS.get(usize::from(i))?;
                    for n in 0..5 {
                        rect(
                            98 + n * 26,
                            72,
                            20,
                            4,
                            if n == usize::from(i) { GOLD } else { BORDER },
                        );
                    }
                    draw_text(&mut pixels, speed, 159, 42)?;
                }
                Indicator::Frame(tick) => draw_text(&mut pixels, &tick.to_string(), 159, 48)?,
                Indicator::Pause => return None,
            }
        }
        Self::from_rgba(pixels.into_flattened())
    }

    /// The D3D upload requires this exact RGBA byte count.
    pub fn from_rgba(rgba: Vec<u8>) -> Option<Self> {
        if rgba.len() != WIDTH * HEIGHT * 4 {
            return None;
        }
        let mut small = Vec::with_capacity(WIDTH * HEIGHT);
        for y in (0..HEIGHT).step_by(2) {
            for x in (0..WIDTH).step_by(2) {
                for channel in 0..4 {
                    let i = 4 * (y * WIDTH + x) + channel;
                    let sum: u16 = [0, 4, 4 * WIDTH, 4 * WIDTH + 4]
                        .into_iter()
                        .map(|offset| u16::from(rgba[i + offset]))
                        .sum();
                    small.push(((sum + 2) / 4) as u8);
                }
            }
        }
        Some(Self {
            full: rgba,
            half: small,
        })
    }
}

fn mix(mut bg: [u8; 4], color: [u8; 4], alpha: u8) -> [u8; 4] {
    let a = u16::from(alpha);
    for (channel, fg) in bg.iter_mut().zip(color) {
        *channel = ((u16::from(*channel) * (255 - a) + u16::from(fg) * a + 127) / 255) as u8;
    }
    bg
}

fn draw_text(pixels: &mut [[u8; 4]], text: &str, cx: usize, cy: usize) -> Option<()> {
    let small = text.chars().count() > 6;
    let glyphs = text.chars().map(|ch| {
        let n = match ch {
            '.' => 10,
            '×' => 11,
            _ => ch.to_digit(10)? as usize,
        };
        let start = (n + if small { 12 } else { 0 }) * STRIDE;
        let glyph = MASKS.get(start..start + STRIDE)?;
        Some((usize::from(glyph[0]), &glyph[1..]))
    });
    let width: usize = glyphs.clone().flatten().map(|(advance, _)| advance).sum();
    if width > 156 {
        return None;
    }
    let mut x = cx.checked_sub(width / 2)?;
    let y = cy - if small { 24 } else { 19 };
    for glyph in glyphs {
        let (advance, mask) = glyph?;
        for (row, coverage) in mask.as_chunks::<32>().0.iter().enumerate() {
            let at = (y + row) * WIDTH + x;
            let line = pixels.get_mut(at..at + advance)?;
            for (p, &a) in line.iter_mut().zip(coverage) {
                *p = mix(*p, TEXT, a);
            }
        }
        x += advance;
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_include_the_entire_tick_range() {
        let mut images = Vec::new();
        for indicator in (0..5)
            .map(Indicator::Speed)
            .chain([Indicator::Pause])
            .chain([0, 1, 252, 253, 12345, 999999, 1000000, u32::MAX].map(Indicator::Frame))
        {
            assert_eq!(Indicator::from_code(indicator.code()), Some(indicator));
            let badge = Badge::render(indicator).unwrap();
            assert_eq!(badge.rgba().len(), WIDTH * HEIGHT * 4);
            assert_eq!(badge.half_rgba().len(), WIDTH * HEIGHT);
            for image in [badge.rgba(), badge.half_rgba()] {
                let pixels = image.as_chunks::<4>().0;
                assert!(pixels.iter().all(|p| p[3] == 255));
                assert!(pixels.contains(&GOLD));
                assert_eq!(pixels.contains(&TEXT), indicator != Indicator::Pause);
            }
            assert!(!images.contains(&badge.half));
            images.push(badge.half);
        }
    }

    #[test]
    fn malformed_tiles_never_reach_the_renderer() {
        assert!(Badge::from_rgba(Vec::new()).is_none());
        assert!(Badge::from_rgba(vec![0; WIDTH * HEIGHT * 4 + 1]).is_none());
        assert!(Indicator::from_code(6 + u64::from(u32::MAX) + 1).is_none());
        assert!(Badge::render(Indicator::Speed(5)).is_none());
        assert!(Indicator::from_code(Indicator::Speed(5).code()).is_none());
    }
}
