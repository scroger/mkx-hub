//! Rest the shell on the crown and outer rim of the original mesh.
use super::*;

// Plane through three support vertices on each of the two convex hulls.
// Roll around the local axis before tipping, then turn on the floor.
// Move the support plane just 0.025 units into the uneven stone.
pub(super) fn pose(pts: &mut [Vertex], hat: Hat) {
    let (yaw, scale, x, y) = match hat.pose {
        HatPose::Flat => return,
        HatPose::RaisedLeft => (-51., 0.89, 12., -0.5),
        HatPose::RaisedRight => (20., 0.78, 22., 1.),
    };
    let (roll, tilt, up) = if hat.woven {
        (6.068934, 145.419_62, 19.095283)
    } else {
        (14.122156, 151.483_75, 15.654916)
    };
    let center = V(x, y, up * scale - 0.025);
    let rotate = |p: V| p.rz(roll).ry(tilt).rz(yaw);
    for v in pts {
        v.point = rotate(v.point) * scale + center;
        v.normal = rotate(v.normal);
    }
}

// Render the underside of the actual mesh from far below. A blurred
// height falloff replaces the radial occlusion used under a horizontal rim.
pub(super) struct Contact {
    map: Vec<f32>,
}
const N: usize = 256;
const P: f32 = N as f32 / 2.;
const S: f32 = N as f32 / 106.;
impl Contact {
    pub(super) fn new(faces: &[Triangle]) -> Self {
        let underside = Camera {
            eye: V(0., 0., -16384.),
            view: V(0., 0., -1.),
            right: V(1., 0., 0.),
            up: V(0., -1., 0.),
            scale: 16384. * S,
            x: P,
            y: P,
        };
        let f = Frame::new(&underside, faces, None, N, N);
        let mut map = vec![0.; N * N];
        for y in 0..N {
            for x in 0..N {
                if let Some(h) = f.at(faces, x, y) {
                    map[x + y * N] = (-h.point.2.max(0.) * 0.36).exp();
                }
            }
        }
        for step in [1, N, 1, N] {
            let mut smooth = map.clone();
            for y in 2..N - 2 {
                for x in 2..N - 2 {
                    let i = y * N + x;
                    smooth[i] = (map[i - 2 * step]
                        + 4. * map[i - step]
                        + 6. * map[i]
                        + 4. * map[i + step]
                        + map[i + 2 * step])
                        * (1. / 16.);
                }
            }
            map = smooth;
        }
        Self { map }
    }
    pub(super) fn visibility(&self, p: V) -> f32 {
        let x = p.0 * S + P - 0.5;
        let y = p.1 * S + P - 0.5;
        if !(0.0..N as f32 - 1.).contains(&x) || !(0.0..N as f32 - 1.).contains(&y) {
            return 1.;
        }
        let i = x as usize + y as usize * N;
        let a = x.fract();
        let row = |i: usize| mix(self.map[i], self.map[i + 1], a);
        1. - mix(row(i), row(i + N), y.fract())
    }
}
