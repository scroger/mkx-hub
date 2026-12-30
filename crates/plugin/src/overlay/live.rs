//! Input ownership for the archive and replay controls.
//! No global hotkeys, device registrations, controller reassignment or file IO.
pub(crate) mod online;
use super::panel::{self, Input};
use super::{Action, Devices, Owner, Scene, Shortcut};
use crate::{ipc, playback, readiness};
use mkx_game::{addr as a, calls::read, hook};
use mkx_log::{StartupIssue, StartupIssues, log};
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicU8, AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows_sys::Win32::UI::Input::{
    GetRawInputData, RAWINPUT, RAWINPUTHEADER, RID_INPUT, RIM_TYPEKEYBOARD, RIM_TYPEMOUSE,
};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const SUBCLASS: usize = 1;
static BASE: AtomicUsize = AtomicUsize::new(0);
static VISIBLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static PAINTS: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, Copy)]
struct Panel {
    owner: Owner,
    last_paint: Instant,
    paints: u32,
}

thread_local! {
    static STICK: RefCell<super::Stick> = RefCell::default();
    static HELP: RefCell<Shortcut> = RefCell::default();
    static KEY: RefCell<Shortcut> = RefCell::default();
    static PANEL: Cell<Option<Panel>> = const { Cell::new(None) };
    static DEVICES: RefCell<Devices> = RefCell::default();
    static TAIL: Cell<Option<Owner>> = const { Cell::new(None) };
}

static HELP_KEY: AtomicU8 = AtomicU8::new(1);
static BINDING: AtomicU8 = AtomicU8::new(u8::MAX);

pub(crate) fn disconnect() {
    BINDING.store(u8::MAX, Ordering::Release);
}

const WINDOW: u8 = 16;
pub(crate) fn help_number() -> u8 {
    HELP_KEY.load(Ordering::Acquire)
}

pub(crate) fn configure(settings: mkx_ipc::OverlaySettings) {
    let settings = crate::lab::original().map_or(settings, |l| l.overlay(settings));
    HELP_KEY.store(settings.help.clamp(1, 12), Ordering::Release);
    BINDING.store(
        settings.digit | if settings.disabled { WINDOW } else { 0 },
        Ordering::Release,
    );
}

// Probe once per request. Never bring a desktop window over an exclusive game.
static MODE: AtomicU8 = AtomicU8::new(0);
thread_local! {
    static FALLBACK: Cell<Option<(Owner, Instant, bool)>>=const{Cell::new(None)};
}
pub(crate) fn needs_mode() -> bool {
    MODE.load(Ordering::Acquire) == 1
}
pub(crate) fn report_mode(windowed: bool) {
    let _ = MODE.compare_exchange(
        1,
        if windowed { 2 } else { 3 },
        Ordering::AcqRel,
        Ordering::Relaxed,
    );
}
fn request_window(owner: Owner) {
    if owner.scene == Scene::Practice || owner.scene.browsing_only() {
        return;
    }
    STICK.with_borrow_mut(super::Stick::release);
    FALLBACK.set(Some((owner, Instant::now(), false)));
    MODE.store(1, Ordering::Release);
}
fn window_event(open: bool) {
    ipc::send(mkx_ipc::Event::OverlayWindow {
        game_pid: std::process::id(),
        open,
    });
}
fn clear_window() {
    if let Some((_, _, sent)) = FALLBACK.take() {
        MODE.store(0, Ordering::Release);
        if sent {
            window_event(false);
        }
    }
}
fn handle_window(base: usize) -> bool {
    let Some((expected, start, sent)) = FALLBACK.get() else {
        return false;
    };
    if ipc::listener() != expected.listener
        || !ipc::is_connected()
        || scene(base) != Some(expected.scene)
    {
        clear_window();
        return false;
    }
    let launcher = ipc::LAUNCHER_PID.load(Ordering::Acquire);
    // SAFETY: only query the foreground PID. The grant targets the connected launcher.
    unsafe {
        let hwnd = GetForegroundWindow();
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if sent && launcher != 0 && pid == launcher {
            return true;
        }
        if hwnd as usize != expected.window
            || start.elapsed() > Duration::from_secs(1)
            || launcher == 0
        {
            clear_window();
            return false;
        }
        if !sent {
            match MODE.load(Ordering::Acquire) {
                2 => {
                    AllowSetForegroundWindow(launcher);
                    FALLBACK.set(Some((expected, start, true)));
                    window_event(true);
                }
                3 => {
                    log!("Overlay window unavailable in exclusive or unknown mode");
                    clear_window();
                }
                _ => {}
            }
        }
    }
    true
}

pub(crate) fn install(base: usize, issues: &mut StartupIssues) {
    BASE.store(base, Ordering::Release);
    // SAFETY: supported executable at startup. The sole call site is checked
    // and the replacement matches the original two-argument member function.
    match unsafe { hook::replace_call(base, a::MENU_BUTTONS, buttons as *const () as usize) } {
        Ok(()) => {
            log!("Overlay input ready");
            // SAFETY: same supported image, active UIController argument and bool result.
            if let Err(e) = unsafe {
                hook::replace_call(
                    base,
                    a::CHECK_MENU_BUTTONS,
                    online::dispatch as *const () as usize,
                )
            } {
                log!("Online menu return unavailable: {e}");
            } else {
                // SAFETY: the supported script input adapter calls Input with a pad and switch.
                if let Err(e) = unsafe {
                    hook::replace_call(
                        base,
                        a::SCRIPT_BUTTON,
                        online::script_button as *const () as usize,
                    )
                } {
                    log!("Online menu final step unavailable: {e}");
                }
            }
        }
        Err(e) => {
            BASE.store(0, Ordering::Release);
            issues.record(StartupIssue::OverlayInput);
            log!("Overlay input unavailable: {e}");
        }
    }
}

pub(crate) fn visible() -> bool {
    VISIBLE.load(Ordering::Acquire)
}

pub(crate) fn painted() {
    PAINTS.fetch_add(1, Ordering::Release);
}

pub(crate) fn active() -> bool {
    PANEL.get().is_some()
}

fn passive_scene(state: u32, online: u32, demo: bool, mode: i32) -> Option<Scene> {
    match (state, online) {
        (a::GS_ATTRACT, 0) => Some(Scene::Demo),
        // The game briefly reports GS_INIT on both edges of an attract
        // fight. Only bridge that frame when IsDemoFight and mode agree.
        (a::GS_INIT, 0) if demo && mode == 0 => Some(Scene::Demo),
        (a::GS_LOADING_FIGHT | a::GS_PLAY, 0) if demo => Some(Scene::Demo),
        (a::GS_PLAY, 0 | 1) if !demo && mode >= 0 && mode != 2 => Some(Scene::Fight),
        _ => None,
    }
}

/// Never infer "menu" from the mere absence of a replay. Recheck the
/// recorder, the scene and Steam focus before consuming a device event.
pub(crate) fn lab_replay(base: usize) -> bool {
    matches!(scene(base), Some(Scene::Replay))
}

fn scene(base: usize) -> Option<Scene> {
    // SAFETY: only called on the supported game's own UI thread after startup.
    unsafe {
        let pc = read::<usize>(base + a::PC_INPUT as usize).filter(|p| *p != 0)?;
        if read::<u32>(pc + a::STEAM_OVERLAY_ACTIVE)? != 0 {
            return None;
        }
        let game = read::<usize>(base + a::FG_GAME_INFO_PTR as usize).filter(|p| *p != 0)?;
        let online = read::<u32>(game + a::GAME_INFO_ONLINE)?;
        let state = read::<u32>(game + a::FGI_GAME_STATE)?;
        if playback::playing(base) {
            return (online == 0
                && state == a::GS_PLAY
                && read::<usize>(base + a::GAME_INFO_PTR as usize)? == game
                && read::<u32>(base + a::PLAYBACK_RUNNING)? == 1
                && read::<usize>(game + a::FGI_PLAYBACK_HEADER)? != 0)
                .then_some(Scene::Replay);
        }
        if state == a::GS_PLAY && playback::practice(base) {
            return Some(Scene::Practice);
        }
        if matches!(
            state,
            a::GS_INIT | a::GS_PLAY | a::GS_ATTRACT | a::GS_LOADING_FIGHT
        ) {
            if read::<usize>(base + a::GAME_INFO_PTR as usize)? != game
                || read::<u32>(base + a::PLAYBACK_RUNNING)? != 0
            {
                return None;
            }
            return passive_scene(
                state,
                online,
                read::<u32>(game + a::GAME_INFO_DEMO_FLAGS)? & 1 != 0,
                read::<i32>(game + a::FGI_GAME_MODE)?,
            );
        }
        let menu = readiness::Menu::classify(state, online)?;
        playback::idle_players(base, game, false).ok()?;
        match menu {
            readiness::Menu::Offline => Some(Scene::Menu),
            readiness::Menu::Online => (read::<usize>(base + a::GAME_INFO_PTR as usize)? == game
                && read::<u32>(base + a::PLAYBACK_RUNNING)? == 0
                && read::<usize>(game + a::FGI_PLAYBACK_HEADER)? == 0)
                .then_some(Scene::OnlineMenu),
        }
    }
}

fn owner(base: usize) -> Option<Owner> {
    if base == 0 || !ipc::is_connected() {
        return None;
    }
    let scene = scene(base)?;
    // SAFETY: query only the foreground window. Never subclass another
    // thread's window, even one belonging to the game.
    let window = unsafe {
        let hwnd = GetForegroundWindow();
        let mut pid = 0;
        if hwnd.is_null()
            || GetWindowThreadProcessId(hwnd, &mut pid) != GetCurrentThreadId()
            || pid != GetCurrentProcessId()
            || IsIconic(hwnd) != 0
            || !GetWindow(hwnd, GW_OWNER).is_null()
        {
            return None;
        }
        hwnd as usize
    };
    let current = Owner {
        window,
        scene,
        listener: ipc::listener(),
    };
    // A window message or the pad poll can see the transition before tick.
    // Invalidate queued input and controls before letting the worker redraw.
    if let Some(mut panel) = PANEL.get()
        && panel.owner.continues(current)
    {
        if !panel::transition(scene) {
            return None;
        }
        panel.owner = current;
        panel.last_paint = Instant::now();
        PANEL.set(Some(panel));
    }
    Some(current)
}

fn discard_tail() {
    TAIL.set(None);
    DEVICES.set(Devices::default());
}

fn close(reason: &str, drain: bool) {
    if let Some(panel) = PANEL.take() {
        online::clear();
        VISIBLE.store(false, Ordering::Release);
        panel::close();
        // SAFETY: identical window, thread, subclass ID and callback as open.
        unsafe {
            RemoveWindowSubclass(panel.owner.window as HWND, Some(window_proc), SUBCLASS);
        }
        if drain && DEVICES.with_borrow(Devices::draining) {
            TAIL.set(Some(panel.owner));
        } else {
            discard_tail();
        }
        log!("Overlay input closed: {reason}");
    } else if !drain {
        discard_tail();
    }
}

pub(crate) fn reset() {
    clear_window();
    close("context", false);
    STICK.with_borrow_mut(super::Stick::release);
    HELP.set(Shortcut::default());
    KEY.set(Shortcut::default());
}

pub(crate) fn tick() {
    let base = BASE.load(Ordering::Acquire);
    if base == 0 {
        return;
    }
    if handle_window(base) {
        return;
    }
    let config = BINDING.load(Ordering::Acquire);
    let binding = config & 15;
    if config & WINDOW != 0 && active() {
        close("disabled", true);
    }
    if binding > 9 {
        STICK.with_borrow_mut(super::Stick::release);
        close("disabled", true);
        HELP.set(Shortcut::default());
        KEY.set(Shortcut::default());
        return;
    }
    let current = owner(base);
    let pressed = KEY.with_borrow_mut(|key| {
        key.pressed(current, binding, |vk| {
            // SAFETY: configured shortcut only, while this thread owns the foreground menu.
            unsafe { GetAsyncKeyState(vk) < 0 }
        })
    });
    let help = HELP.with_borrow_mut(|key| {
        key.pressed(
            current.filter(|o| config & WINDOW == 0 && !o.scene.browsing_only()),
            15 + HELP_KEY.load(Ordering::Acquire),
            |vk| {
                // SAFETY: query only the assigned key and modifiers in the active game.
                unsafe { GetAsyncKeyState(vk) < 0 }
            },
        )
    });
    let stick = STICK.with_borrow_mut(|s| s.pressed(current.filter(|_| config & WINDOW == 0)));
    let pressed = (pressed || stick)
        && !matches!(
            current,
            Some(Owner {
                scene: Scene::Practice,
                ..
            })
        );
    if TAIL.get().is_some_and(|tail| Some(tail) != current) {
        discard_tail();
    }
    if let Some(mut panel) = PANEL.get() {
        if current != Some(panel.owner) {
            reset();
            return;
        }
        if help {
            panel::post(Input::Help);
        }
        if pressed {
            close("shortcut", true);
            return;
        }
        let now = Instant::now();
        let paints = PAINTS.load(Ordering::Acquire);
        if panel.paints != paints {
            panel.paints = paints;
            panel.last_paint = now;
        }
        if now.duration_since(panel.last_paint)
            > Duration::from_millis(if panel.owner.scene == Scene::Demo {
                5000
            } else {
                500
            })
        {
            close("no display", false);
            request_window(panel.owner);
            return;
        }
        if panel::exiting() {
            close("dismissed", true);
            return;
        }
        PANEL.set(Some(panel));
    } else if let Some(owner) = current.filter(|_| pressed || help) {
        if config & WINDOW != 0 {
            request_window(owner);
            return;
        }
        // SAFETY: foreground top-level window on its owning thread, no user pointer.
        if unsafe { SetWindowSubclass(owner.window as HWND, Some(window_proc), SUBCLASS, 0) } == 0 {
            log!("Overlay input unavailable on this window");
            request_window(owner);
            return;
        }
        discard_tail();
        let now = Instant::now();
        PANEL.set(Some(Panel {
            owner,
            last_paint: now,
            paints: PAINTS.load(Ordering::Acquire),
        }));
        if !panel::open(owner.scene, help) {
            reset();
            request_window(owner);
            return;
        }
        VISIBLE.store(true, Ordering::Release);
        log!("Overlay input opened: {:?}", owner.scene);
    }
}

/// The launcher may switch to its desktop window after the last tick.
/// Check the binding at input time as well, before consuming any button.
fn input_owner(base: usize) -> Option<Owner> {
    super::input_owner(BINDING.load(Ordering::Acquire), || owner(base))
}

fn queue(action: Action) {
    panel::post(Input::Key(action));
}

fn is_gamepad(base: usize, vtable: Option<usize>) -> bool {
    matches!(
        vtable.and_then(|table| table.checked_sub(base)),
        Some(a::XINPUT_DEVICE_VTABLE | a::DINPUT_DEVICE_VTABLE)
    )
}

extern "system" fn buttons(pad: usize, device: usize) -> u32 {
    let base = BASE.load(Ordering::Acquire);
    // SAFETY: this is the game's call, with the original this and device.
    let bits = unsafe {
        let original: unsafe extern "system" fn(usize, usize) -> u32 =
            core::mem::transmute(base + a::MENU_BUTTONS.target as usize);
        original(pad, device)
    };
    if FALLBACK.get().is_some_and(|(_, _, sent)| sent) && handle_window(base) {
        return 0;
    }
    let offset = pad.wrapping_sub(base + a::GAMEPADS as usize);
    if !offset.is_multiple_of(a::GAMEPAD_SIZE) || offset / a::GAMEPAD_SIZE >= 8 {
        return bits;
    }
    // A held RS and an open panel need the same foreground and scene check.
    // Read it at most once for this poll. The closed, idle path needs neither
    // the binding nor the scene.
    let mut snapshot = None;
    let mut current = || *snapshot.get_or_insert_with(|| input_owner(base));
    let gamepad = || {
        // SAFETY: this call receives a live InputDevice const&. Read only
        // its vtable pointer during the call, never retaining the device.
        is_gamepad(base, unsafe { read::<usize>(device) })
    };
    let filtered = STICK.with_borrow_mut(|stick| {
        stick.poll_device(offset / a::GAMEPAD_SIZE, bits, gamepad, &mut current)
    });
    let open = PANEL.get();
    let Some(expected) = open.map(|p| p.owner).or(TAIL.get()) else {
        return filtered;
    };
    let active = current();
    if active != Some(expected) && !active.is_some_and(|o| expected.continues(o) && open.is_some())
    {
        reset();
        return bits;
    }
    let (result, action) = DEVICES
        .with_borrow_mut(|pads| pads.route(offset / a::GAMEPAD_SIZE, filtered, open.is_some()));
    // MK10 may map the opening digit to a menu button on the next poll.
    // Drain that edge, while still recording the held state of each pad.
    if let Some(action) = action
        && {
            let digit = BINDING.load(Ordering::Acquire) & 15;
            // SAFETY: query only our currently configured key on the UI thread.
            digit <= 9 && unsafe { GetAsyncKeyState(0x30 + i32::from(digit)) >= 0 }
        }
    {
        queue(action);
    }
    if open.is_none() && !DEVICES.with_borrow(Devices::draining) {
        discard_tail();
    }
    result
}

// Raw keyboard releases still reach the game to clear keys held on entry.
// Leave device notifications, HID reports and system shortcuts to the owner.
fn consume_raw(l: LPARAM) -> bool {
    let mut raw = RAWINPUT::default();
    let mut size = size_of::<RAWINPUT>() as u32;
    // SAFETY: valid WM_INPUT packet and fixed, correctly aligned buffer.
    unsafe {
        let read = GetRawInputData(
            l as _,
            RID_INPUT,
            (&raw mut raw).cast(),
            &mut size,
            size_of::<RAWINPUTHEADER>() as u32,
        );
        if read == u32::MAX || read < size_of::<RAWINPUTHEADER>() as u32 {
            return false;
        }
        match raw.header.dwType {
            RIM_TYPEKEYBOARD => raw.data.keyboard.Flags & RI_KEY_BREAK as u16 == 0,
            RIM_TYPEMOUSE => true,
            _ => false,
        }
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    // SAFETY: forwarded synchronously, inside the subclass callback.
    let pass = || unsafe { DefSubclassProc(hwnd, message, w, l) };
    let Some(panel) = PANEL.get().filter(|p| p.owner.window == hwnd as usize) else {
        return pass();
    };
    if matches!(message, WM_KILLFOCUS | WM_NCDESTROY | WM_CLOSE)
        || (message == WM_ACTIVATEAPP && w == 0)
    {
        reset();
        return pass();
    }
    if !matches!(
        message,
        WM_KEYDOWN | WM_CHAR | WM_DEADCHAR | WM_INPUT | WM_MOUSEFIRST..=WM_MOUSELAST
    ) {
        return pass();
    }
    let current = input_owner(BASE.load(Ordering::Acquire));
    if current != Some(panel.owner) && !current.is_some_and(|o| panel.owner.continues(o)) {
        reset();
        return pass();
    }
    match message {
        WM_INPUT if consume_raw(l) => {
            // SAFETY: default processing frees the foreground raw-input packet.
            return unsafe { DefWindowProcW(hwnd, message, w, l) };
        }
        WM_INPUT => return pass(),
        WM_KEYDOWN if l & (1 << 30) == 0 => match w {
            0x21 => queue(Action::Columns(false)),
            0x22 => queue(Action::Columns(true)),
            0x25 => queue(Action::Left),
            0x26 => queue(Action::Up),
            0x27 => queue(Action::Right),
            0x28 => queue(Action::Down),
            0x0d => queue(Action::Accept),
            0x1b => queue(Action::Dismiss),
            _ => {}
        },
        WM_CHAR => {
            if let Some(c) = char::from_u32(w as u32) {
                panel::post(Input::Char(c));
            }
        }
        WM_MOUSEWHEEL => {
            panel::post(Input::Scroll(((w >> 16) as i16) < 0));
        }
        WM_MOUSEMOVE | WM_LBUTTONDOWN => {
            let mut size = windows_sys::Win32::Foundation::RECT::default();
            // SAFETY: own live window and valid output storage.
            if unsafe { GetClientRect(hwnd, &mut size) } != 0 && size.right > 0 && size.bottom > 0 {
                panel::pointer(
                    l as i16 as f32 / size.right as f32,
                    (l >> 16) as i16 as f32 / size.bottom as f32,
                    message == WM_LBUTTONDOWN,
                );
            }
        }
        WM_RBUTTONDOWN => queue(Action::Dismiss),
        WM_XBUTTONDOWN | WM_XBUTTONUP | WM_XBUTTONDBLCLK => return 1,
        _ => {}
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_known_controller_devices_can_generate_a_stick_shortcut() {
        let base = 0x0001_4000_0000;
        assert!(is_gamepad(base, Some(base + a::XINPUT_DEVICE_VTABLE)));
        assert!(is_gamepad(base, Some(base + a::DINPUT_DEVICE_VTABLE)));
        // KeyboardInputDevice, unknown class, null pointer, no device.
        for table in [Some(base + 0x026f_b618), Some(base + 1), Some(0), None] {
            assert!(!is_gamepad(base, table));
        }
    }

    #[test]
    fn idle_demo_uses_the_same_panel_through_load_and_return() {
        for (state, demo) in [
            (a::GS_ATTRACT, false),
            (a::GS_ATTRACT, true),
            (a::GS_INIT, true),
            (a::GS_LOADING_FIGHT, true),
            (a::GS_PLAY, true),
            (a::GS_INIT, true),
            (a::GS_ATTRACT, false),
        ] {
            assert_eq!(passive_scene(state, 0, demo, 0), Some(Scene::Demo));
        }
        for (online, demo, mode) in [(0, false, 0), (0, true, 1), (0, true, -1), (1, true, 0)] {
            assert_eq!(passive_scene(a::GS_INIT, online, demo, mode), None);
        }
    }

    #[test]
    fn passive_browsing_requires_confirmed_play_or_an_offline_demo() {
        assert_eq!(
            passive_scene(a::GS_ATTRACT, 0, false, -1),
            Some(Scene::Demo)
        );
        assert_eq!(
            passive_scene(a::GS_LOADING_FIGHT, 0, true, -1),
            Some(Scene::Demo)
        );
        assert_eq!(passive_scene(a::GS_PLAY, 0, true, 1), Some(Scene::Demo));
        for online in [0, 1] {
            assert_eq!(
                passive_scene(a::GS_PLAY, online, false, 1),
                Some(Scene::Fight)
            );
            assert_eq!(passive_scene(a::GS_PLAY, online, false, 2), None);
            assert_eq!(passive_scene(a::GS_PLAY, online, false, -1), None);
            assert_eq!(passive_scene(a::GS_LOADING_FIGHT, online, false, 1), None);
        }
        assert_eq!(passive_scene(a::GS_ATTRACT, 1, false, -1), None);
        assert_eq!(passive_scene(a::GS_PLAY, 1, true, 1), None);
        assert_eq!(passive_scene(a::GS_PLAY, 2, false, 1), None);
    }
}
