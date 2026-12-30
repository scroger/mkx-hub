//! Original Frame Lab polls the key itself, regardless of Shift/Ctrl.
//! Choose different physical keys, not just another modifier on the same F-key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LabKeys {
    pub playback: [u8; 5],
    pub hud: [u8; 4],
    occupied: [u8; 5],
}

impl LabKeys {
    pub fn new(occupied: [u8; 5]) -> Self {
        // F5 reloads the ASI with Ctrl. F8..F11 are hard-coded, including
        // optional logging actions. Leave F12 to the Steam screenshot key.
        let mut available = (b'1'..=b'9')
            .chain(std::iter::once(b'0'))
            .chain(0x70..=0x7a)
            .filter(|vk| !matches!(vk, 0x74 | 0x77..=0x7a) && !occupied.contains(vk));
        // At most five of sixteen candidates are configurable in Frame Lab.
        let mut next = |_| available.next().expect("enough non-overlapping keys");
        Self {
            playback: std::array::from_fn(&mut next),
            hud: std::array::from_fn(next),
            occupied,
        }
    }

    pub fn overlay(&self, mut current: crate::OverlaySettings) -> crate::OverlaySettings {
        // Preserve the user's bindings whenever the physical keys are free.
        let free = |k: &u8| !self.occupied.contains(k);
        let available = |n: &u8| free(&(0x6f + *n)) && !matches!(*n, 5 | 8..=11);
        if !available(&current.help.clamp(1, 12)) {
            current.help = (1..=12).find(available).unwrap_or(1);
        }
        if !free(&(b'0' + current.digit.min(9))) {
            current.digit = (0..=9).find(|n| free(&(b'0' + *n))).unwrap_or(1);
        }
        current
    }

    pub fn label(vk: u8) -> String {
        match vk {
            b'0'..=b'9' => format!("Shift+{}", char::from(vk)),
            0x70..=0x7b => format!("Shift+F{}", vk - 0x6f),
            _ => String::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_lab_does_not_consume_any_alternate_key() {
        let standard = LabKeys::new([0x71, 0x72, 0x73, 0x74, 0x75]);
        assert_eq!(standard.playback, *b"12345");
        assert_eq!(standard.hud, *b"6789");
        let o = crate::OverlaySettings::default();
        assert_eq!(standard.overlay(o), o);
        for occupied in [
            *b"12345",
            [0x70, 0x71, b'1', b'9', 0x76],
            [0x71, 0x72, 0x73, 0x74, 0x75],
        ] {
            let l = LabKeys::new(occupied);
            let mut used = occupied.to_vec();
            for vk in l.playback.into_iter().chain(l.hud) {
                assert!(!used.contains(&vk));
                assert!(!matches!(vk, 0x74 | 0x77..=0x7b));
                assert!(!LabKeys::label(vk).is_empty());
                used.push(vk);
            }
            let actual = l.overlay(o);
            assert!(!occupied.contains(&(b'0' + actual.digit)));
            assert!(!occupied.contains(&(0x6f + actual.help)));
        }
    }
}
