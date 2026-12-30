//! Network imports of the one supported Steam build of MK10.exe.
//! No other module is modified. Never chain into an unknown replacement.
use super::{lookup, open_request, resolve};
use mkx_game::version::STEAM_FINAL;
use std::sync::atomic::{AtomicUsize, Ordering};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
use windows_sys::Win32::System::Memory::{PAGE_READWRITE, VirtualProtect};

const OPEN: usize = 0x025b_8390;
const LOOKUP: usize = 0x025b_8428;
const RESOLVE: usize = 0x025b_84c8;
const LEN: usize = RESOLVE - OPEN + size_of::<usize>();
const _: () = {
    assert!(OPEN.is_multiple_of(8) && LOOKUP.is_multiple_of(8) && RESOLVE.is_multiple_of(8));
    assert!(OPEN / 4096 == RESOLVE / 4096 && OPEN + LEN <= STEAM_FINAL.id.size_of_image as usize);
};

/// # Safety
/// Caller verified the exact image on disk and in memory before startup.
pub(super) unsafe fn enable(base: usize) -> bool {
    // SAFETY: the two libraries are regular imports of the verified image.
    // These names are constants and there is no dynamic library loading.
    let originals = unsafe {
        let web = GetModuleHandleA(c"winhttp.dll".as_ptr().cast());
        let ws = GetModuleHandleA(c"ws2_32.dll".as_ptr().cast());
        if web.is_null() || ws.is_null() {
            return false;
        }
        let (Some(a), Some(b), Some(c)) = (
            GetProcAddress(web, c"WinHttpOpenRequest".as_ptr().cast()),
            GetProcAddress(ws, c"gethostbyname".as_ptr().cast()),
            GetProcAddress(ws, c"getaddrinfo".as_ptr().cast()),
        ) else {
            return false;
        };
        [a as usize, b as usize, c as usize]
    };
    let replacements = [
        open_request as *const () as usize,
        lookup as *const () as usize,
        resolve as *const () as usize,
    ];
    // SAFETY: all three slots are aligned x64 imports on the same data page
    // of the supported build. Their addresses are never taken from settings.
    let slots = [OPEN, LOOKUP, RESOLVE]
        .map(|offset| unsafe { AtomicUsize::from_ptr((base + offset) as *mut usize) });
    if slots
        .iter()
        .zip(originals)
        .any(|(slot, system)| slot.load(Ordering::Acquire) != system)
    {
        return false;
    }
    let page = (base + OPEN) as *const core::ffi::c_void;
    let mut protection = 0;
    // SAFETY: this is a single, already mapped import page, not executable code.
    if unsafe { VirtualProtect(page, LEN, PAGE_READWRITE, &mut protection) } == 0 {
        return false;
    }
    let mut count = 0;
    for i in 0..slots.len() {
        if slots[i]
            .compare_exchange(
                originals[i],
                replacements[i],
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_err()
        {
            break;
        }
        count += 1;
    }
    let mut ignored = 0;
    // SAFETY: restore the original protection before the relay is armed.
    if count == slots.len() && unsafe { VirtualProtect(page, LEN, protection, &mut ignored) } != 0 {
        return true;
    }
    // Our handlers remain transparent while ACTIVE is empty. On a conflict
    // roll back our entries only, never overwrite another mod's change.
    for i in (0..count).rev() {
        let _ = slots[i].compare_exchange(
            replacements[i],
            originals[i],
            Ordering::AcqRel,
            Ordering::Acquire,
        );
    }
    // SAFETY: the same bounded range and original protection as above.
    unsafe { VirtualProtect(page, LEN, protection, &mut ignored) };
    false
}
