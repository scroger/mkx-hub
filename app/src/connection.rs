//! Offline setup of the pinned Ultimate ASI Loader and external plugin.
//! Never replace another game's configuration or delete someone else's file.
use super::mods;
use mkx_locale::tr;
use std::fs::File;
use std::io::{Read, Seek, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;
use windows_sys::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
use windows_sys::Win32::Storage::FileSystem::{
    DELETE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ,
    FILE_GENERIC_WRITE, FILE_SHARE_READ,
};

use mkx_log::loader::{Origin, SHA256 as LOADER, SIZE as LOADER_SIZE};

const PACKAGE: &str = "Ultimate-ASI-Loader.bin";

pub(crate) fn report_loader(retail: Option<&Path>, plugin: &Path) {
    let expected = config(plugin);
    let ini = retail.map(|r| r.join("dinput8.ini"));
    mkx_log::loader::refresh(retail.map(|r| r.join("dinput8.dll")), move |file| {
        let Some(ini) = ini else {
            return Origin::Unknown;
        };
        let Ok(bytes) = expected else {
            return Origin::Unknown;
        };
        let Ok(settings) = read_loader(&ini) else {
            return Origin::Unknown;
        };
        match binding(&settings, &bytes) {
            Some(m) if m.is_empty() => Origin::Preexisting,
            Some(m) if marker(file).is_ok_and(|id| id == m) => Origin::Installed,
            _ => Origin::Unknown,
        }
    });
}

fn config(plugin: &Path) -> Result<Vec<u8>, String> {
    let path = plugin
        .to_str()
        .ok_or(tr!("Недопустимый путь к плагину", "Invalid plugin path"))?;
    if !plugin.is_absolute() || path.contains(['|', '\n', '\r']) || path.starts_with(r"\\") {
        return Err(tr!(
            "Для подключения нужна локальная папка",
            "Select a local folder to connect"
        )
        .into());
    }
    let text = format!("\u{feff}; MKX Hub v1\r\n[GlobalSets]\r\nLoadExtraPlugins={path}\r\n");
    Ok(text.encode_utf16().flat_map(u16::to_le_bytes).collect())
}

// Bind ownership to this particular file, not just to the version of the loader.
// A preinstalled loader gets no marker, even if its contents are identical.
fn marker(file: &File) -> Result<Vec<u8>, String> {
    loader_marker(file, false)
}

fn loader_marker(file: &File, newly_created_pending: bool) -> Result<Vec<u8>, String> {
    let info = mods::file_info(file)?;
    let id = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    let time = (u64::from(info.ftCreationTime.dwHighDateTime) << 32)
        | u64::from(info.ftCreationTime.dwLowDateTime);
    // NTFS subtracts the pending deletion from its link count. Only the
    // exclusive CREATE_NEW handle marked for cleanup may report zero.
    let single_link =
        info.nNumberOfLinks == 1 || (newly_created_pending && info.nNumberOfLinks == 0);
    if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 || !single_link || id == 0 {
        return Err(tr!(
            "Не удалось подтвердить файл загрузчика.",
            "Could not identify the loader file."
        )
        .into());
    }
    Ok(format!(
        "; MKX Hub loader {:08x}{id:016x}{time:016x}\r\n",
        info.dwVolumeSerialNumber
    )
    .encode_utf16()
    .flat_map(u16::to_le_bytes)
    .collect())
}

fn binding(mut file: &File, expected: &[u8]) -> Option<Vec<u8>> {
    let info = mods::file_info(file).ok()?;
    if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 || info.nNumberOfLinks != 1 {
        return None;
    }
    let prefix = "; MKX Hub loader ";
    let extra = (prefix.len() + 40 + 2) * 2;
    let size = file.metadata().ok()?.len();
    if size != expected.len() as u64 && size != (expected.len() + extra) as u64 {
        return None;
    }
    let mut bytes = vec![0; size as usize];
    file.read_exact(&mut bytes).ok()?;
    let suffix = bytes.strip_prefix(expected)?;
    if !suffix.is_empty() {
        let ascii = suffix
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| (p[1] == 0).then_some(p[0]))
            .collect::<Option<Vec<_>>>()?;
        let digits = ascii
            .strip_prefix(prefix.as_bytes())?
            .strip_suffix(b"\r\n")?;
        if !digits.iter().all(u8::is_ascii_hexdigit) {
            return None;
        }
    }
    Some(suffix.to_vec())
}

// Recognize only the exact UTF-16 document we emit, never arbitrary INI
// syntax. Do not follow a path supplied by another application's config.
fn own_document(mut f: &File, dll: &File) -> Option<(std::path::PathBuf, Vec<u8>)> {
    let len = f.metadata().ok()?.len();
    if len == 0 || len > 65536 || !len.is_multiple_of(2) {
        return None;
    }
    let mut bytes = vec![0; len as usize];
    f.read_exact(&mut bytes).ok()?;
    let units = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| u16::from_le_bytes(*b))
        .collect::<Vec<_>>();
    let doc = String::from_utf16(&units).ok()?;
    let path = doc
        .strip_prefix("\u{feff}; MKX Hub v1\r\n[GlobalSets]\r\nLoadExtraPlugins=")?
        .split_once("\r\n")?
        .0;
    let plugin = Path::new(path);
    if !matches!(plugin.components().next(),Some(std::path::Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_)))
        || path[2..].contains([':', '/', '\0'])
        || path.split('\\').any(|p| matches!(p, "." | ".."))
        || !path.ends_with("\\MKX-Hub.asi")
    {
        return None;
    }
    let mut expected = config(plugin).ok()?;
    if bytes != expected {
        expected.extend(marker(dll).ok()?);
        if bytes != expected {
            return None;
        }
    }
    Some((plugin.to_path_buf(), bytes))
}

pub(crate) fn previous_copy(retail: &Path) -> Option<std::path::PathBuf> {
    let ini = retail.join("dinput8.ini");
    mods::plain(&ini).ok()?;
    let dll = checked_loader(retail).ok()?;
    let f = read_loader(&ini).ok()?;
    marker(&f).ok()?;
    let (path, _) = own_document(&f, &dll)?;
    Some(path.parent()?.to_owned())
}

fn write_binding(mut f: &File, bytes: &[u8]) -> std::io::Result<()> {
    f.rewind()?;
    f.write_all(bytes)?;
    f.set_len(bytes.len() as u64)?;
    f.sync_all()
}

/// Move only a verified hub binding. The file stays exclusively open from
/// the identity check through the update and any rollback.
pub(crate) fn follow_copy(retail: &Path, plugin: &Path) -> Result<bool, String> {
    let ini = retail.join("dinput8.ini");
    if !mods::exists(&ini)? || connected(retail, plugin) {
        return Ok(false);
    }
    let Some(previous) = previous_copy(retail) else {
        return Ok(false);
    };
    let access_error = || {
        tr!(
            "Чтобы сменить папку хаба, закройте MKX и снова откройте хаб.",
            "To switch hub folders, close MKX and reopen the hub."
        )
        .to_owned()
    };
    let _access = mkx_game::session::claim_game().map_err(|_| access_error())?;
    if super::win::checked_pid()?.is_some() {
        return Err(access_error());
    }
    mods::plain(plugin)?;
    if !plugin.is_file()
        || plugin.file_name() != Some(std::ffi::OsStr::new("MKX-Hub.asi"))
        || !mkx_game::mods::local_plugins(retail).is_ok_and(|v| v.is_empty())
        || mkx_game::mods::check_libraries(retail).is_err()
    {
        return Ok(false);
    }
    let dll = checked_loader(retail)?;
    mods::plain(&ini)?;
    let f = File::options()
        .share_mode(0)
        .read(true)
        .write(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&ini)
        .map_err(|e| e.to_string())?;
    marker(&f)?;
    let (old, bytes) = own_document(&f, &dll).ok_or_else(unverified_binding)?;
    if old.parent() != Some(&previous) {
        return Err(unverified_binding());
    }
    let mut next = config(plugin)?;
    next.extend_from_slice(&bytes[config(&old)?.len()..]);
    if super::win::checked_pid()?.is_some() {
        return Err(access_error());
    }
    if let Err(e) = write_binding(&f, &next) {
        write_binding(&f,&bytes).map_err(|_|tr!("Не удалось восстановить dinput8.ini. Закройте игру и проверьте настройки подключения.","Could not restore dinput8.ini. Close the game and check game integration.").to_owned())?;
        return Err(e.to_string());
    }
    Ok(true)
}

// The updater ships a matched EXE/ASI pair. Only one active module is
// referenced by MKX across all regular copies of the hub.
pub(crate) fn active_plugin(program: &Path) -> std::path::PathBuf {
    let data = super::settings::data_dir();
    if data == super::settings::exe_dir() {
        return program.join("MKX-Hub.asi");
    }
    data.with_file_name("plugin").join("MKX-Hub.asi")
}

fn source_plugin(plugin: &Path) -> std::path::PathBuf {
    let program = super::settings::exe_dir();
    if plugin == active_plugin(&program) {
        program.join("MKX-Hub.asi")
    } else {
        plugin.to_owned()
    }
}

fn module_bytes(path: &Path) -> Result<Vec<u8>, String> {
    mods::plain(path)?;
    let f = read_loader(path).map_err(|e| e.to_string())?;
    marker(&f)?;
    let mut data = Vec::new();
    (&f).take(16 * 1024 * 1024 + 1)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    if data.is_empty() || data.len() > 16 * 1024 * 1024 {
        return Err(tr!(
            "Проверьте файл MKX-Hub.asi в папке приложения.",
            "Check MKX-Hub.asi in the application folder."
        )
        .into());
    }
    Ok(data)
}

fn sync_module(source: &Path, active: &Path) -> Result<bool, String> {
    if source == active {
        return Ok(false);
    }
    let bytes = module_bytes(source)?;
    let exists = mods::exists(active)?;
    if exists && module_bytes(active)? == bytes {
        return Ok(false);
    }
    let busy = || {
        tr!(
            "Для обновления модуля закройте MKX и перезапустите хаб.",
            "Close MKX and restart the hub to update the game module."
        )
        .to_owned()
    };
    let _access = mkx_game::session::claim_game().map_err(|_| busy())?;
    if super::win::checked_pid()?.is_some() {
        return Err(busy());
    }
    let folder = active.parent().ok_or_else(unverified_binding)?;
    if !mods::exists(folder)? {
        std::fs::create_dir(folder).map_err(|e| e.to_string())?;
    }
    mods::plain(folder)?;
    let mut tmp = tempfile::NamedTempFile::new_in(folder).map_err(|e| e.to_string())?;
    tmp.write_all(&bytes)
        .and_then(|_| tmp.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    if super::win::checked_pid()?.is_some() {
        return Err(busy());
    }
    if exists {
        tmp.persist(active)
    } else {
        tmp.persist_noclobber(active)
    }
    .map_err(|e| e.error.to_string())?;
    Ok(true)
}

/// Remove only the shared working copy of the exact bundled module.
/// Another version, links, or an active game must be left alone.
pub(crate) fn remove_shared(program: &Path) -> Result<(), String> {
    let path = active_plugin(program);
    let source = program.join("MKX-Hub.asi");
    if path == source || !mods::exists(&path)? {
        return Ok(());
    }
    let bytes = module_bytes(&source)?;
    if module_bytes(&path)? != bytes {
        return Ok(());
    }
    let mut f = File::options()
        .share_mode(0)
        .access_mode(FILE_GENERIC_READ | DELETE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&path)
        .map_err(|e| e.to_string())?;
    marker(&f)?;
    let mut copy = Vec::new();
    (&mut f)
        .take(bytes.len() as u64 + 1)
        .read_to_end(&mut copy)
        .map_err(|e| e.to_string())?;
    if bytes == copy {
        super::win::remove_on_close(&f)?;
    }
    Ok(())
}

pub(crate) fn refresh_module(retail: &Path, plugin: &Path) -> Result<bool, String> {
    if previous_copy(retail).is_none() {
        return Ok(false);
    }
    sync_module(&source_plugin(plugin), plugin)?;
    follow_copy(retail, plugin)
}

/// Ownership of a binding is separate from readiness. A user must be able to
/// disconnect an exact binding even after losing the external ASI.
pub(crate) fn connected(retail: &Path, plugin: &Path) -> bool {
    let ini = retail.join("dinput8.ini");
    config(plugin).is_ok_and(|expected| {
        mods::plain(&ini).is_ok()
            && read_loader(&ini).is_ok_and(|f| binding(&f, &expected).is_some())
    })
}

pub(crate) fn check_files(retail: &Path, plugin: &Path, bound: bool) -> Result<(), String> {
    if bound && !mods::exists(&retail.join("dinput8.dll"))? {
        return Err(tr!(
            "Загрузчик отсутствует. Отключите связь и настройте её заново.",
            "Loader missing. Disconnect and set up again."
        )
        .into());
    }
    #[cfg(feature = "mod-manager")]
    if bound
        && !mkx_game::mods::local_plugins(retail)
            .map_err(|e| e.to_string())?
            .is_empty()
    {
        // Inspect an existing binding only. The launch still needs a fresh
        // explicit review matching the ASIs and the loader in this folder.
        return prepare_checked(retail, plugin, true, true).map(|_| ());
    }
    prepare(retail, plugin, bound).map(|_| ())
}

/// Only propose an action that can be completed using the current local files.
pub(crate) fn offer(retail: &Path, plugin: &Path, bound: bool) -> Option<bool> {
    if bound && mods::exists(&retail.join("dinput8.dll")).ok()? {
        return None;
    }
    match prepare(retail, plugin, bound).ok()? {
        Loader::Existing { .. } if bound => None,
        Loader::Existing { .. } => Some(false),
        Loader::Install(_) => Some(true),
    }
}

pub(crate) fn unverified_binding() -> String {
    tr!(
        "Не удалось подтвердить связь с хабом в dinput8.ini. Файлы не изменены.",
        "Could not verify the hub connection in dinput8.ini. No files were changed."
    )
    .into()
}

enum Loader {
    Existing { _guard: File },
    Install(Vec<u8>),
}

fn prepare(retail: &Path, plugin: &Path, bound: bool) -> Result<Loader, String> {
    prepare_checked(retail, plugin, bound, false)
}

fn prepare_checked(
    retail: &Path,
    plugin: &Path,
    bound: bool,
    confirmed_lab: bool,
) -> Result<Loader, String> {
    config(plugin)?;
    mods::plain(retail)?;
    if (bound && !connected(retail, plugin))
        || (!bound && mods::exists(&retail.join("dinput8.ini"))?)
    {
        return Err(unverified_binding());
    }
    mkx_game::mods::check_libraries(retail).map_err(|e| {
        tr!(
            format,
            "Конфликт с настройками или библиотекой ({e}).",
            "Conflicting settings or library ({e})."
        )
    })?;
    if confirmed_lab {
        let local = mkx_game::mods::local_plugins(retail).map_err(|e| e.to_string())?;
        if local.is_empty()
            || (!cfg!(feature = "mod-manager")
                && (local.len() != 1 || !mkx_game::mods::frame_lab(retail)))
        {
            return Err(unverified_binding());
        }
    } else if !(bound
        && mkx_game::mods::only_frame_lab(retail, mkx_log::loader::SIZE, mkx_log::loader::SHA256))
        && !mkx_game::mods::local_plugins(retail)
            .map_err(|e| e.to_string())?
            .is_empty()
    {
        return Err(tr!(
            "Обнаружены локальные ASI. Перезапустите лаунчер для проверки модов.",
            "Local ASI files detected. Restart the launcher to check for mods."
        )
        .into());
    }
    let source = source_plugin(plugin);
    if !mods::exists(&source)? || !source.is_file() {
        return Err(tr!(
            "Не хватает файла лаунчера. Положите MKX-Hub.asi рядом с MKX-Hub.exe.",
            "Launcher file missing. Place MKX-Hub.asi beside MKX-Hub.exe."
        )
        .into());
    }
    if mods::exists(&retail.join("dinput8.dll"))? {
        checked_loader(retail).map(|file| Loader::Existing { _guard: file })
    } else {
        bundled(&source).map(Loader::Install)
    }
}

fn verified(mut file: &File) -> Result<Vec<u8>, String> {
    let unknown = tr!(
        "Неизвестный dinput8.dll, файлы не изменены",
        "Unknown dinput8.dll. Files unchanged"
    );
    let md = file.metadata().map_err(|e| e.to_string())?;
    if !md.is_file() || md.len() != LOADER_SIZE as u64 {
        return Err(unknown.into());
    }
    let mut bytes = vec![0; LOADER_SIZE];
    file.read_exact(&mut bytes).map_err(|e| e.to_string())?;
    if digest(&bytes)? != LOADER {
        return Err(unknown.into());
    }
    Ok(bytes)
}

fn read_loader(path: &Path) -> Result<File, String> {
    File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|e| e.to_string())
}

fn bundled(plugin: &Path) -> Result<Vec<u8>, String> {
    let path = plugin.with_file_name(PACKAGE);
    mods::plain(&path)
        .and_then(|_| read_loader(&path))
        .and_then(|f| verified(&f))
        .map_err(|_| {
            tr!(
                "Не удалось проверить Ultimate-ASI-Loader.bin. Распакуйте архив лаунчера целиком.",
                "Could not verify Ultimate-ASI-Loader.bin. Extract the entire launcher archive."
            )
            .into()
        })
}

pub(crate) fn verify_loader(retail: &Path) -> Result<(), String> {
    checked_loader(retail).map(|_| ())
}

#[cfg(feature = "mod-manager")]
pub(crate) fn legacy_loader(retail: &Path) -> bool {
    read_loader(&retail.join("dinput8.dll")).is_ok_and(|f| known_legacy(&f))
}

#[cfg(feature = "mod-manager")]
fn known_legacy(mut f: &File) -> bool {
    let Ok(meta) = f.metadata() else { return false };
    if !matches!(meta.len(), 236544 | 272896) || marker(f).is_err() {
        return false;
    }
    let mut bytes = vec![0; meta.len() as usize];
    f.read_exact(&mut bytes).is_ok()
        && digest(&bytes).is_ok_and(|hash| mkx_game::mods::legacy_loader(meta.len(), &hash))
}

fn checked_loader(retail: &Path) -> Result<File, String> {
    let f = read_loader(&retail.join("dinput8.dll")).map_err(|_| {
        tr!(
            "Не удалось прочитать dinput8.dll. Проверьте связь с игрой.",
            "Could not read dinput8.dll. Check game integration."
        )
    })?;
    #[cfg(feature = "mod-manager")]
    if known_legacy(&f) {
        return Ok(f);
    }
    verified(&f)?;
    Ok(f)
}

fn lock_for_removal(path: &Path) -> std::io::Result<File> {
    File::options()
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .access_mode(FILE_GENERIC_READ | DELETE)
        .open(path)
}

/// A clean loader slot can be used for one session without permanently
/// enabling unrelated ASIs the next time MKX starts outside the hub.
pub(crate) fn check_temporary(retail: &Path, plugin: &Path) -> Result<(), String> {
    config(plugin)?;
    if mods::exists(&retail.join("dinput8.ini"))? || mods::exists(&retail.join("dinput8.dll"))? {
        return Err(unverified_binding());
    }
    let source = source_plugin(plugin);
    module_bytes(&source)?;
    bundled(&source)?;
    Ok(())
}

pub(crate) fn sync_temporary(plugin: &Path) -> Result<(), String> {
    sync_module(&source_plugin(plugin), plugin).map(|_| ())
}

/// Both new files are exclusive and delete-on-close until the recovery
/// journal is durable and all approved ASIs have been moved out of the game.
pub(crate) struct Temporary {
    ini: File,
    dll: File,
    payload: Vec<u8>,
    config: Vec<u8>,
}

fn receipt(ini: &File, creating: bool, owner: &[u8]) -> Result<String, String> {
    let mut ids = loader_marker(ini, creating)?;
    ids.extend_from_slice(owner);
    digest(&ids)
}

impl Temporary {
    pub(crate) fn reserve(retail: &Path, plugin: &Path) -> Result<Self, String> {
        let config = config(plugin)?;
        let payload = bundled(&source_plugin(plugin))?;
        let ini = create_pending(&retail.join("dinput8.ini"))?;
        let dll = create_pending(&retail.join("dinput8.dll"))?;
        Ok(Self {
            ini,
            dll,
            payload,
            config,
        })
    }

    pub(crate) fn id(&self) -> Result<String, String> {
        receipt(&self.ini, true, &loader_marker(&self.dll, true)?)
    }

    pub(crate) fn publish(mut self) -> Result<(), String> {
        self.config.extend(loader_marker(&self.dll, true)?);
        self.dll
            .write_all(&self.payload)
            .and_then(|_| self.dll.sync_all())
            .map_err(|e| e.to_string())?;
        self.ini
            .write_all(&self.config)
            .and_then(|_| self.ini.sync_all())
            .map_err(|e| e.to_string())?;
        super::win::set_delete_on_close(&self.ini, false)?;
        super::win::set_delete_on_close(&self.dll, false)
    }
}

/// A missing DLL is possible if publication was interrupted between the
/// two handles. A DLL without its matching INI is never ours to delete.
pub(crate) fn finish_temporary(retail: &Path, plugin: &Path, id: &str) -> Result<(), String> {
    let ini = retail.join("dinput8.ini");
    let dll = retail.join("dinput8.dll");
    let has_dll = mods::exists(&dll)?;
    let blocked = || {
        tr!(
            "Не удалось убрать временный загрузчик. Проверьте dinput8.dll и dinput8.ini. Моды остались в резерве.",
            "Could not remove the temporary loader. Check dinput8.dll and dinput8.ini. The mods are still backed up."
        ).to_owned()
    };
    if !mods::exists(&ini)? {
        return if has_dll { Err(blocked()) } else { Ok(()) };
    }
    let file = lock_for_removal(&ini).map_err(|_| blocked())?;
    let owner = binding(&file, &config(plugin)?).ok_or_else(blocked)?;
    if owner.is_empty() || receipt(&file, false, &owner)? != id {
        return Err(blocked());
    }
    if has_dll {
        let loader = lock_for_removal(&dll).map_err(|_| blocked())?;
        if marker(&loader)? != owner
            || verified(&loader).is_err()
            || mkx_game::mods::check_libraries(retail).is_err()
            || !mkx_game::mods::local_plugins(retail).is_ok_and(|v| v.is_empty())
        {
            return Err(blocked());
        }
        // Keep the ownership record until the DLL is actually gone.
        super::win::remove_on_close(&loader)?;
        drop(loader);
        if mods::exists(&dll)? {
            return Err(blocked());
        }
    }
    super::win::remove_on_close(&file)
}

fn detach(retail: &Path, ini: &Path, expected: &[u8]) -> Result<(), String> {
    mods::plain(ini)?;
    let file = lock_for_removal(ini).map_err(|e| e.to_string())?;
    let owner = binding(&file, expected).ok_or(tr!(
        "Настройки изменились, файл оставлен без изменений",
        "Settings changed. The file was left intact"
    ))?;
    let dll = retail.join("dinput8.dll");
    // On any ambiguity leave the DLL in place. Never reopen by name to delete.
    let owned = if !owner.is_empty()
        && mods::plain(&dll).is_ok()
        && mkx_game::mods::check_libraries(retail).is_ok()
        && mkx_game::mods::local_plugins(retail).is_ok_and(|v| v.is_empty())
    {
        lock_for_removal(&dll)
            .ok()
            .filter(|f| marker(f).is_ok_and(|id| id == owner) && verified(f).is_ok())
    } else {
        None
    };
    super::win::remove_on_close(&file)?;
    if let Some(loader) = owned
        && let Err(e) = super::win::remove_on_close(&loader)
    {
        super::win::set_delete_on_close(&file, false)?;
        return Err(e);
    }
    Ok(())
}

// An abrupt exit skips Rust cleanup. Keep newly created files disposable
// until both payloads have been written and flushed through their own handles.
fn create_pending(path: &Path) -> Result<File, String> {
    let file = File::options()
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .create_new(true)
        .access_mode(FILE_GENERIC_READ | FILE_GENERIC_WRITE | DELETE)
        .open(path)
        .map_err(|e| e.to_string())?;
    super::win::remove_on_close(&file)?;
    Ok(file)
}

pub(crate) fn change(retail: &Path, plugin: &Path, disconnect: bool) -> Result<(), String> {
    let ini = retail.join("dinput8.ini");
    if disconnect {
        return detach(retail, &ini, &config(plugin)?);
    }
    connect(retail, plugin, false)
}

#[cfg(feature = "mod-manager")]
pub(crate) fn connect_group(
    retail: &Path,
    app: &Path,
    confirmed: &mods::Review,
) -> Result<(), String> {
    let plugin = active_plugin(app);
    mods::verify_group(retail, app, confirmed)?;
    sync_module(&source_plugin(&plugin), &plugin)?;
    let _access = mkx_game::session::claim_game().map_err(|_| unverified_binding())?;
    mods::verify_group(retail, app, confirmed)?;
    connect(retail, &plugin, true)
}

pub(crate) fn connect_lab(
    retail: &Path,
    app: &Path,
    confirmed: &mods::Review,
) -> Result<(), String> {
    let plugin = active_plugin(app);
    mods::verify_lab_review(retail, app, confirmed)?;
    sync_module(&source_plugin(&plugin), &plugin)?;
    let _access = mkx_game::session::claim_game().map_err(|_| unverified_binding())?;
    mods::verify_lab_review(retail, app, confirmed)?;
    connect(retail, &plugin, true)
}

fn connect(retail: &Path, plugin: &Path, confirmed_lab: bool) -> Result<(), String> {
    let ini = retail.join("dinput8.ini");
    let mut bytes = config(plugin)?;
    let dll = retail.join("dinput8.dll");
    // Keep an existing loader locked against replacement until the INI is complete.
    let repair = connected(retail, plugin) && !mods::exists(&dll)?;
    let loader = prepare_checked(retail, plugin, repair, confirmed_lab)?;
    if !confirmed_lab {
        sync_module(&source_plugin(plugin), plugin)?;
    } else if super::win::checked_pid()?.is_some() {
        return Err(unverified_binding());
    }
    // A user may have deleted only the DLL. In that case preserve the exact
    // binding and replace just its ownership suffix through the same handle.
    let mut file = if repair {
        File::options()
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .access_mode(FILE_GENERIC_READ | FILE_GENERIC_WRITE)
            .open(&ini)
            .map_err(|e| e.to_string())?
    } else {
        create_pending(&ini)?
    };
    let previous = if repair {
        marker(&file)?;
        Some(binding(&file, &bytes).ok_or(tr!(
            "Настройки изменились, файл оставлен без изменений",
            "Settings changed. The file was left intact"
        ))?)
    } else {
        None
    };
    let offset = if repair { bytes.len() } else { 0 };
    let mut writing = false;
    let mut installed = None;
    let result = (|| -> Result<(), String> {
        if let Loader::Install(payload) = &loader {
            let loader = installed.insert(create_pending(&dll)?);
            bytes.extend(loader_marker(loader, true)?);
            loader
                .write_all(payload)
                .and_then(|_| loader.sync_all())
                .map_err(|e| e.to_string())?;
        }
        file.seek(std::io::SeekFrom::Start(offset as u64))
            .map_err(|e| e.to_string())?;
        writing = true;
        file.write_all(&bytes[offset..])
            .and_then(|_| file.sync_all())
            .map_err(|e| e.to_string())?;
        // A crash between these two operations leaves an exact binding
        // without its loader, which the repair path above can complete.
        if !repair {
            super::win::set_delete_on_close(&file, false)?;
        }
        if let Some(loader) = &installed {
            super::win::set_delete_on_close(loader, false)?;
        }
        Ok(())
    })();
    if let Err(e) = result {
        let cleanup_ini = match previous {
            Some(original) if writing => file
                .seek(std::io::SeekFrom::Start(offset as u64))
                .and_then(|_| file.write_all(&original))
                .and_then(|_| file.set_len((offset + original.len()) as u64))
                .and_then(|_| file.sync_all())
                .map_err(|e| e.to_string()),
            Some(_) => Ok(()),
            None => super::win::remove_on_close(&file),
        };
        cleanup_ini?;
        return Err(e);
    }
    Ok(())
}

pub(crate) fn digest(dll: &[u8]) -> Result<String, String> {
    let mut hash = [0u8; 32];
    let len = u32::try_from(dll.len())
        .map_err(|_| tr!("Слишком большой файл загрузчика", "Loader file too large"))?;
    // SAFETY: unkeyed SHA-256, buffers cover the exact lengths supplied.
    let status = unsafe {
        BCryptHash(
            BCRYPT_SHA256_ALG_HANDLE,
            std::ptr::null(),
            0,
            dll.as_ptr(),
            len,
            hash.as_mut_ptr(),
            32,
        )
    };
    if status != 0 {
        return Err(tr!(
            "Не удалось вычислить SHA-256",
            "Could not calculate SHA-256"
        )
        .into());
    }
    Ok(hash.map(|byte| format!("{byte:02x}")).concat())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let retail = root.path().join("Retail");
        let desktop = root.path().join("Мои игры");
        fs::create_dir(&retail).unwrap();
        fs::create_dir(&desktop).unwrap();
        let plugin = desktop.join("MKX-Hub.asi");
        fs::write(&plugin, b"test").unwrap();
        (root, retail, plugin)
    }

    #[test]
    fn interrupted_setup_discards_partial_files_and_allows_retry() {
        const CHILD: &str = "MKX_TEST_PENDING_SETUP";
        if std::env::var_os(CHILD).is_some() {
            let retail = std::env::current_dir().unwrap().join("child");
            fs::create_dir(&retail).unwrap();
            let _ini = create_pending(&retail.join("dinput8.ini")).unwrap();
            let mut dll = create_pending(&retail.join("dinput8.dll")).unwrap();
            dll.write_all(b"partial").unwrap();
            std::process::exit(73);
        }

        let root = tempfile::tempdir().unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "connection::tests::interrupted_setup_discards_partial_files_and_allows_retry",
            ])
            .env(CHILD, "1")
            .current_dir(root.path())
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(73));
        let retail = root.path().join("child");
        assert!(fs::read_dir(&retail).unwrap().next().is_none());
        for name in ["dinput8.ini", "dinput8.dll"] {
            let path = retail.join(name);
            let mut file = create_pending(&path).unwrap();
            let pending = loader_marker(&file, true).unwrap();
            file.write_all(b"complete").unwrap();
            file.sync_all().unwrap();
            crate::win::set_delete_on_close(&file, false).unwrap();
            assert_eq!(marker(&file).unwrap(), pending);
            drop(file);
            assert_eq!(fs::read(&path).unwrap(), b"complete");
            fs::hard_link(&path, path.with_extension(format!("{name}.link"))).unwrap();
            assert!(marker(&File::open(path).unwrap()).is_err());
        }
    }

    #[test]
    fn linked_binding_does_not_authorize_detach_or_repair() {
        let (_root, retail, plugin) = fixture();
        let ini = retail.join("dinput8.ini");
        let contents = config(&plugin).unwrap();
        fs::write(&ini, &contents).unwrap();
        assert!(connected(&retail, &plugin));
        let other = plugin.with_file_name("other.ini");
        fs::hard_link(&ini, &other).unwrap();
        assert!(!connected(&retail, &plugin));
        assert!(matches!(prepare(&retail, &plugin, true), Err(e) if e.contains("dinput8.ini")));
        for disconnect in [true, false] {
            assert!(change(&retail, &plugin, disconnect).is_err());
            assert_eq!(fs::read(&ini).unwrap(), contents);
            assert_eq!(fs::read(&other).unwrap(), contents);
        }
        fs::remove_file(other).unwrap();
        change(&retail, &plugin, true).unwrap();
        assert!(!ini.exists());
    }

    #[test]
    fn rejects_damaged_payload_and_large_foreign_loader() {
        let (_root, retail, plugin) = fixture();
        let package = plugin.with_file_name(PACKAGE);
        fs::write(&package, vec![0; LOADER_SIZE]).unwrap();
        assert!(change(&retail, &plugin, false).is_err());
        let dll = retail.join("dinput8.dll");
        assert!(!dll.exists());
        fs::File::create(&dll)
            .unwrap()
            .set_len(64 * 1024 * 1024)
            .unwrap();
        assert!(change(&retail, &plugin, false).is_err());
        assert_eq!(dll.metadata().unwrap().len(), 64 * 1024 * 1024);
        assert!(!retail.join("dinput8.ini").exists());
    }

    #[test]
    #[ignore = "requires the local release payload"]
    fn offline_setup_and_detach() {
        let (_root, retail, plugin) = fixture();
        let package = plugin.with_file_name(PACKAGE);
        fs::copy(std::env::var_os("MKX_TEST_LOADER").unwrap(), &package).unwrap();
        let dll = retail.join("dinput8.dll");
        let ini = retail.join("dinput8.ini");
        for _ in 0..2 {
            change(&retail, &plugin, false).unwrap();
            assert!(connected(&retail, &plugin));
            verify_loader(&retail).unwrap();
            fs::remove_file(&dll).unwrap();
            assert!(check_files(&retail, &plugin, true).is_err());
            assert_eq!(offer(&retail, &plugin, true), Some(true));
            change(&retail, &plugin, false).unwrap();
            verify_loader(&retail).unwrap();
            change(&retail, &plugin, true).unwrap();
            assert!(!dll.exists() && !ini.exists());
        }
        change(&retail, &plugin, false).unwrap();
        let other = retail.join("MKXHook.asi");
        fs::write(&other, b"other").unwrap();
        change(&retail, &plugin, true).unwrap();
        assert!(!ini.exists());
        verify_loader(&retail).unwrap();
        assert_eq!(fs::read(&other).unwrap(), b"other");
        fs::remove_file(other).unwrap();
        fs::remove_file(&dll).unwrap();
        change(&retail, &plugin, false).unwrap();
        fs::rename(&dll, retail.join("old.dll")).unwrap();
        fs::copy(&package, &dll).unwrap();
        change(&retail, &plugin, true).unwrap();
        verify_loader(&retail).unwrap();
        fs::remove_file(&dll).unwrap();
        change(&retail, &plugin, false).unwrap();
        fs::write(&dll, b"modified").unwrap();
        change(&retail, &plugin, true).unwrap();
        assert_eq!(fs::read(&dll).unwrap(), b"modified");
    }

    #[test]
    fn foreign_files_are_preserved() {
        let (_root, retail, plugin) = fixture();
        let ini = retail.join("dinput8.ini");
        let dll = retail.join("dinput8.dll");
        assert!(
            change(&retail, &plugin, false)
                .unwrap_err()
                .contains("Loader")
        );
        fs::write(&dll, b"unknown").unwrap();
        assert!(
            change(&retail, &plugin, false)
                .unwrap_err()
                .contains("Неизвестный")
        );
        assert!(!ini.exists());
        fs::write(&ini, config(&plugin).unwrap()).unwrap();
        assert!(connected(&retail, &plugin));
        let other = plugin.with_file_name("other.asi");
        assert!(change(&retail, &other, true).is_err());
        let mut modified = config(&plugin).unwrap();
        modified[5] ^= 1;
        fs::write(&ini, &modified).unwrap();
        assert!(!connected(&retail, &plugin));
        for disconnect in [true, false] {
            assert!(change(&retail, &plugin, disconnect).is_err());
            assert_eq!(fs::read(&ini).unwrap(), modified);
        }
        assert_eq!(fs::read(dll).unwrap(), b"unknown");
    }

    #[test]
    fn exact_binding_can_be_removed_after_plugin_loss() {
        let (_root, retail, plugin) = fixture();
        let ini = retail.join("dinput8.ini");
        fs::write(&ini, config(&plugin).unwrap()).unwrap();
        fs::write(retail.join("dinput8.dll"), b"existing").unwrap();
        fs::remove_file(&plugin).unwrap();
        assert!(connected(&retail, &plugin));
        assert!(
            check_files(&retail, &plugin, true)
                .unwrap_err()
                .contains("MKX-Hub.asi")
        );
        let guard = File::options().read(true).share_mode(0).open(&ini).unwrap();
        assert!(change(&retail, &plugin, true).is_err());
        drop(guard);
        assert!(connected(&retail, &plugin));
        change(&retail, &plugin, true).unwrap();
        assert!(!ini.exists());
    }

    #[test]
    fn late_mod_or_configuration_blocks_connection() {
        let (_root, retail, plugin) = fixture();
        fs::create_dir_all(retail.join("plugins/extra")).unwrap();
        for path in ["plugins/extra/test.ASI", "plugins/global.ini", "dxgi.dll"] {
            let path = retail.join(path);
            fs::write(&path, b"mod").unwrap();
            let error = change(&retail, &plugin, false).unwrap_err();
            assert!(
                error.contains("ASI.") || error.contains("Конфликт"),
                "{error}"
            );
            assert_eq!(fs::read(&path).unwrap(), b"mod");
            assert!(!retail.join("dinput8.ini").exists());
            fs::remove_file(path).unwrap();
        }
    }

    #[cfg(feature = "mod-manager")]
    #[test]
    #[ignore = "requires local MKXHook ZIP fixtures and verified loader, no running game"]
    fn reviewed_group_accepts_hook_editions_without_replacing_the_loader() {
        use mkx_mod_manager as engine;
        let archives = PathBuf::from(std::env::var_os("MKX_MOD_FIXTURES").unwrap());
        for (zip, id) in [
            ("mkxhook.zip", "mkxhook"),
            ("mkxhook_60only.zip", "mkxhook-60"),
        ] {
            let package = archives.join(zip);
            let before = engine::inspect_zip(&package).unwrap();
            assert_eq!(before.len(), 1);
            assert_eq!(before[0].id, id);
            for bundled in [true, false] {
                let t = tempfile::tempdir().unwrap();
                let game = t.path().join("game");
                let library = t.path().join("library");
                let app = t.path().join("client");
                let retail = game.join("Binaries/Retail");
                fs::create_dir_all(&retail).unwrap();
                fs::create_dir(&app).unwrap();
                let plugin = app.join("MKX-Hub.asi");
                fs::write(&plugin, b"synthetic module").unwrap();
                assert!(engine::import_reviewed(&package, &library, &[]).is_err());
                engine::import_reviewed(&package, &library, &before).unwrap();
                let dll = retail.join("dinput8.dll");
                let source = if bundled {
                    PathBuf::from(std::env::var_os("MKX_TEST_LOADER").unwrap())
                } else {
                    library
                        .join("loaders")
                        .join(format!("{}.dll", before[0].loader.as_ref().unwrap()))
                };
                fs::copy(&source, &dll).unwrap();
                assert_eq!(legacy_loader(&retail), !bundled);
                engine::enable(&game, &library, id, || true).unwrap();
                let initial = mods::scan(&retail, &app).unwrap();
                assert!(initial.group.is_some());
                assert!(mods::verify_group(&retail, &app, &initial).is_ok());
                connect(&retail, &plugin, true).unwrap();
                check_files(&retail, &plugin, true).unwrap();
                assert_eq!(initial, mods::scan(&retail, &app).unwrap());
                if bundled {
                    fs::copy(&source, app.join("Ultimate-ASI-Loader.bin")).unwrap();
                    fs::remove_file(&dll).unwrap();
                    assert!(connected(&retail, &plugin));
                    let repair = mods::scan(&retail, &app).unwrap();
                    assert!(repair.needs_loader);
                    mods::verify_group(&retail, &app, &repair).unwrap();
                    connect(&retail, &plugin, true).unwrap();
                    verify_loader(&retail).unwrap();
                    check_files(&retail, &plugin, true).unwrap();
                }
                let mut desktop = mkx_game::session::Desktop::reserve().unwrap();
                desktop.activate(&app).unwrap();
                desktop.allow_mods(initial.group.as_ref().unwrap()).unwrap();
                let grant = mkx_game::session::Session::current(&app).unwrap();
                assert!(grant.matches_mods(&mkx_game::mods::mod_set(&retail).unwrap()));
                desktop.pause();
                change(&retail, &plugin, true).unwrap();
                assert!(retail.join("MKXHook.asi").is_file());
                engine::restore_all(&game, &library, || true).unwrap();
                assert!(!retail.join("MKXHook.asi").exists());
                assert_eq!(fs::read(&source).unwrap(), fs::read(dll).unwrap());
            }
        }
    }

    #[cfg(feature = "mod-manager")]
    #[test]
    #[ignore = "requires a verified local loader and no running game"]
    fn reviewed_group_keeps_files_and_rejects_late_changes() {
        let (_root, retail, plugin) = fixture();
        let app = plugin.parent().unwrap();
        let loader = retail.join("dinput8.dll");
        fs::copy(std::env::var_os("MKX_TEST_LOADER").unwrap(), &loader).unwrap();
        let asi = retail.join("MKXHook.asi");
        fs::write(&asi, b"synthetic data only").unwrap();
        let first = mods::scan(&retail, app).unwrap();
        assert!(first.group.is_some());
        assert!(!first.frame_lab);
        assert!(mods::verify_group(&retail, app, &first).is_ok());
        assert!(!connected(&retail, &plugin));
        connect(&retail, &plugin, true).unwrap();
        assert!(connected(&retail, &plugin));
        check_files(&retail, &plugin, true).unwrap();
        let approved = mods::scan(&retail, app).unwrap();
        assert_eq!(first, approved);
        let desktop_dir = tempfile::tempdir().unwrap();
        let mut desktop = mkx_game::session::Desktop::reserve().unwrap();
        desktop.activate(desktop_dir.path()).unwrap();
        desktop
            .allow_mods(approved.group.as_ref().unwrap())
            .unwrap();
        let session = mkx_game::session::Session::current(desktop_dir.path()).unwrap();
        assert!(session.matches_mods(&mkx_game::mods::mod_set(&retail).unwrap()));
        assert!(!session.frame_lab());
        fs::write(retail.join("another.asi"), b"extra data").unwrap();
        assert!(!session.matches_mods(&mkx_game::mods::mod_set(&retail).unwrap()));
        assert!(mods::verify_group(&retail, app, &approved).is_err());
        assert_eq!(fs::read(&asi).unwrap(), b"synthetic data only");
        desktop.pause();
        assert!(!session.matches_mods(approved.group.as_ref().unwrap()));
        change(&retail, &plugin, true).unwrap();
        assert!(loader.exists() && asi.exists());
        assert!(!connected(&retail, &plugin));
    }

    #[test]
    #[ignore = "requires a Steam installation with the supported loader"]
    fn reconnect_with_loader_copy() {
        let game = crate::win::steam_paths()
            .find_map(|p| mkx_game::install::find_in_steam(&p))
            .unwrap();
        let (_root, retail, plugin) = fixture();
        let dll = retail.join("dinput8.dll");
        fs::copy(game.retail.join("dinput8.dll"), &dll).unwrap();
        for _ in 0..2 {
            change(&retail, &plugin, false).unwrap();
            assert!(connected(&retail, &plugin));
            check_files(&retail, &plugin, true).unwrap();
            let other = retail.join("other.asi");
            fs::write(&other, b"other").unwrap();
            change(&retail, &plugin, true).unwrap();
            assert_eq!(fs::read(&other).unwrap(), b"other");
            assert!(!retail.join("dinput8.ini").exists());
            verify_loader(&retail).unwrap();
            fs::remove_file(other).unwrap();
        }
    }

    #[test]
    fn foreign_ini_is_never_an_owned_binding() {
        let (_root, retail, plugin) = fixture();
        let ini = retail.join("dinput8.ini");
        let dll = File::open(&plugin).unwrap();
        let prefix = config(&plugin).unwrap();
        fs::write(&ini, &prefix).unwrap();
        assert_eq!(
            own_document(&File::open(&ini).unwrap(), &dll).unwrap().0,
            plugin
        );
        for extra in [
            "\r\n",
            "; MKX Hub loader 0000000000000000000000000000000000000000\r\n",
            "LoadExtraPlugins=foreign.asi\r\n",
        ] {
            let mut bytes = prefix.clone();
            bytes.extend(extra.encode_utf16().flat_map(u16::to_le_bytes));
            fs::write(&ini, &bytes).unwrap();
            assert!(own_document(&File::open(&ini).unwrap(), &dll).is_none());
        }
    }

    #[test]
    #[ignore = "requires the local release payload and MKX closed"]
    fn switching_copies_preserves_exact_loader_ownership() {
        let (root, retail, plugin) = fixture();
        let other = root.path().join("unpacked").join("MKX-Hub.asi");
        fs::create_dir(other.parent().unwrap()).unwrap();
        fs::write(&other, b"second").unwrap();
        let active = root.path().join("plugin").join("MKX-Hub.asi");
        assert!(sync_module(&plugin, &active).unwrap());
        assert!(!sync_module(&plugin, &active).unwrap());
        assert!(sync_module(&other, &active).unwrap());
        assert_eq!(fs::read(&active).unwrap(), b"second");
        let package = plugin.with_file_name(PACKAGE);
        fs::copy(std::env::var_os("MKX_TEST_LOADER").unwrap(), &package).unwrap();
        let ini = retail.join("dinput8.ini");
        let dll = retail.join("dinput8.dll");
        for preinstalled in [false, true] {
            if preinstalled {
                fs::copy(&package, &dll).unwrap();
            }
            change(&retail, &plugin, false).unwrap();
            let original = fs::read(&ini).unwrap();
            assert!(follow_copy(&retail, &other).unwrap());
            assert!(connected(&retail, &other));
            assert!(!follow_copy(&retail, &other).unwrap());
            assert!(follow_copy(&retail, &plugin).unwrap());
            assert_eq!(fs::read(&ini).unwrap(), original);
            let mut modified = original.clone();
            modified.extend(b"extra");
            fs::write(&ini, &modified).unwrap();
            assert!(!follow_copy(&retail, &other).unwrap());
            assert_eq!(fs::read(&ini).unwrap(), modified);
            fs::write(&ini, &original).unwrap();
            assert!(follow_copy(&retail, &other).unwrap());
            change(&retail, &other, true).unwrap();
            assert_eq!(dll.exists(), preinstalled);
        }
    }
}
