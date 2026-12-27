//! Static poses for the two About layouts. Only layout metadata and selected
//! frame numbers are built in. Positions and animation keys are read on demand.
use super::{
    Material, Path, V,
    math::Quat,
    mesh::{Data, Triangle, Vertex},
    resources,
};
mod clip;
use clip::{Channel, sample};

fn read(dir: &Path, name: &str) -> Option<Data> {
    resources::read(dir, name).map(Data)
}

#[derive(Clone, Copy)]
struct Bone {
    rot: Quat,
    pos: V,
}

impl Bone {
    fn child(self, local: Self) -> Self {
        Self {
            rot: self.rot * local.rot,
            pos: self.pos + self.rot.rotate(local.pos),
        }
    }
}

struct Joint {
    bind: Bone,
    pose: Bone,
}

fn angle(axis: V, degrees: f32) -> Quat {
    let (s, c) = (degrees.to_radians() * 0.5).sin_cos();
    Quat(axis * s, c)
}

// Channel numbers come from SharedAnimData. The corresponding runs in
// each local rig skip joints specific to the actor, face and accessories.
type Mapping<'a> = (&'a [Channel], &'a [(usize, usize)]);

fn pose(rig: &Data, start: usize, clips: &[Mapping<'_>], turn: bool) -> Option<Vec<Joint>> {
    let n = rig.long(start - 4)?;
    if !(8..=256).contains(&n) || rig.long(start + 28 * n)? != n {
        return None;
    }
    let parents = start + 28 * n + 4;
    let mut joints = Vec::with_capacity(n);
    for i in 0..n {
        let j = start + 28 * i;
        let bind = Bone {
            rot: rig.quat(j)?.normalized(),
            pos: rig.vec(j + 16)?,
        };
        joints.push(Joint { bind, pose: bind });
    }
    for &(channels, runs) in clips {
        let mut target = 0;
        let mut next = runs.iter().copied().peekable();
        for (i, key) in channels.iter().enumerate() {
            if let Some((_, start)) = next.next_if(|&(at, _)| at == i) {
                target = start;
            }
            let b = &mut joints.get_mut(target)?.pose;
            target += 1;
            if let Some(r) = key.rot {
                b.rot = r.normalized();
            }
            if let Some(p) = key.pos {
                b.pos = p;
            }
        }
        if next.next().is_some() {
            return None;
        }
    }
    for i in 1..n {
        let (previous, rest) = joints.split_at_mut(i);
        let parent = previous.get(rig.short(parents + 2 * i)?)?;
        let joint = &mut rest[0];
        joint.bind = parent.bind.child(joint.bind);
        joint.pose = parent.pose.child(joint.pose);
        // Turn Smoke's neck and head toward the camera. Descendants
        // inherit both adjustments through the world transform above.
        if turn && matches!(i, 6 | 7) {
            let (share, lift) = if i == 6 { (0.42, 0.026) } else { (0.58, 0.012) };
            joint.pose.rot = angle(V(1., 0., 0.), 45. * share) * joint.pose.rot;
            joint.pose.pos.1 -= 45. * lift;
        }
    }
    for j in &mut joints {
        j.pose.rot = j.pose.rot * j.bind.rot.inverse();
    }
    Some(joints)
}

fn head_view(joints: &[Joint], pos: V, degrees: V) -> Option<Bone> {
    let head = joints.get(7)?.pose;
    let rot = angle(V(0., 0., 1.), degrees.0)
        * angle(V(0., 1., 0.), degrees.1)
        * angle(V(1., 0., 0.), degrees.2)
        * head.rot.inverse();
    Some(Bone {
        rot,
        pos: pos - rot.rotate(head.pos),
    })
}

// Offset of the index count, first position, materials in section order.
// Zero skips a section, e.g. an unselected costume variant.
struct Layout(usize, usize, &'static [u8]);

#[derive(Clone, Copy)]
enum Cut {
    All,
    NoBlades,
    Top,
    Bottom,
}

// Four ten-bit palette references followed by three explicit weights.
fn skin(
    point: V,
    normal: V,
    packed: [u8; 8],
    palette: &[[u8; 2]],
    joints: &[Joint],
) -> Option<(V, V, bool)> {
    let bits = u64::from_le_bytes(packed);
    let [a, b, c] = [packed[5], packed[6], packed[7]].map(u16::from);
    let (mut pos, mut norm, mut blade) = (V::default(), V::default(), false);
    for (i, w) in [a, b, c, 255u16.checked_sub(a + b + c)?]
        .into_iter()
        .enumerate()
    {
        if w == 0 {
            continue;
        }
        let local = ((bits >> (10 * i)) & 1023) as usize;
        let id = usize::from(u16::from_le_bytes(*palette.get(local)?));
        let bone = joints.get(id)?;
        let t = f32::from(w) / 255.;
        pos = pos + (bone.pose.rot.rotate(point - bone.bind.pos) + bone.pose.pos) * t;
        norm = norm + bone.pose.rot.rotate(normal) * t;
        blade |= matches!(id, 120 | 121 | 153 | 154);
    }
    Some((pos, norm, blade))
}

impl Layout {
    fn append(
        &self,
        out: &mut Vec<Triangle>,
        mesh: &Data,
        joints: &[Joint],
        place: Bone,
        cut: Cut,
    ) -> Option<()> {
        let Self(index_count, p, parts) = *self;
        let n = mesh.long(p - 8)?;
        let count = mesh.long(index_count)?;
        if !(1..=45000).contains(&n) || count > n * 9 || !count.is_multiple_of(3) {
            return None;
        }
        let normals = p + 12 * n + 12;
        let weights = normals + 8 * n + 12;
        let tex = weights + 8 * n + 16;
        for (start, stride, len) in [
            (p, 12, n),
            (normals, 8, n),
            (weights, 8, n),
            (tex, 8, 2 * n),
        ] {
            if mesh.long(start - 12)? != stride
                || mesh.long(start - 8)? != len
                || mesh.long(start - 4)? != len
            {
                return None;
            }
        }
        let indices = index_count + 4;
        let tables = indices + 2 * count;
        let mut chunk = tables + 20 + 2 * mesh.long(tables + 8)?;
        let mut vertices = Vec::new();
        let mut next = 0;
        for (section, &part) in parts.iter().enumerate() {
            let header = index_count - 13 * (parts.len() - section);
            let start = mesh.long(header + 4)?;
            let len = 3 * mesh.long(header + 8)?;
            let first = mesh.long(chunk)?;
            let size = mesh.long(chunk + 20)?;
            let bones = chunk + 24;
            if size > joints.len() || mesh.short(header + 2)? != section {
                return None;
            }
            let info = bones + 2 * size;
            let limit = first + mesh.long(info)? + mesh.long(info + 4)?;
            chunk = info + 12;
            if start != next || start + len > count || limit > n || first > limit {
                return None;
            }
            next = start + len;
            if part == 0 {
                continue;
            }
            // One bone palette per section, followed by a rigid and soft count.
            let palette = mesh.0.get(bones..info)?.as_chunks::<2>().0;
            vertices.clear();
            vertices.reserve(limit - first);
            for i in first..limit {
                let point = mesh.vec(p + 12 * i)?;
                let [x, y, z] = mesh
                    .bytes::<3>(normals + 8 * i + 4)?
                    .map(|v| f32::from(v) / 127.5 - 1.);
                let normal = V(x, y, z);
                let (pos, norm, blade) =
                    skin(point, normal, mesh.bytes(weights + i * 8)?, palette, joints)?;
                let v = Vertex {
                    point: place.rot.rotate(pos) + place.pos,
                    normal: place.rot.rotate(norm),
                    uv: V(mesh.uv(tex + 8 * i)?, mesh.uv(tex + 8 * i + 2)?, 0.),
                };
                let distance = match cut {
                    Cut::NoBlades if section == 0 && blade => -1.,
                    Cut::Top | Cut::Bottom => {
                        let V(x, y, z) = point;
                        z - (119.6 + 1.6 * (y * 1.1).sin() + (x * 1.9).cos() + 2. * (x * 0.5).sin())
                    }
                    _ => 0.,
                };
                vertices.push((v, distance));
            }
            for i in (start..next).step_by(3) {
                let get = |j| {
                    vertices
                        .get(mesh.short(indices + 2 * (i + j))?.checked_sub(first)?)
                        .copied()
                };
                let [(a, x), (b, y), (c, z)] = [get(0)?, get(1)?, get(2)?];
                let sum = x + y + z;
                let keep = match cut {
                    Cut::All => true,
                    Cut::NoBlades => sum == 0.,
                    Cut::Top => sum > 0.,
                    Cut::Bottom => sum <= 0.,
                };
                if keep {
                    out.push(Triangle {
                        vertices: [a, b, c],
                        material: Material::Part(part),
                    });
                }
            }
        }
        (next == count).then_some(())
    }
}

fn duel(dir: &Path, out: &mut Vec<Triangle>) -> Option<()> {
    let strike = sample(dir, "pa12", &read(dir, "pa409")?, 1490, 94)?;
    let face = sample(dir, "pr238", &read(dir, "pr2312")?, 2089, 107)?;
    let limbs = &[
        (8, 132),
        (32, 163),
        (56, 214),
        (62, 221),
        (68, 228),
        (69, 242),
    ];
    let body = pose(
        &read(dir, "pr3088")?,
        3932,
        &[(&strike, limbs), (&face, &[(108, 243)])],
        false,
    )?;
    let view = head_view(&body, V(4., -61., -20.), V(81., 5., -12.))?;
    Layout(11393, 284606, &[0, 5, 6, 3, 0, 14, 15, 6, 8, 8, 5]).append(
        out,
        &read(dir, "pr2195")?,
        &body,
        view,
        Cut::All,
    )?;
    // The wrist accessory uses its own rig but the same frame and head space.
    let blade = pose(
        &read(dir, "ps3685")?,
        3184,
        &[(
            &strike,
            &[(8, 91), (32, 129), (56, 167), (62, 174), (68, 181)],
        )],
        false,
    )?;
    Layout(8206, 48933, &[12, 13]).append(out, &read(dir, "ps1755")?, &blade, view, Cut::All)?;
    let bend = sample(dir, "ab12", &read(dir, "ab807")?, 1940, 67)?;
    let face = sample(dir, "al189", &read(dir, "al1249")?, 1814, 39)?;
    let limbs = &[
        (8, 16),
        (9, 91),
        (33, 117),
        (34, 120),
        (36, 124),
        (60, 150),
        (61, 153),
        (63, 157),
        (64, 161),
        (71, 169),
        (77, 176),
    ];
    let alien = pose(
        &read(dir, "al1834")?,
        3392,
        &[(&bend, limbs), (&face, &[(91, 198)])],
        false,
    )?;
    let view = head_view(&alien, V(-10., 58., 6.), V(-72., 22., 0.))?;
    Layout(10468, 345652, &[1, 2, 0, 0, 0]).append(
        out,
        &read(dir, "al1159")?,
        &alien,
        view,
        Cut::NoBlades,
    )
}

fn smoke(dir: &Path, out: &mut Vec<Triangle>) -> Option<()> {
    let links = read(dir, "q21565")?;
    let top = sample(dir, "q224", &links, 1477, 770)?;
    let bottom = sample(dir, "q222", &links, 1477, 770)?;
    let model = read(dir, "tr771")?;
    let rig = read(dir, "tr937")?;
    let upper = Bone {
        rot: Quat(V::default(), 1.),
        pos: V::default(),
    };
    let lower = Bone {
        rot: angle(V(0., 0., 1.), 50.),
        pos: V(-234.03067, -270.39667, 1.),
    };
    for (keys, place, cut, parts) in [
        (&top, upper, Cut::Top, &[0, 10, 0, 9, 11]),
        (&bottom, lower, Cut::Bottom, &[0, 0, 0, 9, 11]),
    ] {
        let body = pose(
            &rig,
            4016,
            &[(
                keys,
                &[(8, 145), (32, 179), (56, 230), (62, 238), (68, 248)],
            )],
            matches!(cut, Cut::Top),
        )?;
        Layout(10838, 448966, parts).append(out, &model, &body, place, cut)?;
    }
    for (keys, place, mesh, skeleton, positions) in [
        (&top, upper, "dm270", "dm3514", 22931),
        (&bottom, lower, "dm268", "dm3513", 25505),
    ] {
        let waist = pose(
            &read(dir, skeleton)?,
            3016,
            &[(keys, &[(8, 91), (32, 122), (56, 153), (62, 160), (68, 167)])],
            false,
        )?;
        Layout(7920, positions, &[13]).append(out, &read(dir, mesh)?, &waist, place, Cut::All)?;
    }
    Some(())
}

pub(super) fn load(dir: &Path, smoke_scene: bool) -> Option<Vec<Triangle>> {
    let mut out = Vec::with_capacity(if smoke_scene { 84_100 } else { 81_000 });
    if smoke_scene {
        smoke(dir, &mut out)?;
    } else {
        duel(dir, &mut out)?;
    }
    Some(out)
}
