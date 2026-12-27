//! Wait only for the first visible page. File launches, tray startup and
//! update recovery keep their own activation and error handling.
use crate::ui::{MainWindow, Section, SplashWindow};
use slint::winit_030::{
    EventResult, WinitWindowAccessor,
    winit::{
        dpi::PhysicalPosition,
        event::WindowEvent,
        platform::windows::WindowExtWindows,
        raw_window_handle::{HasWindowHandle, RawWindowHandle},
        window::{Window, WindowButtons},
    },
};
use slint::{ComponentHandle, Timer};
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

// Allow a first scan after moving a library, but never block on a stalled disk.
const LIMIT: Duration = Duration::from_secs(4);

struct Splash {
    window: SplashWindow,
    drawn: Rc<Cell<bool>>,
}

fn can_reveal(elapsed: Duration, ready: bool, drawn: bool, limit: Duration) -> bool {
    elapsed >= limit || (ready && drawn)
}

fn center(window: &Window) {
    let Some(monitor) = window
        .current_monitor()
        .or_else(|| window.primary_monitor())
    else {
        return;
    };
    let origin = monitor.position();
    let screen = monitor.size();
    let size = window.outer_size();
    let x = origin.x + screen.width.saturating_sub(size.width) as i32 / 2;
    let y = origin.y + screen.height.saturating_sub(size.height) as i32 / 2;
    window.set_outer_position(PhysicalPosition::new(x, y));
}

// Only the transient window ignores the standard minimize command. Keep
// Alt+F4, shutdown, accessibility and all normal hub messages untouched.
fn configure(native: &Window) {
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        UI::{
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::{
                GWL_STYLE, GetWindowLongW, SC_MINIMIZE, SetWindowLongW, WM_NCDESTROY,
                WM_SYSCOMMAND, WS_MAXIMIZEBOX, WS_MINIMIZEBOX,
            },
        },
    };
    unsafe extern "system" fn splash_proc(
        hwnd: HWND,
        message: u32,
        w: WPARAM,
        l: LPARAM,
        id: usize,
        _: usize,
    ) -> LRESULT {
        if message == WM_SYSCOMMAND && w & 0xfff0 == SC_MINIMIZE as usize {
            return 0;
        }
        // SAFETY: This callback is registered only on this UI thread and
        // stores no pointers. Windows owns the window during dispatch.
        unsafe {
            if message == WM_NCDESTROY {
                RemoveWindowSubclass(hwnd, Some(splash_proc), id);
            }
            DefSubclassProc(hwnd, message, w, l)
        }
    }

    native.set_enabled_buttons(WindowButtons::CLOSE);
    native.set_skip_taskbar(true);
    center(native);
    if let Ok(handle) = native.window_handle()
        && let RawWindowHandle::Win32(raw) = handle.as_raw()
    {
        let hwnd = raw.hwnd.get() as HWND;
        // SAFETY: The HWND is borrowed from the current thread's live splash.
        unsafe {
            SetWindowSubclass(hwnd, Some(splash_proc), 1, 0);
            let style = GetWindowLongW(hwnd, GWL_STYLE);
            if style != 0 {
                SetWindowLongW(
                    hwnd,
                    GWL_STYLE,
                    style & !((WS_MINIMIZEBOX | WS_MAXIMIZEBOX) as i32),
                );
            }
        }
    }
}

fn show_splash(ui: &MainWindow) -> Result<Splash, slint::PlatformError> {
    let window = SplashWindow::new()?;
    window.set_english(mkx_locale::english());
    window.set_identity(super::about::identity(mkx_archive::art::about::choice()));
    window.set_dragon(ui.get_dragon());
    window.window().on_close_requested(|| {
        let _ = slint::quit_event_loop();
        slint::CloseRequestResponse::HideWindow
    });
    let drawn = Rc::new(Cell::new(false));
    let painted = drawn.clone();
    let main = ui.as_weak();
    let loader = window.as_weak();
    window.window().on_winit_window_event(move |host, event| {
        match event {
            WindowEvent::RedrawRequested if !painted.replace(true) => {
                host.with_winit_window(configure);
                // Fix the logo at the first paint. Late artwork must not move the title.
                if let (Some(splash), Some(ui)) = (loader.upgrade(), main.upgrade()) {
                    splash.set_dragon(ui.get_dragon());
                }
            }
            WindowEvent::Resized(size) if size.width > 0 && size.height > 0 => {
                host.with_winit_window(center);
            }
            _ => {}
        }
        EventResult::Propagate
    });
    window.show()?;
    window.window().with_winit_window(center);
    Ok(Splash { window, drawn })
}

pub(super) fn start(ui: &MainWindow, limit: Option<Duration>) {
    let started = Instant::now();
    let splash = show_splash(ui).ok();
    let weak = ui.as_weak();
    // Give the event loop its first paint even when the main window is ready.
    Timer::single_shot(Duration::ZERO, move || {
        tick(weak, started, splash, limit.unwrap_or(LIMIT))
    });
}

fn tick(weak: slint::Weak<MainWindow>, started: Instant, splash: Option<Splash>, limit: Duration) {
    let Some(ui) = weak.upgrade() else { return };
    let ready = ui.get_mod_dialog()
        || ui.get_section() != Section::Game
        || (!ui.get_preparing() && (!ui.get_game_found() || ui.get_home_ready()));
    let drawn = splash.as_ref().is_none_or(|s| s.drawn.get());
    // Tray commands and file handoff may already have activated this window.
    if !ui.window().is_visible() {
        if !can_reveal(started.elapsed(), ready, drawn, limit) {
            Timer::single_shot(Duration::from_millis(12), move || {
                tick(weak, started, splash, limit)
            });
            return;
        }
        mkx_log::log!(
            "opening ready={ready} ms={} splash={}",
            started.elapsed().as_millis(),
            splash.is_some() && drawn
        );
        if ui.show().is_err() {
            mkx_log::log!("opening main window failed");
            let _ = slint::quit_event_loop();
        }
    }
    if let Some(s) = splash {
        let _ = s.window.hide();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn first_paint_precedes_even_an_instant_start_without_a_minimum_delay() {
        assert!(!can_reveal(Duration::ZERO, true, false, LIMIT));
        assert!(can_reveal(Duration::ZERO, true, true, LIMIT));
        assert!(!can_reveal(Duration::ZERO, false, true, LIMIT));
        assert!(can_reveal(LIMIT, false, true, LIMIT));
        assert!(can_reveal(LIMIT, true, false, LIMIT));
    }
}
