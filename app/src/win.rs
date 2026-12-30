//! Windows-specific bits: Steam, the game process and window.

use mkx_locale::tr;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::PathBuf;
use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
};
use windows_sys::Win32::System::Threading::{
    GetExitCodeProcess, INFINITE, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, WaitForSingleObject,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, SW_SHOWNORMAL};

/// Include native decorations and leave taskbar placement to Windows.
pub(crate) fn fit_initial_window(window: &slint::winit_030::winit::window::Window) {
    use slint::winit_030::winit::platform::windows::MonitorHandleExtWindows;
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFO};

    let Some(monitor) = window.current_monitor() else {
        return;
    };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: the handle comes from winit and info is sized for GetMonitorInfoW.
    if unsafe { GetMonitorInfoW(monitor.hmonitor() as _, &mut info) } == 0 {
        return;
    }
    let area = info.rcWork;
    let size = window.outer_size();
    if size.width > area.right.abs_diff(area.left) || size.height > area.bottom.abs_diff(area.top) {
        window.set_maximized(true);
    }
}

/// Let Windows reclaim cold startup pages after the first window has closed.
/// This changes residency only. Never trim periodically or cap the working set.
pub(crate) fn release_startup_pages() {
    use windows_sys::Win32::System::ProcessStatus::{
        K32EmptyWorkingSet, K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    const TRAY_BUDGET: usize = 30 * 1024 * 1024;
    let mut usage = PROCESS_MEMORY_COUNTERS::default();
    let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    // SAFETY: the pseudo-handle refers only to this process. The output buffer
    // has exactly the declared size. Both calls are best effort.
    unsafe {
        let process = GetCurrentProcess();
        if K32GetProcessMemoryInfo(process, &mut usage, size) != 0
            && usage.WorkingSetSize > TRAY_BUDGET
        {
            K32EmptyWorkingSet(process);
        }
    }
}

// Delete by the same exclusive handle used to check the contents, so a
// replacement at the original path can never be deleted by mistake.
pub(crate) fn remove_on_close(file: &std::fs::File) -> Result<(), String> {
    set_delete_on_close(file, true)
}

pub(crate) fn set_delete_on_close(file: &std::fs::File, delete: bool) -> Result<(), String> {
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_DISPOSITION_INFO, FileDispositionInfo, SetFileInformationByHandle,
    };
    let info = FILE_DISPOSITION_INFO {
        DeleteFile: delete.into(),
    };
    // SAFETY: file is live with DELETE access. The buffer matches the selected
    // information class and remains valid throughout the call.
    let ok = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            std::ptr::from_ref(&info).cast(),
            std::mem::size_of_val(&info) as u32,
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(())
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn registry_string(root: HKEY, key: &str, value: &str) -> Option<String> {
    let (key, value) = (wide(key), wide(value));
    let mut buf = [0u16; 512];
    let mut len = (buf.len() * 2) as u32;
    // SAFETY: valid NUL-terminated strings and a writable buffer of `len` bytes.
    let rc = unsafe {
        RegGetValueW(
            root,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            core::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut len,
        )
    };
    if rc != 0 {
        return None;
    }
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16(&buf[..n]).ok()
}

pub(crate) fn windows_build() -> String {
    registry_string(
        HKEY_LOCAL_MACHINE,
        r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
        "CurrentBuildNumber",
    )
    .unwrap_or_default()
}

fn registry_path(root: HKEY, key: &str, value: &str) -> Option<PathBuf> {
    // Isolate library discovery from both real Steam and uninstall entries.
    #[cfg(test)]
    if let Some(dir) = std::env::var_os("MKX_TEST_STEAM_ROOT") {
        return (value == "SteamPath").then(|| PathBuf::from(dir));
    }

    let path = PathBuf::from(registry_string(root, key, value)?.replace('/', "\\"));
    path.is_absolute().then_some(path)
}

pub(crate) fn steam_paths() -> impl Iterator<Item = PathBuf> {
    [
        (HKEY_CURRENT_USER, r"Software\Valve\Steam", "SteamPath"),
        (
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\WOW6432Node\Valve\Steam",
            "InstallPath",
        ),
    ]
    .into_iter()
    .filter_map(|(root, key, value)| registry_path(root, key, value))
}

pub(crate) fn steam_path() -> Option<PathBuf> {
    steam_paths().find(|p| p.is_dir())
}

pub(crate) fn uninstall_paths() -> impl Iterator<Item = PathBuf> {
    [
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Steam App 307780",
        r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\Steam App 307780",
    ]
    .into_iter()
    .filter_map(|key| registry_path(HKEY_LOCAL_MACHINE, key, "InstallLocation"))
}

/// Process id of a running MK10.exe.
pub(crate) fn game_pid() -> Option<u32> {
    checked_pid().ok().flatten()
}

pub(crate) fn checked_pid() -> Result<Option<u32>, String> {
    processes().map(|(game, _)| game)
}

fn steam_value(name: &str) -> Option<u32> {
    let key = wide(r"Software\Valve\Steam\ActiveProcess");
    let mut value = 0u32;
    let mut size = 4;
    // SAFETY: NUL-terminated inputs and a writable DWORD with its exact size.
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            wide(name).as_ptr(),
            RRF_RT_REG_DWORD,
            core::ptr::null_mut(),
            core::ptr::from_mut(&mut value).cast(),
            &mut size,
        )
    };
    (rc == 0 && size == 4 && value != 0).then_some(value)
}

/// Reuse the game's process snapshot. Steam's registry values can survive a crash.
pub(crate) fn processes() -> Result<(Option<u32>, Option<u32>), String> {
    let steam_pid = steam_value("pid");
    let mut steam_running = false;
    // SAFETY: snapshot handle is closed below; PROCESSENTRY32W is plain data.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let mut e: PROCESSENTRY32W = core::mem::zeroed();
        e.dwSize = core::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut found = None;
        let mut ok = Process32FirstW(snap, &mut e) != 0;
        while ok {
            let n = e
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(e.szExeFile.len());
            let name = String::from_utf16_lossy(&e.szExeFile[..n]);
            if name.eq_ignore_ascii_case("MK10.exe") {
                found.get_or_insert(e.th32ProcessID);
            } else if Some(e.th32ProcessID) == steam_pid && name.eq_ignore_ascii_case("steam.exe") {
                steam_running = true;
            }
            ok = Process32NextW(snap, &mut e) != 0;
        }
        let error = std::io::Error::last_os_error();
        CloseHandle(snap);
        if found.is_none()
            && error.raw_os_error()
                != Some(windows_sys::Win32::Foundation::ERROR_NO_MORE_FILES as i32)
        {
            return Err(error.to_string());
        }
        let account = if steam_running {
            steam_value("ActiveUser").filter(|_| steam_value("pid") == steam_pid)
        } else {
            None
        };
        Ok((found, account))
    }
}

const GAME_URL: &str = "steam://rungameid/307780";
static LAUNCH: std::sync::Mutex<Launch> = std::sync::Mutex::new(Launch(None));

struct Launch(Option<std::time::Instant>);

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum LaunchStatus {
    Idle,
    Waiting,
    TimedOut,
}

impl Launch {
    fn observe(&mut self, running: bool, now: std::time::Instant) -> LaunchStatus {
        if running {
            self.0 = None;
        }
        let Some(started) = self.0 else {
            return LaunchStatus::Idle;
        };
        if now.duration_since(started) < std::time::Duration::from_secs(30) {
            return LaunchStatus::Waiting;
        }
        self.0 = None;
        LaunchStatus::TimedOut
    }

    fn request(
        &mut self,
        pid: Result<Option<u32>, String>,
        open: impl FnOnce(&str) -> isize,
    ) -> Result<bool, String> {
        if pid?.is_some() {
            self.0 = None;
            return Ok(false);
        }
        if self.observe(false, std::time::Instant::now()) == LaunchStatus::Waiting {
            return Ok(true);
        }
        let result = open(GAME_URL);
        if result <= 32 {
            mkx_log::log!("steam rejected code={result}");
            return Err(tr!(
                format,
                "Не удалось открыть ссылку Steam (код {result}). Проверьте установку Steam.",
                "Could not open the Steam link (code {result}). Check your Steam installation."
            ));
        }
        mkx_log::log!("steam launch accepted");
        self.0 = Some(std::time::Instant::now());
        Ok(true)
    }
}

/// Only workers wait for the shell. The UI can keep processing window events.
pub(crate) fn launch_game() -> Result<bool, String> {
    let mut launch = LAUNCH.lock().map_err(|_| {
        tr!(
            "Запуск временно недоступен.",
            "Launch temporarily unavailable."
        )
    })?;
    launch.request(checked_pid(), open_steam)
}

pub(crate) fn launch_status(running: bool) -> LaunchStatus {
    match LAUNCH.try_lock() {
        Ok(mut launch) => launch.observe(running, std::time::Instant::now()),
        Err(std::sync::TryLockError::WouldBlock) => LaunchStatus::Waiting,
        Err(_) => LaunchStatus::Idle,
    }
}

#[cfg(not(test))]
fn open_steam(url: &str) -> isize {
    shell_open(url)
}

type Reply<T> = Box<dyn FnOnce(&crate::ui::MainWindow, T)>;

/// Share the same dispatch code across every folder, URL and ZIP handler.
pub(crate) fn off_ui<T: Default + Send + Sync + 'static>(
    ui: &crate::ui::MainWindow,
    task: impl FnOnce() -> T + Send + 'static,
    reply: impl FnOnce(&crate::ui::MainWindow, T) + 'static,
) {
    dispatch(ui, Box::new(task), Box::new(reply));
}

/// A shell extension can pump nested messages or never return. Never wait for
/// it in a Slint callback. Bound both the wait and detached work on retries.
fn dispatch<T: Default + Send + Sync + 'static>(
    ui: &crate::ui::MainWindow,
    task: Box<dyn FnOnce() -> T + Send>,
    reply: Reply<T>,
) {
    use slint::ComponentHandle;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, OnceLock};
    use std::time::{Duration, Instant};

    static ACTIVE: AtomicUsize = AtomicUsize::new(0);
    struct Slot;
    impl Drop for Slot {
        fn drop(&mut self) {
            ACTIVE.fetch_sub(1, Ordering::Relaxed);
        }
    }

    fn poll<T: Default + 'static>(
        weak: slint::Weak<crate::ui::MainWindow>,
        result: Arc<OnceLock<T>>,
        until: Instant,
        reply: Reply<T>,
    ) {
        let Some(ui) = weak.upgrade() else { return };
        // The worker is the only other owner. Take the value after it exits,
        // without acquiring a lock or joining a thread in the event loop.
        match Arc::try_unwrap(result) {
            Ok(slot) => reply(&ui, slot.into_inner().unwrap_or_default()),
            Err(result) if Instant::now() < until => {
                slint::Timer::single_shot(Duration::from_millis(32), move || {
                    poll(weak, result, until, reply)
                });
            }
            Err(_) => {
                mkx_log::log!("desktop request timed out");
                reply(&ui, T::default());
            }
        }
    }
    if ACTIVE
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
            (n < 6).then_some(n + 1)
        })
        .is_err()
    {
        reply(ui, T::default());
        return;
    }
    let slot = Slot;
    let result = Arc::new(OnceLock::new());
    let out = result.clone();
    let _ = std::thread::Builder::new().spawn(move || {
        let _slot = slot;
        let _ = out.set(task());
    });
    poll(
        ui.as_weak(),
        result,
        Instant::now() + Duration::from_secs(10),
        reply,
    );
}

/// Explorer and browser delegates require an apartment on the calling thread.
pub(crate) fn shell(
    ui: &crate::ui::MainWindow,
    task: impl FnOnce() -> bool + Send + 'static,
    reply: impl FnOnce(&crate::ui::MainWindow, bool) + 'static,
) {
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: constructed once on this thread after successful initialization.
            unsafe { CoUninitialize() };
        }
    }
    off_ui(
        ui,
        move || {
            // SAFETY: a new worker owns this apartment for the duration of the request.
            if unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_err() {
                return false;
            }
            let _apartment = Apartment;
            task()
        },
        reply,
    );
}

pub(crate) fn open_release(version: &str) -> bool {
    mkx_update::release_url(version).is_some_and(|url| shell_open(&url) > 32)
}

pub(crate) fn open_form(url: &str) -> bool {
    url.starts_with("https://github.com/scroger/mkx-hub/issues/new?template=")
        && shell_open(url) > 32
}

#[cfg(feature = "mod-manager")]
pub(crate) fn open_mod_link(address: &str) -> bool {
    mkx_mod_manager::package::web_link(address).is_some_and(|url| shell_open(url.as_str()) > 32)
}

fn shell_open(url: &str) -> isize {
    let url = wide(url);
    let open = wide("open");
    // SAFETY: valid NUL-terminated strings.
    unsafe {
        ShellExecuteW(
            core::ptr::null_mut(),
            open.as_ptr(),
            url.as_ptr(),
            core::ptr::null(),
            core::ptr::null(),
            SW_SHOWNORMAL,
        ) as isize
    }
}

// The Windows UI fixture never calls the real Steam handler.
#[cfg(test)]
fn open_steam(url: &str) -> isize {
    use std::io::Write;
    let Some(log) = std::env::var_os("MKX_TEST_STEAM_LOG") else {
        return 31;
    };
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(log)
        .unwrap();
    writeln!(file, "{url}").unwrap();
    if super::settings::exe_dir().join("reject").exists() {
        31
    } else {
        33
    }
}

/// Scoped to a single process handle. IPC disconnects (including during normal
/// shutdown) do not discard evidence that the module ran in this process.
#[derive(Clone, Debug)]
pub(crate) struct GameWatch {
    pub(crate) pid: u32,
    plugin: std::sync::Arc<std::sync::OnceLock<String>>,
}
impl GameWatch {
    pub(crate) fn confirm(&self, server: Option<u32>, version: &str) {
        if server == Some(self.pid) {
            let _ = self.plugin.set(version.to_owned());
        }
    }
}

pub(crate) fn watch_exit(
    pid: u32,
    root: PathBuf,
    done: impl FnOnce(bool) + Send + 'static,
) -> std::io::Result<GameWatch> {
    // SAFETY: request a non-inheritable handle. If the code cannot be queried,
    // keep the original wait-only behavior for mod recovery.
    let mut raw = unsafe {
        OpenProcess(
            PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
            0,
            pid,
        )
    };
    let query = !raw.is_null();
    if !query {
        // SAFETY: same PID, wait access only.
        raw = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
        if raw.is_null() {
            return Err(std::io::Error::last_os_error());
        }
    }
    let watch = GameWatch {
        pid,
        plugin: Default::default(),
    };
    let confirmed = watch.plugin.clone();
    let fault = mkx_log::fault::FaultView::open(pid).ok();
    // SAFETY: OpenProcess returned a new, non-null handle owned by this caller.
    let process = unsafe { OwnedHandle::from_raw_handle(raw) };
    std::thread::Builder::new()
        .name("game-exit".into())
        .spawn(move || {
            // SAFETY: the owned process handle remains open throughout the wait.
            let result = unsafe { WaitForSingleObject(process.as_raw_handle(), INFINITE) };
            if query
                && result == WAIT_OBJECT_0
                && let Some(version) = confirmed.get()
            {
                let mut code = 0;
                // SAFETY: the waited handle is still live and code is writable.
                if unsafe { GetExitCodeProcess(process.as_raw_handle(), &mut code) } != 0
                    && mkx_log::game_exit(
                        &root,
                        code,
                        version,
                        &fault
                            .as_ref()
                            .map(|view| view.after_exit(code))
                            .unwrap_or_default(),
                    )
                    .is_err()
                {
                    mkx_log::log!("could not save game exit report");
                }
            }
            drop(process);
            done(result == WAIT_OBJECT_0);
        })?;
    Ok(watch)
}

pub(crate) fn allow_game_focus(pid: u32) {
    // SAFETY: pass the game PID identified for this playback request.
    unsafe {
        AllowSetForegroundWindow(pid);
    }
}

/// Select a file in Explorer on a shell worker.
pub(crate) fn reveal_file(path: &std::path::Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems};
    let name: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: name is NUL-terminated. With zero children, the shell selects
    // the absolute item itself. We own its PIDL until the call returns.
    unsafe {
        let item = ILCreateFromPathW(name.as_ptr());
        if item.is_null() {
            return false;
        }
        let result = SHOpenFolderAndSelectItems(item, 0, core::ptr::null(), 0);
        ILFree(item);
        result >= 0
    }
}

/// Opens a folder in Explorer.
pub(crate) fn open_folder(dir: &std::path::Path) -> bool {
    let d = wide(&dir.display().to_string());
    let open = wide("open");
    // SAFETY: valid NUL-terminated strings.
    let result = unsafe {
        ShellExecuteW(
            core::ptr::null_mut(),
            open.as_ptr(),
            d.as_ptr(),
            core::ptr::null(),
            core::ptr::null(),
            SW_SHOWNORMAL,
        ) as isize
    };
    result > 32
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn one_url_until_process_appears_or_request_expires() {
        let mut launch = Launch(None);
        assert!(
            launch
                .request(Err("snapshot failed".into()), |_| panic!())
                .is_err()
        );
        assert!(!launch.request(Ok(Some(7)), |_| panic!()).unwrap());
        for code in [0, 31, 32] {
            let error = launch.request(Ok(None), |_| code).unwrap_err();
            assert!(error.contains(&format!("код {code}")));
            assert!(launch.0.is_none());
        }
        assert!(
            launch
                .request(Ok(None), |url| {
                    assert_eq!(url, "steam://rungameid/307780");
                    33
                })
                .unwrap()
        );
        assert!(launch.request(Ok(None), |_| panic!()).unwrap());
        let start = launch.0.unwrap();
        assert_eq!(
            launch.observe(false, start + Duration::from_secs(29)),
            LaunchStatus::Waiting
        );
        assert_eq!(
            launch.observe(false, start + Duration::from_secs(30)),
            LaunchStatus::TimedOut
        );
        assert_eq!(
            launch.observe(false, start + Duration::from_secs(31)),
            LaunchStatus::Idle
        );
        assert!(launch.request(Ok(None), |_| 33).unwrap());
        assert_eq!(
            launch.observe(true, std::time::Instant::now()),
            LaunchStatus::Idle
        );
        assert!(launch.request(Ok(None), |_| 33).unwrap());
    }

    #[test]
    #[ignore = "isolated UI fixture for the Steam launch tests"]
    fn launch_fixture() {
        assert!(std::env::var_os("MKX_TEST_STEAM_LOG").is_some());
        assert!(
            crate::settings::exe_dir().join("settings.json").is_file()
                || std::env::var_os("MKX_TEST_STEAM_ROOT").is_some()
        );
        let pipe = crate::instance::claim(None, false).unwrap().unwrap();
        let dir = crate::settings::exe_dir();
        let initial = if std::env::var_os("MKX_TEST_WATCH").is_some() {
            let native = include_bytes!("../../crates/record/testdata/native-preview.bin");
            let replay = mkx_record::Replay::preview(native).unwrap();
            let assets = dir.join("fake-game/Asset");
            std::fs::create_dir(&assets).unwrap();
            for name in replay.playback_packages().unwrap() {
                std::fs::write(assets.join(format!("{name}.xxx")), [1]).unwrap();
            }
            let mut file = mkx_record::Mkxr::from_bytes(include_bytes!(
                "../../crates/record/testdata/v1.0-basic.mkxr"
            ))
            .unwrap();
            file.meta.info = replay.info().clone();
            file.game = native.to_vec();
            let records = dir.join("records");
            std::fs::create_dir(&records).unwrap();
            let path = records.join("Матч 1.mkxr");
            std::fs::write(&path, file.to_bytes()).unwrap();
            Some(path)
        } else {
            None
        };
        crate::app::run(
            pipe,
            initial,
            false,
            crate::upgrade::Boot::Normal,
            false,
            false,
        )
        .unwrap();
    }

    #[test]
    fn exit_notification() {
        const CHILD: &str = "MKX_TEST_EXIT_CHILD";
        if let Ok(code) = std::env::var(CHILD) {
            std::io::copy(&mut std::io::stdin(), &mut std::io::sink()).unwrap();
            std::process::exit(code.parse().unwrap());
        }
        // Controlled child exit statuses only. No actual exception or game involved.
        let fault = 0xc0000005_u32 as i32;
        for (code, connected) in [(0, true), (1, true), (fault, false), (fault, true)] {
            let tmp = tempfile::tempdir().unwrap();
            let mut child = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "win::tests::exit_notification"])
                .env(CHILD, code.to_string())
                .stdin(Stdio::piped())
                .spawn()
                .unwrap();
            let (tx, rx) = mpsc::channel();
            let watch = watch_exit(child.id(), tmp.path().into(), move |ok| {
                tx.send(ok).unwrap()
            })
            .unwrap();
            watch.confirm(None, "9.9.9");
            watch.confirm(Some(child.id() + 1), "9.9.9");
            if connected {
                watch.confirm(Some(child.id()), "1.2.3");
            }
            drop(watch);
            assert_eq!(
                rx.recv_timeout(Duration::from_millis(100)),
                Err(mpsc::RecvTimeoutError::Timeout)
            );
            drop(child.stdin.take());
            assert!(rx.recv_timeout(Duration::from_secs(10)).unwrap());
            assert_eq!(child.wait().unwrap().code(), Some(code));
            let report = mkx_log::latest_report(tmp.path());
            assert_eq!(report.is_some(), connected && code == fault);
            if let Some(report) = report {
                assert!(report.game_exit);
                assert_eq!(report.plugin_version.as_deref(), Some("1.2.3"));
            }
        }
        assert!(watch_exit(0, PathBuf::new(), |_| panic!("invalid PID")).is_err());
    }
}
