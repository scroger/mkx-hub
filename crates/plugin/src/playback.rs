//! Playing a recording in the game, from memory, and the replay speed.
//!
//! Start (game thread, once the game has loaded and no fight is running): `mActivePlaybackHeader` = our header, the
//! game's recording buffer is filled with the recording, `SetCharacter` ×2 and
//! `SetupMatchPlayback` — what the game's own replay menu does after loading a slot.
//! «Rewatch» after the replay calls `LoadMatchRecordingData` for the active header;
//! that call is replaced so our recording is filled again from memory.
//!
//! Speed (defaults: F5 slower / F6 normal / F7 faster, ×0.25…×4, keys only while a replay
//! plays and the game window is active): on every replayed `TickCounter` the frame
//! deadline is shifted (`CurrentGGPOSlowdown`, positive = wait longer, negative =
//! start the next frame earlier); the simulation step never changes. How fast ×2/×4
//! really goes depends on how many frames per second the PC renders.

use crate::{frame, labels::Labels};
use mkx_game::{addr, calls};
use mkx_log::{StartupIssue, StartupIssues, log};
use mkx_record::{RecInfo, Replay};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

static INSTALLED: AtomicBool = AtomicBool::new(false);
static BASE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_FENCEPOST: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_MENU_START: AtomicUsize = AtomicUsize::new(0);
/// The main menu has been shown in this session: start-up is over. From then on a
/// replay may start from any idle menu, even if fighters are still loaded.
static MENU_REACHED: AtomicBool = AtomicBool::new(false);

/// The recording being played: its header (the game keeps a pointer to it) and data.
struct Current {
    file_key: u64,
    header: Box<[u8; addr::HEADER_SIZE]>,
    data: Vec<u8>,
    labels: Option<Labels>,
    target: Option<crate::plugin::ScoreTarget>,
    frames: u32,
    quitality_armed: bool,
    attempt: Option<mkx_record::match_data::PlaybackRounds>,
}

static CURRENT: Mutex<Option<Current>> = Mutex::new(None);

const SPEEDS: [f64; 5] = [0.25, 0.5, 1.0, 2.0, 4.0];
const NORMAL: usize = 2;
static SPEED: AtomicUsize = AtomicUsize::new(NORMAL);
static WAS_PLAYING: AtomicBool = AtomicBool::new(false);
// MK10 keeps ticking the recorder behind its error dialog. Once the first
// failed check has discarded this attempt, leave the recorder to the game.
static FAILED: AtomicBool = AtomicBool::new(false);
thread_local! { static PRESSES: std::cell::RefCell<crate::speed::Presses> = std::cell::RefCell::default(); }
/// Last replayed tick and the measurement window for the effective speed log.
static TICK: AtomicU32 = AtomicU32::new(0);
thread_local! {
    static MEASURE: std::cell::Cell<Option<(std::time::Instant, u32, usize)>> =
        const { std::cell::Cell::new(None) };
}

/// Installs the rewatch and speed hooks.
pub(crate) fn install(base: usize, issues: &mut StartupIssues) -> Result<(), String> {
    BASE.store(base, Ordering::Relaxed);
    // SAFETY: supported build; the replay paths are not running during start-up.
    unsafe {
        mkx_game::hook::replace_call(base, addr::REWATCH_LOAD, rewatch_load as *const () as usize)
            .map_err(|e| format!("rewatch: {e}"))?;
        let orig = mkx_game::hook::replace_vtable_slot(
            base,
            addr::PLAYBACK_FENCEPOST_SLOT,
            addr::RECORD_FENCEPOST,
            record_fencepost as *const () as usize,
        )
        .map_err(|e| format!("replay speed: {e}"))?;
        ORIGINAL_FENCEPOST.store(orig, Ordering::Relaxed);
        let orig = mkx_game::hook::replace_vtable_slot(
            base,
            addr::MAIN_MENU_START_SLOT,
            addr::MAIN_MENU_START_SCREEN,
            main_menu_start as *const () as usize,
        )
        .map_err(|e| format!("main menu: {e}"))?;
        ORIGINAL_MENU_START.store(orig, Ordering::Relaxed);
        if let Err(e) = mkx_game::hook::replace_call(
            base,
            addr::HUD_SET_PLAYER_NAME,
            set_player_name as *const () as usize,
        ) {
            issues.record(StartupIssue::ReplayNames);
            log!("replay names unavailable: {e}");
        }
    }
    crate::damage::install(base, issues);
    INSTALLED.store(true, Ordering::Release);
    Ok(())
}

/// Gregorian date from Unix seconds (UTC).
fn date(unix: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = unix.div_euclid(86_400);
    let secs = unix.rem_euclid(86_400) as u32;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d, secs / 3600, secs / 60 % 60, secs % 60)
}

/// `MatchRecordingHeader` for a recording of `size` bytes.
fn header(info: &RecInfo, saved: Option<i64>, size: usize) -> Box<[u8; addr::HEADER_SIZE]> {
    let mut h = Box::new([0u8; addr::HEADER_SIZE]);
    let mut put = |off: usize, max: usize, s: &str| {
        let b = s.as_bytes();
        let n = b.len().min(max - 1);
        h[off..off + n].copy_from_slice(&b[..n]);
    };
    put(addr::HDR_P1, 32, &format!("char_{}", info.fighters[0]));
    put(addr::HDR_P2, 32, &format!("char_{}", info.fighters[1]));
    put(addr::HDR_ARENA, 32, &format!("bgnd_{}", info.arena));
    put(addr::HDR_MATCH_NAME, 64, "MKX Hub");
    if let Some(timestamp) = saved {
        let (y, mo, d, hh, mi, ss) = date(timestamp);
        put(
            addr::HDR_DISPLAY_DATE,
            32,
            &format!("{mo:02}.{d:02}.{y}-{hh:02}:{mi:02}:{ss:02}"),
        );
        put(
            addr::HDR_SORT_DATE,
            32,
            &format!("{y}.{mo:02}.{d:02}-{hh:02}.{mi:02}.{ss:02}"),
        );
    }
    put(addr::HDR_VERSION, 32, &info.version);
    h[addr::HDR_BUFFER_SIZE..addr::HDR_BUFFER_SIZE + 4]
        .copy_from_slice(&(size as u32).to_le_bytes());
    h
}

/// Copies `data` into the game's recording buffer with the game's own allocator.
///
/// # Safety
/// Game thread, supported build.
unsafe fn fill_buffer(base: usize, data: &[u8]) {
    type Resize = unsafe extern "system" fn(usize, i32) -> u64;
    let arr = base + addr::RECORDING_BUFFER as usize;
    // SAFETY: address-table functions of the supported build; `arr` is the global TArray.
    unsafe {
        let reserve: Resize = core::mem::transmute(base + addr::TARRAY_RESERVE as usize);
        let add: Resize = core::mem::transmute(base + addr::TARRAY_ADD as usize);
        let n = data.len() as i32;
        reserve(arr, n);
        let num = calls::read::<i32>(arr + 8).unwrap_or(0);
        if n > num {
            add(arr, n - num);
        }
        core::ptr::write_unaligned((arr + 8) as *mut i32, n);
        let dst = calls::read::<usize>(arr).unwrap_or(0);
        if dst != 0 {
            core::ptr::copy_nonoverlapping(data.as_ptr(), dst as *mut u8, data.len());
        }
    }
}

/// Replacement of `LoadMatchRecordingData(pad, header)` in `RestartMatchReplay`.
extern "system" fn rewatch_load(pad: u64, header: u64) -> u64 {
    let base = BASE.load(Ordering::Relaxed);
    if let Ok(mut cur) = CURRENT.lock()
        && let Some(c) = cur.as_mut()
        && c.header.as_ptr() as u64 == header
    {
        // SAFETY: rewatch starts on the game thread for this header.
        c.quitality_armed = unsafe { calls::quitality_clear(base) };
        c.attempt = Some(Default::default());
        FAILED.store(false, Ordering::Relaxed);
        // SAFETY: called by the game on its thread.
        unsafe { fill_buffer(base, &c.data) };
        log!("rewatch: recording filled from memory");
        return 0;
    }
    type Load = unsafe extern "system" fn(u64, u64) -> u64;
    // SAFETY: the original function of the supported build, same ABI.
    unsafe {
        let load: Load = core::mem::transmute(base + addr::REWATCH_LOAD.target as usize);
        load(pad, header)
    }
}

/// `MatchInputPlayback::RecordFencepost` hook: speed on every replayed tick.
extern "system" fn record_fencepost(this: u64, kind: u32, data: u64, size: u32) -> u64 {
    let failed = FAILED.load(Ordering::Relaxed);
    if !failed && kind == addr::EVENT_TICK_COUNTER && data != 0 {
        // SAFETY: the TickCounter event carries a u32 tick.
        TICK.store(
            unsafe { calls::read::<u32>(data as usize) }.unwrap_or(0),
            Ordering::Relaxed,
        );
        let base = BASE.load(Ordering::Relaxed);
        shift_deadline(base, SPEED.load(Ordering::Relaxed));
    }
    type Fence = unsafe extern "system" fn(u64, u32, u64, u32) -> u64;
    // SAFETY: the original vtable entry, same ABI.
    let result = unsafe {
        let f: Fence = core::mem::transmute(ORIGINAL_FENCEPOST.load(Ordering::Relaxed));
        f(this, kind, data, size)
    };
    if failed {
        return result;
    }
    // This callback runs synchronously on the playback thread. Do not retain
    // or dereference a recorder after the engine has detached it.
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: the supported game's global owns this playback instance.
    let error = unsafe {
        if calls::read::<usize>(base + addr::RECORDER_PTR as usize) != Some(this as usize) {
            Some("recorder-detached")
        } else if calls::read::<u32>(this as usize + addr::PLAYBACK_ERROR) != Some(0) {
            Some("game-error")
        } else if kind == addr::EVENT_TICK_COUNTER && data == 0 {
            Some("missing-tick")
        } else {
            None
        }
    };
    if let Some(reason) = error {
        reject_score(reason, kind);
    } else if kind == addr::EVENT_TICK_COUNTER
        && let Ok(mut cur) = CURRENT.lock()
        && let Some(c) = cur.as_mut()
        && let Some(run) = c.attempt.as_mut()
    {
        run.tick(TICK.load(Ordering::Relaxed));
    }
    result
}

fn reject_score(reason: &str, kind: u32) {
    if FAILED.swap(true, Ordering::Relaxed) {
        return;
    }
    let rejected = CURRENT.lock().ok().and_then(|mut slot| {
        let current = slot.as_mut()?;
        Some((current.attempt.take()?.progress(), current.frames))
    });
    if let Some((frame, frames)) = rejected {
        log!(
            "replay result: frames={frame}/{frames} confirmed=false reason={reason} event={kind:#x}"
        );
    }
}

fn owned_header(base: usize, header: usize) -> bool {
    // SAFETY: both callers run on the supported game thread with Current locked.
    unsafe {
        calls::read::<usize>(base + addr::FG_GAME_INFO_PTR as usize)
            .filter(|gi| *gi != 0)
            .and_then(|gi| calls::read::<usize>(gi + addr::FGI_PLAYBACK_HEADER))
            == Some(header)
    }
}

pub(crate) fn round(base: usize, snapshot: Option<&calls::RoundSnapshot>, over: u32, series: u32) {
    #[cfg(feature = "in-game-overlay")]
    crate::lab::set_playing(false);
    if let Ok(mut cur) = CURRENT.lock()
        && let Some(c) = cur.as_mut()
        && let Some(run) = c.attempt.as_mut()
    {
        if owned_header(base, c.header.as_ptr() as usize)
            && let Some(s) = snapshot
            && s.playback_header
            && let Some((side, wins)) = s.confirmed(over, series, &mut c.quitality_armed)
        {
            if s.quitality_started {
                run.observe_quitality(s.number, side, wins);
            } else {
                run.observe(s.number, side, wins, over == 1);
            }
        } else {
            run.invalidate();
        }
    }
}

fn finish_score() {
    if let Ok(mut cur) = CURRENT.lock()
        && let Some(c) = cur.as_mut()
        && let Some(run) = c.attempt.take()
    {
        let frame = run.progress();
        let rounds = run.finish(c.frames);
        log!(
            "replay result: frames={frame}/{} confirmed={}",
            c.frames,
            rounds.is_some()
        );
        if let (Some(target), Some(rounds)) = (c.target.clone(), rounds) {
            crate::plugin::save_score(target, rounds);
        }
    }
}

/// `UIMainMenuScreen::StartScreen` hook: the main menu is on screen.
extern "system" fn main_menu_start(this: u64) -> u64 {
    if !MENU_REACHED.swap(true, Ordering::Relaxed) {
        log!("main menu reached — the game is loaded");
    }
    type Start = unsafe extern "system" fn(u64) -> u64;
    // SAFETY: the original vtable entry, same ABI.
    unsafe {
        let f: Start = core::mem::transmute(ORIGINAL_MENU_START.load(Ordering::Relaxed));
        f(this)
    }
}

/// Whether the game plays a recording back right now.
pub(crate) fn playing(base: usize) -> bool {
    recorder(base).is_some()
}

fn recorder(base: usize) -> Option<usize> {
    // SAFETY: global pointer of the supported build.
    unsafe {
        let rec = calls::read::<usize>(base + addr::RECORDER_PTR as usize)?;
        (calls::read::<usize>(rec)? == base + addr::PLAYBACK_VTABLE as usize).then_some(rec)
    }
}

pub(crate) fn game_window_active() -> bool {
    #[cfg(feature = "in-game-overlay")]
    if crate::overlay::live::active() {
        return false;
    }
    // SAFETY: plain Win32 queries.
    unsafe {
        let w = GetForegroundWindow();
        let mut pid = 0u32;
        GetWindowThreadProcessId(w, &mut pid);
        !w.is_null() && pid == GetCurrentProcessId()
    }
}

/// # Safety
/// Called on the game thread with the supported base and current FG_GAME_INFO.
pub(crate) unsafe fn idle_players(
    base: usize,
    gi: usize,
    playing: bool,
) -> Result<[usize; 2], mkx_ipc::WaitReason> {
    // SAFETY: ready checks the menu latch, pointer and mode before reading players.
    unsafe {
        crate::readiness::ready(
            MENU_REACHED.load(Ordering::Relaxed),
            playing,
            gi,
            |info| calls::read::<i32>(info + addr::FGI_GAME_MODE),
            |info| {
                let used = calls::read::<i32>(base + addr::RECORDING_BUFFER as usize + 8)?;
                if used != 0 {
                    return None;
                }
                calls::read::<[usize; 2]>(info + addr::FGI_PLAYERS)
            },
        )
    }
}

/// Only replace the name for our own active replay. The game supplies its
/// localized variation, UI lifetime and visibility, including on Rewatch.
extern "system" fn set_player_name(
    hud: usize,
    left: u32,
    original: *const u16,
    variation: *const u16,
) {
    type SetName = unsafe extern "system" fn(usize, u32, *const u16, *const u16);
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: this is the original game's call on its thread, with an already
    // validated HUD. SetPlayerName copies both strings before queuing UI work.
    unsafe {
        let set: SetName = core::mem::transmute(base + addr::HUD_SET_PLAYER_NAME.target as usize);
        if playing(base)
            && let Ok(cur) = CURRENT.try_lock()
            && let Some(c) = cur.as_ref()
            && let Some(name) = c.labels.as_ref().and_then(|l| l.for_hud(left))
            && let Some(gi) = calls::read::<usize>(base + addr::FG_GAME_INFO_PTR as usize)
            && gi != 0
            && calls::read::<usize>(gi + addr::FGI_PLAYBACK_HEADER)
                == Some(c.header.as_ptr() as usize)
        {
            set(hud, left, name.as_ptr(), variation);
            log!("replay label applied left={left}");
            return;
        }
        set(hud, left, original, variation);
    }
}

/// Called every frame on the game thread: speed keys during a replay.
// The engine consumes and clears this offset every frame. Never add catch-up
// ticks or modify the simulation step. Replay and practice own separate speeds.
fn shift_deadline(base: usize, index: usize) {
    if index != NORMAL {
        let shift = (1.0 / SPEEDS[index] - 1.0) / 60.0;
        // SAFETY: single game-thread write on a supported build in a validated scene.
        unsafe {
            core::ptr::write_unaligned((base + addr::GGPO_SLOWDOWN as usize) as *mut f64, shift)
        };
    }
}

static IN_PRACTICE: AtomicBool = AtomicBool::new(false);
thread_local! {
    static PRACTICE_SPEED: std::cell::Cell<usize> = const {std::cell::Cell::new(NORMAL)};
    static PRACTICE_KEYS: std::cell::RefCell<crate::speed::Presses> = std::cell::RefCell::default();
}

pub(crate) fn practice(base: usize) -> bool {
    use mkx_game::{addr as a, calls::read};
    if !crate::ipc::is_connected() {
        return false;
    }
    // SAFETY: on the game thread, check the current game object before any
    // mode-specific fields. Do not retain object pointers across frames.
    unsafe {
        let Some(g) = read::<usize>(base + a::FG_GAME_INFO_PTR as usize).filter(|g| *g != 0) else {
            return false;
        };
        let Some(pc) = read::<usize>(base + a::PC_INPUT as usize).filter(|p| *p != 0) else {
            return false;
        };
        read::<usize>(base + a::GAME_INFO_PTR as usize) == Some(g)
            && read::<i32>(g + a::FGI_GAME_MODE) == Some(2)
            && read::<u32>(g + a::GAME_INFO_ONLINE) == Some(0)
            && read::<u32>(base + a::PLAYBACK_RUNNING) == Some(0)
            && read::<u32>(g + a::FGI_GAME_STATE) == Some(a::GS_PLAY)
            && read::<u32>(g + a::PAUSE_FLAGS) == Some(0)
            && read::<u32>(g + a::PAUSE_REQUESTS) == Some(0)
            && read::<u32>(pc + a::STEAM_OVERLAY_ACTIVE) == Some(0)
    }
}

fn practice_frame(base: usize, active: bool) {
    let was = IN_PRACTICE.swap(active, Ordering::Relaxed);
    if !active && !was {
        return;
    }
    let pressed = PRACTICE_KEYS.with_borrow_mut(|keys| {
        keys.poll(active && game_window_active(), |vk| {
            // SAFETY: query only the configured keys while foreground.
            unsafe { GetAsyncKeyState(vk) < 0 }
        })
    }) & 7;
    let old = PRACTICE_SPEED.get();
    let new = if active {
        crate::speed::change(old, pressed)
    } else {
        NORMAL
    };
    if old != new {
        PRACTICE_SPEED.set(new);
        log!("practice speed ×{}", SPEEDS[new]);
    }
    #[cfg(feature = "replay-hud")]
    if pressed != 0 {
        crate::hud::show(mkx_game::badge::Indicator::Speed(new as u8));
    }
    if active {
        shift_deadline(base, new);
    }
}

pub(crate) fn on_frame() {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 {
        return;
    }
    let active = recorder(base);
    let now = active.is_some();
    // Error dialogs can also originate outside RecordFencepost, after the
    // final round. No subsequent tick is guaranteed in that case.
    if let Some(rec) = active
        && !FAILED.load(Ordering::Relaxed)
        // SAFETY: same supported recorder, before yielding to the game.
        && unsafe { calls::read::<u32>(rec + addr::PLAYBACK_ERROR) } != Some(0)
    {
        reject_score("game-error-between-ticks", 0);
    }
    #[cfg(feature = "in-game-overlay")]
    crate::overlay::live::tick();
    practice_frame(base, !now && practice(base));
    let header = || {
        let cur = CURRENT.try_lock().ok()?;
        Some(cur.as_ref()?.header.as_ptr() as usize)
    };
    #[cfg(feature = "in-game-overlay")]
    if crate::lab::enabled() {
        // MKX also starts replays from Recent Matches without a hub-owned file.
        // Frame Lab only observes playback. Score writes and controls keep their
        // own header checks below.
        let valid = now
            && !FAILED.load(Ordering::Relaxed)
            && crate::ipc::is_connected()
            && crate::overlay::live::lab_replay(base);
        crate::lab::set_playing(valid);
    }
    crate::advantage::sample(base, now, header);
    if WAS_PLAYING.swap(now, Ordering::Relaxed) != now {
        if now {
            #[cfg(feature = "replay-hud")]
            show_speed();
            log!("replay started");
            let file_key = CURRENT
                .try_lock()
                .ok()
                .and_then(|cur| {
                    let c = cur.as_ref()?;
                    owned_header(base, c.header.as_ptr() as usize).then_some(c.file_key)
                })
                .unwrap_or(0);
            crate::ipc::send(mkx_ipc::Event::ReplayStarted { file_key });
        } else {
            SPEED.store(NORMAL, Ordering::Relaxed);
            finish_score();
            FAILED.store(false, Ordering::Relaxed);
            log!("replay ended — speed ×1");
            crate::ipc::send(mkx_ipc::Event::ReplayEnded);
        }
    }
    let pressed = PRESSES.with_borrow_mut(|state| {
        state.poll(now && game_window_active(), |vk| {
            // SAFETY: plain Win32 query for a function key or modifier.
            unsafe { GetAsyncKeyState(vk) < 0 }
        })
    });
    #[cfg(feature = "in-game-overlay")]
    let control = if now && crate::overlay::live::active() {
        crate::overlay::panel::take()
    } else {
        0
    };
    #[cfg(not(feature = "in-game-overlay"))]
    let control = 0;
    let pressed = match control {
        6 => crate::speed::PAUSE,
        7 => crate::speed::STEP,
        _ => pressed,
    };
    let paused = crate::pause::on_frame(base, now, pressed, header);
    if now && !paused && !FAILED.load(Ordering::Relaxed) {
        measure_speed();
    } else {
        MEASURE.set(None);
    }
    #[cfg(feature = "in-game-overlay")]
    if now && crate::overlay::live::active() {
        crate::overlay::panel::playback(SPEED.load(Ordering::Relaxed) as u8, paused);
    }
    if pressed & 7 == 0 && !(1..=5).contains(&control) {
        return;
    }
    let old = SPEED.load(Ordering::Relaxed);
    let new = if (1..=5).contains(&control) {
        (control - 1) as usize
    } else {
        crate::speed::change(old, pressed)
    };
    if new != old {
        SPEED.store(new, Ordering::Relaxed);
        log!("replay speed ×{}", SPEEDS[new]);
        crate::ipc::send(mkx_ipc::Event::ReplaySpeed { speed: SPEEDS[new] });
    }
    #[cfg(feature = "replay-hud")]
    show_speed();
}

/// Logs the effective replay speed every 3 s while it is not ×1 (diagnostics:
/// how fast this PC really replays at ×2/×4).
fn measure_speed() {
    let speed = SPEED.load(Ordering::Relaxed);
    if speed == NORMAL {
        MEASURE.set(None);
        return;
    }
    let tick = TICK.load(Ordering::Relaxed);
    let now = std::time::Instant::now();
    // A window must not span a pause, speed change or restarted recording.
    if let Some((t0, k0, previous)) = MEASURE.get()
        && speed == previous
        && tick >= k0
    {
        let seconds = now.duration_since(t0).as_secs_f64();
        if seconds < 3.0 {
            return;
        }
        let real = f64::from(tick - k0) / 60.0 / seconds;
        log!("replay speed: set ×{}, real ×{real:.2}", SPEEDS[speed]);
    }
    MEASURE.set(Some((now, tick, speed)));
}

/// Queue a validated replay once the game has loaded and is outside a fight.
pub(crate) fn start(
    replay: Replay,
    request: u64,
    target: Option<crate::plugin::ScoreTarget>,
    overlay_serial: Option<u64>,
    file_key: u64,
) -> Result<(), String> {
    if !INSTALLED.load(Ordering::Acquire) {
        return Err(mkx_locale::tr!(
            "Плагин не смог включить просмотр. Проверьте журнал плагина.",
            "The plugin could not enable playback. Check the plugin log."
        )
        .into());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let root = exe.ancestors().nth(3).ok_or(mkx_locale::tr!(
        "Не удалось определить папку игры.",
        "Could not determine the game folder."
    ))?;
    replay.check_playback(&root.join("Asset"))?;
    let labels = Labels::new(replay.meta().map(|m| &m.players), replay.local_match());
    let (info, saved, data) = replay.into_playback();
    let hdr = header(&info, saved, data.len());
    let chars = info
        .fighters
        .iter()
        .map(|f| format!("char_{f}\0"))
        .collect::<Vec<_>>();
    let frames = info.frames;
    let mut slot = Some((hdr, data, labels, target));
    let mut waiting = crate::readiness::Waiting::default();
    let mut return_to_main = false;
    #[cfg(feature = "in-game-overlay")]
    let mut first_press = overlay_serial;
    #[cfg(not(feature = "in-game-overlay"))]
    let _ = overlay_serial;
    frame::post(request, move || {
        let base = BASE.load(Ordering::Relaxed);
        // SAFETY: game thread, supported build; reads/calls follow the game's replay menu.
        unsafe {
            let gi = calls::read::<usize>(base + addr::FG_GAME_INFO_PTR as usize).unwrap_or(0);
            use crate::readiness::Menu;
            use mkx_ipc::WaitReason;
            #[cfg(feature = "in-game-overlay")]
            let press = first_press.take();
            let ready = idle_players(base, gi, playing(base)).and_then(|players| {
                let state =
                    calls::read::<u32>(gi + addr::FGI_GAME_STATE).ok_or(WaitReason::Loading)?;
                let online =
                    calls::read::<u32>(gi + addr::GAME_INFO_ONLINE).ok_or(WaitReason::Loading)?;
                match Menu::classify(state, online) {
                    Some(Menu::Online) => {
                        return_to_main = true;
                        #[cfg(feature = "in-game-overlay")]
                        if crate::overlay::live::online::returning(base, request, press) {
                            return Err(WaitReason::Returning);
                        }
                        Err(WaitReason::OnlineMenu)
                    }
                    Some(Menu::Offline) if !return_to_main || state == addr::GS_MAINMENU => {
                        Ok(players)
                    }
                    _ => Err(WaitReason::Loading),
                }
            });
            let [p1, p2] = match ready {
                Ok(players) => players,
                Err(reason) => {
                    if request == 0
                        && let Some(event) = waiting.update(reason, crate::ipc::listener())
                    {
                        log!("replay queued: {reason:?}");
                        crate::ipc::send(event);
                    }
                    return Some(reason);
                }
            };
            let (hdr, data, labels, target) = slot.take()?;
            #[cfg(feature = "in-game-overlay")]
            crate::overlay::live::reset();
            let mut cur = match CURRENT.lock() {
                Ok(c) => c,
                Err(_) => return None,
            };
            *cur = Some(Current {
                file_key,
                header: hdr,
                frames,
                target,
                quitality_armed: calls::quitality_clear(base),
                attempt: Some(Default::default()),
                data,
                labels,
            });
            let c = cur.as_ref().expect("just set");
            FAILED.store(false, Ordering::Relaxed);
            core::ptr::write_unaligned(
                (gi + addr::FGI_PLAYBACK_HEADER) as *mut usize,
                c.header.as_ptr() as usize,
            );
            fill_buffer(base, &c.data);
            drop(cur);
            type SetChar = unsafe extern "system" fn(usize, *const u8) -> u64;
            type Setup = unsafe extern "system" fn(usize) -> u64;
            let set_char: SetChar = core::mem::transmute(base + addr::SET_CHARACTER as usize);
            let setup: Setup = core::mem::transmute(base + addr::SETUP_MATCH_PLAYBACK as usize);
            set_char(p1, chars[0].as_ptr());
            set_char(p2, chars[1].as_ptr());
            setup(base + addr::RECORDING_BUFFER as usize);
            log!("replay starting");
        }
        None
    })
}

#[cfg(feature = "replay-hud")]
pub(crate) fn hud_active() -> bool {
    WAS_PLAYING.load(Ordering::Relaxed) || IN_PRACTICE.load(Ordering::Relaxed)
}

#[cfg(feature = "replay-hud")]
pub(crate) fn show_speed() {
    crate::hud::show(mkx_game::badge::Indicator::Speed(
        SPEED.load(Ordering::Relaxed) as u8,
    ));
}

#[cfg(test)]
mod tests {
    #[test]
    fn late_error_discards_even_a_complete_attempt_once() {
        use super::*;
        let mut run = mkx_record::match_data::PlaybackRounds::default();
        run.tick(1);
        run.observe(1, 1, [1, 0], false);
        run.tick(2);
        run.observe(2, 1, [2, 0], true);
        run.tick(3);
        *CURRENT.lock().unwrap() = Some(Current {
            file_key: 0,
            header: Box::new([0; addr::HEADER_SIZE]),
            data: Vec::new(),
            labels: None,
            target: None,
            frames: 4,
            quitality_armed: true,
            attempt: Some(run),
        });
        reject_score("game-error", 0xff0006);
        assert!(FAILED.load(Ordering::Relaxed));
        assert!(CURRENT.lock().unwrap().as_ref().unwrap().attempt.is_none());
        // Further callbacks must not attempt to take the mutex again.
        reject_score("game-error", 0xff0005);
        finish_score();
        CURRENT.lock().unwrap().take();
        FAILED.store(false, Ordering::Relaxed);
    }

    #[test]
    fn unix_to_date() {
        assert_eq!(super::date(0), (1970, 1, 1, 0, 0, 0));
        assert_eq!(super::date(1_796_840_699), (2026, 12, 9, 18, 24, 59));
    }
}
