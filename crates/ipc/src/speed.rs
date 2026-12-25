use serde::{Deserialize, Serialize};

/// Function key numbers in slower, normal, faster order.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(from = "[u8; 3]")]
pub struct SpeedKeys([u8; 3]);

impl SpeedKeys {
    pub const STANDARD: Self = Self([5, 6, 7]);

    pub fn is_default(&self) -> bool {
        *self == Self::STANDARD
    }

    pub const fn numbers(self) -> [u8; 3] {
        self.0
    }
}

fn assign(keys: &mut [u8], action: usize, key: u8) {
    if action < keys.len() && (1..=12).contains(&key) {
        if let Some(other) = keys.iter().position(|&n| n == key) {
            keys.swap(action, other);
        } else {
            keys[action] = key;
        }
    }
}

fn valid(keys: &[u8]) -> bool {
    keys.iter()
        .enumerate()
        .all(|(i, k)| (1..=12).contains(k) && !keys[..i].contains(k))
}

impl Default for SpeedKeys {
    fn default() -> Self {
        Self::STANDARD
    }
}

impl From<[u8; 3]> for SpeedKeys {
    fn from(keys: [u8; 3]) -> Self {
        if valid(&keys) {
            Self(keys)
        } else {
            Self::STANDARD
        }
    }
}

/// Stored separately so the original three speed bindings stay readable.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(from = "[u8; 2]")]
pub struct PauseKeys([u8; 2]);

impl PauseKeys {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

impl Default for PauseKeys {
    fn default() -> Self {
        Self([8, 9])
    }
}

impl From<[u8; 2]> for PauseKeys {
    fn from(keys: [u8; 2]) -> Self {
        if valid(&keys) {
            Self(keys)
        } else {
            Self::default()
        }
    }
}

/// One binding group for slower, normal, faster, pause and single step.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PlaybackKeys([u8; 5]);

impl PlaybackKeys {
    pub const STANDARD: Self = Self([5, 6, 7, 8, 9]);

    pub fn new(speed: SpeedKeys, pause: PauseKeys) -> Self {
        let [a, b, c] = speed.numbers();
        let [d, e] = pause.0;
        let mut keys = [a, b, c, d, e];
        // An older installation can already use F8 or F9 for speed. Keep
        // all its assignments, including any non-conflicting pause key.
        for i in 3..5 {
            if keys[..3].contains(&keys[i]) {
                // A duplicate guarantees a free key in this five-key range.
                if let Some(free) = (5..=9).find(|n| !keys.contains(n)) {
                    keys[i] = free;
                }
            }
        }
        Self(keys)
    }

    pub const fn numbers(self) -> [u8; 5] {
        self.0
    }

    pub fn split(self) -> (SpeedKeys, PauseKeys) {
        let [a, b, c, d, e] = self.0;
        (SpeedKeys([a, b, c]), PauseKeys([d, e]))
    }

    pub fn assign(mut self, action: usize, key: u8) -> Self {
        assign(&mut self.0, action, key);
        self
    }
}

/// Ctrl + function key in live, final, table, backdrop order.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(from = "SavedHudKeys")]
pub struct HudKeys([u8; 4]);

impl HudKeys {
    pub const STANDARD: Self = Self([1, 2, 3, 4]);
    pub fn is_default(&self) -> bool {
        *self == Self::STANDARD
    }
    pub const fn numbers(self) -> [u8; 4] {
        self.0
    }
    pub fn assign(mut self, action: usize, key: u8) -> Self {
        assign(&mut self.0, action, key);
        self
    }
}

impl Default for HudKeys {
    fn default() -> Self {
        Self::STANDARD
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum SavedHudKeys {
    Current([u8; 4]),
    WithDamage([u8; 5]),
}

impl From<SavedHudKeys> for HudKeys {
    fn from(saved: SavedHudKeys) -> Self {
        let keys = match saved {
            SavedHudKeys::Current(keys) => keys,
            SavedHudKeys::WithDamage([live, final_key, table, _, backdrop]) => {
                [live, final_key, table, backdrop]
            }
        };
        if valid(&keys) {
            Self(keys)
        } else {
            Self::STANDARD
        }
    }
}

/// Owners indexed by function key (F1 at index 0). Empty entries are free.
/// Plain keys and Ctrl shortcuts are separate assignment groups.
fn owners<const N: usize>(keys: [u8; N], names: [&'static str; N]) -> [&'static str; 12] {
    let mut result = [""; 12];
    for (number, name) in keys.into_iter().zip(names) {
        if (1..=12).contains(&number) {
            result[usize::from(number - 1)] = name;
        }
    }
    result
}

impl PlaybackKeys {
    pub fn owners(self, help: u8, english: bool) -> [&'static str; 12] {
        let [slower, normal, faster, pause, step] = self.numbers();
        owners(
            [slower, normal, faster, pause, step, help],
            if english {
                [
                    "Slower",
                    "Normal speed",
                    "Faster",
                    "Pause",
                    "One frame",
                    "Help",
                ]
            } else {
                [
                    "Медленнее",
                    "Скорость ×1",
                    "Быстрее",
                    "Пауза",
                    "Один кадр",
                    "Справка",
                ]
            },
        )
    }
}

impl HudKeys {
    pub fn owners(self, english: bool) -> [&'static str; 12] {
        owners(self.numbers(), crate::frame_labels(english))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Command, from_line, to_line};

    #[test]
    fn shortcut_owners_follow_swaps_and_keep_modifiers_separate() {
        let mut overlay = crate::OverlaySettings::default();
        let keys = PlaybackKeys::STANDARD;
        assert_eq!(keys.owners(overlay.help, false)[0], "Справка");
        assert_eq!(keys.owners(overlay.help, true)[11], "");
        let keys = overlay.bind_help(keys, 8);
        let plain = keys.owners(overlay.help, true);
        assert_eq!((plain[0], plain[7]), ("Pause", "Help"));
        let keys = keys.assign(0, 6);
        assert_eq!(keys.owners(overlay.help, false)[4], "Скорость ×1");
        let ctrl = HudKeys::default().assign(0, 4).owners(false);
        assert_eq!((ctrl[0], ctrl[3], ctrl[7]), ("Подложка", "Счётчик", ""));
    }

    #[test]
    fn old_hud_keys_keep_custom_modes_and_backdrop() {
        let keys = from_line::<HudKeys>("[9,4,7,10,12]").unwrap();
        assert_eq!(keys.numbers(), [9, 4, 7, 12]);
        assert_eq!(to_line(&keys).trim(), "[9,4,7,12]");
        assert_eq!(HudKeys::default().numbers(), [1, 2, 3, 4]);
        for saved in ["[1,2,3,4,5]", "[1,2,3,5]"] {
            let keys = from_line::<HudKeys>(saved).unwrap();
            assert_eq!(keys.numbers(), [1, 2, 3, 5]);
            assert!(!keys.is_default());
        }
    }

    #[test]
    fn hud_swaps_and_round_trips() {
        let keys = HudKeys::default().assign(3, 1).assign(2, 12);
        assert_eq!(keys.numbers(), [4, 2, 12, 1]);
        assert_eq!(keys.assign(4, 6).assign(0, 0), keys);
        let cmd = Command::SetSpeedKeys {
            english: Some(true),
            overlay: Default::default(),
            keys: SpeedKeys::default(),
            pause_keys: PauseKeys::default(),
            hud: keys,
        };
        assert_eq!(from_line::<Command>(&to_line(&cmd)).unwrap(), cmd);
        for invalid in ["[1,2,3,4,1]", "[0,2,3,4,5]", "[1,2,3,4,13]"] {
            assert!(from_line::<HudKeys>(invalid).unwrap().is_default());
        }
        let old = r#"{"cmd":"set_speed_keys","keys":[8,9,10]}"#;
        assert_eq!(
            from_line::<Command>(old).unwrap(),
            Command::SetSpeedKeys {
                english: None,
                overlay: Default::default(),
                keys: SpeedKeys::from([8, 9, 10]),
                pause_keys: PauseKeys::default(),
                hud: HudKeys::default()
            }
        );
    }

    #[test]
    fn swaps_and_round_trips() {
        let playback = PlaybackKeys::STANDARD
            .assign(2, 5)
            .assign(1, 12)
            .assign(3, 5);
        assert_eq!(playback.numbers(), [7, 12, 8, 5, 9]);
        assert_eq!(playback.assign(5, 3).assign(1, 13), playback);
        let (keys, pause_keys) = playback.split();
        assert_eq!(PlaybackKeys::new(keys, pause_keys), playback);
        let cmd = Command::SetSpeedKeys {
            english: None,
            overlay: Default::default(),
            keys,
            pause_keys,
            hud: HudKeys::default(),
        };
        assert_eq!(from_line::<Command>(&to_line(&cmd)).unwrap(), cmd);
        for invalid in ["[1,2,1]", "[0,2,3]", "[1,2,13]"] {
            assert!(from_line::<SpeedKeys>(invalid).unwrap().is_default());
        }
        for invalid in ["[5,5]", "[0,2]", "[1,13]"] {
            assert!(from_line::<PauseKeys>(invalid).unwrap().is_default());
        }
    }

    #[test]
    fn legacy_speed_bindings_keep_priority() {
        for a in 1..=12 {
            for b in 1..=12 {
                for c in 1..=12 {
                    let old = [a, b, c];
                    if !valid(&old) {
                        continue;
                    }
                    let keys = PlaybackKeys::new(old.into(), PauseKeys::default());
                    let numbers = keys.numbers();
                    assert!(valid(&numbers));
                    assert_eq!(&numbers[..3], &old);
                    for (i, key) in [(3, 8), (4, 9)] {
                        if !old.contains(&key) {
                            assert_eq!(numbers[i], key);
                        }
                    }
                    let (speed, pause) = keys.split();
                    assert_eq!(PlaybackKeys::new(speed, pause), keys);
                }
            }
        }
    }

    #[test]
    fn standard_keys_preserve_the_original_message() {
        let (keys, pause_keys) = PlaybackKeys::STANDARD.split();
        let cmd = Command::SetSpeedKeys {
            english: None,
            overlay: Default::default(),
            keys,
            pause_keys,
            hud: HudKeys::default(),
        };
        assert_eq!(
            to_line(&cmd).trim(),
            r#"{"cmd":"set_speed_keys","keys":[5,6,7]}"#
        );
    }
}
