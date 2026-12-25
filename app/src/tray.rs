//! Notification icon owned by a hidden top-level window on the UI thread.
//! A message-only window would miss the shell's TaskbarCreated broadcast.
use crate::ui::MainWindow;
use std::cell::{Cell, RefCell};
use std::ptr::{null, null_mut};
use std::rc::{Rc, Weak};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Shell::{
            NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIN_SELECT,
            NOTIFYICONDATAW, Shell_NotifyIconW,
        },
        WindowsAndMessaging::*,
    },
};
use windows_sys::w;

const ICON_EVENT: u32 = WM_APP + 1;
const OPEN: usize = 1;
const PLAY: usize = 2;
const EXIT: usize = 3;
const BUG: usize = 4;
const IDEA: usize = 5;

pub(super) struct Tray {
    icon: NOTIFYICONDATAW,
    created: u32,
    active: Cell<bool>,
    ui: slint::Weak<MainWindow>,
}

thread_local! {
    static CURRENT: RefCell<Weak<Tray>> = RefCell::default();
}

fn icon() -> HICON {
    // SAFETY: group 1 is linked into this module. Without LR_SHARED we
    // own the handle and release it after removing the notification icon.
    unsafe {
        LoadImageW(
            GetModuleHandleW(null()),
            std::ptr::without_provenance(1),
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_DEFAULTCOLOR,
        )
    }
}

fn can_play(ui: &MainWindow) -> bool {
    ui.get_can_play_game()
}

impl Tray {
    pub(super) fn install(ui: slint::Weak<MainWindow>) -> Option<Rc<Self>> {
        let name: Vec<_> = mkx_ipc::DESKTOP_WINDOW.encode_utf16().chain([0]).collect();
        // SAFETY: terminated class name, static callback on the UI thread.
        let (window, created) = unsafe {
            let class = WNDCLASSW {
                hInstance: GetModuleHandleW(null()),
                lpfnWndProc: Some(window_proc),
                lpszClassName: name.as_ptr(),
                ..Default::default()
            };
            let created = RegisterWindowMessageW(w!("TaskbarCreated"));
            if created == 0 || RegisterClassW(&class) == 0 {
                return None;
            }
            (
                CreateWindowExW(
                    WS_EX_TOOLWINDOW,
                    class.lpszClassName,
                    w!("MKX Hub"),
                    WS_POPUP,
                    0,
                    0,
                    0,
                    0,
                    null_mut(),
                    null_mut(),
                    class.hInstance,
                    null(),
                ),
                created,
            )
        };
        if window.is_null() {
            return None;
        }
        let mut icon = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: window,
            uID: 1,
            uFlags: NIF_ICON | NIF_TIP | NIF_MESSAGE,
            uCallbackMessage: ICON_EVENT,
            hIcon: icon(),
            ..Default::default()
        };
        for (dst, src) in icon.szTip.iter_mut().zip("MKX Hub".encode_utf16()) {
            *dst = src;
        }
        let tray = Rc::new(Self {
            icon,
            created,
            active: Cell::new(false),
            ui,
        });
        if tray.icon.hIcon.is_null() || !tray.register() {
            return None;
        }
        CURRENT.with(|state| state.replace(Rc::downgrade(&tray)));
        Some(tray)
    }

    fn register(&self) -> bool {
        // SAFETY: the owner window and icon are alive for the lifetime of self.
        let ok = unsafe {
            Shell_NotifyIconW(NIM_ADD, &self.icon) != 0
                || Shell_NotifyIconW(NIM_MODIFY, &self.icon) != 0
        };
        self.active.set(ok);
        ok
    }

    pub(super) fn active(&self) -> bool {
        self.active.get()
    }

    fn command(&self, id: usize) {
        let _ = self.ui.upgrade_in_event_loop(move |ui| match id {
            OPEN => super::app::reveal(&ui),
            PLAY => {
                super::app::reveal(&ui);
                if can_play(&ui) {
                    if ui.get_mods_restored() {
                        ui.invoke_review_mods();
                    } else {
                        ui.invoke_play_game();
                    }
                }
            }
            BUG => ui.invoke_feedback(crate::ui::FeedbackAction::Bug),
            IDEA => ui.invoke_feedback(crate::ui::FeedbackAction::Idea),
            EXIT => ui.invoke_exit_launcher(),
            _ => {}
        });
    }

    fn menu(&self) {
        let hwnd = self.icon.hWnd;
        let mut pos = POINT::default();
        let play_flags = if self.ui.upgrade().as_ref().is_some_and(can_play) {
            MF_STRING
        } else {
            MF_STRING | MF_GRAYED
        };
        // SAFETY: the menu is local to this invocation and all labels are static.
        // TrackPopupMenu delivers WM_COMMAND to our own UI thread.
        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return;
            }
            AppendMenuW(
                menu,
                MF_STRING,
                OPEN,
                if mkx_locale::english() {
                    w!("Open")
                } else {
                    w!("Открыть")
                },
            );
            AppendMenuW(
                menu,
                play_flags,
                PLAY,
                if mkx_locale::english() {
                    w!("Launch game")
                } else {
                    w!("Запустить игру")
                },
            );
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            AppendMenuW(
                menu,
                MF_STRING,
                BUG,
                if mkx_locale::english() {
                    w!("Report a bug")
                } else {
                    w!("Сообщить об ошибке")
                },
            );
            AppendMenuW(
                menu,
                MF_STRING,
                IDEA,
                if mkx_locale::english() {
                    w!("Suggest an improvement")
                } else {
                    w!("Предложить улучшение")
                },
            );
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            AppendMenuW(
                menu,
                MF_STRING,
                EXIT,
                if mkx_locale::english() {
                    w!("Exit")
                } else {
                    w!("Выход")
                },
            );
            SetMenuDefaultItem(menu, OPEN as u32, 0);
            GetCursorPos(&mut pos);
            let previous = GetForegroundWindow();
            let thread = GetWindowThreadProcessId(hwnd, null_mut());
            let restore = thread != 0
                && !previous.is_null()
                && previous != hwnd
                && GetWindowThreadProcessId(previous, null_mut()) == thread;
            SetForegroundWindow(hwnd);
            TrackPopupMenu(menu, TPM_RIGHTBUTTON, pos.x, pos.y, 0, hwnd, null());
            PostMessageW(hwnd, WM_NULL, 0, 0);
            DestroyMenu(menu);
            // The hidden tray owner can retain focus even after Escape. The menu
            // pumps messages, so recheck ownership and visibility before returning.
            if restore
                && GetForegroundWindow() == hwnd
                && GetWindowThreadProcessId(previous, null_mut()) == thread
                && IsWindowVisible(previous) != 0
                && IsIconic(previous) == 0
            {
                SetForegroundWindow(previous);
            }
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        // SAFETY: exclusive ownership, remove shell reference before destroying resources.
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &self.icon);
            if !self.icon.hIcon.is_null() {
                DestroyIcon(self.icon.hIcon);
            }
            DestroyWindow(self.icon.hWnd);
        }
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // Release the TLS borrow before entering a nested native menu loop.
    if let Some(tray) = CURRENT.with(|state| state.borrow().upgrade()) {
        match msg {
            ICON_EVENT => match l as u32 {
                WM_LBUTTONUP | NIN_SELECT => tray.command(OPEN),
                WM_RBUTTONUP | WM_CONTEXTMENU => tray.menu(),
                _ => {}
            },
            mkx_ipc::PLUGIN_READY => {
                let _ = tray.ui.upgrade_in_event_loop(|ui| ui.invoke_refresh_game());
            }
            WM_COMMAND => tray.command(w),
            WM_CLOSE => tray.command(EXIT),
            m if m == tray.created => {
                if !tray.register() {
                    tray.command(OPEN);
                }
            }
            // SAFETY: pass the original parameters through to Windows.
            _ => return unsafe { DefWindowProcW(hwnd, msg, w, l) },
        }
        return 0;
    }
    // SAFETY: during creation and destruction Windows handles default processing.
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}
