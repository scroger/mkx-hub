//! Raiden's hat on the wet stone of Sky Temple.
use super::super::Choice;
use super::*;
use mesh::{Data, Vertex};
use std::hash::{BuildHasher, RandomState};
use std::sync::OnceLock;
mod rest;
mod runoff;
mod shrine;
#[cfg(test)]
mod tests;
mod weather;
mod woven;
use runoff::{Finish, Runoff};
include!("hat/index.rs");

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum HatPose {
    #[default]
    Flat,
    RaisedLeft,
    RaisedRight,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Hat {
    woven: bool,
    pose: HatPose,
}

fn pick(ticket: u64) -> Hat {
    Hat {
        woven: ticket & 1 != 0,
        pose: match (ticket / 2) % 3 {
            0 => HatPose::Flat,
            1 => HatPose::RaisedLeft,
            _ => HatPose::RaisedRight,
        },
    }
}

// Only the selected Hat scene reaches this second draw. Keep it unchanged
// across resizes, color transitions and later visits in the same process.
fn selected() -> Hat {
    if let Some(ticket) = super::super::preview::SELECTED.get().and_then(|s| s.hat) {
        return pick(ticket);
    }
    static HAT: OnceLock<Hat> = OnceLock::new();
    *HAT.get_or_init(|| pick(RandomState::new().hash_one(())))
}

// Both hats have their own skeleton and atlas.
// The brim lies flat after removing the tilt of the reference pose.
fn model(dir: &Path, hat: Hat) -> Option<Vec<Triangle>> {
    let tournament = hat.woven;
    let (asset, n, indices, positions, normals, coords, start) = if tournament {
        (woven::CROWN, 2534, 10704, 33917, 64341, 104909, 7300)
    } else {
        (CROWN, 2339, 6312, 24955, 53039, 90487, 7474)
    };
    let data = Data(asset.load(dir)?);
    let count = data.long(positions - 4)?;
    if count != n
        || data.long(start - 4)? != indices
        || data.long(normals - 8)? != n
        || data.long(coords - 4)? != n * 2
    {
        return None;
    }
    // Fit by the measured radii of the two outer rims.
    let scale = if tournament { 32.043 / 27.053 } else { 1. };
    let rotate = |v: V| v.ry(4.23).rz(31.);
    let mut points = Vec::with_capacity(count);
    for i in 0..count {
        let [x, y, z] = data
            .bytes::<3>(normals + 8 * i)?
            .map(|x| f32::from(x) / 127.5 - 1.);
        let uv = coords + i * 8;
        points.push(Vertex {
            point: (rotate(data.vec(positions + 12 * i)?) - V(1.02, 0.65, 0.155)) * scale,
            normal: rotate(V(x, y, z)),
            uv: V(data.uv(uv)?, data.uv(uv + 2)?, 0.),
        });
    }
    rest::pose(&mut points, hat);
    let mut faces = Vec::with_capacity(indices / 3);
    for i in (0..indices).step_by(3) {
        let at = |k| points.get(data.short(start + 2 * (i + k))?).copied();
        faces.push(Triangle {
            vertices: [at(0)?, at(1)?, at(2)?],
            material: Material::Part(u8::from(!tournament && i >= 3000)),
        });
    }
    Some(faces)
}

// Sky Temple's reflection probe is stored as unsigned HDR. Defocus the
// distant architecture in linear light before sampling the background.
fn temple(dir: &Path) -> Option<Texture> {
    let data = HALL.load(dir)?;
    let mut hdr = vec![0f32; 512 * 512 * 3];
    for (i, b) in data.as_chunks::<16>().0.iter().enumerate() {
        let (x, y) = (i % 128, i / 128);
        bcdec_rs::bc6h_float(b, &mut hdr[(y * 512 + x) * 12..], 512 * 3, false);
    }
    let mut pixels = Vec::with_capacity(512 * 512 * 4);
    for j in 0usize..512 {
        for i in 0usize..512 {
            let at = |x: usize, y: usize| {
                let p = 3 * (y * 512 + x);
                V(hdr[p], hdr[p + 1], hdr[p + 2])
            };
            let mut value = V::default();
            let mut n = 0.;
            for y in j.saturating_sub(2)..=(j + 2).min(511) {
                for x in i.saturating_sub(2)..=(i + 2).min(511) {
                    if x.abs_diff(i).pow(2) + y.abs_diff(j).pow(2) <= 5 {
                        n += 1.;
                        value = value + at(x, y);
                    }
                }
            }
            let gamma = |x: f32| (x / n).max(0.).powf(1. / 2.2) * 255.;
            let ambient = V(gamma(value.0), gamma(value.1), gamma(value.2)) * V(0.47, 0.58, 0.63);
            pixels.extend(ambient.rgb());
            pixels.push(255);
        }
    }
    shrine::draw(dir, &mut pixels)?;
    Some(Texture {
        width: 512,
        height: 512,
        pixels,
    })
}

fn normal(hit: &Surface, face: &Triangle, tex: &Texture) -> V {
    let [a, b, c] = face.vertices;
    let (ab, ac) = (b.point - a.point, c.point - a.point);
    let (u, v) = (b.uv - a.uv, c.uv - a.uv);
    let n = hit.normal;
    let orientation = (u.0 * v.1 - v.0 * u.1).signum();
    let t = (ab * v.1 - ac * u.1) * orientation;
    let tangent = (t - n * n.dot(t)).normalized();
    let side = n.cross(tangent);
    let mapped = tex.sample(hit.uv.0, hit.uv.1) * (1. / 127.5) - gray(1.);
    let y = mapped.1 * side.dot(ac * u.0 - ab * v.0).signum() * orientation;
    (n + tangent * (mapped.0 * 0.45) + side * (y * 0.45)).normalized()
}

// Render the wet floor's reflection once from below the stone. The red
// channel holds reflected intensity, green records the bronze edge and
// blue its coverage. Diffuse all three together to soften the boundary.
fn mirror(
    camera: &Camera,
    faces: &[Triangle],
    wood: &Texture,
    w: f32,
    h: f32,
    span: f32,
) -> Texture {
    let reflect = |v: V| V(v.0, v.1, -v.2);
    let factor = 256. / span;
    let eye = Camera {
        view: reflect(camera.view),
        eye: reflect(camera.eye),
        right: reflect(camera.right),
        up: reflect(camera.up),
        scale: camera.scale * factor,
        x: (camera.x - 0.44 * w) * factor,
        y: (camera.y - 0.38 * h) * factor,
    };
    let frame = Frame::new(&eye, faces, None, 256, 256);
    let mut image = vec![V::default(); 256 * 256];
    for y in 0..256 {
        for x in 0..256 {
            if let Some(hit) = frame.at(faces, x, y) {
                let v = wood.sample(hit.uv.0, hit.uv.1);
                image[y * 256 + x] = V(v.filter(), (v.0 - v.2) * 2., 255.);
            }
        }
    }
    let mut pixels = vec![0; 256 * 256 * 4];
    for y in 1..255 {
        for x in 1..255 {
            let at = y * 256 + x;
            let col = image[at] * 0.26
                + (image[at - 1] + image[at + 1] + image[at + 256] + image[at - 256]) * 0.125
                + (image[at - 257] + image[at - 255] + image[at + 257] + image[at + 255]) * 0.06;
            pixels[4 * at..4 * at + 3].copy_from_slice(&col.rgb());
        }
    }
    Texture {
        width: 256,
        height: 256,
        pixels,
    }
}

struct View {
    width: usize,
    height: usize,
    camera: Camera,
    faces: Vec<Triangle>,
    origin: (usize, usize),
    end: (usize, usize),
    frame: Frame,
    reflection: Texture,
    contact: Option<rest::Contact>,
    variant: Hat,
    span: f32,
    sun: Light,
    hat: Maps,
    finish: Texture,
    stone: Maps,
    water: Texture,
    rain: Texture,
    temple: Texture,
    runoff: Option<Runoff>,
}
fn ease(x: f32) -> f32 {
    let t = unit(x);
    t * t * (3. - 2. * t)
}
fn glow(x: f32, y: f32) -> f32 {
    (-x * x - y * y).exp()
}

// Validate the matching material set before spending time on the shared
// arena. If one costume is missing, keep the same pose with the other one.
fn costume(dir: &Path, variant: Hat) -> Option<(Vec<Triangle>, Maps, Texture)> {
    let faces = model(dir, variant)?;
    let (wood, carving, finish) = if variant.woven {
        (woven::WOOD, woven::CARVING, woven::FINISH)
    } else {
        (WOOD, CARVING, FINISH)
    };
    let mut hat = Maps {
        diffuse: wood.load(dir)?,
        normal: carving.load(dir)?,
    };
    if variant.woven {
        // The dark character atlas needs a higher straw albedo.
        // Apply this once for the diffuse and reflection passes.
        for texel in hat.diffuse.pixels.as_chunks_mut::<4>().0 {
            for c in &mut texel[..3] {
                *c = (f32::from(*c) * 2.15).round() as u8;
            }
        }
    }
    Some((faces, hat, finish.load(dir)?))
}

impl View {
    fn new(dir: &Path, width: usize, height: usize, mut variant: Hat) -> Option<Self> {
        let (faces, hat, finish) = costume(dir, variant).or_else(|| {
            variant.woven = !variant.woven;
            costume(dir, variant)
        })?;
        let side = variant.pose != HatPose::Flat;
        let center = V(0., 0., 7.);
        let (w, h) = (width as f32, height as f32);
        let distance = 117.;
        let orient = |v: V| v.rx(-4.).ry(-11.7);
        let view = orient(V(1., 0., 0.));
        let camera = Camera {
            view,
            eye: center + view * distance,
            right: orient(V(0., 1., 0.)),
            up: orient(V(0., 0., 1.)),
            scale: (w * 0.714).min(h * 1.56),
            x: w * 0.726,
            y: h * 0.546,
        };
        // Four subpixel samples on the hat only. Its projected cone and
        // brim fit in the lower right part of this camera's field.
        let origin = (
            width * 46 / 100,
            if side { height / 10 } else { height / 3 },
        );
        let end = (width - width / 24, height - height / 6);
        let zoom = Camera {
            scale: 2. * camera.scale,
            x: 2. * (camera.x - origin.0 as f32),
            y: 2. * (camera.y - origin.1 as f32),
            ..camera
        };
        let frame = Frame::new(
            &zoom,
            &faces,
            None,
            (end.0 - origin.0) * 2,
            (end.1 - origin.1) * 2,
        );
        let span = (w * 0.57).max(h * 0.64);
        let reflection = mirror(&camera, &faces, &hat.diffuse, w, h, span);
        let sun = Light::shadow(&faces, center, 96., V(-0.88, -0.47, 0.7));
        Some(Self {
            width,
            height,
            camera,
            contact: side.then(|| rest::Contact::new(&faces)),
            variant,
            faces,
            origin,
            end,
            frame,
            reflection,
            sun,
            span,
            hat,
            finish,
            stone: Maps {
                diffuse: STONE.load(dir)?,
                normal: CRACKS.load(dir)?,
            },
            water: WATER.load(dir)?,
            rain: RAIN.load(dir)?,
            temple: temple(dir)?,
            runoff: Runoff::load(dir),
        })
    }

    fn backdrop(&self, u: f32, v: f32) -> V {
        let col = self
            .temple
            .sample(u.clamp(0.005, 0.994), v.clamp(0.01, 0.98));
        let candle = glow((u - 0.978) * 10., (v - 0.67) * 7.);
        let golden = V(55., 24., 6.) * candle;
        let fog = V(13., 23., 28.) * (0.6 + 0.4 * glow((v - 0.54) * 6., (u - 0.33) * 2.));
        col + golden + fog
    }

    fn crown(&self, hit: Surface, ray: V, x: usize, y: usize, marks: Finish) -> V {
        let p = hit.point;
        let n = normal(&hit, &self.faces[hit.face], &self.hat.normal);
        let diffuse = self.hat.diffuse.sample(hit.uv.0, hit.uv.1);
        let mask = self.finish.sample(hit.uv.0, hit.uv.1);
        let metal = unit((mask.2 - 128.) / 127.);
        let warm = V(0.94, 0.73, 0.41);
        let base = diffuse * (V(0.82, 0.77, 0.70) * (1. - metal) + warm * metal);
        let glaze = gray(1. - metal) + warm * metal;
        let angle = unit(n.dot(-ray));
        let fresnel = (1. - angle).powi(4);
        let shadow = self.sun.visibility(p);
        let sky = V(0.49, 0.73, 0.81);
        let fire = V(1., 0.47, 0.20);
        let lamp = V(-0.52, 0.80, 0.30);
        let sun = self.sun.dir;
        let front = V(0.43, -0.58, 0.69);
        let reflected = ray - n * (2. * ray.dot(n));
        let ao = self.frame.ambient(
            x,
            y,
            self.camera.scale * 2.,
            (self.camera.eye - p).dot(self.camera.view),
            3.,
        );
        let diffuse = gray(0.175)
            + sky * (0.50 * unit(n.dot(sun)) * shadow + 0.15 * unit(n.2))
            + fire * (0.57 * unit(n.dot(lamp)))
            + V(0.83, 0.89, 0.92) * (0.22 * unit(n.dot(front)));
        let highlight = |l: V| unit(n.dot((l - ray).normalized()));
        let mut col = base * diffuse * 0.88 + V(3., 6., 8.);
        let bounce = self.backdrop(0.4 + reflected.1 * 0.6, 0.5 - reflected.2 * 0.41);
        col = col + bounce * glaze * (0.065 + 0.38 * fresnel);
        let sun_glint = highlight(sun);
        let h = sun_glint;
        col = col + sky * glaze * ((16. * h.powi(12) + 48. * h.powi(56)) * shadow);
        let lamp_glint = highlight(lamp);
        let h = lamp_glint;
        col = col + fire * glaze * (24. * h.powi(23) + 56. * h.powi(124));
        let front_glint = highlight(front);
        col = col + V(29., 39., 42.) * glaze * front_glint.powi(55);
        // The side resting on the stone faces the cold, wet floor.
        // Include the skylight from the left-hand pool and the smaller
        // amber return from the candle side of the puddle.
        if self.contact.is_some() {
            let pool = V(-0.43, -0.75, -0.5).normalized();
            let echo = V(-0.22, 0.46, -0.86).normalized();
            let blue = unit(n.dot(V(0.20, -0.88, -0.42)));
            let gold = unit(n.dot(V(0.41, 0.77, -0.49)));
            let strength = ease((p.2 + 0.80) / 6.);
            let reflected = sky * (0.43 * blue) + fire * (0.22 * gold);
            let spec = sky * (22. * highlight(pool).powi(16) + 32. * highlight(pool).powi(78))
                + fire * (29. * highlight(echo).powi(50));
            col = col + (base * reflected + spec * glaze) * strength;
            if self.variant.pose == HatPose::RaisedRight {
                let glow = unit(n.dot(V(0.73, 0.41, -0.54)));
                let silver = highlight(V(0.11, 0.73, -0.68));
                let rim = highlight(V(-0.88, 0.45, -0.18));
                let pale = V(0.54, 0.71, 0.78);
                let light = pale * (0.36 * glow) * base;
                let specular = pale * (20. * silver.powi(22) + 35. * silver.powi(105))
                    + fire * (29. * rim.powi(75));
                col = col + (light + specular * glaze) * strength;
            }
        }
        let reflection = glaze
            * (16. * front_glint.powi(24) + 39. * lamp_glint.powi(28) + 21. * sun_glint.powi(28));
        let water = if self.contact.is_some() && n.2 < 0. {
            weather::beads(p.ry(-124.), n.ry(-124.), ray.ry(-124.))
        } else {
            weather::beads(p, n, ray)
        };
        let ambient = ao * (0.23 + 0.77 * ease((p.2 + 0.35) * 0.71));
        let wet = marks.apply(col, reflection, p, n, self.contact.is_none());
        (wet * water.0 + water.1) * ambient
    }

    fn ground(&self, ray: V, x: usize, y: usize, u: f32, v: f32) -> V {
        let eye = self.camera.eye;
        let p = eye + ray * (-eye.2 / ray.2);
        let a = (p.1 * 0.953 + p.0 * 0.30) * 0.0065 + 0.626;
        let b = (p.0 * 0.953 - p.1 * 0.30) * 0.0065 + 0.101;
        let relief = 0.17 + 0.83 * ease((v - 0.575) * 7.5);
        let base = gray(69.) + (self.stone.diffuse.sample(a, b) - gray(69.)) * relief;
        let normal = (self.stone.normal.sample(a, b) * (1. / 127.5) - gray(1.)) * relief;
        let grains = (self.water.sample(a * 2.7, b * 2.7) * (1. / 127.5) - gray(1.)) * relief;
        let puddle = ease(0.63 + grains.1 * 4.4 - normal.0.abs() * 2.9 - normal.1.abs() * 2.7);
        let ripple = weather::rings(p) * relief;
        let bump = normal * (0.56 - 0.35 * puddle) + grains * 0.18 + ripple;
        let n = V(
            bump.1 * 0.94 + bump.0 * 0.34,
            bump.0 * 0.94 - bump.1 * 0.34,
            1.,
        )
        .normalized();
        let shadow = self.sun.visibility(p);
        let rim = if let Some(contact) = &self.contact {
            contact.visibility(p)
        } else {
            let dist = (p.0 * p.0 + p.1 * p.1).sqrt();
            ease((dist - 29.5) / 6.)
        };
        let ao = rim * (0.56 + 0.44 * shadow);
        let back = self.backdrop(u + n.1 * 1.9, 1. - v + n.0 * 2.2);
        let dx = (x as f32 - self.width as f32 * 0.44 + n.1 * self.camera.scale * 0.12) / self.span;
        let dy =
            (y as f32 - self.height as f32 * 0.38 + n.0 * self.camera.scale * 0.13) / self.span;
        let reflected = if (0.0..1.).contains(&dx) && (0.0..1.).contains(&dy) {
            self.reflection.sample(dx, dy)
        } else {
            V::default()
        };
        let coverage = reflected.2 / 255.;
        let scene = V(0.15, 0.19, 0.20) * reflected.0 + V(0.095, 0.037, 0.) * reflected.1;
        let s = unit(n.dot((self.sun.dir - ray).normalized()));
        let light = glow((u - 0.274) * 4., (v - 0.754) * 5.);
        let glint = V(21., 35., 46.) * (s.powi(26) * 1.3 + s.powi(105) * 3.);
        let marble = base * V(0.18, 0.23, 0.28) + glint * (0.2 + 0.80 * shadow);
        let gloss = back * (0.34 + 0.41 * puddle) + V(24., 40., 48.) * light;
        let wet = 0.48 + 0.49 * puddle;
        let result = if self.contact.is_some() {
            marble * (1. - coverage * wet * 0.25)
                + gloss * (1. - coverage * wet * 0.59)
                + scene * (wet * 1.12)
        } else {
            marble * (1. - coverage * wet * 0.37) + gloss * (1. - coverage * wet) + scene * wet
        };
        let stone = self.runoff.as_ref().map_or(result, |runoff| {
            runoff.paint(p, [normal, grains, ripple], puddle, result, gloss)
        });
        stone * (0.09 + 0.91 * ao)
    }

    fn paint(&self, x: usize, y: usize, marks: Finish) -> V {
        let (w, h) = (self.width as f32, self.height as f32);
        let px = x as f32 + 0.5;
        let py = y as f32 + 0.5;
        let (sx, sy) = (px / w, py / h);
        if sx < 0.01 {
            return V(4., 6., 8.);
        }
        let c = &self.camera;
        let ray = c.ray(px, py).normalized();
        let u = (sx - 0.303) / 0.685;
        let u = u - 0.024 * ease((u - 0.932) / 0.09);
        let v = 0.5 - ray.2 * if ray.2 > 0. { 1.55 } else { 1.30 };
        let mut color = V::default();
        let mut coverage = 0.;
        let (ox, oy) = self.origin;
        if (ox..self.end.0).contains(&x) && (oy..self.end.1).contains(&y) {
            let (i, j) = ((x - ox) * 2, (y - oy) * 2);
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                if let Some(hit) = self.frame.at(&self.faces, i + dx, j + dy) {
                    color = color + self.crown(hit, ray, i + dx, j + dy, marks) * 0.25;
                    coverage += 0.25;
                }
            }
        }
        let mut depth = 0.13 * coverage;
        if coverage < 1. {
            let backdrop = self.backdrop(u, v);
            let blend = ease((v - 0.545) / 0.135);
            let scene = if blend > 0. {
                let ground = self.ground(ray, x, y, u, v);
                backdrop + (ground - backdrop) * blend
            } else {
                backdrop
            };
            depth += (1. - coverage) * (1. - 0.68 * unit((v - 0.46) * 3.));
            color = color + scene * (1. - coverage);
        }
        let rain = self.rain.sample((sx + sy * 0.066) * 3.4, sy * 1.62);
        let close = self
            .rain
            .sample((sx + sy * 0.063) * 1.6 + 0.7, sy * 0.66 + 0.13);
        let streaks =
            V(0.47, 0.62, 0.75) * ((rain.0 * 0.44 + rain.2 * 0.054) * depth + close.0 * 0.21);
        // A single-line compact disclaimer reaches the centre of the frame.
        // Keep the reflection outside the text without dimming the sky.
        let edge = 0.465 + 0.036 * ease((sy - 0.39) / 0.24);
        let opacity = (0.152 * ease((sx - 0.20) / 0.32)
            + 0.848 * ease((sx - edge) / (0.585 - edge)))
            * (0.98 - 0.60 * ease((sy - 0.88) / 0.12) - 0.25 * ease((0.135 - sy) / 0.135));
        // Let the rain-soaked flagstones continue behind the information
        // panel, while keeping the type in the shadow of the temple.
        let foreground = 0.31
            * ease((sy - 0.39) / 0.24)
            * ease((sx - 0.01) / 0.26)
            * (1. - ease((sx - 0.43) / 0.20))
            * (1. - 0.38 * ease((sy - 0.88) / 0.12));
        let opacity = opacity + foreground * (1. - opacity);
        let tone = |k: f32| {
            if k < 148. {
                k
            } else {
                255. - 107. * ((148. - k) / 107.).exp()
            }
        };
        let color = color + streaks;
        let light = V(tone(color.0), tone(color.1), tone(color.2));
        let rgb = V(4., 6., 8.) * (1. - opacity) + light * opacity;
        // Keep the full floor visible. Roll off only the brightest glints
        // behind the small print, preserving the colour of the stone.
        if sx >= 0.536 || sy < 0.44 {
            return rgb;
        }
        let l2 = (rgb * rgb).dot(V(0.2126, 0.7152, 0.0722));
        if l2 <= 34. * 34. {
            return rgb;
        }
        let l = l2.sqrt();
        let knee = 34. + 8. * (l - 34.) / (l - 26.);
        let weight = (1. - ease((sx - 0.516) / 0.020)) * ease((sy - 0.44) / 0.12);
        rgb * mix(1., knee / l, weight)
    }
}

pub(super) fn render(
    folder: &Path,
    width: usize,
    height: usize,
    choice: Choice,
    pixels: &mut [u8],
    alternate: Option<&mut [u8]>,
) -> Option<()> {
    let scene = View::new(folder, width, height, selected())?;
    // The initial draw fixes the material. Hover only reveals the RGB
    // sample that produced the monochrome pixel, including its droplets.
    let drops;
    let marks = if choice.color {
        Finish::Stain(scene.runoff.as_ref())
    } else {
        drops = mask_floor::MARKS.load(folder);
        Finish::Spray(drops.as_ref())
    };
    paint_rows(width, height, pixels, alternate, |start, dst, alt| {
        let mut color = alt.unwrap_or_default().as_chunks_mut::<3>().0.iter_mut();
        for (j, row) in dst.chunks_exact_mut(width * 3).enumerate() {
            for (x, pixel) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                let rgb = scene.paint(x, start + j, marks);
                if let Some(other) = color.next() {
                    *other = rgb.rgb();
                }
                *pixel = if choice.color {
                    rgb.rgb()
                } else {
                    [(rgb.dot(V(0.2126, 0.7152, 0.0722)) * 1.12 - 5.).round() as u8; 3]
                };
            }
        }
    });
    Some(())
}
