//! Reuse the two native combo graphs without changing hit counts or game state.
//! SetComboHits only enqueues a display job on this build. A tagged value stays
//! in that queue until the Scaleform callback below, never in PLAYER_INFO.
const TAG: u32 = 0xb10c_0000;
const CLEAR: u32 = TAG | 0xffff;
const HIDE_DAMAGE: u32 = TAG | 0xfffe;

// Keep the localized title in sync with the amount. An actual zero still
// has a title. Both clearing the panel and native hits restore it.
fn hide_damage_title(value: u32) -> bool {
    value == HIDE_DAMAGE || matches!(decode(value), Some((_, None)))
}
fn encode(delta: i32, damage: Option<u8>) -> u32 {
    TAG | (u32::from(damage.map_or(101, |n| n.min(100))) << 8)
        | (delta.clamp(-120, 120) + 120) as u32
}
fn decode(value: u32) -> Option<(i32, Option<u8>)> {
    if value & 0xffff_0000 != TAG || value & 255 > 240 || (value >> 8) & 255 > 101 {
        return None;
    }
    let damage = (value >> 8) as u8;
    Some((
        (value & 255) as i32 - 120,
        (damage <= 100).then_some(damage),
    ))
}
fn graphs(delta: i32) -> [i32; 2] {
    // Scaleform frame 1 is empty and frame 100 is full.
    let filled = 1 + (delta.unsigned_abs().min(30) * 99 / 30) as i32;
    if delta < 0 { [1, filled] } else { [filled, 1] }
}

#[cfg(windows)]
pub(crate) use native::{Panel, install};

#[cfg(windows)]
mod native {
    use super::*;
    use mkx_game::{addr as a, calls::read, hook};
    use mkx_log::{StartupIssue, StartupIssues, log};
    use std::cell::Cell;
    use std::sync::atomic::{
        AtomicUsize,
        Ordering::{Acquire, Release},
    };
    static EMPTY: [u16; 1] = [0];
    static BASE: AtomicUsize = AtomicUsize::new(0);
    static READY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    pub(crate) fn install(base: usize, issues: &mut StartupIssues) {
        BASE.store(base, Release);
        // SAFETY: verify the exact original render job before sending tagged updates.
        match unsafe {
            hook::replace_vtable_slot(
                base,
                a::COMBO_DRAW_SLOT,
                a::COMBO_DRAW,
                draw as *const () as usize,
            )
        } {
            Ok(_) => READY.store(true, Release),
            Err(e) => {
                issues.record(StartupIssue::BlockPanel);
                log!("block panel unavailable: {e}");
            }
        }
    }

    #[derive(Default)]
    pub(crate) struct Panel {
        // Only compare this handle with the current screen. Never dereference it.
        pending: Option<(usize, usize, u32)>,
        busy: [u32; 2],
    }

    fn fight(base: usize) -> Option<usize> {
        // SAFETY: invoked from the game thread using the engine's weak HUD accessor.
        unsafe {
            let gi = read::<usize>(base + a::FG_GAME_INFO_PTR as usize).filter(|v| *v != 0)?;
            let get: unsafe extern "system" fn(usize) -> usize =
                core::mem::transmute(base + a::GET_FIGHT_HUD);
            Some(get(gi)).filter(|v| *v != 0)
        }
    }
    fn queue(base: usize, hud: usize, player: usize, value: u32) {
        // SAFETY: only our checked renderer accepts these UI-only commands.
        unsafe {
            let send: unsafe extern "system" fn(usize, u32, u32) =
                core::mem::transmute(base + a::SET_COMBO_HITS);
            send(hud, u32::from(player == 0), value);
        }
    }
    fn side(hud: usize, player: usize) -> usize {
        hud + if player == 0 { 0x370 } else { 0xdb8 }
    }
    impl Panel {
        pub(crate) fn hide_damage(&self, base: usize) {
            if let Some((hud, player, _)) = self.pending
                && fight(base) == Some(hud)
            {
                queue(base, hud, player, HIDE_DAMAGE);
            }
        }

        pub(crate) fn clear(&mut self, base: usize) {
            if let Some((hud, player, _)) = self.pending.take()
                && fight(base) == Some(hud)
            {
                queue(base, hud, player, CLEAR);
            }
        }
        pub(crate) fn update(
            &mut self,
            base: usize,
            tick: u32,
            value: Option<(usize, i32, Option<u8>)>,
        ) {
            if !READY.load(Acquire) {
                return;
            }
            if self.pending.is_some_and(|(_, p, end)| {
                tick >= end || value.is_some_and(|(other, _, _)| other != p)
            }) {
                self.clear(base);
            }
            let Some(hud) = fight(base) else {
                self.pending = None;
                return;
            };
            for (player, busy) in self.busy.iter_mut().enumerate() {
                // SAFETY: mIsComboDisplayActive belongs to this live HUDSide.
                if unsafe { read::<u32>(side(hud, player) + 0x2d4) } != Some(0) {
                    // The native Finish animation outlives the active flag.
                    *busy = tick.saturating_add(90);
                }
            }
            if let Some((player, delta, damage)) = value {
                if tick < self.busy[player] {
                    return;
                }
                queue(base, hud, player, encode(delta, damage));
                self.pending = Some((
                    hud,
                    player,
                    tick.saturating_add(55 + delta.clamp(0, 30) as u32),
                ));
            }
        }
    }

    #[derive(Copy, Clone)]
    struct Owner {
        hud: usize,
        root: usize,
        hidden: bool,
    }

    thread_local! {static OWNER:Cell<[Option<Owner>;2]>=const{Cell::new([None;2])};}

    extern "system" fn draw(job: usize) {
        let base = BASE.load(Acquire);
        // SAFETY: deferred SetComboHits job contains value, left flag and live
        // UIFightHUD. All movie operations stay on the original Scaleform thread.
        unsafe {
            let original: unsafe extern "system" fn(usize) =
                core::mem::transmute(base + a::COMBO_DRAW as usize);
            let value = read::<u32>(job + 8).unwrap_or_default();
            let player = usize::from(read::<u32>(job + 12) == Some(0));
            let hud = read::<usize>(job + 16).unwrap_or_default();
            let update = decode(value);
            let native = update.is_none() && !matches!(value, CLEAR | HIDE_DAMAGE);
            let mut owners = OWNER.get();
            let owner = owners[player].filter(|o| o.hud == hud);
            if hud == 0 || (owner.is_none() && update.is_none()) {
                if native {
                    original(job);
                }
                return;
            }
            let s = side(hud, player);
            let check: unsafe extern "system" fn(usize) -> usize =
                core::mem::transmute(base + a::CHECK_ELEMENT);
            let root = check(s + 0x2e8);
            let owner = owner.filter(|o| o.root == root);
            if root == 0 || (owner.is_none() && update.is_none()) {
                owners[player] = None;
                OWNER.set(owners);
                if native {
                    original(job);
                }
                return;
            }
            let play: unsafe extern "system" fn(usize, *const i8) =
                core::mem::transmute(base + a::ELEMENT_PLAY);
            let label: unsafe extern "system" fn(usize, *const i8, *const u16) =
                core::mem::transmute(base + a::STATIC_TEXT);
            let localize: unsafe extern "system" fn(*const i8, *const i8) -> *const u16 =
                core::mem::transmute(base + a::MK_STRING);
            let text: unsafe extern "system" fn(usize, *const u16) =
                core::mem::transmute(base + a::ELEMENT_TEXT);
            let hidden = hide_damage_title(value);
            if hidden != owner.is_some_and(|o| o.hidden) {
                let title = if hidden {
                    EMPTY.as_ptr()
                } else {
                    localize(c"Gameplay.Fighting".as_ptr(), c"Damage".as_ptr())
                };
                if !title.is_null() {
                    label(root, c"damageLabel.text".as_ptr(), title);
                }
            }
            if value == HIDE_DAMAGE {
                // A settings change must not replay Start or extend the timer.
                text(s + 0x348, EMPTY.as_ptr());
                owners[player] = Some(Owner { hud, root, hidden });
            } else if let Some((delta, damage)) = update {
                let graph: unsafe extern "system" fn(usize, i32) =
                    core::mem::transmute(base + a::ELEMENT_FRAME);
                if owner.is_none() {
                    let title: Vec<_> = mkx_locale::tr!("Блок", "Block")
                        .encode_utf16()
                        .chain([0])
                        .collect();
                    label(root, c"hitsLabel.text".as_ptr(), title.as_ptr());
                }
                let frames = crate::advantage::row("", Some(delta));
                let amount: Vec<_> = damage
                    .map_or_else(String::new, |n| format!("{n}%"))
                    .encode_utf16()
                    .chain([0])
                    .collect();
                text(s + 0x308, frames.as_ptr());
                text(s + 0x348, amount.as_ptr());
                let [up, down] = graphs(delta);
                graph(s + 0x328, up);
                graph(s + 0x368, down);
                if owner.is_none() {
                    play(s + 0x2e8, c"Start".as_ptr());
                }
                owners[player] = Some(Owner { hud, root, hidden });
            } else {
                play(s + 0x2e8, c"Off".as_ptr());
                let hits = localize(c"Gameplay.Fighting".as_ptr(), c"Hits".as_ptr());
                if !hits.is_null() {
                    label(root, c"hitsLabel.text".as_ptr(), hits);
                }
                owners[player] = None;
            }
            OWNER.set(owners);
            if native {
                original(job);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_hit_counts_never_decode_as_block_labels() {
        for n in 0..=999 {
            assert_eq!(decode(n), None);
        }
        assert_eq!(decode(CLEAR), None);
        for n in -120..=120 {
            for damage in [None, Some(0), Some(7), Some(100)] {
                assert_eq!(decode(encode(n, damage)), Some((n, damage)));
            }
        }
    }
    #[test]
    fn damage_title_follows_the_amount_and_returns_for_native_combos() {
        assert_eq!(decode(HIDE_DAMAGE), None);
        assert!(hide_damage_title(HIDE_DAMAGE));
        assert!(hide_damage_title(encode(-12, None)));
        for value in [encode(2, Some(0)), encode(-4, Some(1)), CLEAR, 2, 13] {
            assert!(!hide_damage_title(value));
        }
    }
    #[test]
    fn sign_selects_one_growing_graph() {
        assert_eq!(graphs(0), [1, 1]);
        assert_eq!(graphs(60), [100, 1]);
        assert_eq!(graphs(-30), [1, 100]);
        for n in 1..=30 {
            assert!(graphs(n)[0] > graphs(n - 1)[0]);
            assert_eq!(graphs(n), [graphs(-n)[1], 1]);
        }
    }
}
