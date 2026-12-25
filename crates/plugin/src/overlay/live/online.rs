//! Only act at MK10's own active-controller button dispatch. A Back callback
//! can suspend its game fiber, so never retain a lock or use a pointer afterwards.
use super::*;
use std::cell::Cell;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Screen {
    Room,
    Rooms,
    Online,
}

impl Screen {
    fn next(self) -> Option<Self> {
        match self {
            Self::Room => Some(Self::Rooms),
            Self::Rooms => Some(Self::Online),
            Self::Online => None,
        }
    }
}

#[derive(Clone, Copy)]
struct Return {
    request: u64,
    owner: Owner,
    next: Option<Screen>,
    last: Option<Screen>,
    started: Instant,
}

impl Return {
    fn advance(&mut self, current: Option<Screen>) -> Option<bool> {
        let screen = current?;
        if self.last == Some(screen) {
            return Some(false);
        }
        if self.next != Some(screen) {
            return None;
        }
        self.last = current;
        self.next = screen.next();
        Some(true)
    }
}

thread_local! {
    static ROOT: Cell<Option<(usize, Instant)>> = const { Cell::new(None) };
    static SCREEN: Cell<Option<Screen>> = const { Cell::new(None) };
    static ROUTE: Cell<Option<Return>> = const { Cell::new(None) };
}

pub(super) fn clear() {
    ROOT.set(None);
    SCREEN.set(None);
    ROUTE.set(None);
}

pub(crate) fn returning(base: usize, request: u64, serial: Option<u64>) -> bool {
    if let Some(serial) = serial
        && request != 0
        && let Some(panel) = PANEL.get()
        && panel.owner.scene == Scene::OnlineMenu
        && let Some(screen) = SCREEN.get()
        && panel::take_exit(serial)
    {
        ROUTE.set(Some(Return {
            request,
            owner: panel.owner,
            next: Some(screen),
            last: None,
            started: Instant::now(),
        }));
    }
    let Some(route) = ROUTE.get() else {
        return false;
    };
    if request == route.request
        && route.started.elapsed() < Duration::from_secs(10)
        && owner(base) == Some(route.owner)
    {
        return true;
    }
    clear();
    false
}

// Match both the screen class and the embedded active controller. A prompt
// or challenge uses a different controller even when GS_ONLINE stays set.
unsafe fn back(base: usize, controller: usize) -> Option<(Screen, usize, usize)> {
    // SAFETY: RunController owns the current controller, its screen and its
    // registered button array until dispatch. Use only known native callbacks.
    unsafe {
        let screen = read::<usize>(controller + 8).filter(|p| *p != 0)?;
        let class = read::<usize>(screen)?.checked_sub(base)?;
        let (step, button, callback) = match (class, controller.checked_sub(screen)?) {
            (a::CHAT_SCREEN, 0xc70) => (Screen::Room, 0x680, a::LEAVE_ROOM),
            (a::CHAT_SCREEN, 0xa00) => (Screen::Rooms, 0x680, a::LEAVE_ROOMS),
            _ => return None,
        };
        if read::<u8>(controller + 0x28)? != 0
            || read::<u8>(screen + 0xc8)? != 0
            || read::<usize>(controller + 0x20)? != 0
        {
            return None;
        }
        let count = read::<i32>(controller + 0x88)?;
        let handlers = read::<usize>(controller + 0x80).filter(|p| *p != 0)?;
        if !(1..=32).contains(&count) {
            return None;
        }
        for i in 0..count as usize {
            let item = read::<[usize; 3]>(handlers + 24 * i)?;
            if item == [screen + button, base + callback, screen]
                && read::<u8>(screen + button + 0x18)? != 0
            {
                return Some((step, screen, base + callback));
            }
        }
        None
    }
}

fn should_exit(base: usize, current: Option<Screen>) -> bool {
    if SCREEN.get() != current {
        log!("Online menu controller: {current:?}");
        SCREEN.set(current);
    }
    let Some(mut route) = ROUTE.get() else {
        return false;
    };
    if route.started.elapsed() >= Duration::from_secs(10)
        || owner(base) != Some(route.owner)
        || !crate::frame::return_pending(route.request)
    {
        clear();
        return false;
    }
    let Some(advance) = route.advance(current) else {
        clear();
        return false;
    };
    if advance {
        ROUTE.set(Some(route));
        log!("Replay: leaving {:?}", route.last);
    }
    advance
}

fn panel_online() -> bool {
    PANEL
        .get()
        .is_some_and(|p| p.owner.scene == Scene::OnlineMenu)
}

// The online menu is a MainMenu.mko submenu. The C++ online panel is a
// separate matchmaking sidebar. Only the submenu's custom input poll followed
// by MainMenuLoop's Cancel check for the same pad can take this last step.
const ONLINE_INPUT: u32 = 0x603f_68a6;
const MAIN_LOOP: u32 = 0x20a5_c895;

fn root_step(function: u32, button: u32, pad: usize, now: Instant) -> Option<Screen> {
    match (function, button) {
        (ONLINE_INPUT, 4) => ROOT.set(Some((pad, now))),
        (MAIN_LOOP, 0x80) => {
            if let Some((device, seen)) = ROOT.take()
                && pad == device
                && now.saturating_duration_since(seen) < Duration::from_millis(150)
            {
                return Some(Screen::Online);
            }
        }
        _ => {}
    }
    None
}

pub(super) extern "system" fn script_button(pad: usize, button: u32) -> u32 {
    let base = BASE.load(Ordering::Acquire);
    // SAFETY: called from the running VM's native input adapter. The current
    // function belongs to this invocation. Never retain script pointers.
    unsafe {
        let original: unsafe extern "system" fn(usize, u32) -> u32 =
            core::mem::transmute(base + a::SCRIPT_BUTTON.target as usize);
        let edge = original(pad, button);
        if matches!(button, 4 | 0x80)
            && pad != 0
            && panel_online()
            && let Some(vm) = read::<usize>(base + a::ACTIVE_VM).filter(|v| *v != 0)
            && let Some(function) = read::<usize>(vm + a::VM_FUNCTION).filter(|v| *v != 0)
            && let Some(hash) = read::<u32>(function + a::FUNCTION_NAME_HASH)
            && root_step(hash, button, pad, Instant::now()).is_some()
            && should_exit(base, Some(Screen::Online))
        {
            return 1;
        }
        edge
    }
}

pub(super) extern "system" fn dispatch(controller: usize) -> bool {
    let base = BASE.load(Ordering::Acquire);
    // SAFETY: checked RunController call, same ABI. Dispatch exactly once.
    unsafe {
        if panel_online() {
            ROOT.set(None);
            let action = back(base, controller);
            if should_exit(base, action.map(|a| a.0))
                && let Some((_, screen, address)) = action
            {
                let run: unsafe extern "system" fn(usize) = core::mem::transmute(address);
                run(screen);
                return true;
            }
        }
        let original: unsafe extern "system" fn(usize) -> bool =
            core::mem::transmute(base + a::CHECK_MENU_BUTTONS.target as usize);
        original(controller)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_online_submenu_can_supply_the_next_main_loop_cancel() {
        let now = Instant::now();
        for (hash, pad, elapsed, allowed) in [
            (0, 1, 0, false),
            (ONLINE_INPUT, 2, 0, false),
            (ONLINE_INPUT, 1, 200, false),
            (ONLINE_INPUT, 1, 17, true),
        ] {
            clear();
            assert_eq!(root_step(hash, 4, 1, now), None);
            let t = now + Duration::from_millis(elapsed);
            assert_eq!(
                root_step(MAIN_LOOP, 0x80, pad, t),
                allowed.then_some(Screen::Online)
            );
            assert_eq!(root_step(MAIN_LOOP, 0x80, pad, t), None);
        }
    }

    #[test]
    fn only_the_expected_screen_can_go_back_once() {
        use Screen::*;
        let mut path = Return {
            request: 1,
            owner: Owner {
                scene: Scene::OnlineMenu,
                listener: 1,
                window: 2,
            },
            next: Some(Room),
            last: None,
            started: Instant::now(),
        };
        assert_eq!(path.advance(None), None);
        assert_eq!(path.advance(Some(Online)), None);
        for step in [Room, Rooms, Online] {
            assert_eq!(path.advance(Some(step)), Some(true));
            assert_eq!(path.advance(Some(step)), Some(false));
        }
        assert_eq!(path.advance(Some(Rooms)), None);
    }
}
