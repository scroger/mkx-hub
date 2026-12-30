//! Two stills with different camera framing but the same geometry pipeline.
//! Lighting, occlusion and tone mapping are evaluated once for both layers.
use super::super::{Choice, Scene};
use super::*;

#[derive(Clone, Copy)]
pub(super) struct Hit {
    pub(super) point: V,
    pub(super) normal: V,
    pub(super) tangent: V,
    pub(super) bitangent: V,
    pub(super) uv: V,
    pub(super) part: u8,
    pub(super) ao: f32,
}

pub(super) struct Stage {
    pub(super) camera: Camera,
    pub(super) lights: Vec<Light>,
    pub(super) aspect: f32,
    faces: Vec<Triangle>,
    frame: Frame,
    width: usize,
    height: usize,
    smoke: bool,
    // Source rectangle, after uniform scaling and cropping.
    crop: [f32; 4],
}

impl Stage {
    fn new(dir: &Path, width: usize, height: usize, smoke: bool) -> Option<Self> {
        let mut faces = actors::load(dir, smoke)?;
        if smoke {
            smoke::scenery(dir, &mut faces)?;
        }
        let (w, h) = (width as f32, height as f32);
        let aspect = w / h;
        let (target, span, distance, ratio, ax, ay, cx, cy) = if smoke {
            (
                V(-68., -21., 14.),
                105.,
                143.,
                3000. / 1670.,
                0.67,
                0.46,
                0.641,
                0.647,
            )
        } else {
            (V(0., -1., -10.), 112., 290., 16. / 9., 0.50, 0.12, 0.5, 0.5)
        };
        let fh = h.max(w / ratio);
        let fw = fh * ratio;
        let left = (fw - w) * ax;
        let top = (fh - h) * ay;
        let basis = |v: V| if smoke { v.rx(12.).ry(-38.).rz(60.) } else { v };
        let view = basis(V(1., 0., 0.));
        let camera = Camera {
            eye: target + view * distance,
            view,
            right: basis(V(0., 1., 0.)),
            up: basis(V(0., 0., 1.)),
            scale: fh * distance / span,
            x: fw * cx - left,
            y: fh * cy - top,
        };
        let frame = Frame::new(&camera, &faces, None, width, height);
        let directions: &[V] = if smoke {
            &smoke::LIGHTS
        } else {
            &versus::LIGHTS
        };
        let lights = directions
            .iter()
            .map(|&dir| Light::shadow(&faces, target, if smoke { 330. } else { 237. }, basis(dir)))
            .collect();
        Some(Self {
            camera,
            lights,
            aspect,
            faces,
            frame,
            width,
            height,
            smoke,
            crop: [left, top, fw, fh],
        })
    }

    fn trace(&self, x: usize, y: usize, ray: V) -> Option<Hit> {
        let hit = self.frame.at(&self.faces, x, y);
        let (point, normal, tangent, bitangent, uv, part) =
            if let Some(h) = hit.filter(|h| !self.smoke || h.point.2 >= -2.) {
                let Material::Part(part) = h.material else {
                    return None;
                };
                let [a, b, c] = self.faces[h.face].vertices;
                let (ab, ac) = (b.point - a.point, c.point - a.point);
                let u = b.uv - a.uv;
                let v = c.uv - a.uv;
                let face_normal = ab.cross(ac);
                let n = if face_normal.dot(ray) * face_normal.dot(h.normal) > 0. {
                    -h.normal
                } else {
                    h.normal
                };
                let orientation = (u.0 * v.1 - u.1 * v.0).signum();
                let t = (ab * v.1 - ac * u.1) * orientation;
                let tangent = (t - n * n.dot(t)).normalized();
                let side = n.cross(tangent);
                let bitangent = side * side.dot(ac * u.0 - ab * v.0).signum() * orientation;
                (h.point, n, tangent, bitangent, h.uv, part)
            } else if self.smoke && ray.2 < -0.0001 {
                let eye = self.camera.eye;
                (
                    eye + ray * ((-2. - eye.2) / ray.2),
                    V(0., 0., 1.),
                    V(1., 0., 0.),
                    V(0., 1., 0.),
                    V::default(),
                    0,
                )
            } else {
                return None;
            };
        let depth = (self.camera.eye - point).dot(self.camera.view);
        let radius = match part {
            0 => 37.,
            14 => 4.,
            _ => 11.,
        };
        let ao = self.frame.ambient(x, y, self.camera.scale, depth, radius);
        Some(Hit {
            point,
            normal,
            tangent,
            bitangent,
            uv,
            part,
            ao,
        })
    }

    fn rows(
        &self,
        first: usize,
        pixels: &mut [u8],
        alt: Option<&mut [u8]>,
        color: bool,
        shade: &dyn Fn(Option<Hit>, V, f32, f32) -> V,
    ) {
        let [left, top, fw, fh] = self.crop;
        let mut colors = alt.unwrap_or_default().as_chunks_mut::<3>().0.iter_mut();
        let w = self.width as f32;
        let h = self.height as f32;
        for (j, row) in pixels.chunks_exact_mut(self.width * 3).enumerate() {
            let y = first + j;
            let py = y as f32 + 0.5;
            let v = py / h;
            let (fade, base) = if self.smoke {
                (
                    1. - 0.44 * unit((v - 0.89) / 0.11) - 0.2 * unit((0.08 - v) / 0.08),
                    V(2., 4., 9.),
                )
            } else {
                let fade = unit((1. - v) / 0.18) * 0.196
                    + unit((0.82 - v) / 0.10) * 0.078
                    + unit((0.72 - v) / 0.18) * 0.651
                    + 0.075;
                (fade * (1. - 0.37 * unit((0.19 - v) / 0.19)), V(2., 4., 7.))
            };
            for (x, dst) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                let px = x as f32 + 0.5;
                let u = px / w;
                let ray = self.camera.ray(px, py).normalized();
                let hit = self.trace(x, y, ray);
                let mut rgb = if self.smoke {
                    let sx = (px + left) / fw;
                    let sy = (py + top) / fh;
                    let square = ((sx - 0.687) / 0.61).powi(2) + ((sy - 0.5) / 0.8).powi(2);
                    let light = 1.04 * (0.34 + 0.66 * (-square).exp());
                    tone(shade(hit, ray, sx, sy) * light + V(2.8, 2.2, 3.8))
                } else if hit.is_some() {
                    tone(shade(hit, ray, u, v) * 1.03)
                } else {
                    shade(None, ray, u, v)
                };
                let opacity = if self.smoke {
                    0.075
                        + 0.059 * unit(u / 0.16)
                        + 0.098 * unit((u - 0.16) / 0.19)
                        + 0.302 * unit((u - 0.35) / 0.10)
                        + 0.466 * unit((u - 0.45) / 0.14)
                } else {
                    0.412 + 0.588 * unit(u.min(1. - u) / 0.13)
                };
                rgb = base + (rgb - base) * (fade * opacity);
                if let Some(extra) = colors.next() {
                    *extra = rgb.rgb();
                }
                *dst = if color {
                    rgb.rgb()
                } else {
                    let grey = rgb.dot(V(0.2126, 0.7152, 0.0722));
                    let value = if self.smoke {
                        // Red emitters otherwise lose most of their contrast
                        // when the hover layer is desaturated.
                        let emitter = if hit.is_some_and(|h| matches!(h.part, 9..=11)) {
                            (rgb.0 - 1.75 * rgb.1.max(rgb.2)).max(0.) * 0.39
                        } else {
                            0.
                        };
                        grey * 1.1445 - 6.375 + emitter
                    } else {
                        grey * 1.02
                    };
                    [value.round() as u8; 3]
                };
            }
        }
    }
}

fn tone(v: V) -> V {
    let f = |v: f32| {
        if v > 152. {
            255. - 103. * ((152. - v) / 103.).exp()
        } else {
            v
        }
    };
    V(f(v.0), f(v.1), f(v.2))
}

// Soften diagonal edges and isolated highlights without a second full-size
// render target. Keep the two unfiltered scanlines needed by the next row.
fn smooth(pixels: &mut [u8], width: usize) {
    let stride = 3 * width;
    if width < 3 || pixels.len() < 3 * stride {
        return;
    }
    let (first, rest) = pixels.split_at_mut(stride);
    let mut previous = first.to_vec();
    let mut current = vec![0; stride];
    let mut remaining = rest;
    while remaining.len() > stride {
        let (row, after) = remaining.split_at_mut(stride);
        current.copy_from_slice(row);
        for i in (3..stride - 3).step_by(3) {
            let differences = |k: u8| u16::from(current[i + 1].abs_diff(k));
            let horiz = differences(current[i - 2]) + differences(current[i + 4]);
            let vert = differences(previous[i + 1]) + differences(after[i + 1]);
            if horiz.min(vert) < 9 || horiz + vert < 38 {
                continue;
            }
            for j in i..i + 3 {
                row[j] = ((u16::from(current[j]) * 4
                    + u16::from(previous[j])
                    + u16::from(after[j])
                    + u16::from(current[j - 3])
                    + u16::from(current[j + 3])
                    + 4)
                    / 8) as u8;
            }
        }
        std::mem::swap(&mut previous, &mut current);
        remaining = after;
    }
}

pub(super) fn render(
    dir: &Path,
    width: usize,
    height: usize,
    choice: Choice,
    pixels: &mut [u8],
    mut alt: Option<&mut [u8]>,
) -> Option<()> {
    let smoke = choice.scene == Scene::Smoke;
    let stage = Stage::new(dir, width, height, smoke)?;
    let mut draw = |shade: &(dyn Fn(Option<Hit>, V, f32, f32) -> V + Sync)| {
        paint_rows(
            width,
            height,
            pixels,
            alt.as_deref_mut(),
            |start, dst, other| stage.rows(start, dst, other, choice.color, shade),
        );
    };
    if smoke {
        let scene = smoke::Scene::load(dir)?;
        draw(&|hit, ray, u, v| scene.shade(&stage, hit, ray, u, v));
    } else {
        let scene = versus::Scene::load(dir)?;
        draw(&|hit, ray, u, v| scene.shade(&stage, hit, ray, u, v));
    }
    smooth(pixels, width);
    if let Some(rgb) = alt {
        smooth(rgb, width);
    }
    Some(())
}
