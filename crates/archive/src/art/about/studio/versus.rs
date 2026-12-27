//! Materials for the two fighters in the wide About composition.
use super::*;

// Camera-relative directions. The last two illuminate the recessed ridges
// and the teeth on the right, independently of the metal on the left.
pub(super) const LIGHTS: [V; 7] = [
    V(0.46, -0.34, 0.88),
    V(0.14, 0.91, 0.32),
    V(-0.65, 0.32, 0.88),
    V(-0.71, -0.84, 0.15),
    V(0.52, 0.11, -1.),
    V(0.65, -0.76, -0.22),
    V(0.64, 0.42, -0.8),
];

const WHITE: V = V(0.85, 0.94, 1.02);
const COOL: V = V(0.61, 0.80, 0.95);
const FIRE: V = V(1.07, 0.68, 0.44);
// Colour, diffuse intensity and specular intensity for each shadow map.
const LIGHTING: [(V, f32, f32); LIGHTS.len()] = [
    (WHITE, 0.64, 0.72),
    (COOL, 0.38, 0.51),
    (COOL, 0.70, 1.39),
    (FIRE, 0.73, 1.08),
    (WHITE, 0.13, 0.24),
    (WHITE, 0.72, 0.52),
    (WHITE, 0.72, 0.60),
];

pub(super) struct Scene {
    hunter: Maps,
    alien: Maps,
    gauntlet: Maps,
    brushed: Texture,
    hammered: Texture,
    wear: Texture,
    skin: Texture,
    tower: Texture,
}

fn normal(tex: &Texture, u: f32, v: f32) -> V {
    tex.sample(u, v) * (1. / 127.5) - gray(1.)
}

// Soft reflections of the light strips and a warm ledge. Varying their
// intensity with the diffuse map keeps the grooves of the mask visible.
fn reflections(ctx: &Stage, reflected: V) -> V {
    let x = reflected.dot(ctx.camera.view);
    let y = reflected.dot(ctx.camera.right);
    let z = reflected.dot(ctx.camera.up);
    let bell = |a: f32, width: f32| (-(a / width).powi(2)).exp();
    let sky = 0.64 * bell(z - 0.38 + 0.28 * y, 0.255) * bell(x - 0.72, 0.52)
        + 0.99 * bell(z - 0.72 - 0.1 * y, 0.093)
        + 0.34 * bell(z + 0.40 + 0.20 * y, 0.049) * bell(x - 0.6, 0.60)
        + 0.56 * bell(y - 0.88, 0.072) * bell(z, 0.74);
    let ledge = bell(y + 0.64, 0.123) * bell(x - 0.50, 0.45);
    WHITE * (137. * sky) + FIRE * (112. * ledge)
}

impl Scene {
    pub(super) fn load(dir: &Path) -> Option<Self> {
        let map = |name| resources::texture(dir, name);
        Some(Self {
            hunter: Maps::load(dir, "pr3128", "pr3129")?,
            alien: Maps::load(dir, "al1862", "al1863")?,
            gauntlet: Maps::load(dir, "ps3715", "ps3716")?,
            brushed: map("st16958")?,
            hammered: map("st16961")?,
            wear: map("st16999")?,
            skin: map("st16979")?,
            tower: map("tower")?,
        })
    }

    fn backdrop(&self, x: f32, y: f32, aspect: f32) -> V {
        // Cover the panel with the Black Dragon background. Keep the red
        // disc above the mask even in the compact layout.
        let width = 1.19_f32.max((16. / 9.) / aspect);
        let height = width * aspect * (9. / 16.);
        let u = 0.55 + (x - 0.55) / width;
        let v = 0.88 + (y - 0.88) / height;
        // The assembled 16:9 backdrop has non-power-of-two dimensions and
        // must clamp at each edge, unlike repeating material textures.
        let map = &self.tower;
        let sample = |u: f32, n: usize| {
            let f = (u * n as f32 - 0.5).clamp(0., (n - 1) as f32);
            let a = f as usize;
            (a, (a + 1).min(n - 1), f - a as f32)
        };
        let (x0, x1, dx) = sample(u, map.width);
        let (y0, y1, dy) = sample(v, map.height);
        let at = |i: usize, j: usize| {
            let p = (map.width * j + i) * 4;
            V(
                map.pixels[p] as f32,
                map.pixels[p + 1] as f32,
                map.pixels[p + 2] as f32,
            )
        };
        let row = |j| at(x0, j) * (1. - dx) + at(x1, j) * dx;
        let color = row(y0) * (1. - dy) + row(y1) * dy;
        let luma = color.dot(V(0.2126, 0.7152, 0.0722));
        (color * 0.6 + gray(0.4 * luma)) * 0.65 + V(5., 6., 9.) * 0.35
    }

    pub(super) fn shade(&self, ctx: &Stage, hit: Option<Hit>, ray: V, x: f32, y: f32) -> V {
        let Some(hit) = hit else {
            return self.backdrop(x, y, ctx.aspect);
        };
        let part = hit.part;
        // Part IDs are material slots in the posed scene. The unused rear
        // surfaces share their adjacent texture set.
        let maps = match part {
            1 | 2 => &self.alien,
            12 | 13 => &self.gauntlet,
            _ => &self.hunter,
        };
        let V(u, v, _) = hit.uv;
        let base = maps.diffuse.sample(u, v);
        let mut map = normal(&maps.normal, u, v);
        let metal = matches!(part, 5 | 12 | 14);
        let mut scratches = 0.;
        let detail = if metal {
            let wear = normal(&self.wear, 4. * u, 4. * v);
            scratches = unit((wear.0.abs() + wear.1.abs() - 0.07) * 5.);
            normal(&self.brushed, 30. * u, 30. * v) * 0.5
                + normal(&self.hammered, 5. * u, 5. * v) * 0.11
                + wear * 0.24
        } else if part == 3 {
            normal(&self.skin, 16. * u, 16. * v) * 0.8
        } else {
            V::default()
        };
        map.0 += detail.0;
        map.1 += detail.1;
        // Relief, highlight exponent, specular gain, rim and diffuse scale.
        let (bump, gloss, specular, rim, gain) = match part {
            1 => (0.72, 108, 1.38, 0.78, 1.),
            2 => (0.40, 210, 1.86, 1.00, 0.56),
            3 => (0.60, 34, 0.22, 0.15, 1.),
            5 | 12 => (0.89, 96, 0.83, 0.78, 0.49),
            6 => (0.78, 52, 0.42, 0.35, 1.),
            7 => (0.78, 38, 0.18, 0.12, 0.79),
            8 => (0.78, 65, 0.33, 0.40, 1.),
            13 => (0.78, 92, 1.05, 0.94, 0.40),
            14 => (0.89, 136, 0.56, 0.97, 0.245),
            15 => (0.78, 20, 0.03, 0.10, 0.035),
            _ => (0.78, 38, 0.45, 0.36, 1.),
        };
        let n = (hit.normal * (0.53 + 0.47 * map.2)
            + hit.tangent * (map.0 * bump)
            + hit.bitangent * (map.1 * bump))
            .normalized();
        let albedo = base * gain;
        let fresnel = (1. - unit(-n.dot(ray))).powi(3);
        let mut color = WHITE * (albedo * (0.13 * hit.ao) + gray(15. * rim * fresnel));
        let origin = hit.point + hit.normal * 0.08;
        let count = if matches!(part, 1 | 2) { 7 } else { 5 };
        for (light, (tint, intensity, shine)) in ctx.lights.iter().zip(LIGHTING).take(count) {
            let diffuse = n.dot(light.dir);
            if diffuse < 0.006 {
                continue;
            }
            let visible = light.visibility(origin);
            if visible <= 0. {
                continue;
            }
            let spec = unit(n.dot((light.dir - ray).normalized()));
            let highlight = 125. * spec.powi(gloss) + 38. * spec.powf(gloss as f32 * 0.24);
            let gleam = specular * shine * (highlight + 15. * fresnel);
            color = color + tint * (albedo * (diffuse * intensity) + gray(gleam)) * visible;
        }
        if metal {
            let strength = match part {
                14 => 1.,
                12 => 0.50,
                _ => 0.48,
            };
            let mark = unit((base.0 - 96.) / 78.);
            let reflection = reflections(ctx, ray - n * (2. * n.dot(ray)));
            let amount = (0.68 + 0.46 * mark)
                * (1. - 0.5 * scratches)
                * strength
                * (0.82 + 0.24 * fresnel)
                * (0.32 + 0.68 * map.2);
            color = color + reflection * amount + gray(18. * scratches + 6. * mark);
            if part == 14 {
                color = color + FIRE * (64. * fresnel.powf(0.95));
            }
        }
        color = color * (0.30 + 0.7 * hit.ao);
        if part == 15 {
            let mesh = (0.5 + 0.5 * (v * 760.).cos()).powi(5);
            color = color + V(105., 16., 6.) * (0.18 + 0.58 * mesh);
        }
        color
    }
}
