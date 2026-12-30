//! The distant altar is drawn once into the temple view. Its lights
//! therefore appear in the wet stone and the lacquered panels as well.
use super::*;

struct Wick {
    point: V,
    height: f32,
}

fn wicks(data: &Data) -> Option<Vec<Wick>> {
    let count = data.long(8)?;
    if !matches!(count, 20 | 24) || data.long(0)? != 12 {
        return None;
    }
    let mut lights = Vec::with_capacity(count / 4);
    for i in (0..count).step_by(4) {
        let at = |j| data.vec(12 + 12 * (i + j));
        let base = (at(0)? + at(2)?) * 0.5;
        let h = at(1)?.2.max(at(3)?.2) - base.2;
        lights.push(Wick {
            point: base,
            height: h.max(17.),
        });
    }
    Some(lights)
}

fn add(
    faces: &mut Vec<Triangle>,
    data: Data,
    n: usize,
    count: usize,
    wax: bool,
    lights: &mut [Wick],
) -> Option<()> {
    let normal = 12 + 12 * n + 24;
    let uv = normal + 8 * n + 16;
    let indices = uv + 8 * n + 16;
    if data.long(8)? != n || data.long(uv - 12)? != 8 || data.long(indices - 4)? != count * 3 {
        return None;
    }
    let mut vertices = Vec::with_capacity(n);
    for i in 0..n {
        let [x, y, z] = data
            .bytes::<3>(normal + 8 * i + 4)?
            .map(|x| f32::from(x) / 127.5 - 1.);
        let at = uv + 8 * i;
        let mut v = Vertex {
            point: data.vec(12 + 12 * i)?,
            normal: V(x, y, z),
            uv: V(data.uv(at)?, data.uv(at + 2)?, 0.),
        };
        if wax {
            // Flames start inside the hollow wax. Raise the glow to each
            // candle's rim so a low camera can still pick out every wick.
            for l in &mut *lights {
                let d = v.point - l.point;
                if d.0 * d.0 + d.1 * d.1 < 144. && d.2 < 16. {
                    l.point.2 = l.point.2.max(v.point.2);
                }
            }
        } else {
            v.point = v.point.rz(-30.) * 1.9;
            v.normal = v.normal.rz(-30.);
        }
        vertices.push(v);
    }
    for i in (indices..indices + count * 6).step_by(6) {
        let corner = |j: usize| vertices.get(data.short(i + 2 * j)?).copied();
        faces.push(Triangle {
            vertices: [corner(0)?, corner(1)?, corner(2)?],
            material: if wax {
                Material::Part(2)
            } else {
                Material::Floor
            },
        });
    }
    Some(())
}

fn burn(light: &Wick, cam: &Camera, flame: &Texture, image: &mut [V]) {
    let delta = light.point - cam.eye;
    let scale = cam.scale / (-cam.view.dot(delta));
    let x = cam.x + scale * cam.right.dot(delta);
    let y = cam.y - scale * cam.up.dot(delta);
    let h = light.height * scale * 1.72;
    for j in (y - 2. * h) as usize..((y + 1.6 * h) as usize).min(512) {
        for i in (x - 1.6 * h) as usize..((x + 1.6 * h) as usize).min(512) {
            let px = (i as f32 + 0.5 - x) / h;
            let py = (j as f32 + 0.5 - y) / h;
            let dst = &mut image[j * 512 + i];
            let u = 0.5 + 2.35 * px - 0.09 * py * py;
            let v = 1. + py;
            if (0.0..1.).contains(&u) && (0.0..1.).contains(&v) {
                *dst = *dst + flame.sample(u, v) * 1.48;
            }
            let r = px * px + (py + 0.21).powi(2);
            *dst = *dst + V(255., 116., 34.) * (0.33 * (-22. * r).exp() + 0.14 * (-2. * r).exp());
        }
    }
}

pub(super) fn draw(dir: &Path, scene: &mut [u8]) -> Option<()> {
    let mut lights = vec![];
    let mut faces = Vec::with_capacity(13000);
    add(
        &mut faces,
        Data(STEPS.load(dir)?),
        1285,
        1629,
        false,
        &mut lights,
    )?;
    for (candles, wicks_mesh, n, tri, base, rotation, scale) in [
        (
            LEFT_WAX,
            LEFT_FLAMES,
            3474,
            5876,
            V(-101., -24.407, 60.),
            152.8,
            0.738,
        ),
        (
            RIGHT_WAX,
            RIGHT_FLAMES,
            2911,
            4934,
            V(-72., 79., 61.),
            -127.1,
            0.623,
        ),
    ] {
        let start = faces.len();
        let mut sources = wicks(&Data(wicks_mesh.load(dir)?))?;
        add(
            &mut faces,
            Data(candles.load(dir)?),
            n,
            tri,
            true,
            &mut sources,
        )?;
        for v in faces[start..]
            .iter_mut()
            .flat_map(|f| f.vertices.iter_mut())
        {
            v.point = v.point.rz(rotation) * scale + base;
            v.normal = v.normal.rz(rotation);
        }
        for l in &mut sources {
            l.point = l.point.rz(rotation) * scale + base;
            l.height *= scale;
        }
        lights.extend(sources)
    }
    let wax = WAX.load(dir)?;
    let pedestal = PEDESTAL.load(dir)?;
    let statue = GUARDIAN.load(dir)?;
    let mut flame = FLAME.load(dir)?;
    for pixel in flame.pixels.as_chunks_mut::<4>().0 {
        let opacity = u16::from(pixel[3]);
        for c in &mut pixel[..3] {
            *c = (u16::from(*c) * opacity / 255) as u8;
        }
    }

    let right = V(1., 0., 0.).rz(-116.);
    let view = V(0., -1., 0.).rx(-10.).rz(-116.);
    let camera = Camera {
        eye: view * 1000.,
        view,
        right: right * 0.77,
        up: view.cross(right),
        scale: 607.,
        x: 374.,
        y: 298.,
    };
    let frame = Frame::new(&camera, &faces, None, 512, 512);
    let mut image = scene
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| V(p[0] as f32, p[1] as f32, p[2] as f32))
        .collect::<Vec<_>>();
    for j in 35..350 {
        for i in 245..512 {
            let at = j * 512 + i;
            // Keep the bright opening behind the left candles in deep shade.
            let shade = glow((i as f32 - 337.) / 27., (j as f32 - 240.) / 43.);
            image[at] = image[at] * (1. - 0.87 * shade);
            let s = (i as f32 - 376.) / 92. + 0.5;
            let t = (j as f32 - 154.) / 149.;
            if (0.0..1.).contains(&s) && (0.0..1.).contains(&t) {
                let figure = statue.sample(s, t);
                let halo = glow((s - 0.49) * 5.5, (t - 0.22) * 4.2);
                image[at] = image[at] + V(22., 31., 35.) * (halo * ease(t * 10.));
                let alpha = ease(figure.filter() / 11.) * ease((1. - t) * 7.);
                let tint = V(0.255, 0.3, 0.34)
                    + V(0.5, 0.22, 0.1) * glow((t - 0.57) * 4., (s - 0.61) * 3.);
                image[at] = image[at] * (1. - alpha) + figure * tint * alpha;
            }
            let Some(hit) = frame.at(&faces, i, j) else {
                continue;
            };
            let candle = hit.material == Material::Part(2);
            let surface = if candle {
                let mask = wax.sample(hit.uv.0, hit.uv.1);
                V(161., 127., 85.) * ((0.6 * mask.0 + 0.4 * mask.1) / 255.)
            } else {
                pedestal.sample(hit.uv.0, hit.uv.1)
            };
            let mut illumination = V(0.35, 0.45, 0.53) * (0.35 + 0.42 * unit(hit.normal.2));
            if candle {
                illumination = illumination * 0.6;
            }
            for light in &lights {
                let to = light.point + V(0., 0., 3.) - hit.point;
                let d = to.dot(to);
                let intensity = (1.12 + unit(hit.normal.dot(to.normalized()))) / (1. + d / 81.);
                illumination =
                    illumination + V(1., 0.54, 0.27) * (intensity * unit(1. - d / 4200.));
            }
            image[at] = surface * illumination;
        }
    }
    for light in &lights {
        burn(light, &camera, &flame, &mut image);
    }
    for j in 36..349 {
        for i in 246..511 {
            let k = j * 512 + i;
            let col = image[k] * 0.36
                + (image[k - 1] + image[k + 1] + image[k - 512] + image[k + 512]) * 0.16;
            scene[k * 4..k * 4 + 3].copy_from_slice(&col.rgb());
        }
    }
    Some(())
}
