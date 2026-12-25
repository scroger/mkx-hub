//! Single-step via MK10's own replay pause request. At frame start the
//! previous request has already been applied, but this tick hasn't run yet.
use crate::speed::{PAUSE, STEP};

pub(crate) const REPLAY: u32 = 2;

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    #[default]
    Running,
    Stopping(Option<u32>),
    Paused(u32),
    Advancing(u32),
    Releasing,
}

impl Phase {
    // Returns a change to the replay bit for the NEXT frame, never a full
    // replacement for the game's flags. Other reasons for pausing take priority.
    fn update(
        &mut self,
        tick: u32,
        applied: u32,
        requested: u32,
        allowed: bool,
        pressed: u8,
    ) -> Option<bool> {
        use Phase::*;
        let clear = applied == 0 && requested == 0;
        let ours = applied == REPLAY && requested == REPLAY;
        let next = match *self {
            Running if allowed && clear && pressed == PAUSE => Stopping(None),
            Running => return None,
            Releasing if requested & REPLAY == 0 => Running,
            Paused(t) if allowed && ours && t == tick && pressed != PAUSE => {
                if pressed == STEP {
                    Advancing(t)
                } else {
                    return None;
                }
            }
            Advancing(t) if allowed && clear && tick == t && t != u32::MAX => Stopping(Some(t + 1)),
            Stopping(expected) if allowed && ours && expected.is_none_or(|t| t == tick) => {
                Paused(tick)
            }
            // The context changed, the request was declined, or a step did
            // not advance exactly once. Never leave a stale stop pending.
            _ if requested & REPLAY != 0 => Releasing,
            _ => Running,
        };
        *self = next;
        match next {
            Stopping(_) => Some(true),
            Advancing(_) | Releasing => Some(false),
            Running | Paused(_) => None,
        }
    }
}

#[cfg(windows)]
/// Returns true while a pause or single step interrupts normal playback.
pub(crate) fn on_frame(
    base: usize,
    playing: bool,
    pressed: u8,
    header: impl FnOnce() -> Option<usize>,
) -> bool {
    use mkx_game::{addr as a, calls::read};
    use mkx_log::log;
    use std::cell::Cell;
    // Keep only identity tokens between frames, never dereference saved addresses.
    thread_local! {
        static STATE: Cell<(usize, usize, Phase)> = const { Cell::new((0, 0, Phase::Running)) };
    }
    let (previous_game, previous_header, mut phase) = STATE.get();
    if phase == Phase::Running && pressed != PAUSE {
        return false;
    }
    if !playing {
        // EndPlaybackUI releases this mask itself.
        STATE.set((0, 0, Phase::Running));
        return false;
    }
    // SAFETY: game thread on the validated build. Require the exact recording
    // supplied by the launcher and the active foreground fight object.
    let snapshot = || unsafe {
        let header = header()?;
        let game = read::<usize>(base + a::FG_GAME_INFO_PTR as usize).filter(|p| *p != 0)?;
        if read::<usize>(base + a::GAME_INFO_PTR as usize) != Some(game)
            || read::<usize>(game + a::FGI_PLAYBACK_HEADER) != Some(header)
            || read::<u32>(base + a::PLAYBACK_RUNNING) != Some(1)
            || read::<u32>(game + a::GAME_INFO_ONLINE) != Some(0)
        {
            return None;
        }
        let table = read::<usize>(game).filter(|p| *p != 0)?;
        if read::<usize>(table + a::REQUEST_GAME_PAUSE_SLOT) != Some(base + a::REQUEST_GAME_PAUSE) {
            return None;
        }
        Some((
            game,
            header,
            read::<u32>(game + a::FGI_TICK)?,
            read::<u32>(game + a::PAUSE_FLAGS)?,
            read::<u32>(game + a::PAUSE_REQUESTS)?,
            read::<u32>(game + a::FGI_GAME_STATE)?,
            read::<u32>(base + a::PLAYBACK_PAUSED)?,
        ))
    };
    let Some((game, header, tick, applied, requested, state, native)) = snapshot() else {
        if phase != Phase::Running || pressed == PAUSE {
            log!("replay pause unavailable: context");
        }
        STATE.set((0, 0, Phase::Running));
        return false;
    };
    if (previous_game, previous_header) != (game, header) {
        phase = Phase::Running;
    }
    let allowed = state == a::GS_PLAY && native == 0 && crate::ipc::is_connected();
    #[cfg(feature = "replay-hud")]
    let before = phase;
    let request = phase.update(tick, applied, requested, allowed, pressed);
    #[cfg(feature = "replay-hud")]
    if allowed {
        use mkx_game::badge::Indicator;
        match (before, phase) {
            (Phase::Stopping(None), Phase::Paused(_)) => crate::hud::show(Indicator::Pause),
            (Phase::Stopping(Some(_)), Phase::Paused(n)) => crate::hud::show(Indicator::Frame(n)),
            (Phase::Releasing, Phase::Running) if applied == 0 && requested == 0 => {
                crate::playback::show_speed();
            }
            _ => {}
        }
    }
    STATE.set((game, header, phase));
    if let Some(stop) = request {
        // SAFETY: verified FG_GAME_INFO::RequestGamePause for this instance.
        // This method combines just our bit with the pending flags.
        unsafe {
            let set: unsafe extern "system" fn(usize, u32, u32) =
                core::mem::transmute(base + a::REQUEST_GAME_PAUSE);
            set(game, u32::from(stop), REPLAY);
        }
    }
    phase != Phase::Running
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_tick_per_step_no_drift_while_paused() {
        let mut state = Phase::Running;
        assert_eq!(state.update(40, 0, 0, true, STEP), None);
        assert_eq!(state.update(40, 0, 0, true, PAUSE), Some(true));
        assert_eq!(state.update(41, 2, 2, true, 0), None);
        for tick in 41..150 {
            for _ in 0..10 {
                assert_eq!(state.update(tick, 2, 2, true, 0), None);
                assert_eq!(state, Phase::Paused(tick));
            }
            assert_eq!(state.update(tick, 2, 2, true, STEP), Some(false));
            assert_eq!(state.update(tick, 0, 0, true, 0), Some(true));
            assert_eq!(state.update(tick + 1, 2, 2, true, 0), None);
        }
        assert_eq!(state.update(150, 2, 2, true, PAUSE), Some(false));
        assert_eq!(state.update(150, 0, 0, true, 0), None);
        assert_eq!(state, Phase::Running);
    }

    #[test]
    fn never_acquire_an_existing_pause_or_request() {
        for (flags, request, allowed) in [(0, 0, false), (2, 2, true), (4, 0, true), (0, 1, true)] {
            let mut state = Phase::Running;
            assert_eq!(state.update(1, flags, request, allowed, PAUSE), None);
            assert_eq!(state, Phase::Running);
        }
    }

    #[test]
    fn relinquish_on_disconnect_foreign_pause_or_missed_tick() {
        for (phase, flags, request, allowed) in [
            (Phase::Paused(9), 2, 2, false),
            (Phase::Paused(9), 6, 6, true),
            (Phase::Stopping(Some(8)), 2, 2, true),
            (Phase::Paused(8), 2, 2, true),
        ] {
            let mut state = phase;
            assert_eq!(state.update(9, flags, request, allowed, STEP), Some(false));
            assert_eq!(state.update(9, 4, 4, allowed, 0), None);
            assert_eq!(state, Phase::Running);
        }
        let mut state = Phase::Advancing(42);
        assert_eq!(state.update(42, 0, 0, false, 0), None);
        assert_eq!(state, Phase::Running);
    }
}
