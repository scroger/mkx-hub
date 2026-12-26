//! Swap only the managed binaries. Keep the original pair until a child
//! confirms the exact version from its event loop.
use crate::{EXECUTABLE as EXE, Prepared};
use std::fs;
use std::io;
use std::path::Path;

const ASI: &str = "MKX-Hub.asi";
const OLD: &str = "previous.exe";
const PREFIX: &str = ".mkx-backup-";

#[derive(Debug)]
pub struct Pending(pub(crate) Prepared);

#[derive(Debug, PartialEq, Eq)]
pub enum ResultState {
    Installed,
    Invalid,
    Deferred,
    RolledBack,
    RecoveryRequired(std::path::PathBuf),
}

impl Pending {
    pub fn version(&self) -> &str {
        self.0.version()
    }

    pub fn apply(
        mut self,
        idle: impl Fn() -> bool,
        start: impl FnOnce(&Path, &str, &str) -> bool,
    ) -> io::Result<ResultState> {
        if !idle() {
            return Ok(ResultState::Deferred);
        }
        if let Err(error) = self.0.stage_installer() {
            return if error.kind() == io::ErrorKind::InvalidData {
                Ok(ResultState::Invalid)
            } else {
                Err(error)
            };
        }
        let dir = self.0.path();
        let root = dir.parent().ok_or(io::ErrorKind::InvalidInput)?;
        let mut invalid = false;
        let result = replace(root, dir, self.version(), &idle, |exe, version, token| {
            let _files = self
                .0
                .verified_pair(root)
                .inspect_err(|error| {
                    invalid = error.kind() == io::ErrorKind::InvalidData;
                })
                .ok()?;
            idle().then(|| start(exe, version, token))
        })?;
        // Never hide a failed recovery behind the original verification error.
        if invalid && result == ResultState::Deferred {
            return Ok(ResultState::Invalid);
        }
        Ok(result)
    }
}

#[cfg(windows)]
fn move_windows(from: &Path, to: &Path, restoring: bool) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{
        ERROR_ACCESS_DENIED, ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION, GetLastError,
    };
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    let wide = |path: &Path| {
        path.as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>()
    };
    let (from, to) = (wide(from), wide(to));
    // A just-started image may briefly be held by the loader. Retry only
    // while restoring the previous pair. Never replace an occupied target.
    for delay in [10, 25, 50, 100, 0] {
        // SAFETY: both buffers are live and NUL-terminated. Capture the error
        // immediately, before making any other OS calls.
        let error = unsafe {
            if MoveFileExW(from.as_ptr(), to.as_ptr(), 0) != 0 {
                return true;
            }
            GetLastError()
        };
        if !restoring
            || delay == 0
            || !matches!(
                error,
                ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION | ERROR_ACCESS_DENIED
            )
        {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(delay));
    }
    false
}

#[cfg(windows)]
fn move_file(from: &Path, to: &Path) -> bool {
    move_windows(from, to, false)
}

fn restore_file(from: &Path, to: &Path) -> bool {
    #[cfg(windows)]
    {
        move_windows(from, to, true)
    }
    #[cfg(not(windows))]
    {
        move_file(from, to)
    }
}

#[cfg(not(windows))]
fn move_file(from: &Path, to: &Path) -> bool {
    matches!(to.symlink_metadata(), Err(e) if e.kind() == io::ErrorKind::NotFound)
        && fs::rename(from, to).is_ok()
}

// A rejected binary can already be gone (e.g. quarantined). Never move
// a directory or link into a temporary backup that will be deleted.
fn park_rejected(from: &Path, to: &Path) -> bool {
    match crate::package::regular(from) {
        Ok(()) => restore_file(from, to),
        Err(e) => e.kind() == io::ErrorKind::NotFound,
    }
}

fn replace(
    root: &Path,
    stage: &Path,
    version: &str,
    idle: impl Fn() -> bool,
    start: impl FnOnce(&Path, &str, &str) -> Option<bool>,
) -> io::Result<ResultState> {
    use ResultState::*;
    if !idle() {
        return Ok(Deferred);
    }
    for path in [
        root.join(EXE),
        root.join(ASI),
        stage.join(EXE),
        stage.join(ASI),
    ] {
        crate::package::regular(&path)?;
    }
    let old = tempfile::Builder::new().prefix(PREFIX).tempdir_in(root)?;
    let backup = old.path();
    let token = backup
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or(io::ErrorKind::InvalidData)?;
    let mut moved = 0;
    let mut started = false;
    // Keep an EXE at the usual path until the plugin has moved successfully.
    let moves = [
        (root.join(ASI), backup.join(ASI)),
        (stage.join(ASI), root.join(ASI)),
        (root.join(EXE), backup.join(OLD)),
        (stage.join(EXE), root.join(EXE)),
    ];
    for (from, to) in &moves {
        if !idle() || crate::package::regular(from).is_err() || !move_file(from, to) {
            break;
        }
        moved += 1;
    }
    if moved == moves.len()
        && idle()
        && let Some(confirmed) = start(&root.join(EXE), version, token)
    {
        started = true;
        if confirmed {
            return Ok(Installed);
        }
    }
    // The extraction directory may no longer be writable or even present.
    // Park rejected files beside the originals, under distinct names. If a
    // new binary is locked, keep both originals together for manual recovery.
    let installed_exe = moved == moves.len();
    let rejected_exe = backup.join("rejected.exe");
    if installed_exe && !park_rejected(&root.join(EXE), &rejected_exe) {
        return Ok(RecoveryRequired(old.keep()));
    }
    if moved >= 2 && !park_rejected(&root.join(ASI), &backup.join("rejected.asi")) {
        // Keep the installed pair together when the plugin is still in use.
        if installed_exe {
            restore_file(&rejected_exe, &root.join(EXE));
        }
        return Ok(RecoveryRequired(old.keep()));
    }
    if (moved >= 3 && !restore_file(&backup.join(OLD), &root.join(EXE)))
        || (moved >= 1 && !restore_file(&backup.join(ASI), &root.join(ASI)))
    {
        return Ok(RecoveryRequired(old.keep()));
    }
    Ok(if started { RolledBack } else { Deferred })
}

// The old process cannot delete its own image while Windows has it mapped.
// Only remove its fixed backup name from a single temporary directory.
pub fn cleanup_previous(root: &Path, token: &str) {
    if !token
        .strip_prefix(PREFIX)
        .is_some_and(|id| id.len() == 6 && id.bytes().all(|c| c.is_ascii_alphanumeric()))
    {
        return;
    }
    let dir = root.join(token);
    for _ in 0..100 {
        let Ok(meta) = dir.symlink_metadata() else {
            return;
        };
        if !meta.is_dir() {
            return;
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return;
            }
        }
        let file = dir.join(OLD);
        if crate::package::regular(&file).is_err() {
            return;
        }
        if fs::remove_file(file).is_ok() {
            let _ = fs::remove_dir(&dir);
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pair(root: &Path, tag: &str) {
        for name in [EXE, ASI] {
            fs::write(root.join(name), format!("{tag}{name}")).unwrap();
        }
    }
    fn check(root: &Path, tag: &str) {
        for name in [EXE, ASI] {
            assert_eq!(
                fs::read_to_string(root.join(name)).unwrap(),
                format!("{tag}{name}")
            );
        }
    }
    #[test]
    fn both_or_neither() {
        for stop in 0..8 {
            let root = tempfile::tempdir().unwrap();
            let stage = tempfile::tempdir_in(root.path()).unwrap();
            pair(root.path(), "old");
            pair(stage.path(), "new");
            for f in ["settings.json", "record.mkxr"] {
                fs::write(root.path().join(f), b"original").unwrap();
            }
            let count = std::cell::Cell::new(0);
            let result = replace(
                root.path(),
                stage.path(),
                "1.0.0",
                || {
                    let n = count.get();
                    count.set(n + 1);
                    n != stop
                },
                |exe, version, _| {
                    assert_eq!(exe, root.path().join(EXE));
                    assert_eq!(version, "1.0.0");
                    check(root.path(), "new");
                    Some(stop == 7)
                },
            )
            .unwrap();
            assert_eq!(
                result,
                match stop {
                    7 => ResultState::Installed,
                    6 => ResultState::RolledBack,
                    _ => ResultState::Deferred,
                }
            );
            check(root.path(), if stop == 7 { "new" } else { "old" });
            for f in ["settings.json", "record.mkxr"] {
                assert_eq!(fs::read(root.path().join(f)).unwrap(), b"original");
            }
        }
    }

    #[test]
    fn rollback_restores_originals_even_when_new_files_disappear() {
        for missing in [&[EXE][..], &[ASI], &[EXE, ASI]] {
            let root = tempfile::tempdir().unwrap();
            let stage = tempfile::tempdir_in(root.path()).unwrap();
            pair(root.path(), "old");
            pair(stage.path(), "new");
            let result = replace(
                root.path(),
                stage.path(),
                "1.0.0",
                || true,
                |_, _, _| {
                    for name in missing {
                        fs::remove_file(root.path().join(name)).unwrap();
                    }
                    Some(false)
                },
            )
            .unwrap();
            assert_eq!(result, ResultState::RolledBack);
            check(root.path(), "old");
        }
    }

    #[test]
    fn a_directory_appearing_after_preflight_never_enters_the_backup() {
        let root = tempfile::tempdir().unwrap();
        let stage = tempfile::tempdir_in(root.path()).unwrap();
        pair(root.path(), "old");
        pair(stage.path(), "new");
        let exe = root.path().join(EXE);
        let result = replace(
            root.path(),
            stage.path(),
            "1.0.0",
            || {
                if !stage.path().join(ASI).exists() && exe.is_file() {
                    fs::remove_file(&exe).unwrap();
                    fs::create_dir(&exe).unwrap();
                    fs::write(exe.join("record.mkxr"), b"keep").unwrap();
                }
                true
            },
            |_, _, _| panic!("changed installation started"),
        )
        .unwrap();
        assert_eq!(result, ResultState::Deferred);
        assert_eq!(fs::read(exe.join("record.mkxr")).unwrap(), b"keep");
        assert_eq!(fs::read(root.path().join(ASI)).unwrap(), b"oldMKX-Hub.asi");
    }

    #[test]
    fn rollback_does_not_move_a_directory_in_place_of_a_binary() {
        let root = tempfile::tempdir().unwrap();
        let stage = tempfile::tempdir_in(root.path()).unwrap();
        pair(root.path(), "old");
        pair(stage.path(), "new");
        let occupied = root.path().join(ASI);
        let result = replace(
            root.path(),
            stage.path(),
            "1.0.0",
            || true,
            |_, _, _| {
                fs::remove_file(&occupied).unwrap();
                fs::create_dir(&occupied).unwrap();
                fs::write(occupied.join("record.mkxr"), b"keep").unwrap();
                Some(false)
            },
        )
        .unwrap();
        let ResultState::RecoveryRequired(dir) = result else {
            panic!("missing backup")
        };
        assert_eq!(fs::read(occupied.join("record.mkxr")).unwrap(), b"keep");
        assert_eq!(fs::read(dir.join(OLD)).unwrap(), b"oldMKX-Hub.exe");
        assert_eq!(fs::read(dir.join(ASI)).unwrap(), b"oldMKX-Hub.asi");
    }

    #[test]
    fn rollback_does_not_depend_on_the_extraction_directory() {
        for vanished in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let stage = tempfile::tempdir_in(root.path()).unwrap();
            pair(root.path(), "old");
            pair(stage.path(), "new");
            let result = replace(
                root.path(),
                stage.path(),
                "1.0.0",
                || true,
                |_, _, _| {
                    if vanished {
                        fs::remove_dir(stage.path()).unwrap();
                    } else {
                        pair(stage.path(), "occupied");
                    }
                    Some(false)
                },
            )
            .unwrap();
            assert_eq!(result, ResultState::RolledBack);
            check(root.path(), "old");
            if vanished {
                assert!(!stage.path().exists());
            } else {
                check(stage.path(), "occupied");
            }
        }
    }

    #[test]
    fn interrupted_install_with_missing_stage_restores_both_files() {
        let root = tempfile::tempdir().unwrap();
        let stage = tempfile::tempdir_in(root.path()).unwrap();
        pair(root.path(), "old");
        pair(stage.path(), "new");
        let result = replace(
            root.path(),
            stage.path(),
            "1.0.0",
            || {
                if !root.path().join(EXE).exists() {
                    fs::remove_dir_all(stage.path()).unwrap();
                }
                true
            },
            |_, _, _| panic!("incomplete update started"),
        )
        .unwrap();
        assert_eq!(result, ResultState::Deferred);
        check(root.path(), "old");
    }

    #[cfg(windows)]
    #[test]
    fn rollback_restores_a_running_windows_image() {
        use std::process::{Command, Stdio};
        use std::time::{Duration, Instant};
        const CHILD: &str = "MKX_TEST_RUNNING_UPDATE";
        if std::env::var_os(CHILD).is_some() {
            fs::File::create_new(std::env::current_exe().unwrap().with_extension("ready")).unwrap();
            io::copy(&mut io::stdin(), &mut io::sink()).unwrap();
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let stage = tempfile::tempdir_in(root.path()).unwrap();
        let exe = root.path().join(EXE);
        let original = std::env::current_exe().unwrap();
        fs::copy(&original, &exe).unwrap();
        fs::write(root.path().join(ASI), b"original").unwrap();
        pair(stage.path(), "new");
        let mut old = Command::new(&exe)
            .args([
                "--exact",
                "replace::tests::rollback_restores_a_running_windows_image",
            ])
            .env(CHILD, "1")
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        // spawn can return while the Windows loader still holds the EXE.
        // Exercise rollback of a running image, not deferral during startup.
        let ready = exe.with_extension("ready");
        let deadline = Instant::now() + Duration::from_secs(15);
        while !ready.exists() {
            assert!(old.try_wait().unwrap().is_none(), "test child exited early");
            assert!(
                Instant::now() < deadline,
                "test child did not signal readiness"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        let result = replace(
            root.path(),
            stage.path(),
            "1.0.0",
            || true,
            |_, _, _| {
                assert!(old.try_wait().unwrap().is_none());
                fs::remove_dir(stage.path()).unwrap();
                Some(false)
            },
        );
        assert!(old.try_wait().unwrap().is_none());
        assert!(old.wait().unwrap().success());
        assert_eq!(fs::read(exe).unwrap(), fs::read(original).unwrap());
        assert_eq!(fs::read(root.path().join(ASI)).unwrap(), b"original");
        assert_eq!(result.unwrap(), ResultState::RolledBack);
    }

    #[cfg(windows)]
    #[test]
    fn short_lock_during_recovery_does_not_require_manual_restore() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join(OLD);
        let target = dir.path().join(EXE);
        fs::write(&original, b"prior").unwrap();
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&original)
            .unwrap();
        assert!(!move_file(&original, &target));
        let unlock = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(30));
            drop(lock);
        });
        assert!(restore_file(&original, &target));
        unlock.join().unwrap();
        assert_eq!(fs::read(target).unwrap(), b"prior");
    }

    #[cfg(windows)]
    #[test]
    fn locked_rejected_binary_preserves_both_pairs() {
        use std::os::windows::fs::OpenOptionsExt;
        for locked in [EXE, ASI] {
            let root = tempfile::tempdir().unwrap();
            let stage = tempfile::tempdir_in(root.path()).unwrap();
            pair(root.path(), "old");
            pair(stage.path(), "new");
            let mut lock = None;
            let result = replace(
                root.path(),
                stage.path(),
                "1.0.0",
                || true,
                |_, _, _| {
                    lock = Some(
                        fs::File::options()
                            .read(true)
                            .share_mode(0)
                            .open(root.path().join(locked))
                            .unwrap(),
                    );
                    Some(false)
                },
            )
            .unwrap();
            drop(lock);
            let ResultState::RecoveryRequired(dir) = result else {
                panic!("missing backup")
            };
            assert_eq!(fs::read(dir.join(OLD)).unwrap(), b"oldMKX-Hub.exe");
            assert_eq!(fs::read(dir.join(ASI)).unwrap(), b"oldMKX-Hub.asi");
            check(root.path(), "new");
        }
    }

    #[test]
    fn failed_recovery_preserves_original() {
        let root = tempfile::tempdir().unwrap();
        let stage = tempfile::tempdir_in(root.path()).unwrap();
        pair(root.path(), "old");
        pair(stage.path(), "new");
        let result = replace(
            root.path(),
            stage.path(),
            "1.0.0",
            || true,
            |_, _, token| {
                fs::write(root.path().join(token).join("rejected.asi"), b"occupied").unwrap();
                Some(false)
            },
        )
        .unwrap();
        let ResultState::RecoveryRequired(dir) = result else {
            panic!("missing backup")
        };
        assert_eq!(fs::read(dir.join(OLD)).unwrap(), b"oldMKX-Hub.exe");
        assert_eq!(fs::read(dir.join(ASI)).unwrap(), b"oldMKX-Hub.asi");
        assert_eq!(fs::read(dir.join("rejected.asi")).unwrap(), b"occupied");
        check(root.path(), "new");
    }
}
