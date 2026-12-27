//! Home backgrounds from the local installation, shaded once outside the UI thread.
use super::*;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

struct Screen(&'static str, u64, usize, u128, usize);
include!("screens.rs");

pub const WIDTH: u32 = 960;
pub const HEIGHT: u32 = 540;
const FACTIONS: usize = 5;
const FIGHTERS: usize = SCREENS.len() - FACTIONS;

// A narrow crop of the snow-covered Lin Kuei menu, above the menu text.
pub const STRIP_HEIGHT: u32 = 96;
pub fn menu_strip(folder: &Path) -> Option<Vec<u8>> {
    let image = load(folder, FIGHTERS + 2)?;
    let stride = WIDTH as usize * 4;
    let top = 52 * stride;
    Some(
        image
            .get(top..top + STRIP_HEIGHT as usize * stride)?
            .to_vec(),
    )
}

/// Only portrait slots select files. Never construct a path from a player name.
pub fn key(avatar: i32) -> usize {
    static FACTION: OnceLock<usize> = OnceLock::new();
    if let Some(i) = usize::try_from(avatar).ok().and_then(|a| a.checked_sub(1))
        && i.is_multiple_of(4)
        && i / 4 < FIGHTERS
    {
        return i / 4;
    }
    *FACTION.get_or_init(|| {
        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        FIGHTERS + (seed.as_nanos() / 1000 % FACTIONS as u128) as usize
    })
}

/// RGBA pixels ready to upload once. Desktop and overlay consume the same pair.
#[derive(Debug)]
pub struct Layer {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}
impl Layer {
    fn canvas(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            rgba: [11, 12, 15, 255].repeat((width * height) as usize),
        }
    }
}

#[derive(Debug)]
pub struct Background {
    pub image: Layer,
    pub dark: Option<Layer>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HomeMode {
    Dark,
    Bright,
    Animated,
}

impl HomeMode {
    pub fn select(home_light: bool, animations: bool) -> Self {
        match (home_light, animations) {
            (false, _) => Self::Dark,
            (true, false) => Self::Bright,
            (true, true) => Self::Animated,
        }
    }
}

/// Static modes use a single 960x540 image. The animated mode produces
/// both layers from the same decoded BC7 blocks.
pub fn home(folder: &Path, index: usize, mode: HomeMode) -> Option<Background> {
    decode(
        folder,
        index,
        mode,
        index >= FIGHTERS && mode != HomeMode::Dark,
    )
}

pub fn load(folder: &Path, index: usize) -> Option<Vec<u8>> {
    Some(decode(folder, index, HomeMode::Bright, false)?.image.rgba)
}

fn screen(folder: &Path, index: usize) -> Option<(Vec<u8>, usize)> {
    let Screen(name, offset, len, digest, focus) = *SCREENS.get(index)?;
    let mut input = File::open(folder.join(name)).ok()?;
    input.seek(SeekFrom::Start(offset)).ok()?;
    let mut bytes = vec![0; len];
    input.read_exact(&mut bytes).ok()?;
    if Sha256::digest(&bytes)[..16] != digest.to_be_bytes() {
        return None;
    }
    Some((unpack(&bytes)?, focus))
}

fn decode(folder: &Path, index: usize, mode: HomeMode, detail: bool) -> Option<Background> {
    let (raw, focus) = screen(folder, index)?;
    let mut out = Background {
        image: if detail {
            Layer::canvas(WIDTH * 2, HEIGHT * 2)
        } else {
            Layer::canvas(WIDTH, HEIGHT)
        },
        dark: (mode == HomeMode::Animated).then(|| Layer::canvas(WIDTH, HEIGHT)),
    };
    let shading = Shading {
        focus,
        lighting: Lighting::for_screen(index),
        brighten: mode != HomeMode::Dark,
        detail: detail.then(Faction::new),
    };
    tiles(&raw, |tile, width, x, y| {
        shading.tile(tile, width, x, y, &mut out)
    })?;
    Some(out)
}

/// The About scene uses the original colors behind the two fighters.
pub(super) fn tower(folder: &Path) -> Option<Vec<u8>> {
    let (raw, _) = screen(folder, FIGHTERS)?;
    let mut rgba = vec![0; (4 * WIDTH * HEIGHT) as usize];
    tiles(&raw, |tile, width, left, top| {
        for (i, block) in tile.as_chunks::<16>().0.iter().enumerate() {
            let x = left + 2 * (i % (width / 4));
            let y = top + 2 * (i / (width / 4));
            if y >= HEIGHT as usize {
                break;
            }
            let mut px = [0; 64];
            bcdec_rs::bc7(block, &mut px, 16);
            for j in 0..2 {
                let dst = 4 * ((y + j) * WIDTH as usize + x);
                for k in 0..8 {
                    let p = j * 32 + k + (k / 4) * 4;
                    rgba[dst + k] =
                        ((px[p] as u16 + px[p + 4] as u16 + px[p + 16] as u16 + px[p + 20] as u16)
                            / 4) as u8;
                }
            }
        }
    })?;
    Some(rgba)
}

// Eight BC7 tiles cover 1920 x 1088, with eight padding rows.
fn tiles(mut textures: &[u8], mut visit: impl FnMut(&[u8], usize, usize, usize)) -> Option<()> {
    for row in 0..2 {
        let mut x = 0;
        for width in [1024, 512, 256, 128] {
            let height = if row == 0 { 1024 } else { 64 };
            let (tile, rest) = textures.split_at_checked(313 + width * height)?;
            textures = rest;
            visit(&tile[305..305 + width * height], width, x, row * 512);
            x += width / 2;
        }
    }
    Some(())
}

fn unpack(mut bytes: &[u8]) -> Option<Vec<u8>> {
    const CHUNKS: [usize; 5] = [524288, 524288, 313, 524288, 518355];
    const BLOCK: usize = 131072;
    let mut raw = vec![0; CHUNKS.iter().sum()];
    let mut dest = raw.as_mut_slice();
    for len in CHUNKS {
        let (header, rest) = bytes.split_at_checked(32 + 16 * len.div_ceil(BLOCK))?;
        bytes = rest;
        let (chunk, rest) = dest.split_at_mut_checked(len)?;
        dest = rest;
        for (size, block) in header[32..]
            .as_chunks::<16>()
            .0
            .iter()
            .zip(chunk.chunks_mut(BLOCK))
        {
            let count = usize::try_from(u64::from_le_bytes(size[..8].try_into().ok()?)).ok()?;
            let (data, rest) = bytes.split_at_checked(count)?;
            bytes = rest;
            if lzokay::decompress::decompress(data, block).ok()? != block.len() {
                return None;
            }
        }
    }
    bytes.is_empty().then_some(raw)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Lighting {
    Arena,
    Fighter,
    Alien,
    Cassie,
    Dvorah,
}

impl Lighting {
    fn for_screen(index: usize) -> Self {
        if index >= FIGHTERS {
            return Self::Arena;
        }
        match ICONS[4 * index].0 {
            "alien" => Self::Alien,
            "cagejr" => Self::Cassie,
            "ladybug" => Self::Dvorah,
            _ => Self::Fighter,
        }
    }

    // Work in the final 960 x 540 canvas so the highlight stays aligned
    // with the character regardless of the window size or UI renderer.
    fn highlight(self, x: usize, y: usize, base: u8) -> u8 {
        if self == Self::Arena || base == 0 {
            return base;
        }
        let (x, y) = (x as f32, y as f32);
        let spot = |cx: f32, cy: f32, rx: f32, ry: f32| {
            (1.0_f32 - ((x - cx) / rx).powi(2) - ((y - cy) / ry).powi(2)).max(0.)
        };
        let gain = match self {
            Self::Alien => 2.8 * spot(580., 137., 245., 214.),
            Self::Cassie => {
                // Subdue the rim beyond the hair and glasses.
                let face = (spot(589., 130., 73., 96.) * 2.4).min(1.);
                (1.54 * face - 0.34) * spot(580., 145., 230., 218.)
            }
            _ => 1.2 * spot(580., 145., 230., 218.),
        };
        let lit = f32::from(base) * (1. + gain);
        if matches!(self, Self::Alien | Self::Dvorah) {
            return lit.min(124.) as u8;
        }
        // Compress only the brightest highlights to retain detail in armor.
        if lit > 86. {
            (86. + (lit - 86.) / (1. + (lit - 86.) / 100.)) as u8
        } else {
            lit as u8
        }
    }
}

// The menu panorama's luminance curve, with the brightest parts of the
// faction artwork attenuated underneath the centered logo.
struct Faction {
    columns: Vec<(f32, f32)>,
    rows: Vec<(f32, f32)>,
}
impl Faction {
    fn new() -> Self {
        let columns = (0..WIDTH * 2)
            .map(|i| {
                let x = (i as f32 + 0.5) / (WIDTH * 2) as f32;
                let edge = 0.25 + 0.75 * (x.min(1. - x) / 0.0875).min(1.);
                (edge, ((x - 0.5) / 0.31).powi(2))
            })
            .collect();
        let rows = (0..HEIGHT * 2)
            .map(|j| {
                let y = (j as f32 + 0.5) / (HEIGHT * 2) as f32;
                (0.84 * (1. - 0.52 * y.powf(2.4)), ((y - 0.46) / 0.6).powi(2))
            })
            .collect();
        Self { columns, rows }
    }
    fn block(&self, out: &mut [u8], left: usize, top: usize, px: &[u8; 64]) {
        for (i, p) in px.as_chunks::<4>().0.iter().enumerate() {
            let (x, y) = (left + i % 4, top + i / 4);
            let (edge, dx) = self.columns[x];
            let (fade, dy) = self.rows[y];
            let light = (p[0] as f32 + 2. * p[1] as f32 + p[2] as f32) * 0.25;
            let veil = 1. - 0.63 * (1. - dx - dy).max(0.).powi(2);
            let v = (light * fade * edge * veil).round() as u8;
            let dst = 4 * (y * self.columns.len() + x);
            out[dst..dst + 3].copy_from_slice(&[7 + v, 8 + v, 11 + v]);
        }
    }
}

struct Shading {
    focus: usize,
    lighting: Lighting,
    brighten: bool,
    detail: Option<Faction>,
}

impl Shading {
    fn tile(&self, tile: &[u8], width: usize, base_x: usize, base_y: usize, out: &mut Background) {
        const W: usize = WIDTH as usize;
        let focus = self.focus;
        let anchor = if focus == 0 { 0 } else { 586 };
        let lift = if self.lighting == Lighting::Alien {
            24
        } else {
            0
        };
        for (row, line) in tile.chunks_exact(width * 4).enumerate() {
            let y = base_y + row * 2;
            if y >= HEIGHT as usize {
                break;
            }
            // The Alien framing predates the transition. Shift both endpoints
            // together so a partial blend cannot show two silhouettes.
            let Some(top) = y.checked_sub(lift) else {
                continue;
            };
            for (col, block) in line.as_chunks::<16>().0.iter().enumerate() {
                let source = base_x + col * 2;
                let Some(x) = (source + anchor).checked_sub(focus) else {
                    continue;
                };
                if x >= W {
                    break;
                }
                let mut px = [0; 64];
                bcdec_rs::bc7(block, &mut px, 16);
                if let Some(curve) = &self.detail {
                    curve.block(&mut out.image.rgba, 2 * x, 2 * y, &px);
                    if out.dark.is_none() {
                        continue;
                    }
                }
                let edge = (W - x).min(x).min(source).min(W - source).min(84);
                let amount = (if focus != 0 { 44 } else { 29 }) * (540 - y) * edge / (540 * 84);
                for (start, offset) in [(0, 0), (8, 1), (32, W), (40, W + 1)] {
                    let mut light = 0;
                    for i in [start, start + 4, start + 16, start + 20] {
                        light += usize::from(px[i])
                            + 2 * usize::from(px[i + 1])
                            + usize::from(px[i + 2]);
                    }
                    let base = (light * amount / 1600) as u8;
                    let dst = (top * W + x + offset) * 4;
                    if let Some(dark) = &mut out.dark {
                        dark.rgba[dst..dst + 3].copy_from_slice(&[11 + base, 12 + base, 15 + base]);
                    }
                    if self.detail.is_none() {
                        let v = if self.brighten {
                            self.lighting
                                .highlight(x + offset % W, top + offset / W, base)
                        } else {
                            base
                        };
                        out.image.rgba[dst..dst + 3].copy_from_slice(&[11 + v, 12 + v, 15 + v]);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn disabled_lighting_never_needs_a_transition() {
        for enabled in [true, false] {
            assert_eq!(HomeMode::select(false, enabled), HomeMode::Dark);
        }
        assert_eq!(HomeMode::select(true, false), HomeMode::Bright);
        assert_eq!(HomeMode::select(true, true), HomeMode::Animated);
    }

    #[test]
    fn only_known_portraits_select_fighters() {
        assert_eq!(FIGHTERS * 4, ICONS.len());
        for (i, s) in SCREENS[..FIGHTERS].iter().enumerate() {
            let id = ICONS[4 * i].0;
            assert_eq!(key(slot(id)), i);
            assert!(s.0.to_lowercase().starts_with(&format!("loadscreen_{id}_")));
        }
        let default = key(0);
        assert!((FIGHTERS..SCREENS.len()).contains(&default));
        for id in [-1, 2, random_slot(), i32::MAX] {
            assert_eq!(key(id), default);
        }
    }
    #[test]
    fn light_follows_the_face_without_raising_the_black_level() {
        let lighting = |id| Lighting::for_screen(key(slot(id)));
        for f in ICONS.iter().step_by(4) {
            let style = lighting(f.0);
            assert!(style.highlight(580, 145, 30) > 55, "{}", f.0);
            assert_eq!(style.highlight(580, 145, 0), 0);
            assert_eq!(style.highlight(850, 145, 45), 45);
        }
        let cassie = lighting("cagejr");
        assert!(cassie.highlight(592, 28, 62) < 62);
        assert!(cassie.highlight(594, 120, 35) > 70);
        assert!(lighting("mastermale") == Lighting::Fighter);
        assert!(lighting("alien") == Lighting::Alien);
        for i in FIGHTERS..SCREENS.len() {
            assert_eq!(Lighting::for_screen(i).highlight(580, 145, 30), 30);
        }
    }

    #[test]
    fn missing_truncated_and_modified_return_black_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let Screen(file, pos, len, _, _) = SCREENS[0];
        assert!(load(dir.path(), 0).is_none());
        let file = File::create(dir.path().join(file)).unwrap();
        assert!(load(dir.path(), 0).is_none());
        file.set_len(pos + len as u64).unwrap();
        assert!(load(dir.path(), 0).is_none());
        assert!(load(dir.path(), usize::MAX).is_none());
    }
    #[test]
    fn faction_curve_keeps_the_center_quiet() {
        let curve = Faction::new();
        let mut frame = Layer::canvas(2 * WIDTH, 2 * HEIGHT);
        let mut draw = |x: usize, y: usize| {
            curve.block(&mut frame.rgba, x, y, &[255; 64]);
            frame.rgba[(y * frame.width as usize + x) * 4]
        };
        let center = draw(960, 496);
        let side = draw(400, 496);
        assert!(center < side / 2 && side > 150);
        assert!(draw(0, 496) < center);
    }

    #[test]
    #[ignore = "requires MKX_ASSET_DIR with the game"]
    fn installed_home_layers_are_consistent() {
        let root = std::env::var_os("MKX_ASSET_DIR").unwrap();
        let dir = Path::new(&root);
        for i in 0..SCREENS.len() {
            let pair = home(dir, i, HomeMode::Animated).unwrap();
            let still = home(dir, i, HomeMode::Bright).unwrap();
            assert!(still.dark.is_none());
            assert!(still.image.rgba == pair.image.rgba);
            let dim = pair.dark.unwrap();
            let plain = home(dir, i, HomeMode::Dark).unwrap();
            assert!(plain.dark.is_none());
            assert_eq!((plain.image.width, plain.image.height), (WIDTH, HEIGHT));
            assert!(plain.image.rgba == dim.rgba);
            assert_eq!((dim.width, dim.height), (WIDTH, HEIGHT));
            assert!(dim.rgba != pair.image.rgba);
            let reference = load(dir, i).unwrap();
            if i >= FIGHTERS {
                assert!(reference == dim.rgba);
                assert_eq!(
                    (pair.image.width, pair.image.height),
                    (WIDTH * 2, HEIGHT * 2)
                );
            } else {
                assert!(reference == pair.image.rgba);
                // Reapplying only the intensity curve to the dark image must
                // reproduce the other endpoint without moving any pixel.
                let style = Lighting::for_screen(i);
                for (pos, px) in dim.rgba.as_chunks::<4>().0.iter().enumerate() {
                    let x = pos % WIDTH as usize;
                    let y = pos / WIDTH as usize;
                    assert_eq!(
                        style.highlight(x, y, px[0] - 11),
                        pair.image.rgba[4 * pos] - 11
                    );
                }
            }
        }
    }

    #[test]
    #[ignore = "requires MKX_ASSET_DIR with the game"]
    fn installed_screens() {
        let root = std::env::var_os("MKX_ASSET_DIR").unwrap();
        for (i, s) in SCREENS.iter().enumerate() {
            let img = load(Path::new(&root), i).expect(s.0);
            assert_eq!(img.len(), (WIDTH * HEIGHT * 4) as usize);
            assert!(img.as_chunks::<4>().0.iter().any(|p| p[0] > 30), "{}", s.0);
        }
    }
}
