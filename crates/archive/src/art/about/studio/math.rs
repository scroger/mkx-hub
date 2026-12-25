use std::ops::{Add, Mul, Neg, Sub};

#[derive(Clone, Copy, Default)]
pub(super) struct V(pub f32, pub f32, pub f32);

impl Add for V {
    type Output = Self;
    fn add(self, r: Self) -> Self {
        Self(self.0 + r.0, self.1 + r.1, self.2 + r.2)
    }
}
impl Sub for V {
    type Output = Self;
    fn sub(self, r: Self) -> Self {
        Self(self.0 - r.0, self.1 - r.1, self.2 - r.2)
    }
}
impl Mul<f32> for V {
    type Output = Self;
    fn mul(self, r: f32) -> Self {
        Self(self.0 * r, self.1 * r, self.2 * r)
    }
}
impl Mul for V {
    type Output = Self;
    fn mul(self, r: Self) -> Self {
        Self(self.0 * r.0, self.1 * r.1, self.2 * r.2)
    }
}
impl Neg for V {
    type Output = Self;
    fn neg(self) -> Self {
        self * -1.
    }
}

impl V {
    pub(super) fn dot(self, b: Self) -> f32 {
        self.0 * b.0 + self.1 * b.1 + self.2 * b.2
    }
    pub(super) fn cross(self, b: Self) -> Self {
        Self(
            self.1 * b.2 - self.2 * b.1,
            self.2 * b.0 - self.0 * b.2,
            self.0 * b.1 - self.1 * b.0,
        )
    }
    pub(super) fn normalized(self) -> Self {
        self * self.dot(self).max(0.00001).sqrt().recip()
    }
    pub(super) fn filter(self) -> f32 {
        (self.0 + 2. * self.1 + self.2) * 0.25
    }
    pub(super) fn rx(self, d: f32) -> Self {
        let (s, c) = d.to_radians().sin_cos();
        Self(self.0, self.1 * c - self.2 * s, self.1 * s + self.2 * c)
    }
    pub(super) fn ry(self, d: f32) -> Self {
        let (s, c) = d.to_radians().sin_cos();
        Self(self.0 * c + self.2 * s, self.1, -self.0 * s + self.2 * c)
    }
    pub(super) fn rz(self, d: f32) -> Self {
        let (s, c) = d.to_radians().sin_cos();
        Self(self.0 * c - self.1 * s, self.0 * s + self.1 * c, self.2)
    }
    pub(super) fn rgb(self) -> [u8; 3] {
        [
            self.0.round() as u8,
            self.1.round() as u8,
            self.2.round() as u8,
        ]
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Quat(pub V, pub f32);
impl Quat {
    pub(super) fn normalized(self) -> Self {
        let n = (self.0.dot(self.0) + self.1 * self.1)
            .max(0.00001)
            .sqrt()
            .recip();
        Self(self.0 * n, self.1 * n)
    }
    pub(super) fn blend(self, other: Self, t: f32) -> Self {
        let b = if self.0.dot(other.0) + self.1 * other.1 < 0. {
            -t
        } else {
            t
        };
        Self(
            self.0 * (1. - t) + other.0 * b,
            self.1 * (1. - t) + other.1 * b,
        )
        .normalized()
    }
    pub(super) fn rotate(self, v: V) -> V {
        let delta = self.0.cross(v) * 2.;
        v + delta * self.1 + self.0.cross(delta)
    }
    pub(super) fn inverse(self) -> Self {
        Self(-self.0, self.1)
    }
}
impl Mul for Quat {
    type Output = Self;
    fn mul(self, b: Self) -> Self {
        Self(
            self.0 * b.1 + b.0 * self.1 + self.0.cross(b.0),
            self.1 * b.1 - self.0.dot(b.0),
        )
    }
}
