//! A cold crypt lit through a portcullis. The ironwork is from the local
//! Crossroads and Kahn's Tomb packages.
use super::*;

// Package range, position offset, vertex count, face count and pivot.
struct Prop(Asset, usize, usize, usize, V);

impl Prop {
    fn append(
        self,
        folder: &Path,
        faces: &mut Vec<Triangle>,
        part: u8,
        aspect: f32,
        places: &[(f32, f32, f32, f32)],
    ) -> Option<()> {
        let Self(asset, start, n, count, pivot) = self;
        let data = mesh::Data(asset.load(folder)?);
        let normals = start + n * 12 + 24;
        let uv = normals + n * 8 + 16;
        let indices = uv + n * 8 + 16;
        if data.long(start - 4)? != n
            || data.long(uv - 12)? != 8
            || data.long(indices - 4)? != count * 3
        {
            return None;
        }
        // Only the right-hand hook in the rack lies beyond X=60. Its two
        // UV islands separate the tip from the shank. Curl the tip into a
        // deep hook while keeping its existing rust pattern.
        let at_index = |i: usize| {
            let k = data.short(i)?;
            vertex(&data, start + 12 * k, normals + 8 * k, uv + 8 * k)
        };
        for i in (indices..indices + count * 6).step_by(6) {
            let src = [at_index(i)?, at_index(i + 2)?, at_index(i + 4)?];
            if part == 0 && src[0].point.0 < 60. {
                continue;
            }
            for &(u, v, yaw, scale) in places {
                let at = V(-1., (u - 0.5) * aspect, 0.5 - v);
                let vertices = src.map(|mut vertex| {
                    let mut point = vertex.point - pivot;
                    if part == 0 {
                        point = point.rz(-41.3);
                        vertex.normal = vertex.normal.rz(-41.3);
                        if vertex.uv.0 > 0.3 {
                            let t = unit(point.0 / 150.4);
                            let phi = t * 3.48;
                            let (sin, cos) = phi.sin_cos();
                            let z =
                                (point.2 + 202. - 31. * t - 53. * t * t - 14. * t.powi(9)) * 0.54;
                            point = V(
                                52. - (52. - z) * cos,
                                point.1 * 1.35,
                                -154. - (61. - z) * sin + 30. * t.powi(7),
                            );
                            vertex.normal = vertex.normal.ry(1.59 - phi * 44.);
                        } else {
                            point = point * V(2.27, 1.24, 0.78);
                        }
                    } else {
                        point = point * V(1.4, 1.4, 1.);
                    }
                    vertex.point = point.rz(yaw) * (scale * 0.001) + at;
                    vertex.normal = vertex.normal.rz(yaw);
                    vertex
                });
                faces.push(Triangle {
                    vertices,
                    material: Material::Part(part),
                });
            }
        }
        Some(())
    }
}

fn glow(x: f32, y: f32) -> f32 {
    1. / (1. + x * x + y * y)
}

// Only the silhouette of the matching outfit is visible through the mist.
// Lower the arms from the bind pose and turn the figure into profile.
fn figure(data: &mesh::Data, aspect: f32, faces: &mut Vec<Triangle>) -> Option<()> {
    for (first, count) in [(14352, 6630), (45090, 828), (47574, 7120), (70698, 3296)] {
        for i in (first..first + 3 * count).step_by(3) {
            let mut vertices = [corner(data, i)?, corner(data, i + 1)?, corner(data, i + 2)?];
            for v in &mut vertices {
                let p = v.point;
                let arm = if first < 70698 {
                    unit((p.1.abs() - 17.) / 15.)
                } else {
                    0.
                };
                let joint = V(0., 21. * p.1.signum(), 179.);
                let shoulder = (p - joint).rx(-76. * p.1.signum()) + joint;
                let local = (p * (1. - arm) + shoulder * arm - V(0., 0., 218.))
                    .ry(6.)
                    .rz(47.);
                v.point =
                    V(-1.36, (0.544 - 0.5) * 1.36 * aspect, (0.5 - 0.405) * 1.36) + local * 0.00445;
            }
            faces.push(Triangle {
                vertices,
                material: Material::Skin,
            });
        }
    }
    Some(())
}
// Project a recessed arch and bars onto the stonework. Let two cloud
// samples break up the backlight inside the opening.
fn crypt(
    wall: &Texture,
    smoke: &Texture,
    x: f32,
    y: f32,
    aspect: f32,
    body: bool,
    goro: bool,
) -> V {
    let dx = (x - if goro { 0.540 } else { 0.554 }) * aspect.max(1.84);
    let dy = y - 0.459;
    let q = 1. + dx * 0.26;
    let u = dx / q;
    let v = dy / q;
    let clouds = smoke.sample(0.78 + x * 1.6, 0.27 + y * 0.92);
    let vapor = smoke.sample(x * 2.9, y * 1.4).1 / 255.;
    let density = unit((clouds.1 - 20.) * 0.008 + vapor * 0.37);
    let tint = if goro {
        V(101., 137., 161.)
    } else {
        V(86., 119., 136.)
    };
    let mist = tint * (0.52 + 0.69 * density);
    let arch = (u * u + (v + 0.122).min(0.).powi(2)).sqrt();
    let mut color;
    let joints = wall.sample(u * 1.14 + 0.2, v * 0.92 + 0.49);
    if arch < 0.233 {
        let moon = glow((u + 0.017) * 4.7, (v + 0.090) * 2.9);
        let shaft = glow((u + v * 0.46 + 0.027) * 9., (v + 0.003) * 2.6);
        let rim = unit((0.233 - arch) * 14.);
        let halo = if goro {
            0.28 * glow((u + 0.09) * 13., (v + 0.035) * 6.)
        } else {
            0.
        };
        let fog = (0.12 + 0.61 * moon + 0.30 * shaft + halo) * (0.35 + 0.65 * rim);
        color = mist * fog;
        if body {
            color = mist
                * if goro {
                    0.026 + 0.066 * density + 0.10 * vapor
                } else {
                    0.035 + 0.09 * density + 0.14 * vapor
                };
        }
        // Widen the gap for the second pair of arms.
        let (offset, spacing) = if goro {
            (-0.029, 0.304)
        } else {
            (0.017, 0.163)
        };
        let f = ((u - offset) / spacing).rem_euclid(1.) - 0.5;
        let g = (v - 0.163).abs();
        if f.abs() < 0.039 || g < 0.012 {
            let beam = if g < 0.012 { g * 84. } else { f * 25. };
            color = joints * V(0.125, 0.14, 0.18) + mist * (0.15 * beam.abs().powi(3) + 0.016);
        }
    } else {
        let hot = glow((x - 0.91) * 12., (y - 0.48) * 6.7);
        let bounce = glow((arch - 0.26) * 19., (v + 0.12) * 2.);
        let facing = 0.16 + 0.44 * glow((x - 0.88) * 6., (y - 0.24) * 4.);
        color = joints * (V(0.51, 0.6, 0.72) * facing + V(0.97, 0.43, 0.16) * hot)
            + mist * (0.28 * bounce);
    }
    let haze = glow((y - 0.66 - 0.10 * vapor) * 16., (x - 0.536) * 12.7);
    let far = color + mist * (0.38 * haze);
    if goro {
        let fog = unit((y - 0.568) / 0.146) * unit((0.23 - u.abs()) * 18.);
        far * (1. - fog) + V(12., 17., 22.) * fog
    } else {
        far
    }
}

fn backdrop(folder: &Path, aspect: f32, model: &mesh::Data, goro: bool) -> Option<Texture> {
    const W: usize = 1024;
    const H: usize = 512;
    // Keep the gate and hooks clear of the mask when the panel gets taller.
    let aspect = aspect.clamp(1.83, 2.38);
    let mut faces = Vec::with_capacity(if goro { 61_000 } else { 28_500 });
    let (hook, top, chain) = if goro {
        goro::append(folder, aspect, &mut faces)?;
        (0.401, 0.051, 0.064)
    } else {
        figure(model, aspect, &mut faces)?;
        (0.540, 0.138, 0.151)
    };
    Prop(HOOKS, 64380, 1457, 1816, V(79., 71., 551.)).append(
        folder,
        &mut faces,
        0,
        aspect,
        &[(hook, top, 80., 0.962), (0.943, 0.085, -72., 0.83)],
    )?;
    Prop(CHAIN, 12, 1330, 1492, V(-3., -1., -460.)).append(
        folder,
        &mut faces,
        1,
        aspect,
        &[
            (hook, chain, 24., 1.25),
            (0.943, 0.102, 12., 1.04),
            (0.973, 0.82, 34., 2.05),
            (0.441, 0.825, 43., 2.01),
        ],
    )?;
    Prop(LOOP, 12, 1330, 1492, V(0., 0., 0.)).append(
        folder,
        &mut faces,
        1,
        aspect,
        &[(0.927, 0.312, 26., 2.08), (0.313, -0.106, -25., 2.24)],
    )?;
    let metal = IRON.load(folder)?;
    let smoke = ASH.load(folder)?;
    let wall = WALL.load(folder)?;
    let camera = Camera {
        eye: V(0., 0., 0.),
        view: V(1., 0., 0.),
        right: V(0., 1., 0.) * (W as f32 / (aspect * H as f32)),
        up: V(0., 0., 1.),
        x: 0.5 * W as f32,
        y: 0.5 * H as f32,
        scale: H as f32,
    };
    let frame = Frame::new(&camera, &faces, None, W, H);
    let mut pixels = vec![0; 4 * W * H];
    let lamp = V(0.07, -0.64, 0.93).normalized();
    for (i, p) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let x = i % W;
        let y = i / W;
        let fx = x as f32 / W as f32;
        let fy = y as f32 / H as f32;
        let hit = frame.at(&faces, x, y);
        let color = if let Some(ref h) = hit
            && h.material != Material::Skin
        {
            let view = (-h.point).normalized();
            let n = if h.normal.dot(view) < 0. {
                -h.normal
            } else {
                h.normal
            };
            let shine = unit(n.dot((lamp + view).normalized())).powi(16);
            let d = unit(n.dot(lamp));
            let rim = (1. - unit(n.dot(view))).powi(3);
            let base = metal.sample(h.uv.0, h.uv.1);
            let light = V(0.225, 0.24, 0.26) + V(0.52, 0.68, 0.77) * d;
            let glint = V(160., 192., 204.) * (shine * 0.9 + rim * (0.08 + 0.54 * d));
            let silver = unit(n.dot(V(0.31, 0.77, 0.56))).powi(5);
            base * light
                + glint
                + V(119., 55., 27.) * (unit(n.1) * fx.powi(4))
                + V(70., 89., 96.) * silver
        } else {
            crypt(&wall, &smoke, fx, fy, aspect, hit.is_some(), goro)
        };
        p[..3].copy_from_slice(&color.rgb());
    }
    // A small, separable optical blur before enlarging the far field.
    let mut scratch = pixels.clone();
    for step in [4, 4 * W] {
        for (i, p) in scratch
            .iter_mut()
            .enumerate()
            .skip(step * 2)
            .take(pixels.len() - 4 * step)
        {
            *p = ((pixels[i - step * 2] as usize
                + 4 * pixels[i - step] as usize
                + 6 * pixels[i] as usize
                + 4 * pixels[i + step] as usize
                + pixels[i + 2 * step] as usize
                + 8)
                / 16) as u8;
        }
        std::mem::swap(&mut pixels, &mut scratch);
    }
    Some(Texture {
        width: W,
        height: H,
        pixels,
    })
}

pub(super) struct Arena {
    back: Texture,
    stone: Texture,
    relief: Texture,
    rock: Texture,
    shadow: Light,
    normal: V,
    eye_height: f32,
}

impl Arena {
    pub(super) fn load(
        folder: &Path,
        camera: &Camera,
        aspect: f32,
        faces: &[Triangle],
        model: &mesh::Data,
        goro: bool,
    ) -> Option<Self> {
        let normal = camera.up - camera.view * 0.055;
        Some(Self {
            back: backdrop(folder, aspect, model, goro)?,
            stone: TILES.load(folder)?,
            relief: SEAMS.load(folder)?,
            rock: GRAIN.load(folder)?,
            shadow: Light::shadow(
                faces,
                CENTER,
                55.,
                camera.up - camera.right * 0.57 + camera.view * 0.24,
            ),
            normal,
            eye_height: normal.dot(camera.eye - CENTER) + 12.13,
        })
    }

    pub(super) fn depth(&self, ray: V) -> f32 {
        self.eye_height / (-self.normal.dot(ray)).max(0.0001)
    }

    pub(super) fn shade(&self, camera: &Camera, ray: V, fx: f32, fy: f32, depth: f32) -> V {
        let back = self
            .back
            .sample(fx.clamp(0.005, 0.995), fy.clamp(0.009, 0.989));
        if depth >= 176. {
            return back;
        }
        // The grazing angle gives the distant floor a long texel footprint.
        // Integrate along its major axis while keeping the contact edge sharp.
        if depth <= 83. {
            return self.ground(camera, camera.eye + ray * depth);
        }
        let blur = unit((depth - 83.) / 48.) * 0.00138;
        let mut ground = V::default();
        for (i, w) in [0.145, 0.225, 0.26, 0.225, 0.145].into_iter().enumerate() {
            let ray = ray + camera.up * ((i as f32 - 2.) * blur);
            let p = camera.eye + ray * self.depth(ray);
            ground = ground + self.ground(camera, p) * w;
        }
        let opacity = unit((176. - depth) / 42.);
        back * (1. - opacity) + ground * opacity
    }

    fn ground(&self, camera: &Camera, p: V) -> V {
        let x = (p - CENTER).dot(camera.right);
        let z = (p - CENTER).dot(camera.view);

        let u = (x + z * 0.14) / 93. + 0.164;
        let v = (z - x * 0.14) / 93. + 0.499;
        let stone = self.stone.sample(u, v);
        let cracks = self.relief.sample(u, v);
        let grit = self.rock.sample(u * 2.15, v * 2.15).filter() / 127.;
        let cold = glow((x + 12. - z * 0.18) * 0.109, z * 0.02);
        let warm = glow((x - 18. + z * 0.21) * 0.14, z * 0.015);
        let shine = unit((cracks.1 - 128.) * 0.041 + 0.42);
        let ground = stone * V(0.44, 0.47, 0.52) * (0.35 + 0.85 * grit);
        let wet = (shine + 0.18) * (0.6 + 0.4 * grit);
        let floor = ground + V(90., 148., 163.) * (cold * wet) + V(149., 60., 20.) * (warm * wet);
        let contact = unit(1. - ((x - 0.83) * 0.073).powi(2) - (z * 0.103).powi(2));
        let shadow = self.shadow.visibility(p + self.normal * 0.15);
        floor * (1. - 0.75 * contact) * (0.65 + 0.35 * shadow)
    }
}
