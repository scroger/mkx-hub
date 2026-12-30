//! Jason's mask resting on the stone floor of a crypt.
use super::*;

mod arena;
mod goro;
include!("mask_floor/ranges.rs");

const CENTER: V = V(10., 0., 202.);
const DISTANCE: f32 = 92.13;

fn vertex(data: &mesh::Data, position: usize, normal: usize, uv: usize) -> Option<mesh::Vertex> {
    let [x, y, z] = data
        .bytes::<3>(normal + 4)?
        .map(|c| f32::from(c) / 127.5 - 1.);
    Some(mesh::Vertex {
        point: data.vec(position)?,
        normal: V(x, y, z),
        uv: V(data.uv(uv)?, data.uv(uv + 2)?, 0.),
    })
}

// The mask and the figure behind the bars share one verified vertex buffer.
fn corner(data: &mesh::Data, idx: usize) -> Option<mesh::Vertex> {
    let i = data.short(11314 + idx * 2)?;
    vertex(data, 246609 + i * 12, 489909 + i * 8, 814321 + i * 8)
}

// Keep the strap arches and their buckles, including the sections behind the shell.
fn gear(data: &mesh::Data) -> Option<Vec<Triangle>> {
    let mut faces = Vec::with_capacity(3616);
    let corner = |idx| corner(data, idx);
    for (first, count, material) in [(34242, 716, Material::Strap), (36390, 2900, Material::Mask)] {
        for i in (first..first + 3 * count).step_by(3) {
            let vertices = [corner(i)?, corner(i + 1)?, corner(i + 2)?];
            faces.push(Triangle { vertices, material });
        }
    }
    Some(faces)
}

struct Mask {
    faces: Vec<Triangle>,
    paint: Texture,
    base: Texture,
    relief: Texture,
    key: V,
    fill: V,
    bloody: bool,
}

impl Mask {
    fn load(folder: &Path, camera: &Camera, bloody: bool, model: &mesh::Data) -> Option<Self> {
        // The panel mask packs scratches in alpha and the painted marks in blue.
        // Move alpha into the unused red channel to share one bilinear fetch.
        let mut paint = MARKS.load(folder)?;
        for p in paint.pixels.as_chunks_mut::<4>().0 {
            p[0] = p[3];
        }
        // Filter only the dye masks, retaining the hard edges of the triangles.
        if bloody {
            let w = paint.width;
            for step in [4, 4 * w] {
                let rows = 340..970;
                let cols = 1080..1910;
                let mut out = Vec::with_capacity(rows.len() * cols.len());
                for y in rows.clone() {
                    for x in cols.clone() {
                        let i = 4 * (y * w + x) + 2;
                        let mut sum = 0;
                        for j in 0..=8 {
                            sum += paint.pixels[i + j * step - step * 4] as usize;
                        }
                        out.push((sum / 9) as u8);
                    }
                }
                for (y, row) in rows.zip(out.chunks_exact(cols.len())) {
                    for (x, a) in cols.clone().zip(row) {
                        paint.pixels[4 * (y * w + x) + 2] = *a;
                    }
                }
            }
        }
        Some(Self {
            faces: gear(model)?,
            paint,
            base: MASK.load(folder)?,
            relief: RELIEF.load(folder)?,
            key: (camera.view * 0.68 - camera.right * 0.57 + camera.up * 0.86).normalized(),
            fill: (camera.view * 0.38 + camera.right * 0.84 + camera.up * 0.44).normalized(),
            bloody,
        })
    }

    fn detail(&self, h: &Surface, ray: V) -> V {
        let [a, b, c] = self.faces[h.face].vertices;
        let (ab, ac) = (b.point - a.point, c.point - a.point);
        let (u, v) = (b.uv - a.uv, c.uv - a.uv);
        let orientation = (u.0 * v.1 - u.1 * v.0).signum();
        let face = ab.cross(ac);
        let n = if face.dot(ray) * face.dot(h.normal) > 0. {
            -h.normal
        } else {
            h.normal
        };
        if h.material != Material::Mask || h.uv.0 > 0.23 || !(0.485..0.69).contains(&h.uv.1) {
            return n;
        }
        let t = (ab * v.1 - ac * u.1) * orientation;
        let tangent = (t - n * n.dot(t)).normalized();
        let side = n.cross(tangent);
        let bitangent = side * side.dot(ac * u.0 - ab * v.0).signum() * orientation;
        // The normal index keeps rows 960..1472 of the 2048 mip.
        let relief = self.relief.sample(h.uv.0, h.uv.1 * 4. - 1.875);
        (n + tangent * ((relief.0 - 127.5) * 0.0105) + bitangent * ((relief.1 - 127.5) * 0.0105))
            .normalized()
    }

    // Reuse the pigment masks on the lower panels of the same costume sheet.
    // These are positioned in the local, projected frame of the mask.
    fn splashes(&self, cam: &Camera, point: V) -> f32 {
        let q = point - CENTER;
        let s = DISTANCE / (DISTANCE - cam.view.dot(q));
        let x = q.dot(cam.right) * s;
        let y = -q.dot(cam.up) * s;
        let mut alpha = 0.0_f32;
        for (u, v, scale, turn, side) in [
            (-4.18, 0.45, 51., -0.48, 0),
            (-1.60, 5.11, 49., -0.86, 0),
            (-2.51, -4.64, 84., 1.71, 0),
            (7.50, 1.37, 58., 0.125, 2),
            (8.13, 9.7, 51., 0.07, 1),
            (-6.95, -0.64, 49., 0.64, 0),
        ] {
            let (s, c) = f32::sin_cos(turn);
            let dx = scale * ((x - u) * c + (y - v) * s);
            let dy = scale * ((y - v) * c - (x - u) * s);
            let (a, b, weight) = match side {
                0 => (1602. - dx, 1550. + dy, 1.),
                1 => (1285. + dx, 1736. + dy, 0.67),
                _ => (1312. + dx, 1429. + dy, 0.93),
            };
            let (lo, hi) = if side == 0 {
                (1504., 1902.)
            } else {
                (1090., 1443.)
            };
            let inner = (a - lo).min(hi - a).min(b - 1292.).min(1930. - b);
            if inner > 0. {
                let blue = self.paint.sample(a / 2048., (b - 960.) / 1024.).2;
                alpha = alpha.max(weight * unit(inner / 40.) * unit((251. - blue) / 165.).sqrt());
            }
        }
        alpha
    }

    fn shade(&self, cam: &Camera, h: &Surface, ray: V, ao: f32) -> V {
        let V(u, v, _) = h.uv;
        let mut base = self.base.sample(u, v);

        let n = self.detail(h, ray);
        let mut gloss = 36.;
        if h.material == Material::Mask && u < 0.24 && (0.48..0.69).contains(&v) {
            // The index contains rows 960..1984 of the 2048-square sheet.
            let paint = self.paint.sample(u, 2. * v - 0.9375);
            let red = unit((118. - paint.2) / 98.);
            let scratches = unit(paint.0 / 116.);
            base = base
                * V(1.09 - 0.105 * red, 1.055 - 0.84 * red, 1.07 - 0.90 * red)
                * ((1. - 0.00116 * paint.1) * (1. - 0.33 * scratches));
            gloss = 47.;
            if self.bloody {
                let wet = self.splashes(cam, h.point);
                let wet = wet * (0.49 + 0.32 * unit((base.1 - 66.) / 55.));
                base = base * (1. - wet) + (base * V(0.59, 0.047, 0.097) + V(23., 5., 8.)) * wet;
                gloss += wet * 28.;
            }
        } else if h.material == Material::Strap {
            base = base * V(1.16, 1.12, 1.11);
        }
        let key = unit(n.dot(self.key));
        let fill = unit(n.dot(self.fill));
        let shine = unit(n.dot((self.key - ray).normalized())).powi(25);
        let highlight = unit(n.dot((self.fill - ray).normalized())).powi(34);
        let ambient = V(0.64, 0.56, 0.54);
        let light = ambient + V(1.29, 1.18, 1.08) * key + V(0.52, 0.49, 0.47) * fill;
        let reflection = V(1., 0.92, 0.82) * (gloss * (shine + 0.55 * highlight));
        let rgb = (base * light + reflection) * (0.6 + 0.4 * ao);
        let bright = (rgb.filter() - 159.).max(0.);
        // Ease the brightest ivory highlights into the lower light of the crypt.
        let high = unit((h.point.2 - 201.) / 12.);
        rgb * (1. - (bright / (188. + bright)).powi(2))
            * (1. - high * (0.058 + 0.086 * unit(bright / 91.)))
    }
}

fn camera(width: usize, height: usize) -> Camera {
    let (w, h) = (width as f32, height as f32);
    let basis = |v: V| v.rx(19.92).ry(-2.22).rz(32.84);
    let view = basis(V(1., 0., 0.));
    Camera {
        eye: CENTER + view * DISTANCE,
        view,
        right: basis(V(0., 1., 0.)),
        up: basis(V(0., 0., 1.)),
        scale: h.min(w * 0.583) * DISTANCE / 32.5,
        x: w * 0.686,
        y: h * 0.52,
    }
}

struct View {
    mask: Mask,
    goro: bool,
    arena: arena::Arena,
    camera: Camera,
    frame: Frame,
    width: usize,
    height: usize,
    crop: [usize; 4],
}

impl View {
    fn new(folder: &Path, width: usize, height: usize, bloody: bool, goro: bool) -> Option<Self> {
        let camera = camera(width, height);
        let model = mesh::Data(GEAR.load(folder)?);
        let mask = Mask::load(folder, &camera, bloody, &model)?;
        let arena = arena::Arena::load(
            folder,
            &camera,
            width as f32 / height as f32,
            &mask.faces,
            &model,
            goro,
        )?;
        drop(model);
        // The fixed view projects the shell, loops and buckles inside this
        // rectangle. Only this region needs the four depth samples per pixel.
        let k = camera.scale / DISTANCE;
        let left = (camera.x - k * 8.6) as usize;
        let top = (camera.y - k * 14.6) as usize;
        let right = ((camera.x + k * 15.6).ceil() as usize).min(width);
        let bottom = ((camera.y + k * 13.2).ceil() as usize).min(height);
        let close = Camera {
            x: (camera.x - left as f32) * 2.,
            y: (camera.y - top as f32) * 2.,
            scale: camera.scale * 2.,
            ..camera
        };
        let frame = Frame::new(
            &close,
            &mask.faces,
            None,
            (right - left) * 2,
            (bottom - top) * 2,
        );
        Some(Self {
            mask,
            goro,
            arena,
            camera,
            frame,
            width,
            height,
            crop: [left, top, right, bottom],
        })
    }

    fn sample(&self, x: usize, y: usize, fx: f32, fy: f32) -> V {
        let cam = &self.camera;
        let ray = cam.ray(x as f32 + 0.5, y as f32 + 0.5);
        let depth = self.arena.depth(ray);
        let mut rgb = V::default();
        let mut count = 0;
        let [left, top, right, bottom] = self.crop;
        if (left..right).contains(&x) && (top..bottom).contains(&y) {
            let dir = ray.normalized();
            for dy in 0..2 {
                for dx in 0..2 {
                    let sx = 2 * (x - left) + dx;
                    let sy = 2 * (y - top) + dy;
                    if let Some(h) = self.frame.at(&self.mask.faces, sx, sy) {
                        let d = (cam.eye - h.point).dot(cam.view);
                        if d < depth {
                            let ao = self.frame.ambient(sx, sy, cam.scale * 2., d, 3.);
                            rgb = rgb + self.mask.shade(cam, &h, dir, ao);
                            count += 1;
                        }
                    }
                }
            }
        }
        if count < 4 {
            // Some compact layouts place the right-aligned version at 51%.
            let edge = unit((fx - 0.489) * 7.08);
            let weight =
                0.048 + 0.125 * unit((fx - 0.18) * 3.83) + 0.827 * edge * edge * (3. - 2. * edge);
            let weight = if self.goro {
                weight
                    + 0.37
                        * unit((fx - 0.431) * 17.)
                        * unit((0.63 - fx) * 10.)
                        * unit((0.65 - fy) * 4.)
            } else {
                weight
            };
            let back = self.arena.shade(cam, ray, fx, fy, depth);
            rgb = rgb + (V(6., 6., 8.) * (1. - weight) + back * weight) * (4 - count) as f32;
        }
        rgb * 0.25
    }

    fn rows(&self, first: usize, pixels: &mut [u8], mut alt: Option<&mut [u8]>, color: bool) {
        for (i, p) in pixels.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let x = i % self.width;
            let y = first + i / self.width;
            let fx = (x as f32 + 0.5) / self.width as f32;
            let fy = (y as f32 + 0.5) / self.height as f32;
            let rgb = self.sample(x, y, fx, fy);
            let tint = (0.33 + 0.67 * unit(fy / 0.115))
                * (0.14 + 0.86 * unit((1. - fy) / 0.132))
                * (0.44 + 0.56 * unit((1. - fx) / 0.082));
            let rgb = V(6., 6., 8.) * (1. - tint) + rgb * tint;
            if let Some(colors) = alt.as_deref_mut() {
                colors[i * 3..i * 3 + 3].copy_from_slice(&rgb.rgb());
            }
            *p = if color {
                rgb.rgb()
            } else {
                // Keep both the painted chevrons and the red pigment dark in mono.
                let gray = rgb.filter() - 0.103 * (rgb.0 - rgb.1 * 1.45).max(0.);
                let c = (gray * (0.94 - 0.34 * fy * fy)).round().min(244.) as u8;
                [7 + c, 8 + c, 11 + c]
            };
        }
    }
}

pub(super) fn render(
    folder: &Path,
    width: usize,
    height: usize,
    choice: super::super::Choice,
    pixels: &mut [u8],
    alternate: Option<&mut [u8]>,
) -> Option<()> {
    let goro = choice.scene == super::super::Scene::MaskFloorGoro;
    let view = View::new(folder, width, height, choice.bloody, goro)?;
    paint_rows(width, height, pixels, alternate, |first, part, alt| {
        view.rows(first, part, alt, choice.color)
    });
    Some(())
}

#[test]
fn floor_assets_keep_their_verified_extents() {
    fn check(blocks: &[Block], size: usize) {
        assert!(blocks.iter().all(|&(_, packed, raw, start, end)| packed > 0
            && raw <= 131072
            && start < end
            && end <= raw));
        assert_eq!(blocks.iter().map(|b| b.4 - b.3).sum::<usize>(), size);
    }
    for Map(h, Icon(_, _, w, _, blocks)) in [RELIEF, MARKS, WALL, TILES, SEAMS] {
        assert!(h.is_power_of_two() && w.is_power_of_two());
        assert!(h <= 1024 && w <= 2048);
        check(blocks, w * h);
    }
    assert!(matches!(MARKS, Map(1024, Icon(_, _, 2048, _, _))));
    for Asset(_, len, _, blocks) in [CHAIN, LOOP, GORO_INDICES, GORO_POSITIONS] {
        check(blocks, len);
    }
}
