//! Native practice/replay text. Leave the input history and the game's options alone.
use mkx_game::{addr, calls::read, hook};
use mkx_log::{StartupIssue, StartupIssues, log};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed};

static BASE: AtomicUsize = AtomicUsize::new(0);
static AVAILABLE: AtomicBool = AtomicBool::new(false);
static BACKDROP_AVAILABLE: AtomicBool = AtomicBool::new(false);
static BACKDROP: AtomicBool = AtomicBool::new(false);
static ACTIVE: AtomicBool = AtomicBool::new(false);
static PRACTICE_EPOCH: AtomicU32 = AtomicU32::new(0);
static RESET_AVAILABLE: AtomicBool = AtomicBool::new(false);

pub(crate) fn practice_epoch() -> Option<u32> {
    RESET_AVAILABLE
        .load(Relaxed)
        .then(|| PRACTICE_EPOCH.load(Relaxed))
}

extern "system" fn reset_hud(camera: u32) {
    // SAFETY: this checked call site passes a single unsigned argument.
    // Forward it unchanged and leave all HUD work to the game thread.
    unsafe {
        let reset: unsafe extern "system" fn(u32) =
            core::mem::transmute(BASE.load(Relaxed) + addr::PRACTICE_RESET.target as usize);
        reset(camera);
    }
    PRACTICE_EPOCH.fetch_add(1, Relaxed);
}

pub(crate) fn install(base: usize, issues: &mut StartupIssues) {
    BASE.store(base, Relaxed);
    crate::combo::install(base, issues);
    // SAFETY: each site is checked against the supported game's original target.
    unsafe {
        match hook::replace_call(base, addr::PRACTICE_RESET, reset_hud as *const () as usize) {
            Ok(()) => RESET_AVAILABLE.store(true, Relaxed),
            Err(e) => {
                issues.record(StartupIssue::PracticeReset);
                log!("practice frame data unavailable: {e}");
            }
        }
        if let Err(e) = hook::replace_call(base, addr::NOTIFY_HIT, notify_hit as *const () as usize)
        {
            issues.record(StartupIssue::Reaction);
            log!("reaction attribution unavailable: {e}");
        }
        match hook::replace_call(base, addr::DAMAGE_POPUP, popup as *const () as usize) {
            Ok(()) => AVAILABLE.store(true, Relaxed),
            Err(e) => {
                issues.record(StartupIssue::DamageRow);
                log!("damage row unavailable: {e}");
            }
        }
        if let Err(e) = hook::replace_vtable_slot(
            base,
            addr::DAMAGE_TEXT_SLOT,
            addr::DAMAGE_TEXT_DRAW,
            draw as *const () as usize,
        ) {
            issues.record(StartupIssue::Backdrop);
            log!("number backdrop unavailable: {e}");
        } else {
            BACKDROP_AVAILABLE.store(true, Relaxed);
        }
    }
}

extern "system" fn notify_hit(game: usize, victim: usize, blocked: u32, reaction: usize) {
    let base = BASE.load(Relaxed);
    // SAFETY: the checked ApplyDamage call supplies a live ReactionInfo on
    // this thread. Forward the original notification exactly once.
    unsafe {
        let original: unsafe extern "system" fn(usize, usize, u32, usize) =
            core::mem::transmute(base + addr::NOTIFY_HIT.target as usize);
        crate::advantage::observe_reaction(base, game, victim, blocked, reaction);
        original(game, victim, blocked, reaction);
    }
}

pub(crate) fn active(value: bool) {
    ACTIVE.store(value, Relaxed);
}

pub(crate) fn tracks_cells() -> bool {
    AVAILABLE.load(Relaxed)
}

pub(crate) fn restore_backdrop(visible: bool) {
    // Later key rebinds must not undo a toggle still in the IPC queue.
    static INITIAL: std::sync::Once = std::sync::Once::new();
    INITIAL.call_once(|| BACKDROP.store(visible, Relaxed));
}

pub(crate) fn backdrop() -> bool {
    BACKDROP.load(Relaxed)
}

pub(crate) fn toggle_backdrop() -> Option<bool> {
    BACKDROP_AVAILABLE
        .load(Relaxed)
        .then(|| !BACKDROP.fetch_xor(true, Relaxed))
}

extern "system" fn popup(kind: i32, object: usize, text: *const i8) {
    let active = ACTIVE.load(Relaxed);
    // SAFETY: original DisplayDamage call, same arguments and ABI.
    unsafe {
        let show: unsafe extern "system" fn(i32, usize, *const i8) =
            core::mem::transmute(BASE.load(Relaxed) + addr::ADD_DAMAGE_TEXT);
        if active {
            crate::advantage::popup(BASE.load(Relaxed), kind, object, text, show);
        } else {
            show(kind, object, text);
        }
    }
}

#[derive(Clone, Copy)]
struct Saved {
    field: usize,
    doc: usize,
    rect: [f32; 4],
    background: u32,
}

thread_local! {
    static SAVED: std::cell::RefCell<[Option<Saved>; 10]> = const { std::cell::RefCell::new([None; 10]) };
}

extern "system" fn draw(job: usize) {
    let base = BASE.load(Relaxed);
    // SAFETY: this is the supported build's deferred damage-text job on
    // Scaleform's own thread. The caller retains the job until we return.
    unsafe {
        let original: unsafe extern "system" fn(usize) =
            core::mem::transmute(base + addr::DAMAGE_TEXT_DRAW as usize);
        original(job);
        let Some(index) = read::<u32>(job + 0x10).filter(|i| *i < 10) else {
            return;
        };
        let index = index as usize;
        let numeric = ACTIVE.load(Relaxed)
            && read::<i32>(job + 0x20).is_some_and(|n| {
                (2..=100).contains(&n)
                    && read::<usize>(job + 0x18).is_some_and(|ptr| {
                        ptr != 0
                            && crate::advantage::is_row(core::slice::from_raw_parts(
                                ptr as *const u16,
                                n as usize,
                            ))
                    })
            });
        if !numeric && !SAVED.with_borrow(|saved| saved[index].is_some()) {
            return;
        }
        let Some(screen) = read::<usize>(job + 8).filter(|s| *s != 0) else {
            return;
        };
        let check: unsafe extern "system" fn(usize) -> usize =
            core::mem::transmute(base + addr::CHECK_TEXT_ITEM);
        let item = check(screen + 0x1d0 + index * 32);
        if item == 0 {
            return;
        }
        let Some(field) = field_for_item(base, item) else {
            return;
        };
        let Some(doc) = read::<usize>(field + 0xe0).filter(|p| *p != 0) else {
            return;
        };
        let saved = SAVED.with_borrow_mut(|saved| {
            let cell = &mut saved[index];
            if cell.is_some_and(|s| s.field != field || s.doc != doc) {
                *cell = None;
            }
            if numeric {
                if cell.is_none() {
                    *cell = Some(Saved {
                        field,
                        doc,
                        rect: read(doc + 0xb0)?,
                        background: read(doc + 0x13c)?,
                    });
                }
                *cell
            } else {
                cell.take()
            }
        });
        if let Some(saved) = saved {
            let set_rect: unsafe extern "system" fn(usize, *const [f32; 4]) =
                core::mem::transmute(base + addr::TEXT_VIEW_RECT);
            let set_background: unsafe extern "system" fn(usize, *const u32) =
                core::mem::transmute(base + addr::TEXT_BACKGROUND);
            let mut rect = saved.rect;
            let mut color = saved.background;
            if numeric {
                let width: unsafe extern "system" fn(usize) -> f32 =
                    core::mem::transmute(base + addr::TEXT_WIDTH);
                // Fit both compact values and localized contact rows. Units are twips.
                // Measure at full width first. Otherwise Scaleform wraps the
                // suffix onto a clipped second line before reporting the width.
                rect[2] = rect[0] + 12000.0;
                set_rect(doc, &rect);
                let measured = width(doc);
                if (100.0..=11800.0).contains(&measured) {
                    rect[2] = rect[0] + measured + 180.0;
                    if BACKDROP.load(Relaxed) {
                        color = 0xa010131a;
                    }
                }
            }
            set_rect(doc, &rect);
            set_background(field, &color);
        }
    }
}

unsafe fn field_for_item(base: usize, item: usize) -> Option<usize> {
    // SAFETY: checked UITextItem. Follow the same display-object branch
    // as UITextItem::setText and AS3ValueObjectInterface::SetText.
    unsafe {
        let wrapper = read::<usize>(item + 0x28).filter(|p| *p != 0)?;
        if read::<u32>(wrapper + 0x18)? & 0x8f != 10 {
            return None;
        }
        let interface = read::<usize>(wrapper + 0x10)?;
        if read::<usize>(interface)? != base + addr::AS3_VALUE_INTERFACE {
            return None;
        }
        let instance = read::<usize>(wrapper + 0x20).filter(|p| *p != 0)?;
        let field = read::<usize>(instance + 0x60)?;
        (read::<usize>(field)? == base + addr::TEXT_FIELD_VTABLE).then_some(field)
    }
}
