//! One-session isolation of local ASI plugins. Never move a DLL or follow links.
use super::{connection, settings, win};
use mkx_locale::tr;
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_RENAME_INFO, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FileRenameInfo, GetFileInformationByHandle, SetFileInformationByHandle,
};

type Result<T> = std::result::Result<T, String>;
use mkx_game::mods::{DIRS, check_libraries, local_plugins};
const JOURNAL: &str = "pending.json";
const MAX_JOURNAL_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Item {
    pub(crate) path: PathBuf,
    pub(crate) hash: String,
    volume: u32,
    id: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    retail: PathBuf,
    files: Vec<Item>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    temporary: Option<String>,
}

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub(crate) struct Review {
    pub(crate) files: Vec<Item>,
    pub(crate) needs_loader: bool,
    pub(crate) frame_lab: bool,
    #[cfg(feature = "mod-manager")]
    pub(crate) group: Option<String>,
}

// Reject ambiguous names before moving anything. The very same plan must
// also be acceptable to recovery, even on a case-sensitive directory.
fn valid_plan(plan: &Plan) -> bool {
    let mut paths = std::collections::HashSet::new();
    !plan.files.is_empty()
        && plan
            .temporary
            .as_ref()
            .is_none_or(|id| id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        && plan.files.iter().all(|item| {
            valid(&item.path)
                && item.hash.len() == 64
                && item.hash.bytes().all(|b| b.is_ascii_hexdigit())
                && paths.insert(item.path.to_string_lossy().to_lowercase())
        })
}

fn error(e: std::io::Error) -> String {
    e.to_string()
}

// symlink_metadata avoids following only the last component. Check from
// the root down, even if the leaf may not exist yet.
fn check_path(path: &Path) -> std::io::Result<()> {
    let parents = path.ancestors().collect::<Vec<_>>();
    for parent in parents.into_iter().rev() {
        let md = fs::symlink_metadata(parent)?;
        if md.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(std::io::Error::other(tr!(
                format,
                "Обнаружена ссылка: {}",
                "Link detected: {}",
                parent.display()
            )));
        }
    }
    Ok(())
}

pub(crate) fn plain(path: &Path) -> Result<()> {
    check_path(path).map_err(error)
}

pub(crate) fn exists(p: &Path) -> Result<bool> {
    match check_path(p) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(error(e)),
    }
}

fn valid(name: &Path) -> bool {
    let parts: Vec<_> = name.components().collect();
    let Some(s) = name.to_str() else { return false };
    if s.contains([':', '/', '*', '?', '"', '<', '>', '|'])
        || s.split('\\').count() != parts.len()
        || s.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        || parts.iter().any(
            |c| !matches!(c, Component::Normal(n) if !n.to_string_lossy().ends_with([' ','.'])),
        )
    {
        return false;
    }
    let depth = match parts.len() {
        1 => true,
        2 | 3 => DIRS
            .iter()
            .any(|dir| parts[0].as_os_str().eq_ignore_ascii_case(dir)),
        _ => false,
    };
    depth
        && name
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("asi"))
        && !name
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("MKX-Hub.asi"))
}

pub(crate) fn file_info(f: &File) -> Result<BY_HANDLE_FILE_INFORMATION> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the live file handle and output buffer are valid for this call.
    if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) } == 0 {
        return Err(error(std::io::Error::last_os_error()));
    }
    Ok(info)
}

fn identify(path: &Path, relative: &Path) -> Result<Item> {
    open_item(path, relative, false).map(|(item, _)| item)
}

// Only the transfer needs rename rights. Keep the file protected against
// writes and competing renames until the destination has been verified.
fn open_item(path: &Path, relative: &Path, moving: bool) -> Result<(Item, File)> {
    plain(path)?;
    if !valid(relative) {
        return Err(tr!(
            format,
            "Неподдерживаемый путь: {}",
            "Unsupported path: {}",
            relative.display()
        ));
    }
    let mut f = OpenOptions::new()
        .access_mode(FILE_GENERIC_READ | if moving { DELETE } else { 0 })
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .share_mode(if moving {
            FILE_SHARE_READ
        } else {
            FILE_SHARE_READ | FILE_SHARE_DELETE
        })
        .open(path)
        .map_err(error)?;
    let info = file_info(&f)?;
    if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || info.nNumberOfLinks != 1
        || !f.metadata().map_err(error)?.is_file()
    {
        return Err(tr!(
            format,
            "Необычный файл или несколько ссылок: {}",
            "Unexpected file or multiple links: {}",
            path.display()
        ));
    }
    let mut bytes = Vec::new();
    (&mut f)
        .take(128 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(error)?;
    if bytes.len() > 128 * 1024 * 1024 {
        return Err(tr!("Слишком большой ASI", "ASI file too large").into());
    }
    Ok((
        Item {
            path: relative.to_owned(),
            hash: connection::digest(&bytes)?,
            volume: info.dwVolumeSerialNumber,
            id: (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
        },
        f,
    ))
}

pub(crate) fn verify_lab_review(retail: &Path, app: &Path, confirmed: &Review) -> Result<()> {
    idle()?;
    let current = scan(retail, app)?;
    if current != *confirmed || !current.frame_lab || current.files.len() != 1 {
        return Err(tr!(
            "Файлы Frame Lab или загрузчика изменились. Откройте хаб заново.",
            "Frame Lab or loader files changed. Reopen the hub."
        )
        .into());
    }
    idle()
}

pub(crate) fn joint_session(retail: &Path, app: &Path, confirmed: &Review) -> Result<()> {
    let _access = mkx_game::session::claim_game().map_err(error)?;
    verify_lab_review(retail, app, confirmed)?;
    if confirmed.needs_loader || !connection::connected(retail, &connection::active_plugin(app)) {
        return Err(connection::unverified_binding());
    }
    Ok(())
}

#[cfg(feature = "mod-manager")]
pub(crate) fn verify_group(retail: &Path, app: &Path, confirmed: &Review) -> Result<()> {
    idle()?;
    if confirmed.group.is_none() || confirmed.files.is_empty() || scan(retail, app)? != *confirmed {
        return Err(tr!(
            "Набор модов изменился. Проверьте папку игры ещё раз.",
            "The mod list changed. Rescan the game folder."
        )
        .into());
    }
    idle()
}

pub(crate) fn scan(retail: &Path, app: &Path) -> Result<Review> {
    plain(retail)?;
    let mut files = vec![];
    for path in local_plugins(retail).map_err(error)? {
        let relative = path.strip_prefix(retail).map_err(|e| e.to_string())?;
        files.push(identify(&path, relative)?);
    }
    check_libraries(retail).map_err(|e|tr!(format, "Проверьте сторонние библиотеки или настройки загрузчика ({e}). Файлы оставлены на месте.", "Check third-party libraries or loader settings ({e}). Files left in place."))?;
    let frame_lab = !files.is_empty() && mkx_game::mods::frame_lab(retail);
    let missing = !exists(&retail.join("dinput8.dll"))?;
    if !missing {
        connection::verify_loader(retail)?;
        if exists(&retail.join("dinput8.ini"))?
            && !connection::connected(retail, &connection::active_plugin(app))
        {
            return Err(connection::unverified_binding());
        }
    } else if frame_lab && files.len() == 1 {
        let plugin = connection::active_plugin(app);
        if !connection::connected(retail, &plugin) {
            connection::check_temporary(retail, &plugin)?;
        }
    } else if !files.is_empty() {
        check_location(app, retail)?;
        let plugin = connection::active_plugin(app);
        // Only the manager can reconnect a reviewed group to an existing
        // binding. A different INI must still fail the empty-slot check.
        if !cfg!(feature = "mod-manager") || !connection::connected(retail, &plugin) {
            connection::check_temporary(retail, &plugin)?;
        }
    }
    Ok(Review {
        #[cfg(feature = "mod-manager")]
        group: if files.is_empty()
            || (files.len() == 1 && frame_lab && (missing || !connection::legacy_loader(retail)))
        {
            None
        } else {
            Some(mkx_game::mods::mod_set(retail).map_err(error)?)
        },
        frame_lab,
        needs_loader: missing && !files.is_empty(),
        files,
    })
}

fn idle() -> Result<()> {
    #[cfg(not(test))]
    if win::checked_pid()?.is_some() {
        return Err(tr!(
            "Для работы с модами закройте игру.",
            "Close the game before managing mods."
        )
        .into());
    }
    Ok(())
}

// Keep the journal exclusively open until staging finishes. Only discard
// our own unpublished file on error, never a path that may have been reused.
fn publish_plan(base: &Path, write: impl FnOnce(&mut File) -> std::io::Result<()>) -> Result<File> {
    let mut file = File::options()
        .write(true)
        .access_mode(FILE_GENERIC_WRITE | DELETE)
        .create_new(true)
        .share_mode(0)
        .open(base.join("plan.tmp"))
        .map_err(error)?;
    // An abrupt process exit skips Rust destructors. Let Windows discard
    // partial writes until the draft has been flushed and is ready to publish.
    let result = win::remove_on_close(&file)
        .and_then(|_| write(&mut file).map_err(error))
        .and_then(|_| file.sync_all().map_err(error))
        .and_then(|_| win::set_delete_on_close(&file, false))
        .and_then(|_| rename_open(&file, &base.join(JOURNAL)));
    if let Err(cause) = result {
        win::remove_on_close(&file).map_err(|cleanup| format!("{cause} · {cleanup}"))?;
        return Err(cause);
    }
    file.sync_all().map_err(error)?;
    Ok(file)
}

// FILE_RENAME_INFO has a variable-length UTF-16 tail. A zeroed header
// requests no replacement and an absolute destination on the same volume.
fn rename_open(file: &File, to: &Path) -> Result<()> {
    use std::mem::{offset_of, size_of, size_of_val};
    let name: Vec<u16> = to.as_os_str().encode_wide().collect();
    if !to.is_absolute() || name.contains(&0) || name.len() > 32767 {
        return Err(tr!("Недопустимый путь назначения", "Invalid destination path").into());
    }
    let bytes = size_of_val(name.as_slice());
    // Windows can scan the destination as a terminated DOS path before
    // renaming. Reserve a zero even when the name ends on a word boundary.
    // FileNameLength counts only the bytes preceding that terminator.
    let len = (offset_of!(FILE_RENAME_INFO, FileName) + bytes + size_of::<u16>())
        .max(size_of::<FILE_RENAME_INFO>());
    let mut buffer = vec![0usize; len.div_ceil(size_of::<usize>())];
    let ptr = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // SAFETY: usize storage provides pointer alignment and at least len bytes.
    // Copying only the name leaves the final UTF-16 code unit zeroed.
    // The owned handle has DELETE access and remains live through the call.
    let ok = unsafe {
        (*ptr).FileNameLength = bytes as u32;
        let dest = buffer
            .as_mut_ptr()
            .cast::<u8>()
            .add(offset_of!(FILE_RENAME_INFO, FileName))
            .cast::<u16>();
        std::ptr::copy_nonoverlapping(name.as_ptr(), dest, name.len());
        SetFileInformationByHandle(file.as_raw_handle(), FileRenameInfo, ptr.cast(), len as u32)
    };
    if ok == 0 {
        let cause = std::io::Error::last_os_error();
        return Err(format!("{} — {cause}", to.display()));
    }
    Ok(())
}

fn transfer(item: &Item, from: &Path, to: &Path) -> Result<()> {
    plain(
        to.parent()
            .ok_or(tr!("Недопустимый путь", "Invalid path"))?,
    )?;
    let (observed, file) = open_item(from, &item.path, true)?;
    if observed != *item {
        return Err(tr!(
            format,
            "Файл изменился: {}",
            "File changed: {}",
            from.display()
        ));
    }
    idle()?;
    rename_open(&file, to)?;
    if identify(to, &item.path)? != *item {
        return Err(tr!(
            "Проверка перенесённого файла не прошла",
            "Moved file failed verification"
        )
        .into());
    }
    Ok(())
}

fn vault(app: &Path) -> PathBuf {
    app.join("backups").join("mods")
}

// Do not replace the executable that owns a migration or recovery journal.
pub(crate) fn ready_for_update(app: &Path) -> bool {
    let dir = vault(app);
    match exists(&dir) {
        Ok(false) => true,
        Ok(true) => fs::read_dir(dir).is_ok_and(|mut entries| entries.next().is_none()),
        Err(_) => false,
    }
}

// Offer a copyable location only for an existing, non-redirected backup folder.
pub(crate) fn backup_dir(app: &Path) -> Option<PathBuf> {
    let dir = vault(app);
    (app.is_absolute() && plain(&dir).is_ok() && dir.is_dir()).then_some(dir)
}

// A successful restore leaves an empty journal directory. It must not
// block uninstall or keep the installation folder occupied on reinstall.
pub(crate) fn release_backup(app: &Path) -> Result<()> {
    let dir = vault(app);
    if exists(&dir)? {
        // Non-recursive removal fails if any backup or plan still exists.
        fs::remove_dir(&dir).map_err(error)?;
    }
    let parent = app.join("backups");
    if exists(&parent)? {
        let _ = fs::remove_dir(parent);
    }
    Ok(())
}

fn slot(vault: &Path, i: usize) -> PathBuf {
    vault.join(format!("{i}.disabled"))
}

// A missing or truncated journal cannot account for extra backup slots.
fn check_slots(base: &Path, count: usize) -> Result<()> {
    for entry in fs::read_dir(base).map_err(error)? {
        let path = entry.map_err(error)?.path();
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("disabled"))
        {
            continue;
        }
        let index = path
            .file_stem()
            .and_then(|n| n.to_str())
            .and_then(|n| n.parse::<usize>().ok());
        if !index.is_some_and(|i| i < count && path == slot(base, i)) {
            return Err(tr!(
                format,
                "В журнале нет файла резерва. Проверьте {}",
                "Backup file missing from journal. Check {}",
                path.display()
            ));
        }
    }
    Ok(())
}

pub(crate) fn recover(app: &Path, retail: &Path) -> Result<()> {
    let base = vault(app);
    let journal = base.join(JOURNAL);
    if !exists(&base)? {
        return Ok(());
    }
    if !exists(&journal)? {
        return check_slots(&base, 0);
    }
    idle()?;
    // Keep the plan locked from parsing through removal. A second recovery
    // must not move files or replace the journal while this one is running.
    let mut file = File::options()
        .access_mode(FILE_GENERIC_READ | DELETE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .share_mode(0)
        .open(&journal)
        .map_err(|e| format!("{} — {e}", journal.display()))?;
    let unfinished = || {
        tr!(
            format,
            "Не удалось подтвердить журнал восстановления. Проверьте резерв в {}",
            "Could not verify the recovery journal. Check the backup in {}",
            base.display()
        )
    };
    let metadata = file.metadata().map_err(|_| unfinished())?;
    if !metadata.is_file()
        || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || metadata.len() > MAX_JOURNAL_BYTES as u64
        || file_info(&file)?.nNumberOfLinks != 1
    {
        return Err(unfinished());
    }
    let mut bytes = vec![0; metadata.len() as usize];
    file.read_exact(&mut bytes).map_err(|_| unfinished())?;
    let plan: Plan = serde_json::from_slice(&bytes).map_err(|_| unfinished())?;
    if plan.retail != retail || !valid_plan(&plan) {
        return Err(unfinished());
    }
    check_slots(&base, plan.files.len())?;
    if let Some(id) = &plan.temporary {
        idle()?;
        connection::finish_temporary(retail, &connection::active_plugin(app), id)
            .map_err(|e| format!("{e}\n{}", base.display()))?;
    }
    let mut errors = vec![];
    let mut missing = vec![];
    for (i, item) in plan.files.iter().enumerate() {
        let from = slot(&base, i);
        let to = retail.join(&item.path);
        let result = match exists(&from) {
            Err(e) => Err(format!("{} — {e}", from.display())),
            Ok(true) => transfer(item, &from, &to),
            Ok(false) => match identify(&to, &item.path) {
                Ok(found) if found == *item => Ok(()),
                _ => {
                    missing.push(item.path.display().to_string());
                    continue;
                }
            },
        };
        if let Err(e) = result {
            errors.push(e)
        }
    }
    if !missing.is_empty() {
        errors.push(tr!(
            format,
            "Исходные файлы изменились или отсутствуют.\nПапка игры: {}\n\n{}",
            "Original files changed or missing.\nGame folder: {}\n\n{}",
            retail.display(),
            missing.join("\n")
        ));
    }
    if !errors.is_empty() {
        return Err(tr!(
            format,
            "{}\n\nПапка резерва: {}",
            "{}\n\nBackup folder: {}",
            errors.join("\n"),
            base.display()
        ));
    }
    check_slots(&base, 0)?;
    win::remove_on_close(&file).map_err(|e| format!("{} — {e}", journal.display()))
}

#[cfg(test)]
fn stage(app: &Path, retail: &Path, files: Vec<Item>) -> Result<()> {
    stage_session(app, retail, files, None)
}

fn check_location(app: &Path, retail: &Path) -> Result<()> {
    let drive = |p: &Path| match p.components().next() {
        Some(Component::Prefix(x)) => match x.kind() {
            std::path::Prefix::Disk(d) => Some(d.to_ascii_uppercase()),
            _ => None,
        },
        _ => None,
    };
    plain(app)?;
    plain(retail)?;
    let inside = fs::canonicalize(app)
        .map_err(error)?
        .to_string_lossy()
        .to_lowercase();
    let root = fs::canonicalize(
        retail
            .parent()
            .and_then(Path::parent)
            .ok_or(tr!("Недопустимый каталог игры", "Invalid game folder"))?,
    )
    .map_err(error)?
    .to_string_lossy()
    .to_lowercase();
    if Path::new(&inside).starts_with(&root) || drive(app).is_none() || drive(app) != drive(retail)
    {
        return Err(tr!(
            "Резерв должен быть вне игры на том же локальном диске.",
            "Backups must be outside the game folder on the same local drive."
        )
        .into());
    }
    Ok(())
}

fn stage_session(
    app: &Path,
    retail: &Path,
    files: Vec<Item>,
    setup: Option<connection::Temporary>,
) -> Result<()> {
    idle()?;
    let base = vault(app);
    check_location(app, retail)?;
    for dir in [app.join("backups"), base.clone()] {
        if !exists(&dir)? {
            fs::create_dir(&dir).map_err(error)?;
        }
        plain(&dir)?;
    }
    let plan = Plan {
        retail: retail.to_owned(),
        files,
        temporary: setup.as_ref().map(connection::Temporary::id).transpose()?,
    };
    let bytes = serde_json::to_vec(&plan).map_err(|e| e.to_string())?;
    if !valid_plan(&plan)
        || bytes.len() > MAX_JOURNAL_BYTES
        || fs::read_dir(&base).map_err(error)?.next().is_some()
    {
        return Err(tr!(
            "Проверьте папку backups\\mods перед переносом",
            "Check backups\\mods before moving files"
        )
        .into());
    }
    let _journal = publish_plan(&base, |file| file.write_all(&bytes))?;
    for (i, item) in plan.files.iter().enumerate() {
        transfer(item, &retail.join(&item.path), &slot(&base, i))?;
    }
    if let Some(setup) = setup {
        idle()?;
        check_libraries(retail).map_err(error)?;
        if !local_plugins(retail).map_err(error)?.is_empty() {
            return Err(tr!("Обнаружены новые моды.", "New mods detected.").into());
        }
        setup.publish()?;
    }
    Ok(())
}

pub(crate) fn begin(retail: &Path, confirmed: &Review) -> Result<Child> {
    let app = settings::exe_dir();
    begin_in(&app, retail, confirmed, || {
        // A crash of the desktop also closes the helper's stdin.
        Command::new(std::env::current_exe().map_err(error)?)
            .arg("--restore-mods")
            .stdin(Stdio::piped())
            .spawn()
            .map_err(error)
    })
}

fn begin_in<T>(
    app: &Path,
    retail: &Path,
    confirmed: &Review,
    start: impl FnOnce() -> Result<T>,
) -> Result<T> {
    idle()?;
    let plugin = connection::active_plugin(app);
    if confirmed.needs_loader {
        // Synchronization takes the game lock itself. Recheck the entire
        // review after acquiring that lock for the rest of the operation.
        connection::sync_temporary(&plugin)?;
    }
    let _access = mkx_game::session::claim_game().map_err(|_| {
        tr!(
            "Доступ к игре занят. Моды не изменены.",
            "Game access busy. Mods unchanged."
        )
        .to_owned()
    })?;
    let review = scan(retail, app)?;
    if review.files.is_empty() || &review != confirmed {
        return Err(tr!(
            "Моды или загрузчик изменились. Повторите проверку.",
            "The mods or loader changed. Check again."
        )
        .into());
    }
    idle()?;
    let helper = start()?;
    let setup = if review.needs_loader {
        Some(connection::Temporary::reserve(retail, &plugin)?)
    } else {
        None
    };
    let attempt = stage_session(app, retail, review.files, setup).and_then(|_| {
        if !scan(retail, app)?.files.is_empty() {
            return Err(tr!("Обнаружены новые моды.", "New mods detected.").into());
        }
        if review.needs_loader {
            connection::verify_loader(retail)?;
            if !connection::connected(retail, &plugin) {
                return Err(connection::unverified_binding());
            }
        }
        idle()
    });
    if let Err(e) = attempt {
        return match recover(app, retail) {
            Ok(()) => Err(e),
            Err(r) => Err(format!("{e} · {r}")),
        };
    }
    Ok(helper)
}

pub(crate) fn watch() {
    let mut signal = [0u8; 1];
    if !matches!(std::io::stdin().read(&mut signal), Ok(0)) {
        return;
    }
    let app = settings::exe_dir();
    if !vault(&app).join(JOURNAL).is_file() {
        return;
    }
    while let Ok(Some(_)) = win::checked_pid() {
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    for _ in 0..50 {
        if let Ok(_lock) = mkx_game::session::Desktop::reserve() {
            let result = settings::Settings::load()
                .map_err(|e| e.message().to_owned())
                .and_then(|settings| {
                    settings.language.apply();
                    super::app::game_folder(&settings).ok_or_else(|| {
                        tr!(
                            "Не удалось найти папку игры.",
                            "Could not find the game folder."
                        )
                        .to_owned()
                    })
                })
                .and_then(|game| recover(&app, &game.retail));
            if let Err(e) = result {
                let folder = vault(&app);
                let mut message = tr!(
                    format,
                    "Не удалось вернуть все моды. Нажмите Ctrl+C, чтобы скопировать сообщение.\n\n{e}",
                    "Some mods could not be restored. Press Ctrl+C to copy this message.\n\n{e}"
                );
                if !e.contains(folder.to_string_lossy().as_ref()) {
                    message.push_str(&tr!(
                        format,
                        "\n\nПапка резерва: {}",
                        "\n\nBackup folder: {}",
                        folder.display()
                    ));
                }
                rfd::MessageDialog::new()
                    .set_title(tr!("Восстановление модов", "Restore mods"))
                    .set_description(message)
                    .show();
            }
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let retail = root.path().join("game/Binaries/Retail");
        let app = root.path().join("Лаунчер");
        fs::create_dir_all(&retail).unwrap();
        fs::create_dir(&app).unwrap();
        (root, retail, app)
    }

    #[test]
    fn missing_loader_must_not_hide_a_foreign_configuration_or_damaged_package() {
        let (_root, retail, app) = fixture();
        assert_eq!(scan(&retail, &app).unwrap(), Review::default());
        let mod_path = retail.join("original.asi");
        fs::write(&mod_path, b"original").unwrap();
        fs::write(app.join("MKX-Hub.asi"), b"module").unwrap();
        fs::write(app.join("Ultimate-ASI-Loader.bin"), b"wrong").unwrap();
        assert!(scan(&retail, &app).is_err());
        let ini = retail.join("dinput8.ini");
        fs::write(&ini, b"other settings").unwrap();
        assert!(scan(&retail, &app).is_err());
        assert_eq!(fs::read(&ini).unwrap(), b"other settings");
        fs::write(retail.join("dinput8.dll"), b"unknown").unwrap();
        assert!(scan(&retail, &app).is_err());
        assert_eq!(fs::read(&mod_path).unwrap(), b"original");
        assert!(!vault(&app).exists());
    }

    #[test]
    #[ignore = "requires the local release payload"]
    fn missing_loader_session_and_recovery() -> Result<()> {
        let (_root, retail, app) = fixture();
        let plugin = app.join("MKX-Hub.asi");
        let payload = app.join("Ultimate-ASI-Loader.bin");
        let dll = retail.join("dinput8.dll");
        let ini = retail.join("dinput8.ini");
        let base = vault(&app);
        let sample = retail.join("sample.asi");
        let nested = retail.join("scripts").join("Pack").join("Мод.ASI");
        fs::create_dir_all(nested.parent().unwrap()).unwrap();
        fs::write(&nested, b"nested").unwrap();
        fs::write(&sample, b"first").unwrap();
        fs::write(&plugin, b"fixture").unwrap();
        fs::copy(std::env::var_os("MKX_TEST_LOADER").unwrap(), &payload).unwrap();
        let list = scan(&retail, &app)?;
        assert!(list.needs_loader && list.files.len() == 2);
        assert!(sample.exists() && nested.exists());
        assert!(!dll.exists() && !ini.exists() && !base.exists());

        // The confirmation describes one exact file set and loader state.
        fs::write(&sample, b"changed").unwrap();
        assert!(begin_in(&app, &retail, &list, || Ok(())).is_err());
        fs::write(&sample, b"first").unwrap();
        fs::copy(&payload, &dll).unwrap();
        assert!(begin_in(&app, &retail, &list, || Ok(())).is_err());
        let existing = scan(&retail, &app)?;
        assert!(!existing.needs_loader);
        fs::remove_file(&dll).unwrap();
        assert!(begin_in(&app, &retail, &existing, || Ok(())).is_err());
        assert!(sample.exists() && nested.exists() && !base.exists());
        let list = scan(&retail, &app)?;
        assert!(
            begin_in(&app, &retail, &list, || Err::<(), _>(
                "cannot start recovery".into()
            ))
            .is_err()
        );
        assert!(!dll.exists() && !ini.exists() && !base.exists());
        let session = || begin_in(&app, &retail, &list, || Ok(()));
        session()?;
        assert!(!sample.exists() && !nested.exists());
        assert!(connection::connected(&retail, &plugin));
        connection::verify_loader(&retail)?;
        recover(&app, &retail)?;
        assert!(!dll.exists() && !ini.exists() && !base.join(JOURNAL).exists());
        assert_eq!(fs::read(&nested).unwrap(), b"nested");
        assert_eq!(fs::read(&sample).unwrap(), b"first");
        recover(&app, &retail)?;

        // The same bytes with a different file identity are not ours to delete.
        session()?;
        let original = app.join("prior.dll");
        fs::rename(&dll, &original).unwrap();
        fs::copy(&original, &dll).unwrap();
        assert!(recover(&app, &retail).is_err());
        assert!(dll.exists() && ini.exists() && base.join(JOURNAL).exists());
        assert!(!sample.exists() && !nested.exists());
        fs::remove_file(&dll).unwrap();
        fs::rename(&original, &dll).unwrap();
        let settings = fs::read(&ini).unwrap();
        fs::write(&ini, b"foreign").unwrap();
        assert!(recover(&app, &retail).is_err());
        assert_eq!(fs::read(&ini).unwrap(), b"foreign");
        fs::write(&ini, settings).unwrap();
        recover(&app, &retail)?;
        assert!(!dll.exists() && !ini.exists());

        // A crash between publishing the INI and the loader leaves only the INI.
        session()?;
        fs::remove_file(&dll).unwrap();
        recover(&app, &retail)?;
        assert!(!ini.exists() && sample.exists() && nested.exists());
        // A preinstalled verified loader must survive normal isolation.
        fs::copy(&payload, &dll).unwrap();
        let confirmed = scan(&retail, &app)?;
        begin_in(&app, &retail, &confirmed, || Ok(()))?;
        recover(&app, &retail)?;
        assert!(dll.exists() && !ini.exists());
        assert_eq!(fs::read(&sample).unwrap(), b"first");
        Ok(())
    }

    #[test]
    fn only_empty_mod_backups_can_be_released() {
        let (_root, _retail, app) = fixture();
        let base = vault(&app);
        release_backup(&app).unwrap();
        fs::create_dir_all(&base).unwrap();
        let file = slot(&base, 0);
        fs::write(&file, b"retained").unwrap();
        assert!(release_backup(&app).is_err());
        assert_eq!(fs::read(&file).unwrap(), b"retained");
        fs::remove_file(file).unwrap();
        release_backup(&app).unwrap();
        assert!(!app.join("backups").exists());
    }

    #[test]
    fn backup_location_requires_an_existing_folder() {
        let (_root, _retail, app) = fixture();
        let base = vault(&app);
        assert!(backup_dir(&app).is_none());
        fs::create_dir_all(&base).unwrap();
        assert_eq!(backup_dir(&app), Some(base.clone()));
        fs::remove_dir(&base).unwrap();
        fs::write(&base, b"not a directory").unwrap();
        assert!(backup_dir(&app).is_none());
    }

    #[test]
    fn rename_preserves_exact_utf16_names_at_every_word_alignment() {
        let (_root, retail, app) = fixture();
        for n in 1..=16 {
            let name = PathBuf::from(format!("{}.asi", "я".repeat(n)));
            let path = retail.join(&name);
            let target = app.join(format!("{}.disabled", "0".repeat(n)));
            fs::write(&path, b"original").unwrap();
            let (item, file) = open_item(&path, &name, true).unwrap();
            rename_open(&file, &target).unwrap();
            assert_eq!(identify(&target, &name).unwrap(), item);
            rename_open(&file, &path).unwrap();
            assert_eq!(identify(&path, &name).unwrap(), item);
        }
    }

    #[test]
    fn held_source_cannot_be_swapped_or_overwritten() {
        let (_root, retail, app) = fixture();
        let name = Path::new("Мой мод.asi");
        let path = retail.join(name);
        let target = app.join("0.disabled");
        fs::write(&path, b"original").unwrap();
        let (item, file) = open_item(&path, name, true).unwrap();
        assert!(fs::rename(&path, retail.join("old.asi")).is_err());
        assert!(fs::write(&path, b"changed").is_err());
        fs::write(&target, b"occupied").unwrap();
        assert!(rename_open(&file, &target).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"occupied");
        fs::remove_file(&target).unwrap();
        rename_open(&file, &target).unwrap();
        assert_eq!(identify(&target, name).unwrap(), item);
    }

    #[test]
    fn partial_stage_can_resume_after_a_locked_second_file() {
        let (_root, retail, app) = fixture();
        let first = retail.join("first.asi");
        let second = retail.join("second.asi");
        fs::write(&first, b"one").unwrap();
        fs::write(&second, b"two").unwrap();
        let items =
            [&first, &second].map(|p| identify(p, Path::new(p.file_name().unwrap())).unwrap());
        let guard = File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&second)
            .unwrap();
        assert!(stage(&app, &retail, items.into()).is_err());
        assert!(!first.exists());
        assert!(second.exists());
        drop(guard);
        recover(&app, &retail).unwrap();
        assert_eq!(fs::read(first).unwrap(), b"one");
        assert_eq!(fs::read(second).unwrap(), b"two");
        assert!(!vault(&app).join(JOURNAL).exists());
    }

    #[test]
    fn short_write_and_publish_collision_allow_retry() {
        let (_root, retail, app) = fixture();
        let base = vault(&app);
        fs::create_dir_all(&base).unwrap();
        let path = retail.join("mod.asi");
        fs::write(&path, b"original").unwrap();
        let journal = base.join(JOURNAL);
        let temp = base.join("plan.tmp");
        assert!(
            publish_plan(&base, |file| {
                file.write_all(b"{")?;
                Err(std::io::Error::from_raw_os_error(112)) // ERROR_DISK_FULL
            })
            .is_err()
        );
        assert!(!temp.exists() && !journal.exists());
        fs::write(&journal, b"existing").unwrap();
        assert!(publish_plan(&base, |file| file.write_all(b"new")).is_err());
        assert_eq!(fs::read(&journal).unwrap(), b"existing");
        assert!(!temp.exists());
        fs::remove_file(journal).unwrap();
        let item = identify(&path, Path::new("mod.asi")).unwrap();
        stage(&app, &retail, vec![item]).unwrap();
        recover(&app, &retail).unwrap();
        assert_eq!(fs::read(path).unwrap(), b"original");
    }

    #[test]
    fn crash_during_journal_write_or_first_move() {
        const PHASE: &str = "MKX_TEST_JOURNAL_EXIT";
        if let Ok(phase) = std::env::var(PHASE) {
            // Only create files inside a fresh child-owned test directory.
            let root = std::env::current_dir().unwrap().join("child");
            fs::create_dir(&root).unwrap();
            let base = vault(&root.join("app"));
            let retail = root.join("game/Binaries/Retail");
            fs::create_dir_all(&base).unwrap();
            fs::create_dir_all(&retail).unwrap();
            let files = ["one.asi", "two.asi"].map(|name| {
                let path = retail.join(name);
                fs::write(&path, name).unwrap();
                identify(&path, Path::new(name)).unwrap()
            });
            let plan = Plan {
                retail,
                files: files.into(),
                temporary: None,
            };
            let bytes = serde_json::to_vec(&plan).unwrap();
            let _journal = publish_plan(&base, |file| {
                file.write_all(&bytes[..1])?;
                if phase == "write" {
                    std::process::exit(71);
                }
                file.write_all(&bytes[1..])
            })
            .unwrap();
            transfer(
                &plan.files[0],
                &plan.retail.join("one.asi"),
                &slot(&base, 0),
            )
            .unwrap();
            std::process::exit(72);
        }

        for (phase, code) in [("write", 71), ("move", 72)] {
            let temp = tempfile::tempdir().unwrap();
            let status = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "mods::tests::crash_during_journal_write_or_first_move",
                ])
                .current_dir(temp.path())
                .env(PHASE, phase)
                .status()
                .unwrap();
            assert_eq!(status.code(), Some(code));
            let root = temp.path().join("child");
            let app = root.join("app");
            let retail = root.join("game/Binaries/Retail");
            let base = vault(&app);
            assert!(!base.join("plan.tmp").exists());
            assert_eq!(base.join(JOURNAL).exists(), phase == "move");
            assert_eq!(slot(&base, 0).exists(), phase == "move");
            assert!(!slot(&base, 1).exists());
            recover(&app, &retail).unwrap();
            let files = ["one.asi", "two.asi"].map(|name| {
                let path = retail.join(name);
                assert_eq!(fs::read_to_string(&path).unwrap(), name);
                identify(&path, Path::new(name)).unwrap()
            });
            stage(&app, &retail, files.into()).unwrap();
            recover(&app, &retail).unwrap();
            assert!(fs::read_dir(&base).unwrap().next().is_none());
        }
    }

    #[test]
    fn competing_recovery_waits_for_staging_and_keeps_replacement() {
        let (_root, retail, app) = fixture();
        let base = vault(&app);
        fs::create_dir_all(&base).unwrap();
        let items = ["first.asi", "second.asi"]
            .into_iter()
            .map(|name| {
                let path = retail.join(name);
                fs::write(&path, name).unwrap();
                identify(&path, Path::new(name)).unwrap()
            })
            .collect();
        let plan = Plan {
            retail: retail.clone(),
            files: items,
            temporary: None,
        };
        let bytes = serde_json::to_vec(&plan).unwrap();
        let journal = publish_plan(&base, |file| file.write_all(&bytes)).unwrap();
        let first = retail.join("first.asi");
        let second = retail.join("second.asi");
        transfer(&plan.files[0], &first, &slot(&base, 0)).unwrap();
        assert!(recover(&app, &retail).is_err());
        assert!(!first.exists());
        fs::rename(&second, retail.join("previous")).unwrap();
        fs::write(&second, b"update").unwrap();
        assert!(transfer(&plan.files[1], &second, &slot(&base, 1)).is_err());
        drop(journal);
        assert!(recover(&app, &retail).is_err());
        assert_eq!(fs::read(first).unwrap(), b"first.asi");
        assert_eq!(fs::read(&second).unwrap(), b"update");
        assert_eq!(fs::read(base.join(JOURNAL)).unwrap(), bytes);
        fs::remove_file(&second).unwrap();
        fs::rename(retail.join("previous"), &second).unwrap();
        recover(&app, &retail).unwrap();
        assert!(!base.join(JOURNAL).exists());
    }

    #[test]
    #[ignore = "requires NTFS ACLs on the temporary directory"]
    fn denied_creation_preserves_original_and_backup() {
        let (_root, retail, app) = fixture();
        let base = vault(&app);
        fs::create_dir_all(&base).unwrap();
        let path = retail.join("mod.asi");
        fs::write(&path, b"original").unwrap();
        let attempt = || {
            stage(
                &app,
                &retail,
                vec![identify(&path, Path::new("mod.asi")).unwrap()],
            )
        };
        let deny_create = |dir: &Path, operation: &dyn Fn() -> Result<()>| {
            let tool =
                PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/icacls.exe");
            let acl = |args: &[&str]| {
                assert!(
                    Command::new(&tool)
                        .arg(dir)
                        .args(args)
                        .output()
                        .unwrap()
                        .status
                        .success()
                );
            };
            // Only this fresh test directory, without inheritance to children.
            acl(&["/deny", "*S-1-1-0:(WD)"]);
            let probe = File::create_new(dir.join("probe"));
            let result = operation();
            acl(&["/remove:d", "*S-1-1-0"]);
            assert_eq!(
                probe.unwrap_err().kind(),
                std::io::ErrorKind::PermissionDenied
            );
            assert!(result.is_err());
        };
        deny_create(&base, &attempt);
        assert_eq!(fs::read(&path).unwrap(), b"original");
        assert!(fs::read_dir(&base).unwrap().next().is_none());
        attempt().unwrap();
        deny_create(&retail, &|| recover(&app, &retail));
        assert_eq!(fs::read(slot(&base, 0)).unwrap(), b"original");
        assert!(base.join(JOURNAL).is_file());
        recover(&app, &retail).unwrap();
        assert_eq!(fs::read(path).unwrap(), b"original");
    }

    #[test]
    fn ambiguous_plan_is_rejected_before_first_move() {
        let (_root, retail, app) = fixture();
        let path = retail.join("one.asi");
        fs::write(&path, b"one").unwrap();
        let files = ["one.asi", "ONE.asi"].map(|name| identify(&path, Path::new(name)).unwrap());
        assert!(stage(&app, &retail, files.into()).is_err());
        assert_eq!(fs::read(path).unwrap(), b"one");
        assert!(!vault(&app).join(JOURNAL).exists());
    }

    #[test]
    fn linked_or_oversized_journal_keeps_backup_for_retry() {
        let (_root, retail, app) = fixture();
        let path = retail.join("one.asi");
        fs::write(&path, b"one").unwrap();
        stage(
            &app,
            &retail,
            vec![identify(&path, Path::new("one.asi")).unwrap()],
        )
        .unwrap();
        let base = vault(&app);
        let journal = base.join(JOURNAL);
        let other = app.join("other.json");
        let original = fs::read(&journal).unwrap();
        fs::hard_link(&journal, &other).unwrap();
        assert!(recover(&app, &retail).is_err());
        assert_eq!(fs::read(&journal).unwrap(), original);
        assert_eq!(fs::read(&other).unwrap(), original);
        fs::remove_file(other).unwrap();
        let mut padded = original.clone();
        padded.resize(MAX_JOURNAL_BYTES + 1, b' ');
        fs::write(&journal, &padded).unwrap();
        assert!(recover(&app, &retail).is_err());
        assert_eq!(fs::read(&journal).unwrap(), padded);
        assert_eq!(fs::read(slot(&base, 0)).unwrap(), b"one");
        assert!(!path.exists());
        fs::write(journal, original).unwrap();
        recover(&app, &retail).unwrap();
        assert_eq!(fs::read(path).unwrap(), b"one");
    }

    #[test]
    #[ignore = "requires Windows directory junction support"]
    fn redirected_slot_does_not_block_unrelated_restores() {
        let (_root, retail, app) = fixture();
        let items = ["one.asi", "two.asi"].map(|name| {
            let path = retail.join(name);
            fs::write(&path, name).unwrap();
            identify(&path, Path::new(name)).unwrap()
        });
        stage(&app, &retail, items.into()).unwrap();
        let base = vault(&app);
        let first = slot(&base, 0);
        let saved = base.join("before");
        fs::rename(&first, &saved).unwrap();
        fs::create_dir(base.join("elsewhere")).unwrap();
        let result = Command::new("cmd.exe")
            .current_dir(&base)
            .args(["/d", "/c", "mklink", "/J", "0.disabled", "elsewhere"])
            .output()
            .unwrap();
        assert!(result.status.success());
        assert!(recover(&app, &retail).unwrap_err().contains("0.disabled"));
        assert!(base.join(JOURNAL).exists());
        assert!(!retail.join("one.asi").exists());
        assert_eq!(fs::read(retail.join("two.asi")).unwrap(), b"two.asi");
        fs::remove_dir(&first).unwrap();
        fs::rename(saved, first).unwrap();
        recover(&app, &retail).unwrap();
        assert_eq!(fs::read(retail.join("one.asi")).unwrap(), b"one.asi");
        assert!(!base.join(JOURNAL).exists());
    }

    #[test]
    fn damaged_or_locked_plan_keeps_backups_for_retry() {
        let (_root, retail, app) = fixture();
        let mut items = vec![];
        for name in ["one.asi", "two.asi"] {
            let path = retail.join(name);
            fs::write(&path, name).unwrap();
            items.push(identify(&path, Path::new(name)).unwrap());
        }
        stage(&app, &retail, items).unwrap();
        let base = vault(&app);
        let journal = base.join(JOURNAL);
        let bytes = fs::read(&journal).unwrap();
        let lock = File::options()
            .read(true)
            .share_mode(0)
            .open(&journal)
            .unwrap();
        assert!(recover(&app, &retail).is_err());
        drop(lock);
        fs::remove_file(&journal).unwrap();
        assert!(recover(&app, &retail).unwrap_err().contains("disabled"));
        fs::write(&journal, b"{").unwrap();
        assert!(recover(&app, &retail).is_err());
        let mut partial: Plan = serde_json::from_slice(&bytes).unwrap();
        partial.files.pop();
        fs::write(&journal, serde_json::to_vec(&partial).unwrap()).unwrap();
        assert!(recover(&app, &retail).is_err());
        assert_eq!(fs::read(slot(&base, 0)).unwrap(), b"one.asi");
        assert_eq!(fs::read(slot(&base, 1)).unwrap(), b"two.asi");
        fs::write(&journal, &bytes).unwrap();
        recover(&app, &retail).unwrap();
        assert_eq!(fs::read(retail.join("one.asi")).unwrap(), b"one.asi");
        assert_eq!(fs::read(retail.join("two.asi")).unwrap(), b"two.asi");
    }

    #[test]
    #[ignore = "requires Windows directory junction support"]
    fn restore_refuses_redirected_plugin_folder() {
        let (_root, retail, app) = fixture();
        let original = retail.join("plugins");
        fs::create_dir(&original).unwrap();
        let relative = Path::new(r"plugins\mod.asi");
        let path = retail.join(relative);
        fs::write(&path, b"original").unwrap();
        stage(&app, &retail, vec![identify(&path, relative).unwrap()]).unwrap();
        fs::rename(&original, retail.join("before")).unwrap();
        fs::create_dir(retail.join("elsewhere")).unwrap();
        let result = Command::new("cmd.exe")
            .current_dir(&retail)
            .args(["/d", "/c", "mklink", "/J", "plugins", "elsewhere"])
            .output()
            .unwrap();
        assert!(result.status.success());
        assert!(exists(&path).is_err());
        assert!(check_libraries(&retail).is_err());
        assert!(recover(&app, &retail).is_err());
        assert!(!retail.join("elsewhere/mod.asi").exists());
        assert_eq!(fs::read(slot(&vault(&app), 0)).unwrap(), b"original");
        fs::remove_dir(&original).unwrap();
        fs::rename(retail.join("before"), &original).unwrap();
        recover(&app, &retail).unwrap();
        assert_eq!(fs::read(path).unwrap(), b"original");
    }

    #[test]
    #[ignore = "requires a second local Windows volume"]
    fn separate_drives_do_not_move_files() {
        let (_root, retail, _app) = fixture();
        let other =
            tempfile::tempdir_in(std::env::var_os("MKX_TEST_SECOND_VOLUME").unwrap()).unwrap();
        assert_ne!(other.path().components().next(), retail.components().next());
        let path = retail.join("mod.asi");
        fs::write(&path, b"original").unwrap();
        let item = identify(&path, Path::new("mod.asi")).unwrap();
        assert!(
            stage(other.path(), &retail, vec![item])
                .unwrap_err()
                .contains("диске")
        );
        assert!(!vault(other.path()).exists());
        assert_eq!(fs::read(path).unwrap(), b"original");
    }

    #[test]
    fn restricted_names() {
        for s in ["a.asi", r"scripts\a.asi", r"plugins\x\a.ASI"] {
            assert!(valid(Path::new(s)));
        }
        for s in [
            "a.dll",
            "MKX-Hub.asi",
            r"..\x.asi",
            r"plugins\..\x.asi",
            r"plugins\.\x.asi",
            r"plugins\\x.asi",
            r"plugins\x.asi\",
            r"X:\y.asi",
            r"scripts\a\b\c.asi",
            "a:evil.asi",
            "scripts/x.asi",
        ] {
            assert!(!valid(Path::new(s)));
        }
    }
    #[test]
    fn restore_never_overwrites_and_can_resume() {
        let root = std::env::temp_dir().join(format!("MKXGuard-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let retail = root.join("game/Binaries/Retail");
        let app = root.join("launcher");
        fs::create_dir_all(&retail).unwrap();
        fs::create_dir(&app).unwrap();
        let path = retail.join("test.asi");
        fs::write(&path, b"first").unwrap();
        let get = || identify(&path, Path::new("test.asi")).unwrap();
        fs::hard_link(&path, retail.join("other.asi")).unwrap();
        assert!(identify(&path, Path::new("test.asi")).is_err());
        fs::remove_file(retail.join("other.asi")).unwrap();
        let files = vec![get()];
        let busy = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&path)
            .unwrap();
        assert!(stage(&app, &retail, files).is_err());
        drop(busy);
        recover(&app, &retail).unwrap();
        stage(&app, &retail, vec![get()]).unwrap();
        assert!(!path.exists());
        fs::write(&path, b"updated").unwrap();
        assert!(recover(&app, &retail).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"updated");
        fs::remove_file(&path).unwrap();
        recover(&app, &retail).unwrap();
        recover(&app, &retail).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"first");
        fs::remove_dir_all(root).unwrap();
    }
}
