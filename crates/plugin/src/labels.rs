//! Match labels are replay-local. Never resolve a name against the current account.
use mkx_locale::tr;
use mkx_record::{Player, match_data::LocalMatch};

#[derive(Debug)]
pub(crate) struct Labels([Option<Vec<u16>>; 2]);

fn wide(name: &str) -> Option<Vec<u16>> {
    // Limit untrusted metadata to one line, keep complete surrogate pairs
    // and prevent formatting tags in the game's text field.
    let mut out = Vec::with_capacity(65);
    for c in name.trim().chars() {
        let c = match c {
            '<' => '‹',
            '>' => '›',
            '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => ' ',
            c if c.is_control() => ' ',
            c => c,
        };
        if out.len() + c.len_utf16() > 64 {
            break;
        }
        out.extend_from_slice(c.encode_utf16(&mut [0; 2]));
    }
    if out.iter().all(|&u| u == 32) {
        return None;
    }
    out.push(0);
    Some(out)
}

impl Labels {
    /// UIFightHUD receives a left-side flag, not the player index.
    pub(crate) fn for_hud(&self, left: u32) -> Option<&[u16]> {
        let side = match left {
            1 => 0,
            0 => 1,
            _ => return None,
        };
        self.0[side].as_deref()
    }

    pub(crate) fn new(players: Option<&[Player; 2]>, local: Option<LocalMatch>) -> Option<Self> {
        if let Some(kind) = local {
            let second = if kind == LocalMatch::SingleVersus {
                tr!("Бот", "Bot")
            } else {
                tr!("Игрок 2", "Player 2")
            };
            return Some(Self([wide(tr!("Игрок 1", "Player 1")), wide(second)]));
        }
        let names = players?
            .each_ref()
            .map(|p| p.name.as_deref().and_then(wide));
        names.iter().any(Option::is_some).then_some(Self(names))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn text(name: &Option<Vec<u16>>) -> String {
        String::from_utf16(name.as_ref().unwrap().strip_suffix(&[0]).unwrap()).unwrap()
    }
    #[test]
    fn keep_slots_and_never_fill_missing_names_from_steam() {
        let mut players = [Player::default(), Player::default()];
        players[0].steam_id = Some("123".into());
        assert!(Labels::new(None, None).is_none());
        assert!(Labels::new(Some(&players), None).is_none());
        players[1].name = Some("  Дым  ".into());
        let names = Labels::new(Some(&players), None).unwrap();
        assert!(names.for_hud(1).is_none());
        assert_eq!(names.for_hud(0), names.0[1].as_deref());
        assert!(names.for_hud(2).is_none());
        assert_eq!(text(&names.0[1]), "Дым");
        for p in &mut players {
            p.name = Some("Steam nickname".into());
        }
        let local = Labels::new(Some(&players), Some(LocalMatch::SingleVersus)).unwrap();
        assert_eq!(text(&local.0[0]), tr!("Игрок 1", "Player 1"));
        assert_eq!(text(&local.0[1]), tr!("Бот", "Bot"));
        let versus = Labels::new(Some(&players), Some(LocalMatch::Other)).unwrap();
        assert_eq!(text(&versus.0[0]), tr!("Игрок 1", "Player 1"));
        assert_eq!(text(&versus.0[1]), tr!("Игрок 2", "Player 2"));
    }

    #[test]
    fn repeat_keeps_both_sides_and_recorded_names() {
        let players = ["Left", "Right"].map(|s| Player {
            name: Some(s.into()),
            ..Default::default()
        });
        let labels = Labels::new(Some(&players), None).unwrap();
        for left in [1, 0, 0, 1] {
            let name = labels.for_hud(left).unwrap().strip_suffix(&[0]).unwrap();
            assert_eq!(
                String::from_utf16(name).unwrap(),
                if left == 1 { "Left" } else { "Right" }
            );
        }
    }

    #[test]
    fn one_bounded_utf16_line() {
        assert_eq!(text(&wide("A\0\n<Z>")), "A  ‹Z›");
        let s = "a".repeat(63);
        assert_eq!(text(&wide(&format!("{s}🎮"))), s);
        assert!(wide(" \0 ").is_none());
    }
}
