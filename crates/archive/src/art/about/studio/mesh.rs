//! Read fixed ranges from previously verified packages. The two Crossroads
//! poses use the same local skeleton and the game's four weights per vertex.
use super::{Asset, BODY, GEAR, HOOKS, IDLE, Material, POST, RIG, ROCK, ROPE, V, WIG, math::Quat};
use std::path::Path;

#[derive(Clone, Copy, Default)]
pub(super) struct Vertex {
    pub point: V,
    pub normal: V,
    pub uv: V,
}
pub(super) struct Triangle {
    pub vertices: [Vertex; 3],
    pub material: Material,
}

pub(super) struct Data(pub(super) Vec<u8>);
impl Data {
    pub(super) fn bytes<const N: usize>(&self, i: usize) -> Option<[u8; N]> {
        self.0.get(i..i + N)?.try_into().ok()
    }
    pub(super) fn short(&self, i: usize) -> Option<usize> {
        Some(usize::from(u16::from_le_bytes(self.bytes(i)?)))
    }
    pub(super) fn long(&self, i: usize) -> Option<usize> {
        Some(u32::from_le_bytes(self.bytes(i)?) as usize)
    }
    pub(super) fn float(&self, i: usize) -> Option<f32> {
        let v = f32::from_le_bytes(self.bytes(i)?);
        v.is_finite().then_some(v)
    }
    pub(super) fn vec(&self, i: usize) -> Option<V> {
        Some(V(self.float(i)?, self.float(i + 4)?, self.float(i + 8)?))
    }
    pub(super) fn quat(&self, i: usize) -> Option<Quat> {
        Some(Quat(self.vec(i)?, self.float(i + 12)?))
    }
    pub(super) fn uv(&self, i: usize) -> Option<f32> {
        let bits = self.short(i)?;
        let exp = (bits >> 10) & 31;
        if exp == 31 {
            return None;
        }
        let frac = (bits & 1023) as f32 / 1024.;
        let n = if exp == 0 {
            frac / 16384.
        } else {
            (1. + frac) * f32::from_bits(((exp + 112) as u32) << 23)
        };
        Some(if bits & 32768 == 0 { n } else { -n })
    }
}

#[derive(Default, Clone, Copy)]
struct Bone {
    rot: Quat,
    pos: V,
}
const JOINTS: usize = 26;
type Skeleton = [Bone; JOINTS];

fn animate(bones: &mut Skeleton, clip: &Data, frame: usize) -> Option<()> {
    let count = clip.long(693)?;
    if !matches!(count, 49 | 193) || frame >= count {
        return None;
    }
    let mut at = 1077;
    for (i, bone) in bones.iter_mut().enumerate().take(25).skip(2) {
        let header = 709 + 16 * (i - 2);
        if usize::from(*clip.0.get(header)?) != i {
            return None;
        }
        let n = clip.short(header + 2)? & 0x7fff;
        let mut keys = (0..n.saturating_sub(1)).map(|k| at + k * 20);
        let start=keys.find(|k|matches!((clip.long(*k+16),clip.long(*k+36)),(Some(a),Some(b)) if a<=frame && frame<=b && a<b))?;
        let a = clip.long(start + 16)?;
        let b = clip.long(start + 36)?;
        bone.rot = clip
            .quat(start)?
            .blend(clip.quat(start + 20)?, (frame - a) as f32 / (b - a) as f32);
        at += n * 20;
        let slot = at + frame * 16;
        if clip.long(slot + 12)? != frame {
            return None;
        }
        bone.pos = clip.vec(slot)?;
        at += count * 16;
    }
    (at + 4 == clip.0.len()).then_some(())
}

struct Pose {
    bind: Skeleton,
    world: Skeleton,
}
impl Pose {
    fn new(rig: Data, clip: Data, frame: usize) -> Option<Self> {
        let mut bind = [Bone::default(); JOINTS];
        for (i, bone) in bind.iter_mut().enumerate() {
            let start = 1228 + 28 * i;
            bone.rot = rig.quat(start)?.normalized();
            bone.pos = rig.vec(start + 16)?;
        }
        let mut world = bind;
        animate(&mut world, &clip, frame)?;
        for i in 1..JOINTS {
            let parent = rig.short(1960 + 2 * i)?;
            if parent >= i {
                return None;
            }
            for bones in [&mut bind, &mut world] {
                let p = bones[parent];
                bones[i].pos = p.pos + p.rot.rotate(bones[i].pos);
                bones[i].rot = p.rot * bones[i].rot;
            }
        }
        for i in 0..JOINTS {
            world[i].rot = world[i].rot * bind[i].rot.inverse()
        }
        Some(Self { bind, world })
    }
    fn skin(&self, data: &Data, index: usize, v: &mut Vertex) -> Option<()> {
        let start = 177708 + index * 8;
        let bits = u64::from_le_bytes(data.bytes(start)?);
        let [a, b, c] = data.bytes::<3>(start + 5)?.map(u16::from);
        let mut pos = V::default();
        let mut normal = V::default();
        for (j, w) in [a, b, c, 255u16.checked_sub(a + b + c)?]
            .into_iter()
            .enumerate()
        {
            if w == 0 {
                continue;
            }
            let local = ((bits >> (10 * j)) & 1023) as usize;
            if local >= JOINTS {
                return None;
            }
            let id = data.short(58744 + 2 * local)?;
            let joint = self.world.get(id)?;
            let factor = f32::from(w) / 255.;
            pos = pos + (joint.rot.rotate(v.point - self.bind[id].pos) + joint.pos) * factor;
            normal = normal + joint.rot.rotate(v.normal) * factor;
        }
        v.point = pos;
        v.normal = normal;
        Some(())
    }
}

struct Mesh {
    asset: Asset,
    // Vertex count and offsets for positions, normals, UVs and index buffer.
    layout: [usize; 5],
    origin: V,
    angles: V,
    scale: V,
    material: Material,
}
impl Mesh {
    fn append(self, dir: &Path, pose: Option<&Pose>, out: &mut Vec<Triangle>) -> Option<()> {
        let data = Data(self.asset.load(dir)?);
        let [n, positions, normals, uv, indices] = self.layout;
        let rotate = |v: V| v.rx(self.angles.2).ry(self.angles.1).rz(self.angles.0);
        let mut vertices = Vec::with_capacity(n);
        for i in 0..n {
            let [x, y, z] = data
                .bytes::<3>(normals + 8 * i + 4)?
                .map(|x| f32::from(x) / 127.5 - 1.);
            let mut v = Vertex {
                point: data.vec(positions + 12 * i)?,
                normal: V(x, y, z),
                uv: V(data.uv(uv + 8 * i)?, data.uv(uv + 8 * i + 2)?, 0.),
            };
            if let Some(pose) = pose {
                pose.skin(&data, i, &mut v)?;
            }
            v.point = rotate(v.point * self.scale) + self.origin;
            v.normal = rotate(v.normal);
            vertices.push(v);
        }
        let count = data.long(indices - 4)?;
        if count > n * 9 || !count.is_multiple_of(3) {
            return None;
        }
        let mut add = |start: usize, len: usize, material| -> Option<()> {
            if start + len > count {
                return None;
            }
            for i in (start..start + len).step_by(3) {
                let get = |j| vertices.get(data.short(indices + (i + j) * 2)?).copied();
                let mut corners = [get(0)?, get(1)?, get(2)?];
                if material == Material::Strap {
                    for v in &mut corners {
                        if v.point.0 < 4.13 {
                            v.point.2 -= (4.13 - v.point.0) * 0.68;
                            v.point.0 = 4.13;
                        }
                    }
                }
                out.push(Triangle {
                    vertices: corners,
                    material,
                });
            }
            Some(())
        };
        if self.material == Material::Mask {
            for (i, material) in [(2, Material::Strap), (3, Material::Mask)] {
                let section = 11310 - 13 * (12 - i);
                add(
                    data.long(section + 4)?,
                    3 * data.long(section + 8)?,
                    material,
                )?;
            }
            Some(())
        } else {
            add(0, count, self.material)
        }
    }
}

pub(super) fn load(dir: &Path, mask: bool, close: bool, rock: bool) -> Option<Vec<Triangle>> {
    let mut out = Vec::new();
    let one = V(1., 1., 1.);
    if mask {
        Mesh {
            asset: GEAR,
            layout: [20274, 246609, 489909, 814321, 11314],
            material: Material::Mask,
            origin: V::default(),
            angles: V::default(),
            scale: one,
        }
        .append(dir, None, &mut out)?;
    } else {
        let pose =
            |clip: Asset, frame| Pose::new(Data(RIG.load(dir)?), Data(clip.load(dir)?), frame);
        let pose = if rock {
            pose(ROCK, if close { 19 } else { 0 }).or_else(|| pose(IDLE, 0))?
        } else {
            pose(IDLE, 0)?
        };
        let post = V(200., 1500., -50.);
        let tilt = V(94.5, -6.2, -5.);
        let body = V(68.7, 1434.3, 35.);
        let scale = V(1.273, 1.273, 1.273);
        for m in [
            Mesh {
                asset: POST,
                layout: [4123, 278788, 328288, 361288, 394288],
                material: Material::Wood,
                origin: post,
                angles: tilt,
                scale: V(1., 1., 1.5),
            },
            Mesh {
                asset: HOOKS,
                layout: [1457, 64380, 81888, 93560, 105232],
                material: Material::Iron,
                origin: post,
                angles: tilt,
                scale: one,
            },
            Mesh {
                asset: ROPE,
                layout: [990, 49652, 61556, 69492, 77428],
                material: Material::Wood,
                origin: V(200.4, 1500.4, -52.),
                angles: V(5.5, -5.8, 5.4),
                scale: one,
            },
            Mesh {
                asset: WIG,
                layout: [693, 38004, 46344, 51904, 60240],
                material: Material::Hair,
                origin: body,
                angles: V(14.8, 0., 0.),
                scale,
            },
        ] {
            m.append(dir, None, &mut out)?;
        }
        Mesh {
            asset: BODY,
            layout: [5395, 69784, 134536, 220884, 7324],
            material: Material::Skin,
            origin: body,
            angles: V(-165.7, 0., 0.),
            scale,
        }
        .append(dir, Some(&pose), &mut out)?;
    }
    Some(out)
}
