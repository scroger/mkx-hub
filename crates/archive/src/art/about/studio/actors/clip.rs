//! Sample a single instant. Track payloads remain in the local game packages.
use super::{Data, Path, Quat, V, read};

#[derive(Default)]
pub(super) struct Channel {
    pub(super) rot: Option<Quat>,
    pub(super) pos: Option<V>,
}

fn signed(bits: u16) -> f32 {
    f32::from((bits << 4) as i16 >> 4)
}

struct Track<'a> {
    clip: &'a Data,
    at: usize,
    kind: u8,
}

impl Track<'_> {
    // Translation keys share the vector part of the return value.
    fn key(&self, i: usize) -> Option<(usize, Quat)> {
        let d = self.clip;
        let p = self.at;
        match self.kind {
            0 => Some((d.long(p + 16 * i + 12)?, Quat(d.vec(p + 16 * i)?, 0.))),
            2 => Some((d.long(p + 20 * i + 16)?, d.quat(p + 20 * i)?)),
            8 => {
                let p = p + i * 8;
                let v = |j| Some(f32::from(i16::from_le_bytes(d.bytes(p + j)?)) / 32.);
                Some((d.short(p)?, Quat(V(v(2)?, v(4)?, v(6)?), 0.)))
            }
            10 => {
                let bits = u64::from_le_bytes(d.bytes(p + i * 8)?);
                let v = |shift: u32| signed((bits >> shift) as u16);
                Some((
                    (bits >> 48) as usize,
                    Quat(V(v(0), v(12), v(24)), v(36)).normalized(),
                ))
            }
            18 => {
                // A pair shares 12 bytes. The time and omitted component
                // occupy the two central 12-bit fields.
                let at = p + i * 6;
                let [a, b, c] =
                    [d.bytes(at)?, d.bytes(at + 2)?, d.bytes(at + 4)?].map(u16::from_le_bytes);
                let (frame, omitted, packed) = if i.is_multiple_of(2) {
                    (
                        c >> 6,
                        c >> 4 & 3,
                        [a, a >> 12 | b << 4, (b >> 8) << 4 | c & 15],
                    )
                } else {
                    (
                        a & 1023,
                        a >> 10 & 3,
                        [(a & 0xf000) >> 4 | b & 255, b >> 8 | c << 8, c >> 4],
                    )
                };
                let [x, y, z] = packed.map(|v| signed(v) / 2048.);
                let w = (1. - x * x - y * y - z * z).max(0.).sqrt();
                let q = match omitted {
                    0 => Quat(V(w, x, y), z),
                    1 => Quat(V(x, w, y), z),
                    2 => Quat(V(x, y, w), z),
                    _ => Quat(V(x, y, z), w),
                };
                Some((frame.into(), q))
            }
            _ => None,
        }
    }

    fn at_frame(&self, count: usize, frame: usize) -> Option<Quat> {
        let (mut lo, mut hi) = (0, count.checked_sub(1)?);
        let (end, b) = self.key(hi)?;
        if end <= frame {
            return Some(b);
        }
        while hi > lo + 1 {
            let mid = (lo + hi) / 2;
            if self.key(mid)?.0 <= frame {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let (start, a) = self.key(lo)?;
        if frame <= start {
            return Some(a);
        }
        let (end, b) = self.key(hi)?;
        if end <= frame {
            return None;
        }
        let t = (frame - start) as f32 / (end - start) as f32;
        Some(if matches!(self.kind, 0 | 8) {
            Quat(a.0 * (1. - t) + b.0 * t, 0.)
        } else {
            a.blend(b, t)
        })
    }
}

pub(super) fn sample(
    dir: &Path,
    name: &str,
    shared: &Data,
    start: usize,
    frame: usize,
) -> Option<Vec<Channel>> {
    let clip = read(dir, name)?;
    let names = shared.long(24)?;
    let count = clip.long(start - 4)?;
    if !(1..=256).contains(&names)
        || shared.long(16)? != 4 + 8 * names
        || !(1..=512).contains(&count)
        || frame >= clip.long(start - 16)?
    {
        return None;
    }
    let mut result: Vec<Channel> = (0..names).map(|_| Channel::default()).collect();
    let mut at = start + 8 * count;
    for i in 0..count {
        let p = start + i * 8;
        let [id, kind] = clip.bytes(p)?;
        let n = clip.short(p + 2)? & 0x7fff;
        let index = usize::from(id);
        if n == 0 || shared.long(28 + 8 * index)? == 0 || shared.long(32 + 8 * index)? != 0 {
            return None;
        }
        let channel = result.get_mut(index)?;
        let t = Track {
            clip: &clip,
            at,
            kind,
        };
        at += match kind {
            0 | 4 => 16 * n,
            2 => 20 * n,
            8 | 10 | 12 => 8 * n,
            18 => n.div_ceil(2) * 12,
            _ => return None,
        };
        if at > clip.0.len() {
            return None;
        }
        match kind {
            // Scale and auxiliary tracks do not move points on these rigs.
            4 | 12 => continue,
            0 | 8 => channel.pos = Some(t.at_frame(n, frame)?.0),
            _ => channel.rot = Some(t.at_frame(n, frame)?),
        }
    }
    (at + 4 == clip.0.len()).then_some(result)
}
