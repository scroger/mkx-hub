//! Restore the main window on an explicit playback request.
use windows_sys::Win32::Foundation::{HWND, LPARAM};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GetForegroundWindow, GetWindow, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, SW_RESTORE, SetForegroundWindow, ShowWindow,
};
use windows_sys::core::BOOL;

struct Find {
    pid: u32,
    hwnd: HWND,
}

unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: lparam is the &mut Find passed to EnumWindows below.
    let f = unsafe { &mut *(lparam as *mut Find) };
    let mut pid = 0u32;
    // SAFETY: plain Win32 queries on a window handle from EnumWindows.
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    // SAFETY: plain Win32 query on a window handle from EnumWindows.
    let visible = unsafe { IsWindowVisible(hwnd) != 0 && GetWindow(hwnd, GW_OWNER).is_null() };
    if pid == f.pid && visible {
        f.hwnd = hwnd;
        return 0;
    }
    1
}

/// Brings the game window to the front (restoring it if minimised).
pub fn focus_game(pid: u32) {
    let mut f = Find {
        pid,
        hwnd: core::ptr::null_mut(),
    };
    // SAFETY: the callback only touches `f` for the duration of the call.
    unsafe {
        EnumWindows(Some(enum_cb), &mut f as *mut Find as LPARAM);
        if f.hwnd.is_null() {
            return;
        }
        if IsIconic(f.hwnd) != 0 {
            ShowWindow(f.hwnd, SW_RESTORE);
        }
        if GetForegroundWindow() != f.hwnd {
            SetForegroundWindow(f.hwnd);
        }
    }
}

#[test]
#[ignore = "requires an interactive Windows desktop"]
fn restore_minimized_window() {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, SW_MINIMIZE, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
    };
    use windows_sys::core::w;
    // SAFETY: the predefined STATIC class needs no registration. All window
    // operations, including destruction, run on the creating thread.
    unsafe {
        let hwnd = CreateWindowExW(
            0,
            w!("STATIC"),
            w!("MKX Hub window test"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            80,
            80,
            320,
            160,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        );
        assert!(!hwnd.is_null());
        ShowWindow(hwnd, SW_MINIMIZE);
        assert_ne!(IsIconic(hwnd), 0);
        focus_game(0);
        assert_ne!(IsIconic(hwnd), 0);
        focus_game(std::process::id());
        let restored = IsIconic(hwnd) == 0;
        let active = GetForegroundWindow() == hwnd;
        DestroyWindow(hwnd);
        assert!(restored);
        assert!(active);
    }
}
