//! The Pit panorama uses two verified menu textures. The finer moon and
//! stars are optional so the menu package can stand on its own.
use super::{BRIDGE, GALAXY, MOON, Plane, VISTA, decode_rows, load_sleigh, mix, unit};
use std::path::Path;

pub(super) struct Panorama {
    vista: Plane,
    bridge: Plane,
    alpha: Plane,
    detail: Option<(Plane, Plane)>,
    sleigh: Option<Plane>,
}

impl Panorama {
    pub(super) fn paint(
        folder: &Path,
        festive: bool,
        width: usize,
        height: usize,
        pixels: &mut [u8],
        reveal: Option<&mut [u8]>,
        color: bool,
    ) -> Option<()> {
        let vista = decode_rows(folder, &VISTA, 1024)?;
        let bridge = decode_rows(folder, &BRIDGE, 512)?;
        let detail = decode_rows(folder, &MOON, 1024)
            .and_then(|moon| decode_rows(folder, &GALAXY, 1024).map(|stars| (moon, stars)));
        let mut view = Self {
            vista: Plane::from_pixels(&VISTA, 1024, &vista, |v, _| v),
            bridge: Plane::from_pixels(&BRIDGE, 512, &bridge, |v, a| v * a),
            alpha: Plane::from_pixels(&BRIDGE, 512, &bridge, |_, a| a * 255.),
            detail: detail.as_ref().map(|(moon, stars)| {
                (
                    Plane::from_pixels(&MOON, 1024, moon, |v, _| v),
                    Plane::from_pixels(&GALAXY, 1024, stars, |v, _| v),
                )
            }),
            sleigh: load_sleigh(folder, festive),
        };
        let target = if color {
            pixels
        } else if let Some(rgb) = reveal {
            view.render(pixels, width, height, None);
            rgb
        } else {
            drop(vista);
            drop(bridge);
            drop(detail);
            view.render(pixels, width, height, None);
            return Some(());
        };
        for ch in 0..3 {
            view.vista.channel(&vista, ch, false);
            view.bridge.channel(&bridge, ch, true);
            if let (Some((moon, stars)), Some((a, b))) = (&mut view.detail, &detail) {
                moon.channel(a, ch, false);
                stars.channel(b, ch, false);
            }
            view.render(target, width, height, Some(ch));
        }
        Some(())
    }

    // Coordinates in units of canvas width. Keep the edges of the original
    // disc, clouds and spires visible under the extra detail layer.
    fn enhance(&self, light: f32, x: f32, y: f32, height: f32, tint: f32) -> f32 {
        let Some((moon, stars)) = &self.detail else {
            return light;
        };
        let u = (x - 0.4826) / 0.1775;
        let v = (y - 0.157) / 0.1775;
        let radius = (u * u + v * v).sqrt() * 2.;
        if radius < 1. {
            let m = moon.sample(0.5 + u / 1.1, 0.5 + v / 1.1);
            let across = u * 0.447 + v * 0.553 + 0.5;
            let above = u * 0.288 - v * 0.712 + 0.5;
            let mask = unit((1. - radius) / 0.08)
                * unit((across - 0.14) / 0.10)
                * unit((0.84 - across) / 0.34)
                * unit((above - 0.25) / 0.33);
            mix(
                light,
                (1.39 * (tint + (if tint == 80. { 0.69 } else { 1. - tint / 255. }) * m)).min(255.),
                mask * 0.92,
            )
        } else {
            let r = (((x - 0.478) / 0.31).powi(2) + ((y - 0.034) / 0.155).powi(2)).sqrt();
            if r >= 0.98 {
                return light;
            }
            let star = stars.sample(x, y + (1. - height) * 0.56);
            light
                + (255. - light)
                    * (star / 255.)
                    * 0.44
                    * unit((0.98 - r) / 0.63)
                    * unit((radius - 1.) / 0.03)
        }
    }

    fn render(&self, pixels: &mut [u8], width: usize, height: usize, channel: Option<usize>) {
        let tint = channel.map_or(80., |i| [66., 63., 128.][i]);
        let aspect = width as f32 / height as f32;
        // Match the native menu framing at the two launcher sizes. On
        // ultrawide windows keep the moon round and above the information.
        let scale = aspect.clamp(1.30, 2.1);
        let (sin, cos) = 9f32.to_radians().sin_cos();
        let columns: Vec<_> = (0..width)
            .map(|i| {
                let x = (i as f32 + 0.5) / width as f32;
                let u = 0.4826 + (x - 0.4826) * aspect / scale;
                let edge = unit(x.min(1. - x) / 0.0875);
                let frame = unit(u.min(1. - u) / 0.07);
                (u, 0.25 + 0.75 * edge, frame)
            })
            .collect();
        for (j, row) in pixels.chunks_exact_mut(width * 3).enumerate() {
            let y = (j as f32 + 0.5) / height as f32;
            let v = y / scale;
            let fog = if y < 0.44 {
                1.
            } else if y < 0.67 {
                mix(1., 0.196, (y - 0.44) / 0.23)
            } else {
                0.196 * unit((0.75 - y) / 0.08)
            };
            let fade = 0.84 * (1. - 0.52 * y.powf(2.4));
            let sky = 1. - 0.686 * unit(1. - y / 0.08);
            let deck = (y - 0.07) / (scale * 0.4625);
            for (&(u, edge, frame), dst) in columns.iter().zip(row.as_chunks_mut::<3>().0) {
                let mut value = 7.;
                if frame > 0. && y < 0.75 && v < 0.55 {
                    // Sample only the arena, never the atlas title or other art.
                    let mut light = self.vista.sample(u / 1.492, (v + 0.826) / 1.492) * 0.98;
                    if v < 0.25 {
                        light = self.enhance(light, u, v, 1. / scale, tint);
                    }
                    if (0.0..1.0).contains(&deck) {
                        let bx = (u + 0.13) / 1.85;
                        light = light * (1. - self.alpha.sample(bx, deck) / 255.)
                            + 0.49 * self.bridge.sample(bx, deck);
                    }
                    if let Some(sleigh) = &self.sleigh {
                        let dx = (u - 0.48) / 0.1;
                        let dy = (v - 0.156) / 0.1;
                        let a = 0.5 + dx * cos - dy * sin;
                        let b = 0.5 + (dx * sin + dy * cos) * 1024. / 276.;
                        if (0.0..1.0).contains(&a) && (0.0..1.0).contains(&b) {
                            light = mix(light, 10., sleigh.sample(a, b) / 255.);
                        }
                    }
                    let radius = (((u - 0.48) / 0.75).powi(2) + ((y - 0.28) / 0.57).powi(2)).sqrt();
                    let veil = 1.
                        - 0.333 * unit((radius - 0.15) / 0.48)
                        - 0.404 * unit((radius - 0.63) / 0.37);
                    value = mix(
                        7.,
                        light,
                        veil * sky * fog * frame * unit((0.55 - v) / 0.065),
                    );
                }
                if let Some(ch) = channel {
                    dst[ch] = value.round() as u8;
                    continue;
                }
                let c = (value * fade * edge).round() as u8;
                *dst = [7 + c, 8 + c, 11 + c];
            }
        }
    }
}
