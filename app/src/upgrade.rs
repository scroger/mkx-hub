//! Run before creating the first window. The previous EXE supervises the
//! replacement until its event loop replies on an inherited pipe.
use crate::{instance, settings, win};
use mkx_update::{Outcome, ResultState};
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

pub(crate) const PLAY: &str = "--update-before-play";

// The current instance has an active pipe listener until process exit.
// A login-style claim never forwards a second request to that listener.
pub(crate) fn claim_after_exit() -> io::Result<Option<File>> {
    let start = std::time::Instant::now();
    loop {
        if let Some(pipe) = instance::claim(None, true)? {
            return Ok(Some(pipe));
        }
        if start.elapsed() >= Duration::from_secs(10) {
            return instance::claim(None, false);
        }
        std::thread::sleep(Duration::from_millis(40));
    }
}

pub(crate) fn restart_for_play(p: &mkx_update::Preferences) -> bool {
    let root = settings::exe_dir();
    if !root.is_absolute() || !mkx_update::queued(&root, p) || !idle() {
        return false;
    }
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    if exe != root.join(mkx_update::EXECUTABLE) {
        return false;
    }
    Command::new(exe).arg(PLAY).spawn().is_ok()
}

pub(crate) const START: &str = "--after-update";
pub(crate) const HIDDEN: &str = "--after-update-hidden";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Boot {
    Normal,
    Updated,
    Restored,
    Deferred,
    Invalid,
}

pub(crate) fn writable(root: &Path) -> bool {
    mkx_game::storage::local_drive(root)
        && root
            .canonicalize()
            .is_ok_and(|p| mkx_game::storage::local_drive(&p))
        && !root
            .join("settings.json")
            .metadata()
            .is_ok_and(|m| m.permissions().readonly())
        && tempfile::tempfile_in(root).is_ok()
}

fn idle() -> bool {
    matches!(win::checked_pid(), Ok(None)) && crate::mods::ready_for_update(&settings::exe_dir())
}

pub(crate) fn apply(pipe: File, background: bool, play: bool) -> io::Result<Option<(File, Boot)>> {
    let root = settings::exe_dir();
    let normal = Some((pipe, Boot::Normal));
    if !root.is_absolute()
        || std::env::current_exe()?.file_name()
            != Some(std::ffi::OsStr::new(mkx_update::EXECUTABLE))
        || !root.join("MKX-Hub.pending").is_file()
    {
        return Ok(normal);
    }
    let Ok(mut config) = settings::Settings::load() else {
        return Ok(normal);
    };
    if !idle() || !writable(&root) {
        return Ok(normal);
    }
    let Ok(desktop) = mkx_game::session::Desktop::reserve() else {
        return Ok(normal);
    };
    let pending = match mkx_update::pending(&root, &config.updates) {
        Ok(Some(verified)) => verified,
        Ok(None) => return Ok(normal),
        Err(_) => return Ok(normal.map(|(p, _)| (p, Boot::Invalid))),
    };
    let version = pending.version().to_string();
    let mut pipe = normal;
    let mut owner = Some(desktop);
    let result = pending.apply(idle, |exe, version, token| {
        drop(owner.take());
        drop(pipe.take());
        let token = if play {
            format!("play:{token}")
        } else {
            token.into()
        };
        start(exe, version, &token, background)
    });
    let boot = match result {
        Ok(ResultState::Installed) => {
            let _ = mkx_update::discard(&root);
            return Ok(None);
        }
        Ok(state @ (ResultState::RolledBack | ResultState::RecoveryRequired(_))) => {
            // The failed child may have migrated settings. Both rollback paths
            // must exclude the rejected release before the next start.
            config = settings::Settings::load().unwrap_or(config);
            config.updates.rolled_back = Some(version);
            config.updates.outcome = Outcome::Skipped;
            let _ = mkx_update::discard(&root);
            let _ = config.save(); // A write failure must not block recovery.
            if let ResultState::RecoveryRequired(dir) = state {
                config.language.apply();
                show_recovery(&dir);
                return Ok(None);
            }
            Boot::Restored
        }
        Ok(ResultState::Invalid) => Boot::Invalid,
        Ok(ResultState::Deferred) | Err(_) => Boot::Deferred,
    };
    let claim = if let Some((pipe, _)) = pipe {
        Some(pipe)
    } else {
        instance::claim(None, background)?
    };
    Ok(claim.map(|p| (p, boot)))
}

// No main window exists yet. Windows lets the user copy this entire
// message with Ctrl+C, even if the backup path wraps onto several lines.
fn show_recovery(dir: &Path) {
    rfd::MessageDialog::new()
        .set_title(mkx_locale::tr!(
            "MKX Hub — восстановление после обновления",
            "MKX Hub — Update recovery"
        ))
        .set_description(mkx_locale::tr!(
            format,
            "Не удалось полностью вернуть предыдущую версию.\nНажмите Ctrl+C, чтобы скопировать инструкцию и путь.\n\n1. Закройте это окно и игру.\n2. Откройте папку резервной копии:\n{}\n\n3. Если в ней есть MKX-Hub.asi, скопируйте его с заменой в папку лаунчера.\n4. Если есть previous.exe, скопируйте его во временную папку. Там переименуйте его в MKX-Hub.exe и скопируйте с заменой в папку лаунчера.\n\nНе используйте файлы rejected.exe и rejected.asi. Сохраните копию до успешного запуска.",
            "The previous version could not be fully restored.\nPress Ctrl+C to copy these instructions and the folder path.\n\n1. Close this window and the game.\n2. Open the backup folder:\n{}\n\n3. If it contains MKX-Hub.asi, copy it to the launcher folder and replace the existing file.\n4. If it contains previous.exe, copy it to a temporary folder. Rename the copy to MKX-Hub.exe, then copy it to the launcher folder and replace the existing file.\n\nDo not use rejected.exe or rejected.asi. Keep the backup until the launcher starts successfully.",
            dir.display()
        ))
        .show();
}

fn start(exe: &Path, version: &str, token: &str, background: bool) -> bool {
    let mut command = Command::new(exe);
    command.arg(if background { HIDDEN } else { START });
    if !background {
        command.args(crate::launch_args::display_switches(
            std::env::args_os().skip(1).collect(),
        ));
    }
    supervise(&mut command, version, token, Duration::from_secs(30))
}

fn supervise(command: &mut Command, version: &str, token: &str, timeout: Duration) -> bool {
    let Ok(mut child) = command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn() else {
        return false;
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let mut output = child.stdout.take().expect("piped stdout");
    let expected = format!("MKX Hub {version}\n");
    let _ = std::thread::Builder::new().spawn(move || {
        let mut reply = vec![0; expected.len()];
        if output.read_exact(&mut reply).is_ok() && reply == expected.as_bytes() {
            let _ = tx.send(());
        }
    });
    if rx.recv_timeout(timeout).is_ok() && matches!(child.try_wait(), Ok(None)) {
        // Only a confirmed child may clean up the old mapped image.
        if let Some(mut input) = child.stdin.take() {
            let _ = input.write_all(token.as_bytes());
        }
        return true;
    }
    // Only the new, unconfirmed child we created can be stopped here.
    let _ = child.kill();
    let _ = child.wait();
    false
}

pub(crate) fn confirm(play: impl FnOnce() + Send + 'static) {
    let mut out = io::stdout().lock();
    if writeln!(out, "MKX Hub {}", env!("CARGO_PKG_VERSION"))
        .and_then(|_| out.flush())
        .is_err()
    {
        return;
    }
    std::thread::spawn(move || {
        let mut token = String::new();
        if io::stdin().take(64).read_to_string(&mut token).is_ok() {
            let dir = if let Some(dir) = token.strip_prefix("play:") {
                if idle() {
                    play();
                }
                dir
            } else {
                &token
            };
            mkx_update::cleanup_previous(&settings::exe_dir(), dir);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "isolated recovery dialog without changing files"]
    fn recovery_window() {
        mkx_locale::set_english(std::env::var("MKX_TEST_UPDATE_LANGUAGE").unwrap() == "en");
        show_recovery(Path::new(r"C:\Games\Игры\MKX-Hub\.mkx-backup-aB1234"));
    }

    #[test]
    fn redirected_update_roots_are_not_candidates_for_in_place_replacement() {
        for path in [
            r"\\server\share\app",
            r"\\wsl.localhost\Ubuntu\tmp",
            r"\\?\UNC\server\share\app",
            "relative",
        ] {
            assert!(!writable(Path::new(path)));
        }
    }

    #[test]
    fn readonly_config_disables_installation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, "{}").unwrap();
        let original = path.metadata().unwrap().permissions();
        let mut locked = original.clone();
        locked.set_readonly(true);
        std::fs::set_permissions(&path, locked).unwrap();
        assert!(!writable(dir.path()));
        std::fs::set_permissions(&path, original).unwrap();
        assert!(writable(dir.path()));
    }
    #[test]
    #[ignore = "child process for startup timeout"]
    fn silent_child() {
        std::thread::sleep(Duration::from_secs(8));
    }

    #[test]
    fn rejects_hung_and_exited_children() {
        for args in [
            vec![
                "--exact",
                "upgrade::tests::silent_child",
                "--ignored",
                "--quiet",
            ],
            vec!["--list", "no_such_test"],
        ] {
            let mut cmd = Command::new(std::env::current_exe().unwrap());
            cmd.args(args);
            let before = std::time::Instant::now();
            // The test harness emits a short banner before running a test.
            assert!(!supervise(
                &mut cmd,
                &"9".repeat(128),
                "",
                Duration::from_millis(500)
            ));
            assert!(before.elapsed() < Duration::from_secs(5));
        }
    }
}
