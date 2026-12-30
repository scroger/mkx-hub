//! Static, light monochrome composition for About. Nothing here runs on
//! the game's render thread or requires a running game.
use super::{Block, Icon, decode_rows, read_blocks};
use std::hash::{BuildHasher, RandomState};
use std::path::Path;
use std::sync::OnceLock;

include!("pit.rs");
mod panorama;
mod preview;
pub use preview::Preview;
mod studio;

fn festive(month: i8, day: i8, draw: u8) -> bool {
    match (month, day) {
        (12, 15..=23) => draw == 0,
        (12, 24..=31) | (1, 1..=7) => draw < 2,
        _ => false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scene {
    Moon,
    Panorama,
    Mask,
    MaskFloor,
    MaskFloorGoro,
    Hat,
    Crossroads,
    Versus,
    Smoke,
}

// One ticket per subject. Neither camera angles nor rare details receive
// extra tickets. Versus is a separate draw for an eligible profile.
const SCENES: [Scene; 6] = [
    Scene::Moon,
    Scene::Panorama,
    Scene::Mask,
    Scene::Crossroads,
    Scene::Smoke,
    Scene::Hat,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choice {
    pub scene: Scene,
    pub sleigh: bool,
    pub close: bool,
    pub rocker: bool,
    pub bloody: bool,
    pub color: bool,
}

// Independent digits of one session draw: subject, camera, season,
// pose or blood, color, then the optional silhouette behind the mask.
fn select(month: i8, day: i8, draw: u64) -> Choice {
    let count = SCENES.len() as u64;
    let subject = SCENES[(draw % count) as usize];
    let camera = draw / count;
    let season = camera / 2;
    let detail = season / 4;
    let tint = detail / 20;
    let alternate = camera & 1 != 0;
    let standing = subject == Scene::Mask && alternate;
    let scene = if standing {
        if (tint / 100).is_multiple_of(20) {
            Scene::MaskFloorGoro
        } else {
            Scene::MaskFloor
        }
    } else {
        subject
    };
    Choice {
        scene,
        close: subject == Scene::Crossroads && alternate,
        sleigh: festive(month, day, (season % 4) as u8),
        rocker: subject == Scene::Crossroads && detail.is_multiple_of(20),
        bloody: standing && detail % 20 == 7,
        color: tint.is_multiple_of(100),
    }
}

// Try the same mask with Jason first if the optional model is missing.
// Allow either camera as a fallback, but never invent a new Easter egg.
fn candidates(requested: Scene) -> impl Iterator<Item = Scene> {
    let related: &[Scene] = match requested {
        Scene::MaskFloorGoro => &[Scene::MaskFloor, Scene::Mask],
        Scene::MaskFloor => &[Scene::Mask],
        Scene::Mask => &[Scene::MaskFloor],
        _ => &[],
    };
    std::iter::once(requested)
        .chain(related.iter().copied())
        .chain(
            SCENES
                .into_iter()
                .chain([Scene::MaskFloor])
                .filter(move |s| *s != requested && !related.contains(s)),
        )
}

/// Changes of installation, size or language never reroll the scene.
pub fn choice() -> Choice {
    if let Some(preview) = preview::SELECTED.get() {
        return preview.choice;
    }
    static PICK: OnceLock<Choice> = OnceLock::new();
    *PICK.get_or_init(|| {
        let today = crate::search::today();
        select(today.month(), today.day(), RandomState::new().hash_one(()))
    })
}

fn qualifies(matches: usize, ticket: u8) -> bool {
    matches > 0 && usize::from(ticket) < matches.min(9) + 1
}

/// One independent ticket per process. No retries on profile refresh.
/// Two fortieths for the first meeting, plus one per extra meeting up to ten.
pub fn versus(matches: usize) -> bool {
    if preview::SELECTED.get().is_some() {
        return false;
    }
    static TICKET: OnceLock<u8> = OnceLock::new();
    qualifies(
        matches,
        *TICKET.get_or_init(|| (RandomState::new().hash_one(()) % 40) as u8),
    )
}

fn draws_emblem(ticket: u64) -> bool {
    ticket.is_multiple_of(50)
}

/// Independent of the scene, its wordmark and the seasonal decorations.
pub fn show_emblem() -> bool {
    if let Some(preview) = preview::SELECTED.get() {
        return preview.emblem;
    }
    static SHOW: OnceLock<bool> = OnceLock::new();
    *SHOW.get_or_init(|| draws_emblem(RandomState::new().hash_one(())))
}

/// Bound the RGB cache even when a window spans multiple displays.
pub fn size(width: u32, height: u32) -> (u32, u32) {
    let factor = (width as f64 / 2560.).max(height as f64 / 1440.).max(1.);
    let fit = |n| ((f64::from(n) / factor).round() as u32).max(1);
    (fit(width), fit(height))
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn unit(x: f32) -> f32 {
    x.clamp(0., 1.)
}

// The same channel weights as the home backdrop. Keep coverage separately
// for the two mountain layers. Filter their premultiplied intensity.
struct Plane {
    width: usize,
    height: usize,
    values: Vec<u8>,
}
impl Plane {
    fn new(width: usize, height: usize, values: Vec<u8>) -> Self {
        Self {
            width,
            height,
            values,
        }
    }

    fn from_pixels(
        icon: &Icon,
        height: usize,
        pixels: &[u8],
        map: impl Fn(f32, f32) -> f32,
    ) -> Self {
        let values = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&[r, g, b, a]| {
                let grey = (r as f32 + 2. * g as f32 + b as f32) * 0.25;
                map(grey, a as f32 / 255.).round() as u8
            })
            .collect();
        Self::new(icon.2, height, values)
    }

    fn channel(&mut self, rgba: &[u8], channel: usize, premultiply: bool) {
        self.values.clear();
        self.values.extend(rgba.as_chunks::<4>().0.iter().map(|p| {
            if premultiply {
                (u16::from(p[channel]) * u16::from(p[3]) / 255) as u8
            } else {
                p[channel]
            }
        }));
    }

    fn load(folder: &Path, icon: &Icon, height: usize) -> Option<Self> {
        let pixels = decode_rows(folder, icon, height)?;
        Some(Self::from_pixels(icon, height, &pixels, |grey, _| grey))
    }

    fn sample(&self, u: f32, v: f32) -> f32 {
        let x = (u * self.width as f32 - 0.5).clamp(0., (self.width - 1) as f32);
        let y = (v * self.height as f32 - 0.5).clamp(0., (self.height - 1) as f32);
        let (i, j) = (x as usize, y as usize);
        let next = (i + 1).min(self.width - 1);
        let row = |k: usize| {
            let p = k * self.width;
            mix(
                self.values[p + i] as f32,
                self.values[p + next] as f32,
                x - i as f32,
            )
        };
        mix(row(j), row((j + 1).min(self.height - 1)), y - j as f32)
    }
}

// PT_Klaus_St is a planar silhouette. Read just its Y/Z coordinates and
// triangle indices from one verified block. No model data is shipped.
fn silhouette(raw: &[u8]) -> Option<Plane> {
    const W: usize = 1024;
    const H: usize = 276;
    let mut mask = vec![0; W * H];
    let mut points = [[0f32; 2]; 598];
    for (p, v) in points
        .iter_mut()
        .zip(raw.get(21552..28728)?.as_chunks::<12>().0)
    {
        let y = f32::from_le_bytes(v[4..8].try_into().ok()?);
        let z = f32::from_le_bytes(v[8..].try_into().ok()?);
        if !(y.abs() <= 150. && z.abs() <= 40.) {
            return None;
        }
        *p = [
            W as f32 * (0.5 + y / 305.3),
            H as f32 * 0.5 - z * W as f32 / 305.3,
        ];
    }
    for triangle in raw.get(35960..39554)?.as_chunks::<6>().0 {
        let at = |i: usize| {
            points
                .get(usize::from(u16::from_le_bytes([
                    triangle[i],
                    triangle[i + 1],
                ])))
                .copied()
        };
        let [a, b, c] = [at(0)?, at(2)?, at(4)?];
        let first = a[1].min(b[1]).min(c[1]).floor() as usize;
        let last = a[1].max(b[1]).max(c[1]).ceil() as usize;
        for row in first..last.min(H) {
            let y = row as f32 + 0.5;
            let (mut left, mut right) = (W, 0);
            for (p, q) in [(a, b), (b, c), (c, a)] {
                if (p[1] > y) != (q[1] > y) {
                    let x = mix(p[0], q[0], (y - p[1]) / (q[1] - p[1])).round() as usize;
                    left = left.min(x);
                    right = right.max(x.min(W));
                }
            }
            if left < right {
                mask[row * W + left..row * W + right].fill(255);
            }
        }
    }
    Some(Plane::new(W, H, mask))
}

fn load_sleigh(folder: &Path, show: bool) -> Option<Plane> {
    if !show {
        return None;
    }
    let bytes = read_blocks(folder, FILE, SLEIGH.0, SLEIGH.1, 53954)?;
    silhouette(&bytes)
}

struct Sky {
    galaxy: Plane,
    moon: Plane,
    clouds: Plane,
    peaks: Plane,
    coverage: Plane,
    sleigh: Option<Plane>,
}
impl Sky {
    fn load(folder: &Path, show: bool) -> Option<Self> {
        let moon = Plane::load(folder, &MOON, 1024)?;
        let galaxy = Plane::load(folder, &GALAXY, 1024)?;
        let clouds = Plane::load(folder, &CLOUDS, 512)?;
        let mountains = decode_rows(folder, &MOUNTAINS, 256)?;
        let peaks = Plane::from_pixels(&MOUNTAINS, 256, &mountains, |v, a| v * a);
        let coverage = Plane::from_pixels(&MOUNTAINS, 256, &mountains, |_, a| a * 255.);
        let sleigh = load_sleigh(folder, show);
        Some(Self {
            moon,
            galaxy,
            clouds,
            peaks,
            coverage,
            sleigh,
        })
    }

    fn ridge(&self, light: f32, u: f32, v: f32, brightness: f32, opacity: f32) -> f32 {
        if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
            return light;
        }
        let alpha = self.coverage.sample(u, v) / 255.;
        light * (1. - opacity * alpha) + self.peaks.sample(u, v) * brightness * opacity
    }

    fn color(
        folder: &Path,
        show: bool,
        pixels: &mut [u8],
        width: usize,
        height: usize,
        monochrome: Option<&mut [u8]>,
    ) -> Option<()> {
        // Both views share the same decoded tiles, geometry and seasonal roll.
        let moon = decode_rows(folder, &MOON, 1024)?;
        let galaxy = decode_rows(folder, &GALAXY, 1024)?;
        let clouds = decode_rows(folder, &CLOUDS, 512)?;
        let peaks = decode_rows(folder, &MOUNTAINS, 256)?;
        let mut sky = Self {
            moon: Plane::new(1024, 1024, vec![]),
            galaxy: Plane::new(1024, 1024, vec![]),
            clouds: Plane::new(1024, 512, vec![]),
            peaks: Plane::new(512, 256, vec![]),
            coverage: Plane::from_pixels(&MOUNTAINS, 256, &peaks, |_, a| a * 255.),
            sleigh: load_sleigh(folder, show),
        };
        if let Some(target) = monochrome {
            sky.moon = Plane::from_pixels(&MOON, 1024, &moon, |v, _| v);
            sky.galaxy = Plane::from_pixels(&GALAXY, 1024, &galaxy, |v, _| v);
            sky.clouds = Plane::from_pixels(&CLOUDS, 512, &clouds, |v, _| v);
            sky.peaks = Plane::from_pixels(&MOUNTAINS, 256, &peaks, |v, a| v * a);
            sky.render(target, width, height, None);
        }
        for channel in 0..3 {
            sky.moon.channel(&moon, channel, false);
            sky.galaxy.channel(&galaxy, channel, false);
            sky.clouds.channel(&clouds, channel, false);
            sky.peaks.channel(&peaks, channel, true);
            sky.render(pixels, width, height, Some(channel));
        }
        Some(())
    }

    fn render(&self, pixels: &mut [u8], width: usize, height: usize, channel: Option<usize>) {
        let (space, glow, lunar, background) = match channel {
            Some(0) => (11., 148., 28., 5.),
            Some(1) => (21., 196., 48., 6.),
            Some(2) => (40., 238., 73., 8.),
            _ => (23., 190., 49., 6.),
        };
        let aspect = width as f32 / height as f32;
        // Coordinates in the artwork are fractions of the viewport height.
        let radius = 0.24_f32.min(aspect * 0.21);
        let span = (aspect * 0.155).min(radius * 1.35);
        let (sin, cos) = 9f32.to_radians().sin_cos();
        let columns: Vec<_> = (0..width)
            .map(|i| {
                let x = (i as f32 + 0.5) / width as f32;
                let veil = if x < 0.23 {
                    mix(0., 0.08, x / 0.23)
                } else if x < 0.39 {
                    mix(0.08, 0.26, (x - 0.23) / 0.16)
                } else if x < 0.59 {
                    mix(0.26, 0.81, (x - 0.39) / 0.2)
                } else if x < 0.78 {
                    mix(0.81, 0.99, (x - 0.59) / 0.19)
                } else {
                    mix(0.99, 0.41, (x - 0.78) / 0.22)
                };
                let edge = 0.25 + 0.75 * unit(x.min(1. - x) / 0.0875);
                (x, veil, edge)
            })
            .collect();
        for (j, row) in pixels.chunks_exact_mut(width * 3).enumerate() {
            let y = (j as f32 + 0.5) / height as f32;
            let fade = 0.84 * (1. - 0.52 * y.powf(2.4));
            let sky = if y < 0.54 {
                mix(11., 48., y / 0.54)
            } else {
                mix(48., 9., (y - 0.54) / 0.46)
            };
            let vertical = if y < 0.24 {
                mix(0.55, 1., y / 0.24)
            } else if y < 0.57 {
                1.
            } else if y < 0.89 {
                mix(1., 0.15, (y - 0.57) / 0.32)
            } else {
                0.15 * unit((0.99 - y) / 0.10)
            };
            let fog = 0.42 * unit(((y - 0.24) / 0.72 - 0.1) / 0.35);
            let cloud_y = (y - 0.24 - (0.72 - 0.63 * aspect) * 0.58) / (0.63 * aspect);
            let galaxy_y = (y - (1. - 0.87 * aspect) * 0.54) / (0.87 * aspect);
            for (&(x, veil, edge), dst) in columns.iter().zip(row.as_chunks_mut::<3>().0) {
                let stars = if x >= 0.13 {
                    self.galaxy.sample((x - 0.13) / 0.87, galaxy_y)
                } else {
                    0.
                };
                let mut value = mix(
                    sky,
                    space
                        + if channel.is_none() {
                            0.91
                        } else {
                            1. - space / 255.
                        } * stars,
                    0.84,
                );
                let halo = (((x - 0.75) / 0.52).powi(2) + ((y - 0.41) / 0.68).powi(2)).sqrt();
                value = mix(
                    value,
                    glow * (1. - unit(halo) * 0.91),
                    0.8 * unit(1. - halo),
                );
                let (dx, dy) = ((x - 0.75) * aspect, y - 0.36);
                let r = (dx * dx + dy * dy).sqrt();
                // Blend the rim over the glow on both sides of the disc.
                let d = ((r - radius) / radius).max(0.);
                value += 42. * unit(1. - d * 3.).powi(2) + 17. * unit(1. - d * 18.);
                if r < radius {
                    let v = self
                        .moon
                        .sample(0.5 + dx / (2.12 * radius), 0.5 + dy / (2.12 * radius));
                    let disc = (1.5
                        * (lunar
                            + v * if channel.is_none() {
                                0.805
                            } else {
                                1. - lunar / 255.
                            }))
                    .min(255.);
                    value = mix(value, disc, unit((radius - r) * height as f32));
                }
                if let Some(sleigh) = &self.sleigh {
                    let rx = (x - 0.745) * aspect;
                    let ry = y - 0.325 - span * 0.26953125 * 0.28;
                    let u = 0.5 + (rx * cos - ry * sin) / span;
                    let v = 0.5 + (rx * sin + ry * cos) / (span * 0.26953125);
                    if (0.0..1.0).contains(&u) && (0.0..1.0).contains(&v) {
                        value = mix(value, 10., 0.9 * sleigh.sample(u, v) / 255.);
                    }
                }
                if fog > 0. && (0.0..=1.0).contains(&cloud_y) {
                    let haze = self.clouds.sample((x + 0.09) / 1.26, cloud_y);
                    value += (255. - value) * unit((haze * 1.64 - 76.5) / 255.) * fog;
                }
                value = self.ridge(value, 1. - (x - 0.14) / 1.11, (y - 0.12) / 0.91, 1., 0.48);
                value = self.ridge(value, (x - 0.04) / 1.11, (y + 0.02) / 1.2, 0.34, 1.);
                if let Some(ch) = channel {
                    dst[ch] = mix(background, value, veil * vertical).round() as u8;
                    continue;
                }
                let v = ((6. + (value - 6.) * veil * vertical) * fade * edge)
                    .round()
                    .min(244.) as u8;
                dst.copy_from_slice(&[7 + v, 8 + v, 11 + v]);
            }
        }
    }
}

/// Only a deliberate, full-color panorama preview gets the secret wordmark.
pub fn preview_panorama_color() -> bool {
    preview::SELECTED
        .get()
        .is_some_and(|p| p.choice.scene == Scene::Panorama && p.choice.color)
}

/// Return the actual layout after falling back to the available packages.
/// Panorama ignores the random color ticket, including on fallback.
pub fn compose(
    folder: &Path,
    width: u32,
    height: u32,
    pick: Choice,
    pixels: &mut [u8],
) -> Option<Scene> {
    compose_layers(folder, width, height, pick, pixels, None).map(|(scene, _)| scene)
}

/// Optional RGB endpoint for the same scene. A naturally colored draw
/// already occupies the primary buffer, so it never needs a second image.
pub fn compose_layers(
    folder: &Path,
    width: u32,
    height: u32,
    pick: Choice,
    pixels: &mut [u8],
    mut hover: Option<&mut [u8]>,
) -> Option<(Scene, bool)> {
    if !valid(width, height, pixels) || hover.as_ref().is_some_and(|p| p.len() != pixels.len()) {
        return None;
    }
    let (w, h) = (width as usize, height as usize);
    let fallback = if pick.scene == Scene::Versus {
        choice().scene
    } else {
        pick.scene
    };
    for scene in (pick.scene != fallback)
        .then_some(pick.scene)
        .into_iter()
        .chain(candidates(fallback))
    {
        let color = pick.color && (scene != Scene::Panorama || preview_panorama_color());
        let alternate = hover.as_deref_mut().filter(|_| !color);
        let paired = alternate.is_some();
        let ok = match scene {
            Scene::Moon => {
                if let Some(rgb) = alternate {
                    Sky::color(folder, pick.sleigh, rgb, w, h, Some(pixels)).is_some()
                } else if color {
                    Sky::color(folder, pick.sleigh, pixels, w, h, None).is_some()
                } else {
                    render(folder, width, height, pick.sleigh, pixels)
                }
            }
            Scene::Panorama => {
                panorama::Panorama::paint(folder, pick.sleigh, w, h, pixels, alternate, color)
                    .is_some()
            }
            Scene::Mask
            | Scene::MaskFloor
            | Scene::MaskFloorGoro
            | Scene::Hat
            | Scene::Crossroads
            | Scene::Versus
            | Scene::Smoke => {
                studio::render(folder, w, h, Choice { scene, ..pick }, pixels, alternate).is_some()
            }
        };
        if ok {
            return Some((scene, paired));
        }
    }
    None
}

fn valid(width: u32, height: u32, pixels: &[u8]) -> bool {
    width > 0
        && height > 0
        && size(width, height) == (width, height)
        && pixels.len() == width as usize * height as usize * 3
}

/// The caller owns a single RGB pixel buffer. Drop all decoded layers after
/// composition. Missing scenery is a normal fallback, independent of branding.
pub fn render(
    folder: &Path,
    width: u32,
    height: u32,
    show_sleigh: bool,
    pixels: &mut [u8],
) -> bool {
    if !valid(width, height, pixels) {
        return false;
    }
    let Some(sky) = Sky::load(folder, show_sleigh) else {
        return false;
    };
    sky.render(pixels, width as usize, height as usize, None);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versus_is_a_single_personal_draw_with_a_quarter_cap() {
        let hits = |matches| (0..40).filter(|&t| qualifies(matches, t)).count();
        assert_eq!(
            [0, 1, 2, 5, 8, 9, 10, usize::MAX].map(hits),
            [0, 2, 3, 6, 9, 10, 10, 10]
        );
        assert!(!SCENES.contains(&Scene::Versus));
        assert!(!versus(0));
        let initial = versus(4);
        assert_eq!(initial, versus(4));
        assert!(!initial || versus(9));
    }

    #[test]
    fn one_emblem_ticket_in_fifty_and_no_reroll() {
        for start in [0, 7, 94, u64::MAX - 50] {
            assert_eq!((start..start + 50).filter(|&t| draws_emblem(t)).count(), 1);
        }
        let first = show_emblem();
        assert!((0..32).all(|_| show_emblem() == first));
    }

    #[test]
    fn six_subjects_share_the_draw_and_only_standing_masks_get_rare_details() {
        // Count every combination, including the 1% static color draw.
        let mut subjects = [0; 6];
        let mut masks = [[0; 2]; 5];
        let mut roads = [[0; 2]; 4];
        let mut hats_in_color = 0;
        for ticket in 0..320_000 * 6 {
            let p = select(12, 24, ticket);
            let subject = match p.scene {
                Scene::MaskFloor | Scene::MaskFloorGoro => Scene::Mask,
                other => other,
            };
            subjects[SCENES.iter().position(|&s| s == subject).unwrap()] += 1;
            let color = usize::from(p.color);
            if subject == Scene::Mask {
                let view = match p.scene {
                    Scene::Mask => 0,
                    Scene::MaskFloor => 1 + usize::from(p.bloody),
                    Scene::MaskFloorGoro => 3 + usize::from(p.bloody),
                    _ => unreachable!(),
                };
                masks[view][color] += 1;
            }
            if subject == Scene::Crossroads {
                roads[usize::from(p.close) * 2 + usize::from(p.rocker)][color] += 1;
            }
            if subject == Scene::Hat {
                hats_in_color += color;
            }
            if !matches!(p.scene, Scene::MaskFloor | Scene::MaskFloorGoro) {
                assert!(!p.bloody);
            }
        }
        assert_eq!(subjects, [320_000; 6]);
        assert_eq!(hats_in_color, 3200);
        // First camera, plain upright, blood only, Goro only, both.
        assert_eq!(
            masks,
            [
                [158_400, 1600],
                [142_956, 1444],
                [7524, 76],
                [7524, 76],
                [396, 4]
            ]
        );
        assert_eq!(
            roads,
            [[150_480, 1520], [7920, 80], [150_480, 1520], [7920, 80]]
        );
    }

    #[test]
    fn unavailable_mask_details_fall_back_without_duplicates_or_extra_draws() {
        use Scene::*;
        let order = candidates(MaskFloorGoro).collect::<Vec<_>>();
        assert_eq!(&order[..3], &[MaskFloorGoro, MaskFloor, Mask]);
        assert_eq!(candidates(Mask).nth(1), Some(MaskFloor));
        for first in SCENES.into_iter().chain([MaskFloor, MaskFloorGoro, Versus]) {
            let mut seen = Vec::new();
            for scene in candidates(first) {
                assert!(!seen.contains(&scene));
                if matches!(scene, Versus | MaskFloorGoro) {
                    assert_eq!(scene, first);
                }
                seen.push(scene);
            }
            for required in SCENES.into_iter().chain([MaskFloor]) {
                assert!(seen.contains(&required));
            }
        }
    }

    #[test]
    fn one_seasonal_choice_with_local_cutoffs() {
        let chances = |m, d| (0..4).filter(|&n| festive(m, d, n)).count();
        for (m, d, expected) in [
            (11, 30, 0),
            (12, 14, 0),
            (12, 15, 1),
            (12, 23, 1),
            (12, 24, 2),
            (12, 31, 2),
            (1, 1, 2),
            (1, 7, 2),
            (1, 8, 0),
            (6, 25, 0),
        ] {
            assert_eq!(chances(m, d), expected, "{m}/{d}");
        }
        for scene in [Scene::Moon, Scene::Panorama] {
            let rolls = (0..16000 * SCENES.len() as u64)
                .map(|d| select(12, 24, d))
                .filter(|p| p.scene == scene);
            assert_eq!(rolls.clone().count(), 16000);
            assert_eq!(rolls.clone().filter(|p| p.sleigh).count(), 8000);
            assert_eq!(rolls.filter(|p| p.color && p.sleigh).count(), 80);
        }
        let first = choice();
        assert!((0..32).all(|_| choice() == first));
    }

    #[test]
    #[ignore = "requires MKX_ASSET_DIR"]
    fn hover_matches_the_same_view_and_never_rerolls_an_effect() {
        let folder = std::env::var_os("MKX_ASSET_DIR").unwrap();
        let folder = Path::new(&folder);
        for scene in
            SCENES
                .into_iter()
                .chain([Scene::MaskFloor, Scene::MaskFloorGoro, Scene::Versus])
        {
            let pick = Choice {
                scene,
                sleigh: true,
                rocker: true,
                bloody: true,
                close: true,
                color: false,
            };
            let mut plain = vec![0; 480 * 270 * 3];
            let mut first = plain.clone();
            let mut reveal = plain.clone();
            assert_eq!(compose(folder, 480, 270, pick, &mut plain), Some(scene));
            assert_eq!(
                compose_layers(folder, 480, 270, pick, &mut first, Some(&mut reveal)),
                Some((scene, true))
            );
            assert!(first == plain);
            assert!(
                reveal
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .filter(|v| v[0].abs_diff(v[2]) > 15)
                    .count()
                    > 80
            );
            if scene != Scene::Panorama {
                let mut spare = vec![99; plain.len()];
                assert_eq!(
                    compose_layers(
                        folder,
                        480,
                        270,
                        Choice {
                            color: true,
                            ..pick
                        },
                        &mut first,
                        Some(&mut spare)
                    ),
                    Some((scene, false))
                );
                if scene == Scene::Hat {
                    // The static color ticket uses large stains. Revealing an
                    // initially monochrome hat must keep every small droplet.
                    assert!(first != reveal);
                    for (base, rgb) in plain
                        .as_chunks::<3>()
                        .0
                        .iter()
                        .zip(reveal.as_chunks::<3>().0)
                    {
                        let [r, g, b] = rgb.map(f32::from);
                        let gray =
                            ((0.2126 * r + 0.7152 * g + 0.0722 * b) * 1.12 - 5.).round() as u8;
                        // The RGB buffer rounds each channel before comparison.
                        assert!(base.iter().all(|v| v.abs_diff(gray) <= 1));
                    }
                } else {
                    assert!(first == reveal);
                }
                assert!(spare.iter().all(|n| *n == 99));
            }
        }
    }

    #[test]
    fn bound_output_and_reject_bad_inputs() {
        assert_eq!(size(2288, 1278), (2288, 1278));
        assert_eq!(size(3840, 2160), (2560, 1440));
        assert_eq!(size(1440, 2880), (720, 1440));
        assert_eq!(size(u32::MAX, 1), (2560, 1));
        let tmp = tempfile::tempdir().unwrap();
        let mut pixels = [12; 6];
        assert!(!render(tmp.path(), 0, 1, true, &mut pixels));
        assert!(!render(tmp.path(), 3, 1, true, &mut pixels));
        assert!(!render(tmp.path(), 2, 1, true, &mut pixels));
        assert_eq!(pixels, [12; 6]);
        assert!(silhouette(&[]).is_none());
        let mut bytes = vec![0; 53954];
        bytes[35960..35962].copy_from_slice(&598u16.to_le_bytes());
        assert!(silhouette(&bytes).is_none());
        bytes[21556..21560].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(silhouette(&bytes).is_none());
    }

    #[test]
    fn block_ranges_cover_only_required_layers() {
        let check = |blocks: &[Block], size: usize| {
            assert!(blocks.iter().all(|&(_, n, len, start, end)| n > 0
                && start < end
                && end <= len
                && len <= 131072));
            assert_eq!(blocks.iter().map(|b| b.4 - b.3).sum::<usize>(), size);
        };
        for (icon, height) in [
            (&MOON, 1024),
            (&GALAXY, 1024),
            (&CLOUDS, 512),
            (&MOUNTAINS, 256),
        ] {
            assert_eq!(icon.1, FILE);
            check(icon.4, icon.2 * height);
        }
        check(SLEIGH.1, 53954);
        for (icon, height) in [(&VISTA, 1024), (&BRIDGE, 512)] {
            assert_eq!(icon.1, COVER);
            check(icon.4, icon.2 * height);
        }
    }

    #[test]
    #[ignore = "requires MKX_ASSET_DIR"]
    fn installed_about_and_changed_layers() {
        use std::{
            fs::File,
            io::{Read, Seek, SeekFrom, Write},
        };
        let folder = std::env::var_os("MKX_ASSET_DIR").unwrap();
        let mut original = File::open(Path::new(&folder).join(FILE)).unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let mut copy = File::create(tmp.path().join(FILE)).unwrap();
        // Sparse fixture: never modify the installed package.
        for &(offset, count, ..) in [MOON.4, GALAXY.4, CLOUDS.4, MOUNTAINS.4, SLEIGH.1]
            .into_iter()
            .flatten()
        {
            let mut chunk = vec![0; count];
            original.seek(SeekFrom::Start(offset)).unwrap();
            original.read_exact(&mut chunk).unwrap();
            copy.seek(SeekFrom::Start(offset)).unwrap();
            copy.write_all(&chunk).unwrap();
        }
        let scene = |show| {
            let mut pixels = vec![0; 480 * 270 * 3];
            render(tmp.path(), 480, 270, show, &mut pixels).then_some(pixels)
        };
        let damage = |file: &mut File, offset| {
            file.seek(SeekFrom::Start(offset)).unwrap();
            file.write_all(&[0; 32]).unwrap();
        };
        let wide = |panorama, sleigh| {
            let mut pixels = vec![0; 480 * 270 * 3];
            let layout = compose(
                tmp.path(),
                480,
                270,
                Choice {
                    scene: if panorama {
                        Scene::Panorama
                    } else {
                        Scene::Moon
                    },
                    sleigh,
                    ..select(1, 8, 2000)
                },
                &mut pixels,
            );
            (layout, pixels)
        };
        // Absent menu package: both choices still have a moon.
        assert_eq!(wide(true, false).0, Some(Scene::Moon));
        // A missing arena or character pack should leave the two layers
        // in sync. The rare mask must not change the fallback composition.
        let layers = |scene, bloody| {
            let mut first = vec![0; 480 * 270 * 3];
            let mut second = vec![0; first.len()];
            let pick = Choice {
                scene,
                bloody,
                sleigh: false,
                rocker: false,
                close: false,
                color: false,
            };
            let result = compose_layers(tmp.path(), 480, 270, pick, &mut first, Some(&mut second));
            assert_eq!(result, Some((Scene::Moon, true)));
            (first, second)
        };
        let expected = layers(Scene::Moon, false);
        for (requested, rare) in [
            (Scene::Hat, false),
            (Scene::MaskFloor, false),
            (Scene::MaskFloor, true),
            (Scene::MaskFloorGoro, true),
        ] {
            let fallback = layers(requested, rare);
            assert!(fallback == expected, "incorrect fallback for {requested:?}");
        }
        let menu = tmp.path().join(COVER);
        let source = Path::new(&folder).join(COVER);
        std::fs::copy(&source, &menu).unwrap();
        let (layout, enhanced) = wide(true, false);
        assert_eq!(layout, Some(Scene::Panorama));
        assert!(enhanced != wide(true, true).1);
        // A modified menu layer falls back to the full moon and no layout change on the next resize.
        let mut cover = File::options().write(true).open(&menu).unwrap();
        damage(&mut cover, BRIDGE.4[0].0);
        assert_eq!(wide(true, false).0, Some(Scene::Moon));
        drop(cover);
        std::fs::copy(&source, &menu).unwrap();
        let plain = scene(false).unwrap();
        let seasonal = scene(true).unwrap();
        assert!(plain.iter().any(|&b| b > 160));
        assert!(plain.iter().zip(&seasonal).filter(|(a, b)| a != b).count() > 150);
        damage(&mut copy, SLEIGH.1[0].0);
        assert!(scene(true).unwrap() == plain);
        assert!(wide(true, true).1 == enhanced);
        damage(&mut copy, MOON.4[0].0);
        let (layout, regular) = wide(true, false);
        assert_eq!(layout, Some(Scene::Panorama));
        assert!(enhanced != regular);
        assert!(wide(false, true).1 == regular);
        damage(
            &mut File::options().write(true).open(menu).unwrap(),
            VISTA.4[0].0,
        );
        assert_eq!(wide(true, true).0, None);
        assert!(scene(true).is_none());
        assert!(scene(false).is_none());
    }
}
