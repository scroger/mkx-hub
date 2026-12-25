//! Check a pending replay on the current frame. The readers are lazy: never
//! access game fields until their owner exists, or players during a match.
use mkx_ipc::WaitReason::{self, Fight, Loading, Playback};

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Menu {
    Offline,
    Online,
}

#[cfg(windows)]
impl Menu {
    /// The cached online flag is also set in the room browser and chat.
    /// Reject mismatched flags during transitions, even before a mode is set.
    pub(crate) fn classify(state: u32, online: u32) -> Option<Self> {
        use mkx_game::addr::*;
        match (state, online) {
            (GS_ONLINE, 1) => Some(Self::Online),
            (GS_MAINMENU | GS_PROFILES | GS_PSELECT | GS_LADDER, 0) => Some(Self::Offline),
            _ => None,
        }
    }
}

pub(crate) fn ready(
    menu_reached: bool,
    playing: bool,
    info: usize,
    mode: impl FnOnce(usize) -> Option<i32>,
    idle_players: impl FnOnce(usize) -> Option<[usize; 2]>,
) -> Result<[usize; 2], WaitReason> {
    if playing {
        return Err(Playback);
    }
    if !menu_reached || info == 0 {
        return Err(Loading);
    }
    match mode(info) {
        Some(-1) => idle_players(info)
            .filter(|slots| !slots.contains(&0))
            .ok_or(Loading),
        Some(0..) => Err(Fight),
        _ => Err(Loading),
    }
}

/// One notification per state transition or newly connected launcher.
#[derive(Default)]
pub(crate) struct Waiting(Option<(WaitReason, usize)>);

impl Waiting {
    pub(crate) fn update(&mut self, reason: WaitReason, listener: usize) -> Option<mkx_ipc::Event> {
        let current = (reason, listener);
        if self.0 == Some(current) {
            return None;
        }
        self.0 = Some(current);
        Some(mkx_ipc::Event::ReplayQueued {
            reason: Some(reason),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn network_menu_excludes_fights_loading_selection_and_stale_flags() {
        use mkx_game::addr::*;
        assert_eq!(Menu::classify(GS_MAINMENU, 0), Some(Menu::Offline));
        assert_eq!(Menu::classify(GS_ONLINE, 1), Some(Menu::Online));
        for state in 0..=14 {
            if state != GS_ONLINE {
                assert_eq!(Menu::classify(state, 1), None);
            }
            assert_eq!(Menu::classify(state, 2), None);
        }
        for state in [0, 1, 2, GS_ONLINE, 5, GS_PLAY, 9, 10, 11, 13, u32::MAX] {
            assert_eq!(Menu::classify(state, 0), None);
        }
    }

    #[test]
    fn report_changes_and_late_listeners_once() {
        let mut waiting = Waiting::default();
        for (reason, listener) in [
            (Loading, 0),
            (Loading, 1),
            (Fight, 1),
            (Fight, 2),
            (Playback, 2),
        ] {
            assert_eq!(
                waiting.update(reason, listener),
                Some(mkx_ipc::Event::ReplayQueued {
                    reason: Some(reason)
                })
            );
            assert_eq!(waiting.update(reason, listener), None);
        }
    }

    #[test]
    fn never_read_unavailable_fields() {
        for (loaded, info) in [(false, 0), (false, 1), (true, 0)] {
            assert_eq!(
                ready(loaded, false, info, |_| unreachable!(), |_| unreachable!()),
                Err(Loading)
            );
        }
        assert_eq!(
            ready(true, true, 1, |_| unreachable!(), |_| unreachable!()),
            Err(Playback)
        );
    }

    #[test]
    fn fight_and_unknown_modes_never_access_players() {
        for (mode, why) in [
            (Some(0), Fight),
            (Some(2), Fight),
            (Some(-2), Loading),
            (None, Loading),
        ] {
            assert_eq!(
                ready(true, false, 1, |_| mode, |_| unreachable!()),
                Err(why)
            );
        }
    }

    #[test]
    fn only_a_free_menu_with_both_players_can_start() {
        for players in [None, Some([0, 0]), Some([1, 0]), Some([0, 2])] {
            assert_eq!(
                ready(true, false, 7, |_| Some(-1), |_| players),
                Err(Loading)
            );
        }
        assert_eq!(
            ready(true, false, 7, |_| Some(-1), |p| Some([p + 1, p + 2])),
            Ok([8, 9])
        );
    }
}
