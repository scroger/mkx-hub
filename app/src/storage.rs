//! Prepare a user library before logging, checking for updates or loading the UI.
use super::{app, connection, mods, settings};
use mkx_locale::tr;
use rfd::{MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};
use std::fs::{self, File};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ};

pub(crate) fn unavailable(path: Option<&Path>) {
    let path = path.map_or_else(|| "%LOCALAPPDATA%".to_owned(), |p| p.display().to_string());
    MessageDialog::new().set_title("MKX Hub").set_level(MessageLevel::Error)
        .set_description(tr!(format,"Не удалось открыть папку данных хаба. Проверьте доступ к папке и свободное место на диске.\n\n{}","Could not open the hub data folder. Check folder access and free disk space.\n\n{}",path)).show();
}

fn other(s: String) -> io::Error {
    io::Error::other(s)
}
fn copy_file(from: &Path, to: &Path) -> io::Result<()> {
    mods::plain(from).map_err(other)?;
    let mut source = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(from)?;
    if !source.metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    mkx_game::history_key::ensure_single_file(&source)?;
    let mut out = File::create_new(to)?;
    let len = io::copy(&mut source, &mut out)?;
    if len != source.metadata()?.len() {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    out.sync_all()
}

// Only original recordings and the hub's one-level trash slots belong here.
// Never copy executables, game mods, backups, logs, or a stale session.
fn recordings(from: &Path, to: &Path, depth: u8) -> io::Result<()> {
    mods::plain(from).map_err(other)?;
    for item in fs::read_dir(from)? {
        let item = item?;
        let path = item.path();
        let dst = to.join(item.file_name());
        if path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("mkxr"))
        {
            copy_file(&path, &dst)?;
        } else if (depth == 0 && item.file_name() == "deleted")
            || (depth == 1 && item.file_type()?.is_dir())
        {
            mods::plain(&path).map_err(other)?;
            fs::create_dir(&dst)?;
            recordings(&path, &dst, depth + 1)?;
        }
    }
    Ok(())
}

fn migrate(previous: &Path, target: &Path) -> io::Result<()> {
    let parent = target.parent().ok_or(io::ErrorKind::InvalidInput)?;
    mods::plain(parent).map_err(other)?;
    if mods::exists(target).map_err(other)? {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    let stage = tempfile::Builder::new()
        .prefix(".mkx-import-")
        .tempdir_in(parent)?;
    let old = previous.join("records");
    let new = stage.path().join("records");
    fs::create_dir(&new)?;
    // Refuse to copy an active or incompletely closed database.
    let closed = || -> io::Result<()> {
        for ext in [
            "archive.db-wal",
            "archive.db-shm",
            "archive.db-journal",
            "archive.db.key.pending",
        ] {
            if mods::exists(&old.join(ext)).map_err(other)? {
                return Err(io::ErrorKind::WouldBlock.into());
            }
        }
        Ok(())
    };
    closed()?;
    if mods::exists(&previous.join("settings.json")).map_err(other)? {
        copy_file(
            &previous.join("settings.json"),
            &stage.path().join("settings.json"),
        )?;
    }
    let database = old.join("archive.db");
    if mods::exists(&database).map_err(other)? {
        let _hold = File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&database)?;
        for name in ["archive.db", "archive.db.key"] {
            copy_file(&old.join(name), &new.join(name))?;
        }
        copy_file(
            &previous.join("history.checkpoint"),
            &stage.path().join("history.checkpoint"),
        )?;
        let future = parent
            .canonicalize()?
            .join(target.file_name().ok_or(io::ErrorKind::InvalidInput)?)
            .join("records");
        mkx_archive::verify_migration(&new, &old, &future)
            .map_err(|_| io::ErrorKind::InvalidData)?;
        recordings(&old, &new, 0)?;
        closed()?;
    } else if mods::exists(&old.join("archive.db.key")).map_err(other)?
        || mods::exists(&previous.join("history.checkpoint")).map_err(other)?
    {
        return Err(io::ErrorKind::InvalidData.into());
    } else if mods::exists(&old).map_err(other)? {
        recordings(&old, &new, 0)?;
    }
    fs::rename(stage.path(), target)
}

fn legacy(source: &Path) -> bool {
    source.is_absolute()
        && ["settings.json", "records/archive.db", "history.checkpoint"]
            .iter()
            .any(|name| mods::exists(&source.join(name)).unwrap_or(false))
}
fn previous(program: &Path) -> Option<PathBuf> {
    if legacy(program) {
        return Some(program.to_owned());
    }
    let game = app::game_folder(&settings::Settings::default())?;
    connection::previous_copy(&game.retail).filter(|p| legacy(p))
}

fn confirm(previous: &Path, target: &Path) -> bool {
    let copy = tr!("Скопировать", "Copy");
    let fresh = tr!("Начать заново", "Start fresh");
    let answer=MessageDialog::new().set_title("MKX Hub").set_description(tr!(format,
        "Скопировать историю матчей, повторы и настройки в общую папку хаба?\n\nИз папки\n{}\n\nВ папку\n{}\n\nПрежняя копия останется на месте. Если для повторов выбрана отдельная папка, хаб продолжит использовать её.",
        "Copy match history, replays and settings to the shared hub folder?\n\nFrom\n{}\n\nTo\n{}\n\nThe original files will stay in place. If you chose a separate replay folder, the hub will keep using it.",
        previous.display(),target.display()))
        .set_buttons(MessageButtons::YesNoCancelCustom(copy.into(),fresh.into(),tr!("Отмена","Cancel").into())).show();
    if answer == MessageDialogResult::Yes || answer == MessageDialogResult::Custom(copy.into()) {
        if migrate(previous, target).is_ok() {
            return true;
        }
        MessageDialog::new().set_title("MKX Hub").set_level(MessageLevel::Error)
            .set_description(tr!("Не удалось скопировать библиотеку. Прежние файлы сохранены. Закройте игру и другие копии хаба, проверьте свободное место и доступ к обеим папкам. Затем повторите запуск.",
            "Could not copy the library. Your original files are intact. Close the game and other copies of the hub, check free space and access to both folders, then try again.")).show();
        return false;
    }
    answer == MessageDialogResult::No || answer == MessageDialogResult::Custom(fresh.into())
}

pub(crate) fn prepare(background: bool) -> bool {
    let dir = settings::data_dir();
    let program = settings::exe_dir();
    if dir != program
        && !dir.parent().is_some_and(|base| {
            mods::exists(base).is_ok_and(|exists| exists || fs::create_dir(base).is_ok())
                && mods::plain(base).is_ok()
        })
    {
        unavailable(Some(&dir));
        return false;
    }
    if dir != program
        && matches!(mods::exists(&dir), Ok(false))
        && let Some(source) = previous(&program)
        && (background || !confirm(&source, &dir))
    {
        return false;
    }
    if !mods::exists(&dir).is_ok_and(|exists| exists || fs::create_dir(&dir).is_ok())
        || mods::plain(&dir).is_err()
        || !dir.is_dir()
        || tempfile::NamedTempFile::new_in(&dir).is_err()
    {
        unavailable(Some(&dir));
        return false;
    }
    true
}

/// Called only by the per-user uninstaller. Never remove the library or a
/// registration pointing to another copy.
pub(crate) fn disconnect_for_removal() -> Result<(), ()> {
    use super::{association, startup};
    if !settings::exe_dir().join("Uninstall.exe").is_file() {
        return Err(());
    }
    let _desktop = mkx_game::session::Desktop::reserve().map_err(|_| ())?;
    if !matches!(super::win::checked_pid(), Ok(None)) {
        return Err(());
    }
    let cfg = settings::Settings::load().map_err(|_| ())?;
    let program = settings::exe_dir();
    if mods::backup_dir(&program).is_some() {
        return Err(());
    }
    if let Some(game) = app::game_folder(&cfg) {
        let plugin = connection::active_plugin(&program);
        if connection::connected(&game.retail, &plugin) {
            let _guard = mkx_game::session::claim_game().map_err(|_| ())?;
            connection::change(&game.retail, &plugin, true).map_err(|_| ())?;
        }
    }
    super::connection::remove_shared(&program).map_err(|_| ())?;
    if matches!(association::status(), Ok(association::Status::On)) {
        association::change(false).map_err(|_| ())?;
    }
    if matches!(startup::status(), Ok(startup::Status::On)) {
        startup::change(startup::Status::On, false).map_err(|_| ())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_library_is_copied_once_without_executables_or_sessions() {
        let t = tempfile::tempdir().unwrap();
        let old = t.path().join("old");
        let target = t.path().join("MKX Hub");
        fs::create_dir_all(old.join("records/deleted/a")).unwrap();
        for f in [
            "settings.json",
            "MKX-Hub.session",
            "records/test.mkxr",
            "records/skip.dll",
            "records/deleted/a/match.mkxr",
        ] {
            fs::write(old.join(f), b"original").unwrap();
        }
        migrate(&old, &target).unwrap();
        assert_eq!(fs::read(target.join("settings.json")).unwrap(), b"original");
        assert_eq!(
            fs::read(target.join("records/test.mkxr")).unwrap(),
            b"original"
        );
        assert!(target.join("records/deleted/a/match.mkxr").exists());
        assert!(!target.join("MKX-Hub.session").exists());
        assert!(!target.join("records/skip.dll").exists());
        fs::write(old.join("records/test.mkxr"), b"second").unwrap();
        assert!(migrate(&old, &target).is_err());
        assert_eq!(
            fs::read(target.join("records/test.mkxr")).unwrap(),
            b"original"
        );
    }

    #[test]
    fn incomplete_or_open_library_never_leaves_a_partial_destination() {
        let t = tempfile::tempdir().unwrap();
        let old = t.path().join("old");
        let target = t.path().join("MKX Hub");
        fs::create_dir_all(old.join("records")).unwrap();
        for name in [
            "archive.db-wal",
            "archive.db.key.pending",
            "archive.db.key",
            "archive.db",
        ] {
            let path = old.join("records").join(name);
            fs::write(&path, b"incomplete").unwrap();
            assert!(migrate(&old, &target).is_err());
            assert!(!target.exists());
            assert_eq!(fs::read(&path).unwrap(), b"incomplete");
            fs::remove_file(path).unwrap();
        }
    }

    #[test]
    fn migration_validates_the_snapshot_without_touching_the_source() {
        let t = tempfile::tempdir().unwrap();
        let old = t.path().join("original");
        let records = old.join("records");
        let target = t.path().join("MKX Hub");
        fs::create_dir_all(&records).unwrap();
        mkx_archive::protect_history(records.clone());
        let path = records.join("test.mkxr");
        let raw = include_bytes!("../../crates/record/testdata/v1.0-result.mkxr");
        fs::write(&path, raw).unwrap();
        mkx_archive::sync(&records, true).unwrap();
        mkx_archive::Editor::open(&records, &path)
            .unwrap()
            .remove()
            .unwrap();
        let before = fs::read(records.join("archive.db")).unwrap();
        migrate(&old, &target).unwrap();
        assert_eq!(fs::read(records.join("archive.db")).unwrap(), before);
        for f in ["records/archive.db.key", "history.checkpoint"] {
            assert_eq!(
                fs::read(old.join(f)).unwrap(),
                fs::read(target.join(f)).unwrap()
            );
        }
        fs::write(old.join("history.checkpoint"), b"bad").unwrap();
        let bad = t.path().join("broken");
        assert!(migrate(&old, &bad).is_err());
        assert!(!bad.exists());
    }
}
