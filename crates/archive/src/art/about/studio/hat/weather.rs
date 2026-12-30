use super::*;

fn noise(x: i32, y: i32) -> f32 {
    let k = (x as u32)
        .wrapping_mul(0xa511e9b3)
        .wrapping_add((y as u32).wrapping_mul(0x63d83595));
    let k = (k ^ (k >> 16)).wrapping_mul(0xed5ad4bb);
    (k ^ (k >> 15)) as f32 / u32::MAX as f32
}
fn drop(p: V, frequency: f32) -> (V, f32) {
    let u = p.0 * frequency;
    let v = p.1 * frequency;
    let (a, b) = (u.floor() as i32, v.floor() as i32);
    let x = (u - u.floor()) - 0.18 - noise(a, b) * 0.64;
    let y = (v - v.floor()) - 0.18 - noise(b, a) * 0.64;
    (V(x, y, 0.), noise(a + 7, b - 4))
}
pub(super) fn beads(p: V, n: V, ray: V) -> (f32, V) {
    let (v, r) = drop(p, 0.84);
    let radius = 0.024 + 0.141 * r * r;
    let q = v * (1. / radius);
    let d = q.dot(q);
    if d > 1. || n.2 < 0.24 {
        return (1., V::default());
    }
    let bubble = (q + n * (1. - d).sqrt()).normalized();
    let spark = unit(bubble.dot((V(-0.74, -0.47, 0.85) - ray).normalized())).powi(8);
    let rim = unit(1. - bubble.dot(-ray)).powi(3);
    (0.65, V(56., 80., 97.) * (0.6 * rim + 1.6 * spark))
}
pub(super) fn rings(p: V) -> V {
    let (q, t) = drop(p, 0.075);
    let radius = q.dot(q).sqrt();
    let pulse = (radius - 0.208 * t) * 66.;
    if pulse.abs() > 4. || radius > 0.27 {
        return V::default();
    }
    let intensity = pulse.sin() * (-pulse * pulse * 0.17).exp();
    q * (0.17 * intensity / (radius + 0.03))
}
