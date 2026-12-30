//! The optional four-armed silhouette behind the portcullis.
use super::*;

// Static silhouette from the verified character mesh.
pub(super) fn append(dir: &Path, aspect: f32, faces: &mut Vec<Triangle>) -> Option<()> {
    let ids = mesh::Data(GORO_INDICES.load(dir)?);
    let at = mesh::Data(GORO_POSITIONS.load(dir)?);
    if ids.long(0)? != 143610 || at.long(0)? != 33398 {
        return None;
    }
    let (base, top, size) = (0.525, 0.203, 0.00274);
    let (yaw, head) = (-2., -67.);
    let (upper, lower, bend) = (-17., -43., -34.);
    let hair = 12.;
    let mut pts = Vec::with_capacity(33398);
    for i in 0..33398 {
        let p = at.vec(4 + 12 * i)?;
        let sign = p.1.signum();
        let d = p.1.abs();
        // Turn the tied hair into the light above the shoulders.
        let skinned = if (31856..32980).contains(&i) {
            let tip = unit((-p.0 - 2.) / 19.);
            p + V(-hair, -hair * 0.53, hair * 0.31) * tip
        } else if d > 19. && p.2 > 110. {
            let b = unit((d - 19.) / 17.) * unit((p.2 - 109.) / 16. + (d - 34.).max(0.) * 0.04);
            // The four wrist guards and hands overlap in projection in the
            // bind pose. Keep each connected part on the same pair of arms.
            let above = if d > 32. {
                upper_arm(i)
            } else {
                p.2 > 166. - (d - 25.) * 0.42 + 0.29 * p.0
            };
            let (joint, elbow, rot, flex) = if above {
                (
                    V(-6., sign * 25., 182.),
                    V(-8., sign * 60., 163.),
                    upper,
                    bend,
                )
            } else {
                (
                    V(4., sign * 22., 153.),
                    V(10., sign * 54., 135.),
                    lower,
                    -11.,
                )
            };
            // Curling the fingertips slightly softens the straight bind pose.
            let (wrist, tip) = if above { (91., 110.) } else { (77., 93.) };
            let t = unit((d - wrist) / (tip - wrist));
            let p = p + V(0., -sign * 4.2, -4.5) * (t * t);
            let f = unit((d - elbow.1.abs() + 5.) / 12.);
            let forearm = p * (1. - f) + ((p - elbow).rx(flex * sign) + elbow) * f;
            let upper_angle = if sign > 0. { rot - 3.5 } else { rot + 1.5 };
            let arm = (forearm - joint).rx(upper_angle * sign) + joint;
            p * (1. - b) + arm * b
        } else {
            p
        };
        let turn = unit((p.2 - 194.) / 12.);
        let local = (skinned - V(0., 0., 242.)).rz(yaw + (head - yaw) * turn);

        let point = V(-1.36, (base - 0.5) * 1.36 * aspect, (0.5 - top) * 1.36) + local * size;
        pts.push(mesh::Vertex {
            point,
            normal: V(1., 0., 0.),
            uv: V::default(),
        });
    }
    // Discard stretched triangles spanning the gap between the arms.
    let skip = |p: V| p.dot(p) > (size * 36.).powi(2);
    for i in (0usize..143610).step_by(3) {
        let get = |j: usize| pts.get(ids.short(4 + 2 * (i + j))?).copied();
        let vertices = [get(0)?, get(1)?, get(2)?];
        let [a, b, c] = vertices.map(|v| v.point);
        if skip(a - b) || skip(a - c) || skip(b - c) {
            continue;
        }
        faces.push(Triangle {
            vertices,
            material: Material::Skin,
        });
    }
    Some(())
}

// These disconnected guards and fingers follow the upper wrists even when
// the two arm pairs overlap in the source mesh.
fn upper_arm(i: usize) -> bool {
    matches!(
        i,
        661..=910
            | 1231..=1480
            | 1986..=2215
            | 2446..=2597
            | 8443..=8979
            | 11807..=12343
            | 17506..=17749
            | 18712..=19360
            | 19798..=19962
            | 21468..=21508
            | 22136..=23041
            | 23479..=23638
            | 25069..=25109
            | 25731..=26252
            | 27740..=28189
            | 28217..=28220
            | 28897..=29346
            | 29368..=29371
    )
}
