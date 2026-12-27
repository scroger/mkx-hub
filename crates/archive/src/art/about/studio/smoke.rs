//! Black steel on wet stone. Only the armour receives neutral reflections.
//! The floor, metal props and smoke keep the colours of the arena.
use super::*;
mod arena;
pub(super) use arena::scenery;

pub(super) const LIGHTS: [V; 6] = [
    V(0.43, 0.04, 0.68),
    V(0.69, -0.94, 0.09),
    V(-0.4, -0.01, 1.),
    V(-0.44, 0.92, 0.17),
    V(0.72, -0.34, -0.6),
    V(0.2, 0.65, 0.56),
];

// Diffuse and specular intensity for each direction. The last source
// lights only the distant part of the figure.
const LIGHTING: [(f32, f32); LIGHTS.len()] = [
    (0.50, 0.44),
    (1.12, 1.35),
    (0.48, 0.87),
    (1.02, 1.49),
    (0.33, 0.61),
    (1., 1.30),
];

pub(super) struct Scene {
    body: Maps,
    mask: Maps,
    body_mask: Texture,
    face_mask: Texture,
    waist: Maps,
    props: [Maps; 8],
    rock: Maps,
    stone: Texture,
    mist: Texture,
}

struct Finish {
    normal: V,
    base: V,
    emission: V,
    metal: f32,
    gloss: f32,
    reflectance: f32,
}

// Smooth value noise breaks up the reflected light in patches of moisture.
// Both the lamp and the camera can move without the patches sliding.
fn moisture(mut u: f32, mut v: f32) -> f32 {
    fn value(x: u32, y: u32) -> f32 {
        let k = x
            .wrapping_mul(805_459_861)
            .wrapping_add(y.wrapping_mul(3_124_691_111));
        let k = (k ^ (k >> 17)).wrapping_mul(0xed5a_d4bb);
        ((k ^ (k >> 16)) & 0xffff) as f32 / 65535.
    }
    let smooth = |t: f32| t * t * (3. - 2. * t);
    let mut result = 0.;
    let mut weight = 0.5;
    for _ in 0..6 {
        let x = u.floor() as i32 as u32;
        let y = v.floor() as i32 as u32;
        let dx = smooth(u - u.floor());
        let dy = smooth(v - v.floor());
        let row = |j| mix(value(x, j), value(x.wrapping_add(1), j), dx);
        result += weight * mix(row(y), row(y.wrapping_add(1)), dy);
        u = 2.04 * u + 0.12 * v;
        v = 1.98 * v - 0.12 * u;
        weight *= 0.51;
    }
    result
}

impl Scene {
    pub(super) fn load(dir: &Path) -> Option<Self> {
        let map = |name| resources::texture(dir, name);
        Some(Self {
            body: Maps::load(dir, "tr943", "tr944")?,
            mask: Maps::load(dir, "tr952", "tr953")?,
            body_mask: map("tr945")?,
            face_mask: map("tr954")?,
            waist: Maps::load(dir, "dm3666", "dm3667")?,
            props: [
                Maps::load(dir, "cr1641", "cr1642")?,
                Maps::load(dir, "cr1643", "cr1644")?,
                Maps::load(dir, "cr1645", "cr1646")?,
                Maps::load(dir, "cr1650", "cr1651")?,
                Maps::load(dir, "cr1654", "cr1655")?,
                Maps::load(dir, "cr1595", "cr1596")?,
                Maps::load(dir, "cr1597", "cr1598")?,
                Maps::load(dir, "cr1601", "cr1602")?,
            ],
            rock: Maps::load(dir, "cr1627", "cr1628")?,
            stone: map("cr1639")?,
            mist: map("q21593")?,
        })
    }

    fn floor(&self, p: V) -> Finish {
        let u = p.0 * 0.005 + 0.46;
        let v = p.1 * 0.005 + 0.72;
        let rock = |x, y| self.rock.diffuse.sample(x, y);
        let map = self.rock.normal.sample(u, v) * (1. / 127.5) - gray(1.);
        let x = rock(u - 0.0006, v).1 - rock(u + 0.0006, v).1;
        let y = rock(u, v - 0.0006).1 - rock(u, v + 0.0006).1;
        let normal = V(x * 0.00306 + map.0 * 0.74, y * 0.00306 + map.1 * 0.74, 1.).normalized();
        let grain = self.stone.sample(0.7 * u, 0.7 * v).0;
        let wet = unit((moisture(p.0 * 0.018, p.1 * 0.02) - 0.46) * 5.);
        let trail = 1. - unit((p.1 - p.0 * 0.21 + 9.).abs() * 0.02);
        let stain = if trail > 0.25 {
            unit((moisture(p.0 * 0.047 + 64.5, p.1 * 0.04 - 12.31) + 0.8 * trail - 1.25) * 12.)
        } else {
            0.
        };
        let strength = 0.63 * (0.48 + grain / 210.) * (1. - wet * 0.52) * (1. - stain * 0.83);
        Finish {
            normal: (normal * (1. - stain * 0.81) + V(0., 0., stain * 0.81)).normalized(),
            base: rock(u, v) * V(0.76, 1.02, 1.30) * strength,
            emission: V::default(),
            metal: 0.36,
            gloss: 65. + 200. * wet + 80. * stain,
            reflectance: 0.13 + 0.87 * wet + 0.86 * stain,
        }
    }

    fn material(&self, h: &Hit) -> Finish {
        let (maps, mask) = match h.part {
            9 | 11 => (&self.body, Some(&self.body_mask)),
            10 => (&self.mask, Some(&self.face_mask)),
            13 => (&self.waist, None),
            15..=22 => (&self.props[usize::from(h.part - 15)], None),
            _ => return self.floor(h.point),
        };
        let V(u, v, _) = h.uv;
        let map = maps.normal.sample(u, v) * (1. / 127.5) - gray(1.);
        let normal = (h.normal * (0.53 + 0.47 * map.2)
            + h.tangent * (0.72 * map.0)
            + h.bitangent * (0.72 * map.1))
            .normalized();
        let base = maps.diffuse.sample(u, v);
        if let Some(mask) = mask {
            let V(red, green, blue) = mask.sample(u, v);
            let armour = unit((blue - 0.35 * red) / 120.);
            let glow = unit((green - 64.) / 175.);
            let grain = base.dot(V(0.2126, 0.7152, 0.0722)) * 0.069 * (1. - 0.34 * armour);
            let (strength, reflectance) = match h.part {
                10 => (1.22, 0.84),
                11 => (0.58, 0.32),
                _ => (1., 0.75),
            };
            return Finish {
                normal,
                base: gray(grain * strength),
                emission: V(181., 117., 302.) * glow * if h.part == 10 { 2.35 } else { 1. },
                metal: 0.74,
                gloss: if h.part == 11 {
                    115.
                } else {
                    227. + 28. * armour
                },
                reflectance,
            };
        }
        let (tint, metal, gloss, reflectance) = match h.part {
            13 => (V(0.24, 0.19, 0.30), 0.77, 117., 0.7),
            17 | 18 => (gray(0.55), 0.78, 68., 0.7),
            _ => (gray(0.55), 0.11, 35., 0.22),
        };
        Finish {
            normal,
            base: base * tint,
            emission: V::default(),
            metal,
            gloss,
            reflectance,
        }
    }

    fn lit(&self, ctx: &Stage, h: &Hit, ray: V) -> V {
        let (moon, fire, white) = if matches!(h.part, 9..=11) {
            (
                V(0.715, 0.724, 0.747),
                V(1.05, 0.582, 0.393),
                V(0.89, 0.90, 0.91),
            )
        } else {
            (V(0.22, 0.7, 0.84), V(1.35, 0.49, 0.14), V(0.97, 0.91, 0.85))
        };
        let surface = self.material(h);
        let n = surface.normal;
        let fresnel = (1. - unit(-n.dot(ray))).powi(3);
        let mut color =
            surface.base * moon * (0.144 * h.ao) + white * (fresnel * 22. * surface.metal);
        let origin = h.point + h.normal * 0.028;
        let distant = if matches!(h.part, 9..=13) {
            unit(((-h.point.0 - 135.) * 0.035).max((-h.point.1 - 88.) * 0.025))
        } else {
            0.
        };
        let reflect = |dir: V, cosine: f32, diffuse: f32, shine: f32| {
            let half = unit(n.dot((dir - ray).normalized()));
            let wide = half.powf(surface.gloss * 0.25);
            let specular =
                surface.reflectance * shine * (148. * wide.powi(4) + 38. * wide + 15. * fresnel);
            surface.base * (cosine * diffuse) + gray(specular)
        };
        for (i, (light, (diffuse, shine))) in ctx.lights.iter().zip(LIGHTING).enumerate() {
            let tint = match i {
                1 | 2 => moon,
                3 => fire,
                5 if distant == 0. => continue,
                5 => fire * distant,
                _ => white,
            };
            let cosine = n.dot(light.dir);
            if cosine < 0.006 {
                continue;
            }
            let seen = light.visibility(origin);
            if seen == 0. {
                continue;
            }
            color = color + tint * reflect(light.dir, cosine, diffuse, shine) * seen;
        }
        if h.part == 10 {
            // These soft reflections only affect the visor. Use local
            // occlusion instead of two more full-scene shadow maps.
            let camera = &ctx.camera;
            for (V(x, y, z), diffuse, shine) in [
                (V(0.33, 0.75, -0.4), 0.32, 0.63),
                (V(-0.4, -0.7, 0.22), 0.43, 0.79),
            ] {
                let dir = (camera.view * x + camera.right * y + camera.up * z).normalized();
                let cosine = n.dot(dir);
                if cosine > 0.006 {
                    color = color + white * reflect(dir, cosine, diffuse, shine) * (0.78 * h.ao);
                }
            }
            color = color + gray(9. * fresnel);
        }
        let scale = match h.part {
            0 => 0.16 + 0.44 * h.ao,
            15.. => 0.62,
            _ => 1.,
        };
        color * ((0.32 + 0.68 * h.ao) * scale) + surface.emission
    }

    pub(super) fn shade(&self, ctx: &Stage, hit: Option<Hit>, ray: V, u: f32, v: f32) -> V {
        let (mut color, depth) = if let Some(h) = hit {
            let delta = h.point - ctx.camera.eye;
            let depth = unit((delta.dot(ray) - 143. * 0.99) / (143. * 0.95));
            let mut color = self.lit(ctx, &h, ray);
            if h.part == 10 {
                // Violet glow around the two apertures of the visor.
                let edge = h.point - V(-67.7838, -10.7105, 13.5344);
                let axis = V(0.143, -0.087, 0.986);
                let offset = edge.dot(axis);
                let r = edge - axis * offset;
                let glow = (-0.38 * (offset.abs() - 3.4).powi(2)).exp();
                color = color
                    + V(34., 16., 75.) * (glow * (-0.41 * r.dot(r)).exp())
                    + V(23., 14., 55.) * (glow * (-0.09 * r.dot(r)).exp());
            }
            (color, depth)
        } else {
            (V(17., 16., 22.), 1.)
        };
        let a = self.mist.sample(u * 2.35 + 0.63, v * 1.07 + 0.32).0;
        let b = self.mist.sample(u * 4.77 - 0.18, v * 1.76 - 0.12).0;
        let fog = unit((0.47 * a + 0.53 * b) / 255. - 0.33).powf(1.85);
        color = color * (1. - 0.15 * depth)
            + V(50., 110., 115.) * (depth * 0.054 + fog * (0.29 + depth * 0.64));
        let radial =
            |x: f32, y: f32, w: f32, h: f32| (-((u - x) / w).powi(2) - ((v - y) / h).powi(2)).exp();
        let warm = (0.12 + fog * 0.25) * radial(0.716, 0.212, 0.231, 0.135)
            + (0.13 + fog * 0.4) * radial(0.917, 0.401, 0.074, 0.3);
        color + V(240., 108., 37.) * warm
    }
}
