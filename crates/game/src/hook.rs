//! Redirecting `call rel32` instructions of the game to our handlers.
//!
//! A redirected call goes to a small thunk allocated within ±2 GB of the call
//! site (a `rel32` cannot reach the plugin DLL, which is loaded far away):
//!
//! ```text
//! push rcx / rdx / r8 / r9      ; the original call's register arguments
//! sub  rsp, 0x28                ; shadow space, 16-byte stack alignment
//! mov  rax, handler
//! call rax                      ; our extern "system" fn()
//! add  rsp, 0x28
//! pop  r9 / r8 / rdx / rcx
//! jmp  [rip+0] → original target ; stack arguments are untouched
//! ```
//!
//! The handler sees nothing of the call's arguments and must be short and
//! non-blocking: it runs on the game thread. It receives the register arguments
//! of the original call (rcx, rdx, r8, r9) unchanged; stack arguments stay untouched.
//!
//! The same thunk wraps a function pointer loaded by `lea rcx, [rip+disp32]`
//! (a callback the game passes along): the `lea` is retargeted to the thunk.

use crate::addr::{CallSite, LeaSite};

/// `jmp [rip+0]` followed by the absolute destination (14 bytes).
fn jump_code(dest: u64) -> [u8; 14] {
    let mut c = [0u8; 14];
    c[..6].copy_from_slice(&[0xff, 0x25, 0, 0, 0, 0]);
    c[6..].copy_from_slice(&dest.to_le_bytes());
    c
}
use core::ffi::c_void;
use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, PAGE_PROTECTION_FLAGS,
    PAGE_READWRITE, VirtualAlloc, VirtualProtect,
};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

/// A handler called before the original function with its register arguments.
pub type Handler = extern "system" fn(u64, u64, u64, u64);

/// Why a hook was not installed. The game keeps running unmodified in every case.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookError {
    /// The bytes at the call site are not the expected `call` (another build or another mod).
    UnexpectedCode,
    /// No free memory within ±2 GB of the call site.
    NoNearMemory,
    /// Changing page protection failed.
    Protect,
}

impl core::fmt::Display for HookError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::UnexpectedCode => "unexpected code at the call site",
            Self::NoNearMemory => "no free memory near the game image",
            Self::Protect => "cannot change memory protection",
        })
    }
}

/// Keep the in-engine cinematics at the normal presentation interval.
/// The original function would both skip frames and change the sync interval.
///
/// # Safety
/// Call only at startup on the verified Steam build before gameplay.
pub unsafe fn smooth_scenes(base: usize) -> Result<(), HookError> {
    use std::sync::atomic::{AtomicU16, Ordering};
    let address = base + 0x0002_af90;
    const ENTRY: [u8; 15] = [
        0x40, 0x57, 0x48, 0x83, 0xec, 0x40, 0x48, 0xc7, 0x44, 0x24, 0x20, 0xfe, 0xff, 0xff, 0xff,
    ];
    // SAFETY: all three addresses are in the verified image. Reject late
    // activation so the engine can still clear an existing frame skip.
    unsafe {
        if (address as *const [u8; 15]).read() != ENTRY
            || ((base + 0x0321_2e54) as *const u32).read_volatile() != 0
            || ((base + 0x0321_2e68) as *const u32).read_volatile() != 0
        {
            return Err(HookError::UnexpectedCode);
        }
        let ptr = address as *const c_void;
        let mut old = 0;
        if VirtualProtect(ptr, 2, PAGE_EXECUTE_READWRITE, &mut old) == 0 {
            return Err(HookError::Protect);
        }
        // Replace the entire aligned first instruction in one operation.
        let result = (&*(address as *const AtomicU16)).compare_exchange(
            u16::from_le_bytes([0x40, 0x57]),
            u16::from_le_bytes([0xc3, 0x90]),
            Ordering::SeqCst,
            Ordering::Relaxed,
        );
        let mut tmp = 0;
        let restored = VirtualProtect(ptr, 2, old, &mut tmp);
        let flushed = FlushInstructionCache(GetCurrentProcess(), ptr, 2);
        if restored == 0 || flushed == 0 {
            return Err(HookError::Protect);
        }
        result.map(|_| ()).map_err(|_| HookError::UnexpectedCode)
    }
}

const THUNK_LEN: usize = 46;

/// Machine code of the thunk: `handler` at bytes 12..20, original target at 38..46.
fn thunk_code(handler: u64, original: u64) -> [u8; THUNK_LEN] {
    let mut c = [0u8; THUNK_LEN];
    c[..12].copy_from_slice(&[
        0x51, // push rcx
        0x52, // push rdx
        0x41, 0x50, // push r8
        0x41, 0x51, // push r9
        0x48, 0x83, 0xec, 0x28, // sub rsp, 0x28
        0x48, 0xb8, // mov rax, imm64
    ]);
    c[12..20].copy_from_slice(&handler.to_le_bytes());
    c[20..38].copy_from_slice(&[
        0xff, 0xd0, // call rax
        0x48, 0x83, 0xc4, 0x28, // add rsp, 0x28
        0x41, 0x59, // pop r9
        0x41, 0x58, // pop r8
        0x5a, // pop rdx
        0x59, // pop rcx
        0xff, 0x25, 0x00, 0x00, 0x00, 0x00, // jmp [rip+0]: the qword right after it
    ]);
    c[38..46].copy_from_slice(&original.to_le_bytes());
    c
}

/// Target of a `call rel32` at `site` given its 5 bytes.
fn call_target(site: usize, code: [u8; 5]) -> Option<usize> {
    if code[0] != 0xe8 {
        return None;
    }
    let rel = i32::from_le_bytes([code[1], code[2], code[3], code[4]]);
    Some(site.wrapping_add(5).wrapping_add_signed(rel as isize))
}

/// Allocates an executable page within reach of a `rel32` from `near`.
///
/// # Safety
/// Calls `VirtualAlloc`; the returned page is owned by the caller for the
/// lifetime of the process.
unsafe fn alloc_near(near: usize) -> Option<*mut u8> {
    const STEP: usize = 0x1_0000; // allocation granularity
    const RANGE: usize = 0x7000_0000; // stay well inside ±2 GB
    let base = near & !(STEP - 1);
    for i in 1..RANGE / STEP {
        for addr in [base.checked_sub(i * STEP), base.checked_add(i * STEP)]
            .into_iter()
            .flatten()
        {
            // SAFETY: asking for a fresh page at a hint address; VirtualAlloc
            // returns null if the range is taken.
            let p = unsafe {
                VirtualAlloc(
                    addr as *const c_void,
                    0x1000,
                    MEM_COMMIT | MEM_RESERVE,
                    PAGE_EXECUTE_READWRITE,
                )
            };
            if !p.is_null() {
                return Some(p.cast());
            }
        }
    }
    None
}

/// Builds the thunk for `handler` + `original` near `near`.
///
/// # Safety
/// See [`alloc_near`].
unsafe fn make_thunk(near: usize, handler: Handler, original: usize) -> Result<usize, HookError> {
    // SAFETY: fresh page owned by us; see `alloc_near`.
    let thunk = unsafe { alloc_near(near) }.ok_or(HookError::NoNearMemory)?;
    let bytes = thunk_code(handler as usize as u64, original as u64);
    // SAFETY: the page is at least 4 KiB and writable; nobody else uses it.
    unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr(), thunk, THUNK_LEN) };
    let mut old: PAGE_PROTECTION_FLAGS = 0;
    // SAFETY: our own page; dropping write access once the code is in place.
    if unsafe { VirtualProtect(thunk.cast(), 0x1000, PAGE_EXECUTE_READ, &mut old) } == 0 {
        return Err(HookError::Protect);
    }
    Ok(thunk as usize)
}

/// Writes a rel32 at `field` so that it points to `dest` relative to `next_ip`.
///
/// # Safety
/// `field` must be 4 bytes of code in the loaded module that no thread executes now.
unsafe fn patch_rel32(field: usize, next_ip: usize, dest: usize) -> Result<(), HookError> {
    let rel =
        i32::try_from(dest as isize - next_ip as isize).map_err(|_| HookError::NoNearMemory)?;
    let mut old: PAGE_PROTECTION_FLAGS = 0;
    // SAFETY: 4 bytes of the module's code; made writable for the patch, then restored.
    unsafe {
        if VirtualProtect(field as *const c_void, 4, PAGE_EXECUTE_READWRITE, &mut old) == 0 {
            return Err(HookError::Protect);
        }
        core::ptr::write_unaligned(field as *mut i32, rel);
        let mut tmp: PAGE_PROTECTION_FLAGS = 0;
        VirtualProtect(field as *const c_void, 4, old, &mut tmp);
        FlushInstructionCache(GetCurrentProcess(), field as *const c_void, 4);
    }
    Ok(())
}

/// Redirects the `call` at `module_base + site.at` through a thunk that calls
/// `handler` first. Checks that the instruction really calls `site.target`.
///
/// # Safety
/// `module_base` must be the base of the loaded MK10.exe whose build matches
/// the address table, and no other thread may be executing the call site while
/// it is patched (call this during plugin start-up, before the game reaches it).
pub unsafe fn redirect_call(
    module_base: usize,
    site: CallSite,
    handler: Handler,
) -> Result<(), HookError> {
    let at = module_base + site.at as usize;
    let expected = module_base + site.target as usize;
    // SAFETY: `at` is inside the mapped, readable code section of the module.
    let code: [u8; 5] = unsafe { core::ptr::read_unaligned(at as *const [u8; 5]) };
    if call_target(at, code) != Some(expected) {
        return Err(HookError::UnexpectedCode);
    }
    // SAFETY: forwarded caller guarantees.
    unsafe {
        let thunk = make_thunk(at, handler, expected)?;
        patch_rel32(at + 1, at + 5, thunk)
    }
}

/// Retargets `lea rcx, [rip+disp32]` at `module_base + site.at` (which loads
/// `site.target` as a callback) to a thunk that calls `handler` and then the callback.
///
/// # Safety
/// Same as [`redirect_call`].
pub unsafe fn redirect_lea_rcx(
    module_base: usize,
    site: LeaSite,
    handler: Handler,
) -> Result<(), HookError> {
    let at = module_base + site.at as usize;
    let expected = module_base + site.target as usize;
    // SAFETY: `at` is inside the mapped, readable code section of the module.
    let code: [u8; 7] = unsafe { core::ptr::read_unaligned(at as *const [u8; 7]) };
    if lea_rcx_target(at, code) != Some(expected) {
        return Err(HookError::UnexpectedCode);
    }
    // SAFETY: forwarded caller guarantees.
    unsafe {
        let thunk = make_thunk(at, handler, expected)?;
        patch_rel32(at + 3, at + 7, thunk)
    }
}

/// Points the `call` at `module_base + site.at` to `replacement` instead of
/// `site.target` (the replacement decides whether to call the original).
///
/// # Safety
/// Same as [`redirect_call`]; `replacement` must have the original's ABI.
pub unsafe fn replace_call(
    module_base: usize,
    site: CallSite,
    replacement: usize,
) -> Result<(), HookError> {
    let at = module_base + site.at as usize;
    let expected = module_base + site.target as usize;
    // SAFETY: `at` is inside the mapped, readable code section of the module.
    let code: [u8; 5] = unsafe { core::ptr::read_unaligned(at as *const [u8; 5]) };
    if call_target(at, code) != Some(expected) {
        return Err(HookError::UnexpectedCode);
    }
    // SAFETY: fresh page owned by us; then the 4-byte rel32 of the call.
    unsafe {
        let page = alloc_near(at).ok_or(HookError::NoNearMemory)?;
        let jmp = jump_code(replacement as u64);
        core::ptr::copy_nonoverlapping(jmp.as_ptr(), page, jmp.len());
        let mut old: PAGE_PROTECTION_FLAGS = 0;
        if VirtualProtect(page.cast(), 0x1000, PAGE_EXECUTE_READ, &mut old) == 0 {
            return Err(HookError::Protect);
        }
        patch_rel32(at + 1, at + 5, page as usize)
    }
}

/// Replaces a function pointer in a vtable (`module_base + slot`), checking that it
/// currently points to `module_base + expected`. Returns the original pointer.
///
/// # Safety
/// `slot` must be a vtable entry of the supported build; the replacement must have
/// the original's ABI.
pub unsafe fn replace_vtable_slot(
    module_base: usize,
    slot: u32,
    expected: u32,
    replacement: usize,
) -> Result<usize, HookError> {
    let at = module_base + slot as usize;
    let original = module_base + expected as usize;
    // SAFETY: vtables live in the module's read-only data.
    let cur = unsafe { core::ptr::read_unaligned(at as *const usize) };
    if cur != original {
        return Err(HookError::UnexpectedCode);
    }
    let mut old: PAGE_PROTECTION_FLAGS = 0;
    // SAFETY: 8 bytes of the vtable, made writable for the swap and restored.
    unsafe {
        if VirtualProtect(at as *const c_void, 8, PAGE_READWRITE, &mut old) == 0 {
            return Err(HookError::Protect);
        }
        core::ptr::write_volatile(at as *mut usize, replacement);
        let mut tmp: PAGE_PROTECTION_FLAGS = 0;
        VirtualProtect(at as *const c_void, 8, old, &mut tmp);
    }
    Ok(original)
}

/// Target of `lea rcx, [rip+disp32]` (`48 8D 0D disp32`) at `site`.
fn lea_rcx_target(site: usize, code: [u8; 7]) -> Option<usize> {
    if code[..3] != [0x48, 0x8d, 0x0d] {
        return None;
    }
    let rel = i32::from_le_bytes([code[3], code[4], code[5], code[6]]);
    Some(site.wrapping_add(7).wrapping_add_signed(rel as isize))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_call_target() {
        // MK10 STEAM_FINAL: 0x140380c3a  e8 21 87 30 00  → 0x140689360
        let t = call_target(0x1_4038_0c3a, [0xe8, 0x21, 0x87, 0x30, 0x00]);
        assert_eq!(t, Some(0x1_4068_9360));
        assert_eq!(call_target(0x1000, [0x90; 5]), None);
    }

    #[test]
    fn decodes_lea_rcx_target() {
        // MK10 STEAM_FINAL: 0x14013d9c4  48 8d 0d a5 96 ff ff  → 0x140137070
        let t = lea_rcx_target(0x1_4013_d9c4, [0x48, 0x8d, 0x0d, 0xa5, 0x96, 0xff, 0xff]);
        assert_eq!(t, Some(0x1_4013_7070));
        assert_eq!(lea_rcx_target(0, [0x48, 0x8d, 0x15, 0, 0, 0, 0]), None);
    }

    #[test]
    fn thunk_layout() {
        let t = thunk_code(0x1122_3344_5566_7788, 0x99aa_bbcc_ddee_ff00);
        assert_eq!(&t[10..12], &[0x48, 0xb8]);
        assert_eq!(
            u64::from_le_bytes(t[12..20].try_into().unwrap()),
            0x1122_3344_5566_7788
        );
        assert_eq!(&t[32..38], &[0xff, 0x25, 0, 0, 0, 0]);
        assert_eq!(
            u64::from_le_bytes(t[38..46].try_into().unwrap()),
            0x99aa_bbcc_ddee_ff00
        );
    }
}
