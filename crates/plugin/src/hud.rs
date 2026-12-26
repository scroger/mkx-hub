//! Short replay notifications, separate from the interactive overlay.
use mkx_game::{
    addr,
    badge::{Badge, Indicator},
    hook,
    hud::{Renderer, Shaders},
};
use mkx_log::{StartupIssue, StartupIssues, log};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

// One writer on the game thread. Publish the entire value at once to Present.
const GENERATION: u64 = 1 << 33;
static MESSAGE: AtomicU64 = AtomicU64::new(0);
static SHADERS: OnceLock<Shaders> = OnceLock::new();
#[derive(Default)]
struct Display {
    flash: crate::fade::Flash,
    renderer: Renderer,
    frame: Option<(u32, Badge)>,
}

thread_local! {
    static DISPLAY: std::cell::RefCell<Display> = std::cell::RefCell::default();
}

pub(crate) fn show(indicator: Indicator) {
    let previous = MESSAGE.load(Ordering::Relaxed) / GENERATION;
    let next = (previous + 1).wrapping_mul(GENERATION).max(GENERATION);
    MESSAGE.store(next | indicator.code(), Ordering::Release);
}

#[cfg(feature = "in-game-overlay")]
thread_local! {
    static PANEL_RENDERER: std::cell::RefCell<mkx_game::hud::panel::PanelRenderer> = std::cell::RefCell::default();
}

static BADGES: OnceLock<Vec<Badge>> = OnceLock::new();

static LAST: AtomicU64 = AtomicU64::new(0);

pub(crate) fn install(base: usize, issues: &mut StartupIssues) {
    let Some(badges) = (0..5)
        .map(Indicator::Speed)
        .chain([Indicator::Pause])
        .map(Badge::render)
        .collect::<Option<Vec<_>>>()
    else {
        issues.record(StartupIssue::Indicators);
        log!("Replay HUD disabled: could not prepare replay indicators");
        return;
    };
    let Some(shaders) = Shaders::compile() else {
        issues.record(StartupIssue::Shaders);
        log!("Replay HUD disabled: shaders unavailable");
        return;
    };
    if SHADERS.set(shaders).is_err() || BADGES.set(badges).is_err() {
        return;
    }
    #[cfg(feature = "in-game-overlay")]
    crate::overlay::panel::start();
    // SAFETY: installed at supported game startup with the other callbacks,
    // before the main viewport starts presenting. The call target is checked.
    match unsafe { hook::redirect_call(base, addr::VIEWPORT_PRESENT, on_present) } {
        Ok(()) => {
            log!("Replay HUD ready for replay");
            #[cfg(feature = "in-game-overlay")]
            crate::overlay::live::install(base, issues);
        }
        Err(e) => {
            issues.record(StartupIssue::Present);
            log!("Replay HUD unavailable: {e}");
        }
    }
}

unsafe fn swap_chain(viewport: u64) -> *mut core::ffi::c_void {
    // SAFETY: the supported engine supplies a live FD3D11Viewport as this.
    // Present owns the immediate context here. Borrow the same chain used
    // by the original method, without retaining anything across a resize.
    unsafe {
        (viewport as *const u8)
            .add(addr::VIEWPORT_CHAIN)
            .cast::<*mut core::ffi::c_void>()
            .read()
    }
}

static GRAPHICS_REQUEST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub(crate) fn request_graphics() {
    GRAPHICS_REQUEST.store(true, Ordering::Relaxed);
}

extern "system" fn on_present(viewport: u64, _: u64, _: u64, _: u64) {
    #[cfg(feature = "in-game-overlay")]
    if viewport != 0 && crate::overlay::live::needs_mode() {
        // SAFETY: query DXGI on the thread that owns this live viewport.
        let windowed = unsafe { mkx_game::hud::windowed(swap_chain(viewport)) };
        request_graphics();
        crate::overlay::live::report_mode(windowed == Some(true));
    }
    // Take one snapshot per connection or explicit display mode check.
    if viewport != 0
        && GRAPHICS_REQUEST.load(Ordering::Relaxed)
        && GRAPHICS_REQUEST.swap(false, Ordering::Relaxed)
    {
        // SAFETY: this is the current viewport on its presentation thread.
        if let Some(g) = unsafe { mkx_game::hud::graphics(swap_chain(viewport)) } {
            mkx_log::environment::graphics(g.vendor, g.device, g.driver, g.windowed);
            crate::ipc::try_graphics(mkx_ipc::Event::Graphics {
                vendor: g.vendor,
                device: g.device,
                driver: g.driver,
                windowed: g.windowed,
            });
        }
    }
    #[cfg(feature = "in-game-overlay")]
    let open = crate::overlay::live::visible();
    #[cfg(not(feature = "in-game-overlay"))]
    let open = false;
    if (!open && !crate::playback::hud_active()) || !crate::ipc::is_connected() {
        return;
    }
    let (Some(badges), Some(shaders)) = (BADGES.get(), SHADERS.get()) else {
        return;
    };
    if viewport == 0 {
        return;
    }
    #[cfg(feature = "in-game-overlay")]
    if !open && let Some(data) = crate::lab::packet() {
        PANEL_RENDERER.with_borrow_mut(|renderer| {
            // SAFETY: this is the current viewport on the presentation thread.
            unsafe { renderer.paint(swap_chain(viewport), &data, 0) };
        });
    }
    #[cfg(feature = "in-game-overlay")]
    if open {
        let Some((epoch, packet)) = crate::overlay::panel::packet() else {
            return;
        };
        PANEL_RENDERER.with_borrow_mut(|renderer| {
            // SAFETY: the engine owns the viewport and immediate context until Present returns.
            if let Some(frame) = unsafe { renderer.paint(swap_chain(viewport), &packet, 0) }
                && crate::overlay::panel::painted(epoch, frame)
            {
                crate::overlay::live::painted();
            }
        });
        return;
    }
    DISPLAY.with_borrow_mut(
        |Display {
             flash,
             renderer,
             frame,
         }| {
            let message = MESSAGE.load(Ordering::Acquire);
            let key = message % GENERATION;
            let alpha = flash.opacity(message, std::time::Instant::now());
            if alpha <= 0. {
                return;
            }
            let Some(indicator) = Indicator::from_code(key) else {
                return;
            };
            let badge = if let Indicator::Frame(tick) = indicator {
                if !matches!(frame, Some((n, _)) if *n == tick) {
                    *frame = Badge::render(indicator).map(|b| (tick, b));
                }
                frame.as_ref().map(|(_, b)| b)
            } else {
                badges.get(key as usize)
            };
            let Some(badge) = badge else { return };
            // SAFETY: the owner is the active viewport for this callback.
            let chain = unsafe { swap_chain(viewport) };
            // SAFETY: the chain is borrowed from the live viewport above.
            let frame = unsafe { renderer.paint(chain, shaders, badge, key, alpha) };
            if let Some(frame) = frame {
                let (w, h) = frame.screen;
                let size = (u64::from(w) << 32) | u64::from(h);
                if LAST.load(Ordering::Relaxed) != size {
                    LAST.store(size, Ordering::Relaxed);
                    log!("Replay HUD: replay frame {w}x{h}");
                }
            } else if LAST.load(Ordering::Relaxed) != u64::MAX {
                LAST.store(u64::MAX, Ordering::Relaxed);
                log!("Replay HUD: back buffer unavailable or unsupported");
            }
        },
    );
}
