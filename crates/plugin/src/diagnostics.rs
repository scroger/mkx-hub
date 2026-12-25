//! Observe only faults whose instruction belongs to this image. Windows and the
//! game's handlers retain control. The desktop decides whether the game exited.
use mkx_game::session::Session;
use mkx_log::fault::{DEPTH, FaultView};
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicBool, Ordering},
};
use windows_sys::Win32::Foundation::{HMODULE, WAIT_OBJECT_0};
use windows_sys::Win32::System::{
    Diagnostics::Debug::{
        AddVectoredExceptionHandler, EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS,
        MiniDumpFilterMemory, MiniDumpFilterModulePaths, MiniDumpIgnoreInaccessibleMemory,
        MiniDumpWithoutOptionalData, MiniDumpWriteDump, RtlCaptureStackBackTrace,
    },
    LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN, GetModuleHandleExW,
    },
    ProcessStatus::{K32GetModuleInformation, MODULEINFO},
    Threading::{CreateEventW, GetCurrentProcess, INFINITE, SetEvent, WaitForSingleObject},
};

struct Observer {
    base: usize,
    size: usize,
    view: FaultView,
    dump: Option<Arc<Signals>>,
    busy: AtomicBool,
}

static OBSERVER: OnceLock<Observer> = OnceLock::new();

pub(crate) fn install(root: &Path) {
    // Registered callbacks must remain mapped even if a loader drops its reference.
    let mut module: HMODULE = null_mut();
    let mut info = MODULEINFO::default();
    // SAFETY: FROM_ADDRESS interprets the callback pointer as an address, not a string.
    if unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
            observe as *const () as *const u16,
            &mut module,
        )
    } == 0
    {
        return;
    }
    // SAFETY: pinned local image and correctly sized output buffer.
    if unsafe {
        K32GetModuleInformation(
            GetCurrentProcess(),
            module,
            &mut info,
            size_of::<MODULEINFO>() as u32,
        )
    } == 0
    {
        return;
    }
    let Ok(view) = FaultView::open(std::process::id()) else {
        return;
    };
    let dump = Session::current(root)
        .filter(|s| s.dumps_allowed())
        .and_then(|s| Signals::start(root, s).ok());
    if OBSERVER
        .set(Observer {
            base: info.lpBaseOfDll as usize,
            size: info.SizeOfImage as usize,
            view,
            dump,
            busy: AtomicBool::new(false),
        })
        .is_err()
    {
        return;
    }
    // SAFETY: process-lifetime callback, registered last. Never replace the game's filter.
    if unsafe { AddVectoredExceptionHandler(0, Some(observe)) }.is_null() {
        mkx_log::log!("module exception diagnostics unavailable");
    }
}

unsafe extern "system" fn observe(data: *mut EXCEPTION_POINTERS) -> i32 {
    if let Some(observer) = OBSERVER.get()
        // SAFETY: Windows supplies a live exception record for the duration of this call.
        && let Some(record) = unsafe { data.as_ref().and_then(|p| p.ExceptionRecord.as_ref()) }
    {
        observer.record(
            record.ExceptionCode as u32,
            record.ExceptionAddress as usize,
        );
    }
    EXCEPTION_CONTINUE_SEARCH
}

impl Observer {
    fn offset(&self, address: usize) -> Option<u32> {
        let rva = address.checked_sub(self.base)?;
        (0x1000..self.size).contains(&rva).then_some(rva as u32)
    }

    #[inline(never)]
    fn record(&self, code: u32, address: usize) {
        // No stack walk on stack exhaustion, breakpoints, language exceptions
        // or ordinary faults outside our image.
        if !matches!(code, 0xc0000005 | 0xc000001d | 0xc0000094) {
            return;
        }
        let Some(first) = self.offset(address) else {
            return;
        };
        if self.busy.swap(true, Ordering::Acquire) {
            return;
        }
        let mut offsets = [0; DEPTH];
        offsets[0] = first;
        let mut frames = [null_mut(); 48];
        // SAFETY: fixed writable array with one slot per requested frame. No symbols or heap.
        let count = unsafe {
            RtlCaptureStackBackTrace(1, frames.len() as u32, frames.as_mut_ptr(), null_mut())
        };
        // Ignore the observer and dispatch frames before the actual fault site.
        let mut seen = false;
        let mut rest = offsets[1..].iter_mut();
        for pc in frames.iter().take(count as usize) {
            let Some(offset) = self.offset(*pc as usize) else {
                continue;
            };
            if !seen {
                seen = offset == first;
                continue;
            }
            let Some(out) = rest.next() else { break };
            *out = offset;
        }
        self.view.publish(code, &offsets);
        if let Some(dump) = &self.dump {
            dump.request();
        }
        self.busy.store(false, Ordering::Release);
    }
}

// One optional snapshot per process. No allocation, symbol handling, or disk
// access on the exception thread. No borrowed exception pointers cross threads.
struct Signals {
    start: OwnedHandle,
    done: OwnedHandle,
    used: AtomicBool,
}

fn event() -> io::Result<OwnedHandle> {
    // SAFETY: unnamed, non-inheritable auto-reset event.
    let h = unsafe { CreateEventW(null(), 0, 0, null()) };
    if h.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: new owned event handle.
    Ok(unsafe { OwnedHandle::from_raw_handle(h) })
}

impl Signals {
    fn start(root: &Path, session: Session) -> io::Result<Arc<Self>> {
        let signals = Arc::new(Self {
            start: event()?,
            done: event()?,
            used: AtomicBool::new(false),
        });
        let worker = signals.clone();
        let root = root.to_owned();
        std::thread::Builder::new()
            .name("local-diagnostic".into())
            .spawn(move || {
                // SAFETY: worker retains both handles independently of the observer.
                if unsafe { WaitForSingleObject(worker.start.as_raw_handle(), INFINITE) }
                    == WAIT_OBJECT_0
                {
                    if session.dumps_allowed() {
                        let _ = write_dump(&root);
                    }
                    // SAFETY: live event handle.
                    unsafe {
                        SetEvent(worker.done.as_raw_handle());
                    }
                }
            })?;
        Ok(signals)
    }

    fn request(&self) {
        if self.used.swap(true, Ordering::Relaxed) {
            return;
        }
        // SAFETY: both events remain live. A timeout cannot invalidate worker data.
        unsafe {
            if SetEvent(self.start.as_raw_handle()) != 0 {
                WaitForSingleObject(self.done.as_raw_handle(), 2000);
            }
        }
    }
}

fn write_dump(root: &Path) -> io::Result<()> {
    let dir = mkx_log::report_directory(root)?;
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_nanos();
    let path = dir.join(format!("local-plugin-{timestamp}.dmp"));
    let file = std::fs::File::create_new(&path)?;
    // SAFETY: only this process and a fresh local file. No request for full
    // memory, handles, data segments or unloaded modules.
    let ok = unsafe {
        MiniDumpWriteDump(
            GetCurrentProcess(),
            std::process::id(),
            file.as_raw_handle(),
            MiniDumpFilterMemory
                | MiniDumpFilterModulePaths
                | MiniDumpWithoutOptionalData
                | MiniDumpIgnoreInaccessibleMemory,
            null(),
            null(),
            null(),
        )
    };
    if ok == 0 {
        let error = io::Error::last_os_error();
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use mkx_game::session::Desktop;

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn native_fault_reaches_the_next_handler_in_an_isolated_child() {
        const CHILD: &str = "MKX_TEST_FAULT_CHILD";
        const STATUS: u32 = 0xc000001d;
        unsafe extern "system" fn finish(data: *mut EXCEPTION_POINTERS) -> i32 {
            // SAFETY: this test runs in a disposable subprocess. The dispatcher
            // owns the record. Only consume the deliberate illegal instruction.
            unsafe {
                if (*(*data).ExceptionRecord).ExceptionCode as u32 == STATUS {
                    windows_sys::Win32::System::Threading::ExitProcess(73);
                }
            }
            EXCEPTION_CONTINUE_SEARCH
        }
        #[inline(never)]
        fn test_fault() {
            // SAFETY: test-only child; a second handler terminates it with a
            // known status before the fault can reach the operating system UI.
            unsafe {
                std::arch::asm!("ud2", options(noreturn));
            }
        }
        if let Some(dir) = std::env::var_os(CHILD) {
            std::io::copy(&mut std::io::stdin(), &mut std::io::sink()).unwrap();
            install(Path::new(&dir));
            assert!(OBSERVER.get().is_some_and(|o| o.dump.is_none()));
            // SAFETY: registered only inside this short-lived child executable.
            assert!(!unsafe { AddVectoredExceptionHandler(0, Some(finish)) }.is_null());
            test_fault();
            return;
        }
        use std::process::{Command, Stdio};
        let folder = tempfile::tempdir().unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "diagnostics::tests::native_fault_reaches_the_next_handler_in_an_isolated_child",
            ])
            .env(CHILD, folder.path())
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let view = FaultView::open(child.id()).unwrap();
        drop(child.stdin.take());
        assert_eq!(child.wait().unwrap().code(), Some(73));
        let offsets = view.after_exit(STATUS);
        assert!(offsets.len() >= 2, "missing caller: {offsets:?}");
        assert!(view.after_exit(73).is_empty());
        assert!(!folder.path().join("logs").exists());
    }

    #[test]
    fn only_our_faults_and_current_consent_can_trigger_a_local_dump() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let _guard = crate::TEST_DESKTOP.lock().unwrap();
        let mut desktop = Desktop::reserve().unwrap();
        desktop.activate(root).unwrap();
        let session = Session::current(root).unwrap();
        let pid = std::process::id();
        let mut observer = Observer {
            base: 0x100000,
            size: 0x4000,
            view: FaultView::open(pid).unwrap(),
            dump: None,
            busy: AtomicBool::new(false),
        };
        let code = 0xc0000005;
        observer.record(code, 0x101234);
        assert_eq!(observer.view.after_exit(code), [0x1234]);
        assert!(!root.join("logs").exists());
        desktop.allow_dumps(true).unwrap();
        observer.dump = Some(Signals::start(root, session).unwrap());
        for (c, pc) in [
            (code, 0x104000),
            (code, 0x100),
            (0x80000003, 0x101000),
            (0xc00000fd, 0x101000),
        ] {
            observer.record(c, pc);
        }
        assert!(!observer.dump.as_ref().unwrap().used.load(Ordering::Acquire));
        desktop.allow_dumps(false).unwrap();
        observer.record(code, 0x102000);
        assert!(!root.join("logs").exists());
        desktop.allow_dumps(true).unwrap();
        observer.dump = Some(Signals::start(root, session).unwrap());
        observer.record(code, 0x102000);
        observer.record(code, 0x102003);
        let dir = mkx_log::report_directory(root).unwrap();
        let paths = std::fs::read_dir(dir)
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(paths.len(), 1);
        let path = paths[0].path();
        assert_eq!(path.extension().unwrap(), "dmp");
        let bytes = std::fs::read(path).unwrap();
        assert!(bytes.starts_with(b"MDMP"));
        assert!(mkx_log::latest_report(root).is_none());
    }
}
