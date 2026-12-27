//! Static props from the local Crossroads package. Reuse each mesh for
//! all its placements and only keep the triangles needed for the still.
use super::super::{
    Material, Triangle, V,
    mesh::{Data, Vertex},
    resources,
};
use std::path::Path;

// Translation, yaw, roll, uniform scale.
struct Place(V, f32, f32, f32);

// Resource, material, start of the position buffer, vertices, triangles.
struct Prop(&'static str, u8, usize, usize, usize);

#[rustfmt::skip]
const PROPS: &[(Prop, &[Place])] = &[
    (Prop("cr1516", 16, 63756, 5257, 1795), &[
        Place(V(-6.11584, -179.15015, -11.), 110., 0., 1.12),
    ]),
    (Prop("cr1517", 16, 28324, 2391, 809), &[
        Place(V(-74.90344, -219.68683, -7.), 44., 0., 0.68),
        Place(V(-267.43732, -73.7094, -10.), 216., 0., 1.03),
    ]),
    (Prop("cr1514", 15, 35068, 2909, 983), &[
        Place(V(-72.46862, -244.00455, -12.), 65., 0., 0.66),
        Place(V(-124.68853, 24.54439, -3.), 120., 0., 0.27),
        Place(V(-45.35096, -12.29387, -6.), 122., 0., 0.24),
        Place(V(-168.68126, -13.73699, -9.), 201., 0., 0.33),
        Place(V(-159.33786, 6.39143, -6.), 89., 0., 0.205),
    ]),
    (Prop("cr1472", 20, 59740, 1218, 1670), &[
        Place(V(-41.92625, -91.30464, -2.), 181., 0., 0.986),
    ]),
    (Prop("cr1473", 21, 69100, 1303, 1958), &[
        Place(V(-67.79458, -120.4574, -2.), 270., 0., 1.05),
    ]),
    (Prop("cr1475", 22, 168116, 3087, 4713), &[
        Place(V(-38.78802, -134.60393, -3.), 250., 0., 1.32),
    ]),
    (Prop("cr1515", 15, 60308, 4902, 1674), &[
        Place(V(-35.67402, 2.84578, -7.), 12., 0., 0.51),
    ]),
    (Prop("cr1521", 19, 278788, 4123, 7904), &[
        Place(V(-26.00007, -174.4668, -30.), 43., 0., 0.56),
    ]),
    (Prop("cr1519", 17, 82276, 1712, 2318), &[
        Place(V(-45.80913, -228.61115, -12.), 211., 0., 0.96),
    ]),
    (Prop("cr1524", 18, 114476, 2627, 3228), &[
        Place(V(-82.76095, -153.31499, 1.24), 91., 88., 0.31),
        Place(V(-83.7467, -116.31208, 1.43), 150., -88., 0.246),
    ]),
];

// A single loose hook in the combined rack. These are triangle ranges
// in the verified resource, relative to its index buffer.
fn hook(i: usize) -> bool {
    matches!(i, 2201..=2466 | 2479..=2529 | 2543..=2566 | 2594..=2621
        | 2901..=2912 | 3014..=3034 | 3185..=3188)
}

impl Prop {
    fn append(&self, data: &Data, places: &[Place], faces: &mut Vec<Triangle>) -> Option<()> {
        let Self(_, part, pos, n, count) = *self;
        let normals = pos + n * 12 + 24;
        let uv = normals + n * 8 + 16;
        let indices = uv + n * 8 + 16;
        for (start, stride) in [(pos, 12), (normals, 8), (uv, 8)] {
            if data.long(start - 12)? != stride || data.long(start - 4)? != n {
                return None;
            }
        }
        if data.long(indices - 4)? != 3 * count {
            return None;
        }
        let pivot = if part == 18 {
            V(1.52537, -180.75522, 325.0276)
        } else {
            V::default()
        };
        let mut vertices = Vec::with_capacity(n);
        for i in 0..n {
            let [x, y, z] = data
                .bytes::<3>(normals + i * 8 + 4)?
                .map(|c| f32::from(c) / 127.5 - 1.);
            vertices.push(Vertex {
                point: data.vec(pos + i * 12)? - pivot,
                normal: V(x, y, z),
                uv: V(data.uv(uv + i * 8)?, data.uv(uv + i * 8 + 2)?, 0.),
            });
        }
        for &Place(offset, yaw, roll, scale) in places {
            let rotate = |v: V| v.rx(roll).rz(yaw);
            for i in 0..count {
                if part == 18 && !hook(i) {
                    continue;
                }
                let at = indices + i * 6;
                let corner = |k| vertices.get(data.short(at + k)?).copied();
                let mut tri = [corner(0)?, corner(2)?, corner(4)?];
                for v in &mut tri {
                    v.point = rotate(v.point * scale) + offset;
                    v.normal = rotate(v.normal);
                }
                faces.push(Triangle {
                    vertices: tri,
                    material: Material::Part(part),
                });
            }
        }
        Some(())
    }
}

pub(in super::super) fn scenery(dir: &Path, faces: &mut Vec<Triangle>) -> Option<()> {
    for (prop, places) in PROPS {
        let data = Data(resources::read(dir, prop.0)?);
        prop.append(&data, places, faces)?;
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn static_props_require_the_expected_streams_and_valid_corners() {
        let prop = Prop("", 15, 12, 3, 1);
        let place = [Place(V::default(), 0., 0., 1.)];
        let mut data = Data(vec![0; 158]);
        for (start, stride) in [(12, 12_u32), (72, 8), (112, 8)] {
            data.0[start - 12..start - 8].copy_from_slice(&stride.to_le_bytes());
            data.0[start - 4..start].copy_from_slice(&3_u32.to_le_bytes());
        }
        data.0[148..152].copy_from_slice(&3_u32.to_le_bytes());
        data.0[152..].copy_from_slice(&[0, 0, 1, 0, 2, 0]);
        let mut faces = Vec::new();
        assert!(prop.append(&data, &place, &mut faces).is_some());
        data.0[156] = 3;
        assert!(prop.append(&data, &place, &mut faces).is_none());
        data.0[156] = 2;
        data.0[100] = 4;
        assert!(prop.append(&data, &place, &mut faces).is_none());
        data.0.clear();
        assert!(prop.append(&data, &place, &mut faces).is_none());
        assert_eq!(faces.len(), 1);
    }

    #[test]
    fn hook_uses_only_the_loose_piece_of_the_rack() {
        assert_eq!((0..3228).filter(|&i| hook(i)).count(), 406);
    }
}
