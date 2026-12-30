use mkx_ipc::PlaybackKeys;
use std::sync::atomic::{AtomicU64, Ordering};

// One snapshot per frame. A rebind also clears the edge detector.
const fn pack(keys: PlaybackKeys) -> u64 {
    let [a, b, c, d, e] = keys.numbers();
    u64::from_le_bytes([a, b, c, d, e, 0, 0, 0])
}
static KEYS: AtomicU64 = AtomicU64::new(pack(PlaybackKeys::STANDARD));

#[cfg(all(windows, feature = "in-game-overlay"))]
pub(crate) fn numbers() -> [u8; 5] {
    let [a, b, c, d, e, ..] = KEYS.load(Ordering::Relaxed).to_le_bytes();
    [a, b, c, d, e]
}

pub(crate) fn original() -> Option<&'static mkx_ipc::LabKeys> {
    #[cfg(all(windows, feature = "in-game-overlay"))]
    {
        crate::lab::original()
    }
    #[cfg(not(all(windows, feature = "in-game-overlay")))]
    {
        None
    }
}

pub(crate) fn exact_modifiers(shift: bool, ctrl: bool, down: impl Fn(i32) -> bool) -> bool {
    down(0x10) == shift && down(0x11) == ctrl && ![0x12, 0x5b, 0x5c].into_iter().any(down)
}

pub(crate) fn change(old: usize, pressed: u8) -> usize {
    if pressed & 1 != 0 {
        old.saturating_sub(1)
    } else if pressed & 2 != 0 {
        2
    } else if pressed & 4 != 0 {
        (old + 1).min(4)
    } else {
        old
    }
}

pub(crate) const PAUSE: u8 = 8;
pub(crate) const STEP: u8 = 16;

pub(crate) fn set(keys: PlaybackKeys) {
    KEYS.store(pack(keys), Ordering::Relaxed);
}

#[derive(Default)]
pub(crate) struct Presses {
    previous: Option<([u8; 5], u8)>,
}

impl Presses {
    pub(crate) fn poll(&mut self, active: bool, held: impl Fn(i32) -> bool) -> u8 {
        self.poll_with(active, held, original())
    }
    fn poll_with(
        &mut self,
        active: bool,
        held: impl Fn(i32) -> bool,
        lab: Option<&mkx_ipc::LabKeys>,
    ) -> u8 {
        if !active {
            self.previous = None;
            return 0;
        }
        let keys = lab.map_or_else(
            || {
                let [a, b, c, d, e, ..] = KEYS.load(Ordering::Relaxed).to_le_bytes();
                [a, b, c, d, e].map(|n| 0x6f + n)
            },
            |l| l.playback,
        );

        let mut down = 0;
        for (i, key) in keys.into_iter().enumerate() {
            if held(i32::from(key)) {
                down |= 1 << i;
            }
        }
        let Some((old, before)) = self.previous.replace((keys, down)) else {
            return 0;
        };
        let pressed = down & !before;
        // Held keys and mixed modifier chords must not trigger on release.
        if old != keys || pressed == 0 || !exact_modifiers(lab.is_some(), false, held) {
            return 0;
        }
        pressed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_frame_lab_keeps_f_keys_and_only_shift_digits_control_playback() {
        let map = mkx_ipc::LabKeys::new([0x71, 0x72, 0x73, 0x74, 0x75]);
        let mut state = Presses::default();
        let mut press =
            |active, keys: &[i32]| state.poll_with(active, |vk| keys.contains(&vk), Some(&map));
        assert_eq!(press(true, &[]), 0);
        for key in 0x70..=0x7b {
            assert_eq!(press(true, &[key]), 0);
            assert_eq!(press(true, &[0x10, key]), 0);
            assert_eq!(press(true, &[0x11, key]), 0);
        }
        for (key, mask) in [(0x31, 1), (0x32, 2), (0x33, 4), (0x34, PAUSE), (0x35, STEP)] {
            assert_eq!(press(true, &[]), 0);
            assert_eq!(press(true, &[key]), 0);
            assert_eq!(press(true, &[0x10, key]), 0);
            assert_eq!(press(true, &[0x10]), 0);
            assert_eq!(press(true, &[0x10, key]), mask);
            assert_eq!(press(true, &[0x10, key]), 0);
            for extra in [0x11, 0x12, 0x5b, 0x5c] {
                assert_eq!(press(true, &[]), 0);
                assert_eq!(press(true, &[0x10, extra, key]), 0);
            }
            assert_eq!(press(false, &[]), 0);
            assert_eq!(press(true, &[0x10, key]), 0);
        }
    }

    #[test]
    fn practice_speed_ignores_pause_step_and_stays_in_range() {
        let mut state = 2;
        for (key, next) in [
            (1, 1),
            (1, 0),
            (1, 0),
            (PAUSE, 0),
            (STEP, 0),
            (2, 2),
            (4, 3),
            (4, 4),
            (4, 4),
            (2, 2),
        ] {
            state = change(state, key);
            assert_eq!(state, next);
        }
    }

    #[test]
    fn only_fresh_presses_in_active_playback() {
        let mut state = Presses::default();
        assert_eq!(state.poll(false, |_| panic!()), 0);
        let mut press = |keys: &[i32]| state.poll(true, |vk| keys.contains(&vk));
        assert_eq!(press(&[0x74]), 0);
        assert_eq!(press(&[]), 0);
        assert_eq!(press(&[0x74]), 1);
        assert_eq!(press(&[0x74]), 0);
        assert_eq!(press(&[0x75]), 2);
        assert_eq!(press(&[0x76]), 4);
        assert_eq!(press(&[0x77]), PAUSE);
        assert_eq!(press(&[0x77]), 0);
        assert_eq!(press(&[0x78]), STEP);
        assert_eq!(press(&[0x78]), 0);
        assert_eq!(press(&[0x77, 0x11]), 0);
        assert_eq!(press(&[0x77]), 0);
        set(PlaybackKeys::new([8, 6, 9].into(), Default::default()));
        assert_eq!(press(&[]), 0);
        assert_eq!(press(&[0x77]), 1);
        assert_eq!(press(&[0x78]), 4);
        assert_eq!(press(&[0x74]), PAUSE);
        assert_eq!(press(&[0x76]), STEP);
        set(PlaybackKeys::STANDARD.assign(3, 10).assign(4, 1));
        assert_eq!(press(&[0x79]), 0);
        assert_eq!(press(&[0x79]), 0);
        assert_eq!(press(&[0x70]), STEP);
        assert_eq!(press(&[0x79]), PAUSE);
        assert_eq!(press(&[0x70, 0x11]), 0);
        assert_eq!(press(&[0x70]), 0);
        assert_eq!(press(&[0x77, 0x78]), 0);
        set(PlaybackKeys::new([4, 6, 12].into(), Default::default()));
        assert_eq!(press(&[0x73]), 0);
        assert_eq!(press(&[]), 0);
        assert_eq!(press(&[0x73, 0x12]), 0);
        assert_eq!(press(&[0x73]), 0);
        assert_eq!(press(&[0x74]), 0);
        assert_eq!(press(&[0x7b]), 4);
        assert_eq!(state.poll(false, |_| panic!()), 0);
        assert_eq!(state.poll(true, |vk| vk == 0x73), 0);
        set(PlaybackKeys::STANDARD);
    }
}
