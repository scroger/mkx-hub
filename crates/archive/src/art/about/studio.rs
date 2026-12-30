//! Static About scenes. The game supplies the meshes, materials and pose.
//! The launcher draws one still in its artwork worker, never in the game.
mod actors;
mod feature;
mod hat;
mod mask_floor;
mod math;
mod mesh;
mod raster;
mod resources;
mod smoke;
mod versus;
use super::{Block, Icon, decode_rows, mix, read_blocks, unit};
use feature::{Hit, Stage};
use math::V;
use mesh::Triangle;
use raster::{Camera, Frame, Light, Surface};
use std::path::Path;

struct Asset(&'static str, usize, u128, &'static [Block]);
impl Asset {
    fn load(&self, dir: &Path) -> Option<Vec<u8>> {
        read_blocks(dir, self.0, self.2, self.3, self.1)
    }
}
struct Map(usize, Icon);
include!("studio/assets.rs");

struct Texture {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
}
impl Map {
    fn load(&self, dir: &Path) -> Option<Texture> {
        Some(Texture {
            width: self.1.2,
            height: self.0,
            pixels: decode_rows(dir, &self.1, self.0)?,
        })
    }
}
impl Texture {
    fn sample(&self, u: f32, v: f32) -> V {
        let x = (u - u.floor()) * self.width as f32;
        let y = (v - v.floor()) * self.height as f32;
        let i = x as usize;
        let j = y as usize;
        let at = |a: usize, b: usize| {
            let p = 4 * ((b & (self.height - 1)) * self.width + (a & (self.width - 1)));
            V(
                self.pixels[p] as f32,
                self.pixels[p + 1] as f32,
                self.pixels[p + 2] as f32,
            )
        };
        let t = x - i as f32;
        let s = y - j as f32;
        let row = |b| at(i, b) * (1. - t) + at(i + 1, b) * t;
        row(j) * (1. - s) + row(j + 1) * s
    }
    fn opaque(&self, uv: V) -> bool {
        let idx = |a: f32, n: usize| ((a - a.floor()) * (n - 1) as f32) as usize;
        self.pixels[4 * (idx(uv.1, self.height) * self.width + idx(uv.0, self.width)) + 3] >= 130
    }
}

struct Maps {
    diffuse: Texture,
    normal: Texture,
}

impl Maps {
    fn load(dir: &Path, diffuse: &str, normal: &str) -> Option<Self> {
        Some(Self {
            diffuse: resources::texture(dir, diffuse)?,
            normal: resources::texture(dir, normal)?,
        })
    }
}

fn gray(x: f32) -> V {
    V(x, x, x)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Material {
    Mask,
    Strap,
    Wood,
    Iron,
    Skin,
    Hair,
    Floor,
    Part(u8),
}

struct Set {
    faces: Vec<Triangle>,
    maps: Vec<Texture>,
    lights: Vec<Light>,
    mask: bool,
}
impl Set {
    fn load(folder: &Path, mask: bool, close: bool, rock: bool) -> Option<Self> {
        let faces = mesh::load(folder, mask, close, rock)?;
        if faces.is_empty() || faces.len() >= usize::from(u16::MAX) {
            return None;
        }
        let sources: &[&Map] = if mask {
            &[&MASK, &PAINT, &STONE, &GRAIN]
        } else {
            &[&WOOD, &IRON, &SKIN, &HAIR, &CLOUDS, &ASH]
        };
        let maps = sources
            .iter()
            .map(|m| m.load(folder))
            .collect::<Option<Vec<_>>>()?;
        let lighting = if mask {
            [
                (V(0.76, -0.55, 0.45), V(0.92, 1., 1.09), 0.82, 32),
                (V(0.18, 0.79, 0.63), V(0.44, 0.64, 0.92), 0.84, 46),
                (V(0.18, -0.9, -0.6), V(1., 0.41, 0.19), 0.49, 26),
            ]
        } else {
            [
                (V(-0.66, 0.24, 0.71), V(0.935, 0.91, 0.94), 1.06, 22),
                (V(0.35, 0.9, -0.35), V(1., 0.44, 0.17), 2.1, 26),
                (V(0.44, -0.64, 0.45), V(0.98, 0.65, 0.38), 1.28, 24),
            ]
        };
        let lights = lighting
            .into_iter()
            .map(|(dir, color, bright, gloss)| Light::new(&faces, mask, dir, color, bright, gloss))
            .collect();
        Some(Self {
            faces,
            maps,
            lights,
            mask,
        })
    }
    fn floor(&self, p: V) -> Surface {
        let u = (p.1 + 8.) * 0.015;
        let v = (p.2 - 202.) * 0.015;
        let stone = |x, y| self.maps[2].sample(x, y).1;
        let y = (stone(u - 0.0006, v) - stone(u + 0.0006, v)) * 0.018;
        let z = (stone(u, v - 0.0006) - stone(u, v + 0.0006)) * 0.018;
        Surface {
            point: p,
            uv: V(u, v, 0.),
            normal: V(1., y, z).normalized(),
            material: Material::Floor,
            face: 0,
        }
    }
    fn shade(&self, hit: Surface, ray: V) -> V {
        let Surface {
            point: p,
            uv: V(u, v, _),
            normal,
            material,
            ..
        } = hit;
        let n = if normal.dot(ray) > 0. {
            -normal
        } else {
            normal
        };
        let (base, glint) = match material {
            Material::Mask => {
                let paint = self.maps[1].sample(u, v);
                let red = unit((118. - paint.2) / 98.);
                (
                    self.maps[0].sample(u, v)
                        * V(1., 0.998 - 0.88 * red, 0.978 - 0.923 * red)
                        * (1. - 0.003 * paint.1),
                    52.,
                )
            }
            Material::Strap => (self.maps[0].sample(u, v), 14.),
            Material::Floor => {
                let grain = self.maps[3].sample(u * 0.62, v * 0.62).0;
                (
                    self.maps[2].sample(u, v) * V(0.76, 1.02, 1.3) * (0.38 * (0.48 + grain / 210.)),
                    21.,
                )
            }
            Material::Skin => (self.maps[2].sample(u, v), 14.),
            Material::Wood => (self.maps[0].sample(u, v), 22.),
            Material::Iron => (self.maps[1].sample(u, v), 14.),
            Material::Hair => (self.maps[3].sample(u, v) * 0.56, 14.),
            Material::Part(_) => return V::default(),
        };
        let mut color = base
            * if self.mask {
                V(0.175, 0.22, 0.29)
            } else {
                V(0.35, 0.27, 0.25)
            };
        let mut visibility = 0.;
        let bias = if self.mask { 0.034 } else { 0.36 };
        for light in &self.lights {
            let seen = light.visibility(p + n * bias);
            visibility += seen;
            let diffuse = n.dot(light.dir);
            if diffuse <= 0.005 || seen == 0. {
                continue;
            }
            let gloss = glint * unit(n.dot((light.dir - ray).normalized())).powi(light.gloss);
            color = color
                + light.color
                    * (base * (diffuse * light.brightness) + V(gloss, gloss, gloss))
                    * seen;
        }
        color = color * (0.54 + visibility * (0.46 / 3.));
        match material {
            Material::Floor => {
                let d = ((p.1 + 0.8) * 1.2).powi(2) + (p.2 - 202.).powi(2);
                color * ((0.41 + 0.70 * (-0.0021 * d).exp()) * (1. - 0.8 * (-0.0055 * d).exp()))
            }
            Material::Wood => color * 0.86,
            Material::Skin => {
                let d = p - V(92., 1354., 275.);
                let warmth =
                    (-d.dot(d) / 520.).exp() * (0.52 + 0.48 * n.dot(V(-0.58, -0.58, 0.58)).max(0.));
                color * 1.14 + base * V(0.95, 0.68, 0.44) * warmth
            }
            _ => color,
        }
    }
    fn sky(&self, x: f32, y: f32, aspect: f32) -> V {
        let clouds = self.maps[4]
            .sample(0.68 + (x - 0.68) * aspect / 5.6, 0.5 + (y - 0.5) / 1.4)
            .filter();
        let ash =
            unit((self.maps[5].sample(x, 0.5 + (y - 0.5) / aspect).filter() - 128.) / 150. + 0.5);
        let fire = unit(1. - (((x - 0.78) / 0.64).powi(2) + ((y - 0.92) / 0.57).powi(2)).sqrt());
        (V(1.95, 1.28, 0.89) * (clouds * 0.79) + V(227., 69., 13.) * fire) * (0.5 + ash)
    }
}

struct View<'a> {
    set: &'a Set,
    camera: Camera,
    frame: Frame,
    width: usize,
    height: usize,
    color: bool,
}
impl View<'_> {
    fn rows(&self, first: usize, pixels: &mut [u8], mut alternate: Option<&mut [u8]>) {
        let aspect = self.width as f32 / self.height as f32;
        for (j, row) in pixels.chunks_exact_mut(self.width * 3).enumerate() {
            let extra = alternate
                .as_deref_mut()
                .map(|buf| &mut buf[j * self.width * 3..(j + 1) * self.width * 3]);
            let mut rgb_row = extra.map(|buf| buf.as_chunks_mut::<3>().0);
            let y = first + j;
            let fy = (y as f32 + 0.5) / self.height as f32;
            let fade = 0.94 * (1. - 0.52 * fy.powf(2.4));
            let vertical = if self.set.mask {
                (0.32 + 0.68 * unit(fy / 0.13)) * (0.16 + 0.84 * unit((1. - fy) / 0.2))
            } else {
                (0.37 + 0.63 * unit(fy / 0.32))
                    * (0.09 + 0.37 * unit((1. - fy) / 0.07) + 0.54 * unit((0.93 - fy) / 0.29))
            };
            for (x, dst) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                let fx = (x as f32 + 0.5) / self.width as f32;
                let horizontal = if self.set.mask {
                    0.07 * unit(fx / 0.21)
                        + 0.26 * unit((fx - 0.21) / 0.18)
                        + 0.67 * unit((fx - 0.39) / 0.21)
                } else {
                    0.09 * unit(fx / 0.23)
                        + 0.14 * unit((fx - 0.23) / 0.18)
                        + 0.64 * unit((fx - 0.41) / 0.27)
                        + 0.07 * unit((fx - 0.68) / 0.11)
                        - 0.4 * unit((fx - 0.79) / 0.21)
                };
                let mut rgb = if self.set.mask && fx < 0.395 {
                    V(8., 10., 11.)
                } else {
                    let ray = self.camera.ray(x as f32 + 0.5, y as f32 + 0.5);
                    let mut hit = self.frame.at(&self.set.faces, x, y);
                    if self.set.mask && ray.0 < 0. {
                        let p = self.camera.eye + ray * ((3.94 - self.camera.eye.0) / ray.0);
                        if hit.as_ref().is_none_or(|h| h.point.0 < 3.94) {
                            hit = Some(self.set.floor(p))
                        }
                    }
                    if let Some(h) = hit {
                        let light = self.set.shade(h, ray.normalized());
                        if self.set.mask {
                            let weight = unit((fx - 0.395) / 0.15);
                            V(8., 10., 11.) * (1. - weight) + light * (1.03 * weight)
                        } else {
                            (light * 0.84 + V(1., 1., 1.) * (light.filter() * 0.16)) * 1.23
                        }
                    } else if self.set.mask {
                        V(8., 10., 11.)
                    } else {
                        self.set.sky(fx, fy, aspect)
                    }
                };
                if !self.set.mask {
                    let spark = unit(
                        1. - (((fx - 0.72) / 0.54).powi(2) + ((fy - 1.05) / 0.37).powi(2)).sqrt(),
                    ) * 0.64;
                    rgb = rgb * (1. - spark) + V(186., 52., 0.) * spark;
                }
                let tint = horizontal * vertical;
                rgb = V(6., 6., 8.) * (1. - tint) + rgb * tint;
                if let Some(ref mut colors) = rgb_row {
                    colors[x] = rgb.rgb();
                }
                *dst = if self.color {
                    rgb.rgb()
                } else {
                    let edge = 0.25 + 0.75 * unit(fx.min(1. - fx) / 0.0875);
                    let c = (rgb.filter() * fade * edge).round().min(244.) as u8;
                    [7 + c, 8 + c, 11 + c]
                };
            }
        }
    }
}

// Static, sparse embers. Kept off the text column and the sign.
fn embers(pixels: &mut [u8], w: usize, h: usize, color: bool) {
    let mut seed = 6359021u32;
    let mut next = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed as f32 / 4294967296.
    };
    let scale = w as f32 / 1144.;
    for _ in 0..180 {
        let r = next();
        let x = (next() * 0.93 + 0.06) * w as f32;
        let y = (1. - 0.92 * next().powf(1.6)) * h as f32;
        let ratio = next() * 1.7 + 0.6;
        let alpha = next() * 0.78 + 0.11;
        let (sin, cos) = (10. + 55. * next()).to_radians().sin_cos();
        if x < 0.43 * w as f32 || y < 0.15 * h as f32 {
            continue;
        }
        let size = (0.6 + r * r * 2.7) * scale;
        let radius = 7. * scale + size;
        let tint = if color {
            [255., 165., 68.]
        } else {
            [121., 122., 125.]
        };
        for j in (y - radius) as usize..((y + radius).ceil() as usize).min(h) {
            for i in (x - radius) as usize..((x + radius).ceil() as usize).min(w) {
                let dx = i as f32 - x;
                let dy = j as f32 - y;
                let d = ((dx * cos + dy * sin).powi(2) + ((dy * cos - dx * sin) / ratio).powi(2))
                    .sqrt();
                let a = alpha
                    * (unit(size * 0.5 + 0.5 - d) + 0.17 * unit(1. - d / radius))
                    * unit((x / w as f32 - 0.43) * 3.)
                    * unit((1. - y / h as f32) * 5.);
                let offset = (j * w + i) * 3;
                for (p, t) in pixels[offset..offset + 3].iter_mut().zip(tint) {
                    *p = mix(f32::from(*p), t, unit(a)) as u8;
                }
            }
        }
    }
}

pub(super) fn render(
    folder: &Path,
    width: usize,
    height: usize,
    choice: super::Choice,
    pixels: &mut [u8],
    mut alternate: Option<&mut [u8]>,
) -> Option<()> {
    if matches!(
        choice.scene,
        super::Scene::MaskFloor | super::Scene::MaskFloorGoro
    ) {
        return mask_floor::render(folder, width, height, choice, pixels, alternate);
    }
    if choice.scene == super::Scene::Hat {
        return hat::render(folder, width, height, choice, pixels, alternate);
    }
    if matches!(choice.scene, super::Scene::Versus | super::Scene::Smoke) {
        return feature::render(folder, width, height, choice, pixels, alternate);
    }
    let mask = choice.scene == super::Scene::Mask;
    let set = Set::load(folder, mask, choice.close, choice.rocker)?;
    let camera = Camera::new(width, height, mask, choice.close);
    let frame = Frame::new(
        &camera,
        &set.faces,
        if mask { None } else { Some(&set.maps[3]) },
        width,
        height,
    );
    let view = View {
        set: &set,
        camera,
        frame,
        width,
        height,
        color: choice.color,
    };
    paint_rows(
        width,
        height,
        pixels,
        alternate.as_deref_mut(),
        |start, rgb, pair| view.rows(start, rgb, pair),
    );
    if !mask {
        embers(pixels, width, height, choice.color);
        if let Some(colors) = alternate {
            embers(colors, width, height, true);
        }
    }
    Some(())
}

fn paint_rows(
    width: usize,
    height: usize,
    pixels: &mut [u8],
    mut alternate: Option<&mut [u8]>,
    paint: impl Fn(usize, &mut [u8], Option<&mut [u8]>) + Sync,
) {
    let rows = height.div_ceil(4);
    let stride = rows * width * 3;
    let complete = std::thread::scope(|scope| {
        let mut stripes = pixels.chunks_mut(stride);
        let first = stripes.next().expect("non-empty image");
        let mut colors = alternate
            .as_deref_mut()
            .unwrap_or_default()
            .chunks_mut(stride);
        let head = colors.next();
        for (i, stripe) in stripes.enumerate() {
            let v = &paint;
            let second = colors.next();
            if std::thread::Builder::new()
                .spawn_scoped(scope, move || v((i + 1) * rows, stripe, second))
                .is_err()
            {
                return false;
            }
        }
        paint(0, first, head);
        true
    });
    if !complete {
        paint(0, pixels, alternate);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::art::about::{Choice, Scene, compose};

    #[test]
    fn asset_index_is_bounded_and_maps_are_power_of_two() {
        let bounded = |blocks: &[Block], len: usize| {
            assert!(blocks.iter().all(|&(_, size, raw, start, end)| size > 0
                && raw <= 131072
                && start < end
                && end <= raw));
            assert_eq!(blocks.iter().map(|b| b.4 - b.3).sum::<usize>(), len);
        };
        for Map(height, Icon(_, _, width, _, blocks)) in [
            MASK, PAINT, STONE, GRAIN, WOOD, IRON, SKIN, HAIR, CLOUDS, ASH,
        ] {
            assert!(height.is_power_of_two() && width.is_power_of_two());
            assert!(width <= 2048 && height <= 2048);
            bounded(blocks, width * height);
        }
        for Asset(_, len, _, blocks) in [GEAR, POST, ROPE, HOOKS, BODY, WIG, RIG, IDLE, ROCK] {
            bounded(blocks, len);
        }
    }

    #[test]
    #[ignore = "requires MKX_ASSET_DIR"]
    fn arena_stills_keep_their_own_materials_and_variants() {
        let path = std::env::var_os("MKX_ASSET_DIR").unwrap();
        let folder = Path::new(&path);
        let draw = |scene, bloody, color| {
            let pick = Choice {
                scene,
                bloody,
                color,
                rocker: false,
                sleigh: false,
                close: false,
            };
            let mut px = vec![0; 640 * 360 * 3];
            assert_eq!(compose(folder, 640, 360, pick, &mut px), Some(scene));
            px
        };
        for color in [false, true] {
            let original = draw(Scene::Mask, false, color);
            assert!(original == draw(Scene::Mask, true, color));
            let clean = draw(Scene::MaskFloor, false, color);
            let rare = draw(Scene::MaskFloor, true, color);
            let goro = draw(Scene::MaskFloorGoro, false, color);
            let combined = draw(Scene::MaskFloorGoro, true, color);
            // Blood changes the foreground, a new silhouette the background.
            // Neither draw can erase the other or move the mask.
            let mut stains = 0;
            let mut silhouette = 0;
            for ((plain, marked), (guest, both)) in
                clean.iter().zip(&rare).zip(goro.iter().zip(&combined))
            {
                if plain != marked && guest != both {
                    stains += 1;
                }
                if plain != guest && marked != both {
                    silhouette += 1;
                }
            }
            assert!(stains > 150 && silhouette > 150);
            assert!(original != clean);
            assert!(clean.iter().zip(&rare).filter(|(a, b)| a != b).count() > 150);
            let hat = draw(Scene::Hat, false, color);
            assert!(hat != clean && hat == draw(Scene::Hat, true, color));
            if !color {
                for pixels in [&clean, &rare, &goro, &combined, &hat] {
                    // The mask’s charcoal base has a slight cool tint.
                    assert!(
                        pixels
                            .as_chunks::<3>()
                            .0
                            .iter()
                            .all(|p| p[0].abs_diff(p[1]) <= 4
                                && p[0].abs_diff(p[2]) <= 4
                                && p[1].abs_diff(p[2]) <= 4)
                    );
                }
            }
        }
        let rgb = draw(Scene::Smoke, false, true);
        // Check the visor and the illuminated leg separately.
        for (x, y, w, h) in [(390, 216, 62, 70), (476, 50, 80, 54)] {
            let red = rgb
                .as_chunks::<3>()
                .0
                .iter()
                .enumerate()
                .filter(|(n, p)| {
                    (x..x + w).contains(&(n % 640))
                        && (y..y + h).contains(&(n / 640))
                        && p[0] > 150
                        && p[1] < 100
                        && p[2] < 80
                })
                .count();
            assert!(red >= 4, "no red emitter at {x},{y}");
        }
    }

    #[test]
    #[ignore = "requires MKX_ASSET_DIR"]
    fn installed_scenes_and_variants() {
        let dir = std::env::var_os("MKX_ASSET_DIR").unwrap();
        let folder = Path::new(&dir);
        let draw = |scene, close, rocker, color, sleigh| {
            let mut px = vec![0; 640 * 360 * 3];
            let pick = Choice {
                scene,
                close,
                rocker,
                bloody: false,
                color,
                sleigh,
            };
            assert_eq!(compose(folder, 640, 360, pick, &mut px), Some(scene));
            let colorful = px
                .as_chunks::<3>()
                .0
                .iter()
                .filter(|v| v[0].abs_diff(v[2]) > 12)
                .count();
            assert_eq!(colorful > 500, color && scene != Scene::Panorama);
            px
        };
        let plain = draw(Scene::Mask, false, false, false, false);
        assert!(plain == draw(Scene::Mask, true, true, false, true));
        assert!(plain != draw(Scene::Mask, false, false, true, false));
        let mut previous = None;
        for close in [false, true] {
            let idle = draw(Scene::Crossroads, close, false, false, false);
            let rocker = draw(Scene::Crossroads, close, true, false, false);
            assert!(idle.iter().zip(&rocker).filter(|(a, b)| a != b).count() > 150);
            if let Some(other) = previous {
                assert!(idle != other);
            }
            previous = Some(idle);
            assert!(rocker != draw(Scene::Crossroads, close, true, true, false));
        }
        for sleigh in [false, true] {
            let pano = draw(Scene::Panorama, false, false, false, sleigh);
            assert!(pano == draw(Scene::Panorama, true, true, true, sleigh));
            assert!(
                draw(Scene::Moon, false, false, false, sleigh)
                    != draw(Scene::Moon, false, false, true, sleigh)
            );
        }
    }
}
