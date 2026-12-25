//! Real time, independent of the number of replay ticks per frame.
use std::time::{Duration, Instant};

#[derive(Default)]
pub(crate) struct Flash {
    active: Option<(u64, Instant, f32)>,
}

fn smooth(t: f32) -> f32 {
    let v = t.clamp(0., 1.);
    v * v * (3. - 2. * v)
}

impl Flash {
    pub(crate) fn opacity(&mut self, serial: u64, now: Instant) -> f32 {
        if serial == 0 {
            self.active = None;
            return 0.;
        }
        let (old, start, from) = self.active.unwrap_or((0, now, 0.));
        let elapsed = now.saturating_duration_since(start);
        let value = if elapsed >= Duration::from_millis(2500) {
            0.
        } else {
            let t = elapsed.as_secs_f32();
            (from + (1. - from) * smooth(t / 0.15)) * smooth((2.5 - t) / 0.35)
        };
        if serial != old {
            self.active = Some((serial, now, value));
        }
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repeat_during_fade_reverses_without_blinking() {
        let start = Instant::now();
        let mut flash = Flash::default();
        let mut sample = |id, ms| flash.opacity(id, start + Duration::from_millis(ms));
        assert_eq!(sample(1, 0), 0.);
        assert!((sample(1, 75) - 0.5).abs() < 0.001);
        assert_eq!(sample(1, 150), 1.);
        assert_eq!(sample(2, 1800), 1.);
        assert_eq!(sample(2, 2600), 1.);
        let mid = sample(2, 4125);
        assert!((mid - 0.5).abs() < 0.001);
        assert_eq!(sample(3, 4125), mid);
        assert_eq!(sample(3, 4275), 1.);
        assert_eq!(sample(3, 6625), 0.);
        assert_eq!(sample(3, 9000), 0.);
        assert_eq!(sample(4, 9001), 0.);
        assert_eq!(sample(4, 9200), 1.);
        assert_eq!(sample(0, 9210), 0.);
        assert_eq!(sample(5, 9211), 0.);
    }
}
