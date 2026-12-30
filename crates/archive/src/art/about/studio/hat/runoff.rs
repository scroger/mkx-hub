//! Optional surface details for Sky Temple, shared by both layers of one view.
use super::*;

#[derive(Clone, Copy)]
pub(super) enum Finish<'a> {
    Spray(Option<&'a Texture>),
    Stain(Option<&'a Runoff>),
}

impl Finish<'_> {
    pub(super) fn apply(self, color: V, reflection: V, p: V, n: V, flat: bool) -> V {
        let (wet, tint) = match self {
            Self::Spray(mask) => (
                spray(mask, p, n, flat),
                V(64., 2., 3.) + color * V(0.8, 0.076, 0.14),
            ),
            Self::Stain(Some(stone)) => (
                stone.stain(p, n, flat),
                V(34., 1.1, 2.1) + color * V(0.75, 0.14, 0.14),
            ),
            Self::Stain(None) => return color,
        };
        color + (tint + reflection - color) * wet
    }
}

// Verified Sky Temple ground-blood and pooling masks. Use alpha to
// define the pooling pattern, green to soften the boundary under rain.
pub(super) struct Runoff {
    pool: Texture,
    splash: Texture,
}
impl Runoff {
    pub(super) fn load(dir: &Path) -> Option<Self> {
        let mut pool = POOL.load(dir)?;
        for p in pool.pixels.as_chunks_mut::<4>().0 {
            p[0] = p[3];
        }
        let splash = SPLAT.load(dir)?;
        Some(Self { pool, splash })
    }
    fn decal(&self, x: f32, y: f32) -> f32 {
        if x.abs() > 0.495 || y.abs() > 0.495 {
            return 0.;
        }
        let p = self.pool.sample(x + 0.5, y + 0.5).0 / 255.;
        let s = self.splash.sample(x + 0.5, y + 0.5).1 / 255.;
        unit(1.13 * p + 0.19 * s)
    }
    // A deterministic spatter field projected on the surface, before
    // lighting. Streamlets extend down the slope of each wet blade.
    fn flecks(x: f32, y: f32, scale: f32, amount: f32) -> f32 {
        let (x, y) = (x * scale, y * scale);
        let (i, j) = (x.floor(), y.floor());
        let hash = |k: u32| {
            let a = (i as u32).wrapping_mul(374_761_393) ^ (j as u32).wrapping_mul(668_265_263) ^ k;
            let b = (a ^ (a >> 13)).wrapping_mul(1_274_126_177);
            ((b ^ (b >> 16)) & 65535) as f32 / 65536.
        };
        let r = hash(6193);
        if r > amount {
            return 0.;
        }
        let dx = x - i - 0.18 - hash(7312) * 0.63;
        let dy = y - j - 0.22 - hash(99) * 0.56;
        let radius = 0.024 + hash(52943).powi(3) * 0.155;
        let d = (dx + dy * 0.52).powi(2) + dy * dy * 0.46;
        unit((1. - d / (radius * radius)) * 4.)
    }
    fn stain(&self, p: V, n: V, flat: bool) -> f32 {
        let z = p.2 - p.0 * 0.18;
        let x = p.1 + z * 0.41 + n.0 * 0.49 + n.2 * 0.4;
        let a = x - 3.8;
        let b = z - if flat { 4.8 } else { 7.2 };
        let mottled = self.pool.sample(x * 0.088, z * 0.103).0 * 0.0039;
        let swath = self.decal((a + 2. * mottled) / 28., (b - 0.45 * a) / 22.);
        let rim = self.decal((z + 2.6 - 0.12 * x) / 10., (x + 2.) / 51.);
        let trail = self.decal((a + 4. + 0.11 * b) / 4.3, (b + 2.) / 38.);
        let trail2 = self.decal((a - 5. - 0.13 * b) / 3.3, (b + 6.) / 34.);
        let mist = self.decal((a + 10.) / 36., (b + 1.) / 33.);
        let wet = ease(
            1.28 * swath + 1.07 * rim + 1.16 * trail + 0.85 * trail2 + 0.48 * mist - mottled * 0.82,
        );
        let spray =
            Self::flecks(x + 40., z + 30., 0.61, 0.44) + Self::flecks(x + 45., z + 32., 1.41, 0.30);
        unit(wet + spray * (0.84 + mist * 0.42))
    }
    // Project the pools in floor coordinates, independent of the hat pose.
    // Far patches use a larger physical footprint and a softer edge.
    fn waterline(&self, x: f32, y: f32) -> f32 {
        let distance = (118. - x) / 115.;
        let u = (y + 0.118 * x) / distance;
        let v = 106. * distance.ln();
        let k = self.splash.sample(x * 0.036, y * 0.019).1 / 255.;
        let a = u + 4. * k;
        let b = v - 3.1 * k;
        let mut f = 0.;
        for (cx, cy, w, h, slope, wash) in [
            (-93., -53., 118., 86., -0.31, 1.8),
            (-103., 14., 55., 127., 0.43, 2.5),
            (-79., 91., 97., 81., -0.83, 1.97),
            (8., -28., 103., 117., 0.24, 2.4),
            (-29., -22., 56., 97., -0.33, 1.72),
            (47., -45., 82., 106., 0.49, 2.27),
            (-2., -79., 36., 89., 0.68, 1.67),
            (-18., -72., 93., 32., 0.36, 1.47),
            (-44., -61., 53., 40., -0.69, 1.5),
            (-63., -21., 39., 91., -0.35, 1.72),
            (-31., 15., 89., 53., -0.58, 2.00),
            (23., 22., 108., 51., 0.24, 1.94),
            (11., 53., 87., 38., -0.12, 2.4),
            (-42., 65., 79., 44., 0.37, 1.83),
            (-66., 45., 24., 130., -0.29, 1.62),
            (49., 79., 80., 76., 0.41, 1.87),
            (-11., 95., 112., 50., -0.42, 1.97),
            (-47., 124., 90., 66., 0.15, 1.89),
            (25., 129., 151., 62., -0.35, 1.86),
            (-10., 164., 186., 64., 0.14, 1.95),
            (-23., -5., 19., 156., -0.72, 1.95),
            (9., -31., 14., 204., 0.24, 1.75),
            (-26., 31., 140., 17., 0.32, 2.24),
            (-23., 81., 125., 12., 0.08, 1.71),
            (-3., 98., 143., 16., -0.18, 1.98),
        ] {
            let p = a - cx;
            let q = b - cy;
            f += self.decal((p - slope * q) / w, (q + slope * p) / h) * wash;
        }
        let tide = self
            .pool
            .sample(0.022 * x + 0.013 * y, 0.026 * y - 0.014 * x)
            .0
            / 255.;
        let trail = self.pool.sample(v * 0.05, u * 0.017).0 / 255.;
        let clear = self
            .pool
            .sample(x * 0.015 - y * 0.033, y * 0.023 + x * 0.006)
            .0
            / 255.;
        let seam = self
            .splash
            .sample(x * 0.106 + y * 0.033, y * 0.019 + x * 0.03)
            .1
            / 255.;
        unit(f * 0.87 + tide * 0.76 + trail * 0.68 - clear * 0.73 - seam * 0.36 - 0.17)
    }
    pub(super) fn paint(
        &self,
        point: V,
        [normal, grains, rings]: [V; 3],
        puddle: f32,
        stone: V,
        reflection: V,
    ) -> V {
        let (x, y) = (point.0, point.1);
        if !(-780.0..82.).contains(&x) {
            return stone;
        }
        let x = x + normal.1 * 6. + grains.1 * 6.8 + rings.0 * 9.4;
        let y = y + normal.0 * 6.5 + grains.0 * 5. + rings.1 * 8.;
        let field = self.waterline(x, y);
        let fade = ease((x + 760.) / 480.);
        let spray = Self::flecks(x + 810., y + 810., 0.26, 0.47)
            + Self::flecks(x + 820., y + 855., 0.68, 0.24);
        let broken = unit(field * 1.14 + normal.1 * field * 1.65 + grains.0 * field * 1.9);
        let wet = unit(ease(broken) + spray * 0.65) * fade * (0.74 + 0.26 * puddle);
        let wine = V(54., 1.7, 3.) + stone * V(0.58, 0.085, 0.11);
        let thin = V(87., 7., 6.) + stone * V(0.53, 0.24, 0.24);
        let liquid = thin
            + (wine - thin) * broken
            + reflection * (0.24 + 0.53 * unit(grains.0 * 7. + rings.0 * 17. + normal.1 * 2.4));
        stone + (liquid - stone) * wet
    }
}

fn spray(paint: Option<&Texture>, p: V, n: V, flat: bool) -> f32 {
    // The same stippled material islands used for the mask. Only project
    // small clusters onto the individual slats or the weave.
    let z = p.2 - p.0 * 0.18;
    let x = p.1 + 0.12 * n.0;
    let y = if flat { 5.4 - z } else { 8.4 - z };
    let flecks = Runoff::flecks(x + 40., z + 30., 1.2, 0.095);
    // Keep small droplets even without the optional character package.
    let Some(paint) = paint else {
        return flecks * 0.64;
    };
    let mut wet = 0.0f32;
    for (u, v, scale, turn, side) in [
        (-11.6, 2.4, 31., 0.44, 0),
        (-5.3, 1.9, 40., -0.18, 1),
        (9.1, -3.6, 38., 0.71, 2),
        (14.6, -7.2, 53., 0.72, 0),
        (4.8, 7.6, 47., -0.44, 1),
        (-18.2, 6.6, 51., -1.42, 2),
    ] {
        let (s, c) = f32::sin_cos(turn);
        let dx = scale * ((x - u) * c + (y - v) * s);
        let dy = scale * ((y - v) * c - (x - u) * s);
        let (a, b, weight) = match side {
            0 => (1602. - dx, 1550. + dy, 1.),
            1 => (1285. + dx, 1736. + dy, 0.70),
            _ => (1312. + dx, 1429. + dy, 0.96),
        };
        let (lo, hi) = if side == 0 {
            (1504., 1902.)
        } else {
            (1090., 1443.)
        };
        let inner = (a - lo).min(hi - a).min(b - 1292.).min(1930. - b);
        if inner > 0. {
            let blue = paint.sample(a / 2048., (b - 960.) / 1024.).2;
            wet = wet.max(weight * unit(inner / 40.) * unit((251. - blue) / 165.).sqrt());
        }
    }
    unit(wet * 0.90 + flecks * 0.64)
}
