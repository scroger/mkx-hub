//! A single short-lived breadcrumb shared only for the lifetime of the game.
//! Both endpoints can arrive first. Never share raw addresses or process memory.
use std::io;
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_WRITE, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, PAGE_READWRITE,
    UnmapViewOfFile,
};
use windows_sys::Win32::System::SystemInformation::GetTickCount64;

pub const DEPTH: usize = 24;

#[repr(C)]
struct Slot {
    when: AtomicU64,
    code: AtomicU32,
    offsets: [AtomicU32; DEPTH],
}

/// The view is page aligned, zero initialized and held until the last owner exits.
#[derive(Debug)]
pub struct FaultView {
    address: usize,
    _mapping: OwnedHandle,
}

impl FaultView {
    pub fn open(pid: u32) -> io::Result<Self> {
        let name: Vec<_> = format!("Local\\MKXHub.Fault.v1.{pid}")
            .encode_utf16()
            .chain(Some(0))
            .collect();
        // SAFETY: paging-file backed, non-inheritable mapping with a live UTF-16 name.
        let handle = unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                std::ptr::null(),
                PAGE_READWRITE,
                0,
                size_of::<Slot>() as u32,
                name.as_ptr(),
            )
        };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the successful call returned a new owned handle.
        let mapping = unsafe { OwnedHandle::from_raw_handle(handle) };
        // SAFETY: map exactly one Slot, refusing undersized existing mappings.
        let view = unsafe { MapViewOfFile(handle, FILE_MAP_WRITE, 0, 0, size_of::<Slot>()) };
        if view.Value.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            address: view.Value as usize,
            _mapping: mapping,
        })
    }

    fn slot(&self) -> &Slot {
        // SAFETY: the mapping outlives self's borrows. All fields are fixed-size
        // aligned atomics with valid representations for every bit pattern.
        unsafe { &*(self.address as *const Slot) }
    }

    pub fn publish(&self, code: u32, offsets: &[u32; DEPTH]) {
        let slot = self.slot();
        slot.when.store(0, Ordering::Release);
        for (out, value) in slot.offsets.iter().zip(offsets) {
            out.store(*value, Ordering::Relaxed);
        }
        slot.code.store(code, Ordering::Relaxed);
        // SAFETY: no parameters or preconditions.
        slot.when
            .store(unsafe { GetTickCount64() }, Ordering::Release);
    }

    /// The launcher reads only after the watched process has terminated.
    pub fn after_exit(&self, code: u32) -> Vec<u32> {
        // SAFETY: no parameters or preconditions.
        self.read_at(code, unsafe { GetTickCount64() })
    }

    fn read_at(&self, code: u32, now: u64) -> Vec<u32> {
        let slot = self.slot();
        let when = slot.when.load(Ordering::Acquire);
        if when == 0 || now.wrapping_sub(when) > 30_000 || slot.code.load(Ordering::Relaxed) != code
        {
            return Vec::new();
        }
        let result = slot
            .offsets
            .iter()
            .map(|n| n.load(Ordering::Relaxed))
            .take_while(|v| *v != 0)
            .collect::<Vec<_>>();
        if slot.when.load(Ordering::Acquire) != when || !super::crash::valid_offsets(&result) {
            return Vec::new();
        }
        result
    }
}
impl Drop for FaultView {
    fn drop(&mut self) {
        // SAFETY: this is the original view, released exactly once after all borrows.
        unsafe {
            UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                Value: self.address as *mut _,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_recent_matching_exit_can_use_the_module_trace() {
        let pid = std::process::id();
        let reader = FaultView::open(pid).unwrap();
        let writer = FaultView::open(pid).unwrap();
        let mut offsets = [0; DEPTH];
        offsets[..2].copy_from_slice(&[0x1200, 0x3456]);
        writer.publish(0xc0000005, &offsets);
        drop(writer);
        assert!(reader.after_exit(1).is_empty());
        assert_eq!(reader.after_exit(0xc0000005), offsets[..2]);
        let tick = reader.slot().when.load(Ordering::Acquire);
        assert!(reader.read_at(0xc0000005, tick + 30_001).is_empty());
        assert!(reader.read_at(0xc0000005, tick - 1).is_empty());
        offsets[0] = 0xffff_ffff;
        reader.publish(0xc0000005, &offsets);
        assert!(reader.after_exit(0xc0000005).is_empty());
    }
}
