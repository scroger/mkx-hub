//! Reading game state and calling game/Steam functions from inside the process.

use crate::addr;
use core::ffi::{CStr, c_char, c_void};

/// Reads a NUL-terminated string of at most `max` bytes at `p` (lossy UTF-8).
///
/// # Safety
/// `p` must point to at least `max` readable bytes (or be null).
pub unsafe fn read_cstr(p: usize, max: usize) -> String {
    if p == 0 {
        return String::new();
    }
    // SAFETY: caller guarantees `max` readable bytes.
    let bytes = unsafe { core::slice::from_raw_parts(p as *const u8, max) };
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(max);
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

/// Reads a `T` at `p` (unaligned), or `None` for null.
///
/// # Safety
/// `p` must be null or point to readable memory of `size_of::<T>()` bytes.
pub unsafe fn read<T: Copy>(p: usize) -> Option<T> {
    // SAFETY: caller guarantees readability.
    (p != 0).then(|| unsafe { core::ptr::read_unaligned(p as *const T) })
}

/// Whether the current match is online (`GAME_INFO.mbCachedWithinOnline_HACK`).
///
/// # Safety
/// `base` is the base of a supported MK10.exe; call on the game thread.
pub unsafe fn is_online(base: usize) -> bool {
    // SAFETY: GGameInfo is a global pointer inside the module; GAME_INFO is live
    // whenever the game runs.
    unsafe {
        let gi = read::<usize>(base + addr::GAME_INFO_PTR as usize).unwrap_or(0);
        gi != 0 && read::<u32>(gi + addr::GAME_INFO_ONLINE).unwrap_or(0) != 0
    }
}

/// Steam IDs of the two match slots (online only), via `MKOnline_GetPlayerName`.
///
/// # Safety
/// `base` is the base of a supported MK10.exe; call on the game thread while a
/// match is being set up.
pub unsafe fn online_player_ids(base: usize) -> [Option<String>; 2] {
    type GetName = unsafe extern "system" fn(i32, *mut u8, u32) -> u64;
    // SAFETY: the address table entry is this function for the supported build.
    let f: GetName = unsafe { core::mem::transmute(base + addr::GET_ONLINE_PLAYER_NAME as usize) };
    let mut out: [Option<String>; 2] = [None, None];
    for (slot, o) in out.iter_mut().enumerate() {
        let mut buf = [0u8; 64];
        // SAFETY: the function writes at most `len` bytes including the terminator.
        unsafe { f(slot as i32, buf.as_mut_ptr(), buf.len() as u32) };
        let end = buf.iter().position(|&b| b == 0).unwrap_or(0);
        let s = String::from_utf8_lossy(&buf[..end]).trim().to_string();
        if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) {
            *o = Some(s);
        }
    }
    out
}

/// Steam persona name of `steam_id` as the game shows it at the health bar.
/// Returns `None` while Steam is still fetching it (call again later).
///
/// # Safety
/// `base` is the base of a supported MK10.exe with Steam initialised.
pub unsafe fn steam_persona_name(base: usize, steam_id: u64) -> Option<String> {
    type SteamFriends = unsafe extern "system" fn() -> *mut c_void;
    type Request = unsafe extern "system" fn(*mut c_void, u64, bool) -> u8;
    type Persona = unsafe extern "system" fn(*mut c_void, u64) -> *const c_char;
    // SAFETY: import thunk of steam_api64 `SteamFriends()` in the supported build;
    // the ISteamFriends vtable layout is fixed by the Steamworks version it ships.
    unsafe {
        let friends: SteamFriends = core::mem::transmute(base + addr::STEAM_FRIENDS as usize);
        let iface = friends();
        let vt = read::<usize>(iface as usize)?;
        let request: Request =
            core::mem::transmute(read::<usize>(vt + addr::FRIENDS_REQUEST_USER_INFORMATION)?);
        let persona: Persona =
            core::mem::transmute(read::<usize>(vt + addr::FRIENDS_GET_PERSONA_NAME)?);
        let pending = request(iface, steam_id, true) != 0;
        let p = persona(iface, steam_id);
        if p.is_null() {
            return None;
        }
        let name = CStr::from_ptr(p).to_string_lossy().into_owned();
        (!pending && !name.is_empty() && name != "[unknown]").then_some(name)
    }
}

/// Diagnostic snapshot only. No raw game pointers leave the callback.
#[derive(Debug)]
pub struct RoundSnapshot {
    pub number: i32,
    pub condition: u32,
    pub winner: &'static str,
    pub wins: [Option<i32>; 2],
    pub mode: i32,
    pub playback_header: bool,
    pub quitality_started: bool,
}

impl RoundSnapshot {
    /// Require consistent end flags and a matching winner pointer. A set
    /// Quitality bit carried over from a previous fight is not evidence.
    pub fn confirmed(&self, over: u32, series: u32, armed: &mut bool) -> Option<(u8, [i32; 2])> {
        if over != series || over > 1 || (self.quitality_started && (over == 0 || !*armed)) {
            return None;
        }
        let side = match (self.condition, self.winner) {
            (1, "P1") => 1,
            (2, "P2") => 2,
            _ => return None,
        };
        let wins = [self.wins[0]?, self.wins[1]?];
        *armed = true;
        Some((side, wins))
    }
}

/// # Safety
/// Called on the game thread while starting a recording or replay on a supported build.
pub unsafe fn quitality_clear(base: usize) -> bool {
    // SAFETY: the supported game owns the current FG_GAME_INFO on this thread.
    unsafe {
        read::<usize>(base + addr::FG_GAME_INFO_PTR as usize)
            .filter(|&gi| gi != 0)
            .and_then(|gi| read::<u64>(gi + addr::FGI_FINISH_FLAGS))
            .is_some_and(|flags| flags & addr::QUITALITY_STARTED == 0)
    }
}

/// # Safety
/// Called at SubMissionGenericRoundFinish on the supported build and game thread.
pub unsafe fn round_snapshot(base: usize) -> Option<RoundSnapshot> {
    // SAFETY: same supported game-thread callback as below.
    unsafe { round_from_game(read::<usize>(base + addr::FG_GAME_INFO_PTR as usize)?) }
}

/// # Safety
/// The game and both non-null player pointers must be readable during this call.
unsafe fn round_from_game(gi: usize) -> Option<RoundSnapshot> {
    // SAFETY: the game still owns FG_GAME_INFO and its active players here.
    unsafe {
        if gi == 0 {
            return None;
        }
        let players = read::<[usize; 2]>(gi + addr::FGI_PLAYERS)?;
        let winner = read::<usize>(gi + addr::FGI_ROUND_WINNER)?;
        Some(RoundSnapshot {
            number: read(gi + addr::FGI_ROUND_NUMBER)?,
            condition: read(gi + addr::FGI_ROUND_CONDITION)?,
            winner: crate::round::winner_side(players, winner),
            wins: players.map(|p| {
                if p == 0 {
                    None
                } else {
                    read(p + addr::PLAYER_NUM_WINS)
                }
            }),
            mode: read(gi + addr::FGI_GAME_MODE)?,
            playback_header: read::<usize>(gi + addr::FGI_PLAYBACK_HEADER)? != 0,
            quitality_started: read::<u64>(gi + addr::FGI_FINISH_FLAGS)? & addr::QUITALITY_STARTED
                != 0,
        })
    }
}

/// # Safety
/// Called at the game's recording save on the supported build and game thread.
pub unsafe fn recording_mode(base: usize, name: &str, size: u32) -> Option<String> {
    // SAFETY: fixed-size inline array in the supported image, read synchronously.
    let slots = unsafe {
        core::slice::from_raw_parts(
            (base + addr::TEMP_RECORDINGS as usize) as *const u8,
            addr::TEMP_SLOT_COUNT * addr::HEADER_SIZE,
        )
    };
    crate::round::recorded_mode(slots, name, size).map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quitality_requires_a_fresh_flag_and_a_confirmed_winner() {
        let mut game = [0u8; addr::FGI_ROUND_CONDITION + 4];
        let mut p1 = [0u8; addr::PLAYER_NUM_WINS + 4];
        let p2 = [0u8; addr::PLAYER_NUM_WINS + 4];
        p1[addr::PLAYER_NUM_WINS] = 1;
        let players = [p1.as_ptr() as usize, p2.as_ptr() as usize];
        for (index, ptr) in players.iter().enumerate() {
            let at = addr::FGI_PLAYERS + index * 8;
            game[at..at + 8].copy_from_slice(&ptr.to_le_bytes());
        }
        let win = addr::FGI_ROUND_WINNER;
        game[win..win + 8].copy_from_slice(&players[0].to_le_bytes());
        game[addr::FGI_ROUND_NUMBER] = 1;
        game[addr::FGI_ROUND_CONDITION] = 1;
        game[addr::FGI_GAME_MODE] = 1;
        // Byte 13 bit 0 is the flag read by MKX. Adjacent bits are unrelated.
        game[13] = 0xfe;
        let sample = |g: &[u8; addr::FGI_ROUND_CONDITION + 4]| {
            // SAFETY: the three buffers above cover every field and outlive the snapshot.
            unsafe { round_from_game(g.as_ptr() as usize) }.unwrap()
        };
        let ordinary = sample(&game);
        assert!(!ordinary.quitality_started);
        game[13] |= 1;
        let quit = sample(&game);
        assert!(quit.quitality_started);
        let mut armed = false;
        assert_eq!(quit.confirmed(1, 1, &mut armed), None);
        assert_eq!(ordinary.confirmed(0, 0, &mut armed), Some((1, [1, 0])));
        assert_eq!(quit.confirmed(0, 0, &mut armed), None);
        assert_eq!(quit.confirmed(1, 0, &mut armed), None);
        assert_eq!(quit.confirmed(1, 1, &mut armed), Some((1, [1, 0])));
        game[addr::FGI_ROUND_CONDITION] = 2;
        assert_eq!(sample(&game).confirmed(1, 1, &mut armed), None);
    }
}
