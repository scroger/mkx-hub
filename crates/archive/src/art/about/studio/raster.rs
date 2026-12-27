//! A depth pass for the camera and orthographic shadow maps for the lights.
//! Work only happens on an About background request.
use super::{Material, Texture, V, mesh::Triangle};
use std::ops::Range;

pub(super) struct Camera {
    pub eye: V,
    pub view: V,
    pub right: V,
    pub up: V,
    pub scale: f32,
    pub x: f32,
    pub y: f32,
}
impl Camera {
    pub(super) fn new(w: usize, h: usize, mask: bool, close: bool) -> Self {
        let (az, elev, roll, span, look, distance) = if mask {
            (0., 42., 21., 32., V(10., 0., 201.), 54.)
        } else if close {
            (165., -9., 0., 253., V(69., 1434., 239.), 670.)
        } else {
            (156., 0., 0., 362., V(69., 1434., 224.), 870.)
        };
        let basis = |v: V| v.rx(roll).rz(-az).ry(elev);
        let view = basis(V(1., 0., 0.));
        let aspect = w as f32 / h as f32;
        let size = if mask {
            (0.69 * aspect * 1696. / 2048.).clamp(1., 1.125)
        } else {
            1.16_f32.min(0.74 * aspect)
        };
        Self {
            eye: look + view * distance,
            view,
            right: basis(V(0., 1., 0.)),
            up: basis(V(0., 0., 1.)),
            scale: h as f32 * size * distance / span,
            x: w as f32 * if mask { 0.745 } else { 0.74 },
            y: h as f32 * if mask { 0.5 } else { 0.51 },
        }
    }
    pub(super) fn ray(&self, x: f32, y: f32) -> V {
        self.right * ((x - self.x) / self.scale) + self.up * ((self.y - y) / self.scale) - self.view
    }
    fn project(&self, p: V) -> Option<V> {
        let q = p - self.eye;
        let d = -q.dot(self.view);
        if d <= 0.01 {
            return None;
        }
        let z = d.recip();
        Some(V(
            self.x + self.scale * z * q.dot(self.right),
            self.y - self.scale * z * q.dot(self.up),
            z,
        ))
    }
}

struct Projection {
    origin: V,
    dx: V,
    dy: V,
}
impl Projection {
    fn new([a, b, c]: [V; 3]) -> Option<Self> {
        let ab = b - a;
        let ac = c - a;
        let det = ab.0 * ac.1 - ab.1 * ac.0;
        if det.abs() < 0.00001 {
            return None;
        }
        let dx = V(ac.1, -ab.1, ab.2 * ac.1 - ac.2 * ab.1) * det.recip();
        let dy = V(-ac.0, ab.0, ac.2 * ab.0 - ab.2 * ac.0) * det.recip();
        Some(Self { origin: a, dx, dy })
    }
    fn at(&self, x: f32, y: f32) -> V {
        self.dx * (x - self.origin.0) + self.dy * (y - self.origin.1) + V(0., 0., self.origin.2)
    }
}

fn bounds(c: [f32; 3], limit: usize) -> Range<usize> {
    let [a, b, d] = c;
    (a.min(b).min(d) as usize).min(limit)..(a.max(b).max(d).ceil() as usize).min(limit)
}

pub(super) struct Surface {
    pub face: usize,
    pub point: V,
    pub uv: V,
    pub normal: V,
    pub material: Material,
}

pub(super) struct Frame {
    width: usize,
    ids: Vec<u32>,
    depths: Vec<f32>,
    projections: Vec<Option<(Projection, V)>>,
}
fn weights(v: V, depth: V) -> V {
    V(1. - v.0 - v.1, v.0, v.1) * depth * v.2.recip()
}
fn mix(pts: [V; 3], w: V) -> V {
    pts[0] * w.0 + pts[1] * w.1 + pts[2] * w.2
}
impl Frame {
    pub(super) fn new(
        camera: &Camera,
        faces: &[Triangle],
        hair: Option<&Texture>,
        w: usize,
        h: usize,
    ) -> Self {
        let mut ids = vec![u32::MAX; w * h];
        let mut screen = vec![0.; w * h];
        let mut projections = Vec::with_capacity(faces.len());
        for (id, f) in faces.iter().enumerate() {
            let projected = f.vertices.map(|v| camera.project(v.point));
            let [Some(a), Some(b), Some(c)] = projected else {
                projections.push(None);
                continue;
            };
            let pts = [a, b, c];
            let Some(p) = Projection::new(pts) else {
                projections.push(None);
                continue;
            };
            let depth = V(a.2, b.2, c.2);
            let xspan = bounds(pts.map(|p| p.0), w);
            for y in bounds(pts.map(|p| p.1), h) {
                for x in xspan.clone() {
                    let at = y * w + x;
                    let v = p.at(x as f32 + 0.5, y as f32 + 0.5);
                    if v.0 < 0. || v.1 < 0. || v.0 + v.1 > 1. || v.2 <= screen[at] {
                        continue;
                    }
                    if f.material == Material::Hair
                        && let Some(map) = hair
                    {
                        let uv = mix(f.vertices.map(|v| v.uv), weights(v, depth));
                        if !map.opaque(uv) {
                            continue;
                        }
                    }
                    screen[at] = v.2;
                    ids[at] = id as u32;
                }
            }
            projections.push(Some((p, depth)));
        }
        Self {
            width: w,
            ids,
            depths: screen,
            projections,
        }
    }
    pub(super) fn at(&self, faces: &[Triangle], x: usize, y: usize) -> Option<Surface> {
        let id = self.ids[y * self.width + x] as usize;
        let (projection, depth) = self.projections.get(id)?.as_ref()?;
        let v = projection.at(x as f32 + 0.5, y as f32 + 0.5);
        let w = weights(v, *depth);
        let f = &faces[id];
        let interpolate =
            |get: fn(&super::mesh::Vertex) -> V| mix(f.vertices.each_ref().map(get), w);
        Some(Surface {
            face: id,
            point: interpolate(|p| p.point),
            normal: interpolate(|p| p.normal).normalized(),
            uv: interpolate(|p| p.uv),
            material: f.material,
        })
    }

    // Sample a shallow neighbourhood of the already rasterized frame. Limit
    // darkening to nearby surfaces to avoid halos around distant silhouettes.
    pub(super) fn ambient(&self, x: usize, y: usize, scale: f32, depth: f32, radius: f32) -> f32 {
        let step = (radius * scale / depth).max(1.);
        let mut sum = 0.;
        for (u, v) in [
            (0.23, 0.),
            (-0.23, 0.),
            (0., 0.23),
            (0., -0.23),
            (0.44, 0.44),
            (0.44, -0.44),
            (-0.44, 0.44),
            (-0.44, -0.44),
        ] {
            let i = x
                .saturating_add_signed((u * step).round() as isize)
                .min(self.width - 1);
            let j = y
                .saturating_add_signed((v * step).round() as isize)
                .min(self.depths.len() / self.width - 1);
            let nearby = self.depths[j * self.width + i];
            if nearby > 0. {
                let gap = (depth - nearby.recip()) / radius;
                sum += super::unit(gap * 8.) * super::unit(1. - gap);
            }
        }
        1. - sum * 0.095
    }
}

const SIDE: usize = 768;
pub(super) struct Light {
    pub dir: V,
    pub color: V,
    pub brightness: f32,
    pub gloss: i32,
    center: V,
    sx: V,
    sy: V,
    scale: f32,
    depth: Vec<f32>,
}
impl Light {
    pub(super) fn new(
        faces: &[Triangle],
        mask: bool,
        dir: V,
        color: V,
        brightness: f32,
        gloss: i32,
    ) -> Self {
        let center = if mask {
            V(10., 0., 201.)
        } else {
            V(74., 1434., 245.)
        };
        let mut light = Self::shadow(faces, center, if mask { 43. } else { 510. }, dir);
        light.color = color;
        light.brightness = brightness;
        light.gloss = gloss;
        light
    }

    pub(super) fn shadow(faces: &[Triangle], center: V, span: f32, dir: V) -> Self {
        let dir = dir.normalized();
        let right = dir.cross(V(0., 0., 1.)).normalized();
        let scale = SIDE as f32 / span;
        let mut light = Self {
            dir,
            color: V::default(),
            brightness: 0.,
            gloss: 0,
            center,
            sx: right * scale,
            sy: dir.cross(right) * scale,
            scale,
            depth: vec![f32::NEG_INFINITY; SIDE * SIDE],
        };
        for f in faces {
            if f.material == Material::Hair {
                continue;
            }
            let pts = f.vertices.map(|v| light.project(v.point));
            let Some(p) = Projection::new(pts) else {
                continue;
            };
            let xspan = bounds(pts.map(|p| p.0), SIDE);
            for y in bounds(pts.map(|p| p.1), SIDE) {
                for x in xspan.clone() {
                    let v = p.at(x as f32 + 0.5, y as f32 + 0.5);
                    if v.0 >= 0. && v.1 >= 0. && v.0 + v.1 <= 1. {
                        let z = &mut light.depth[y * SIDE + x];
                        *z = z.max(v.2);
                    }
                }
            }
        }
        light
    }
    fn project(&self, p: V) -> V {
        let q = p - self.center;
        let half = SIDE as f32 * 0.5;
        V(
            half + self.sx.dot(q),
            half + self.sy.dot(q),
            self.dir.dot(q),
        )
    }
    pub(super) fn visibility(&self, pos: V) -> f32 {
        let V(x, y, z) = self.project(pos);
        if x < 4. || y < 4. || x >= SIDE as f32 - 4. || y >= SIDE as f32 - 4. {
            return 1.;
        }
        let ix = (x - 0.5) as usize;
        let iy = (y - 0.5) as usize;
        let u = x - 0.5 - ix as f32;
        let v = y - 0.5 - iy as f32;
        let sample = |i: usize, j: usize| {
            let at = j * SIDE + i;
            super::unit(1.3 + (z - self.depth[at]) * self.scale * 0.23)
        };
        let row = |j| super::mix(sample(ix, j), sample(ix + 1, j), u);
        super::mix(row(iy), row(iy + 1), v)
    }
}
