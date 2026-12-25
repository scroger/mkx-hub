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
    if !mkx_game::mods::local_plugins(retail)
        .map_err(|e| e.to_string())?
        .is_empty()
    {
        return Err(tr!(
            "Обнаружены локальные ASI. Перезапустите лаунчер для проверки модов.",
            "Local ASI files detected. Restart the launcher to check for mods."
        )
        .into());
    }
    if !mods::exists(plugin)? || !plugin.is_file() {
        return Err(tr!(
            "Не хватает файла лаунчера. Положите MKX-Hub.asi рядом с MKX-Hub.exe.",
            "Launcher file missing. Place MKX-Hub.asi beside MKX-Hub.exe."
        )
        .into());
    }
    if mods::exists(&retail.join("dinput8.dll"))? {
        checked_loader(retail).map(|file| Loader::Existing { _guard: file })
    } else {
        bundled(plugin).map(Loader::Install)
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

fn checked_loader(retail: &Path) -> Result<File, String> {
    let f = read_loader(&retail.join("dinput8.dll")).map_err(|_| {
        tr!(
            "Не удалось прочитать dinput8.dll. Проверьте связь с игрой.",
            "Could not read dinput8.dll. Check game integration."
        )
    })?;
    verified(&f)?;
    Ok(f)
}

fn detach(retail: &Path, ini: &Path, expected: &[u8]) -> Result<(), String> {
    mods::plain(ini)?;
    let locked = |path: &Path| {
        File::options()
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .access_mode(FILE_GENERIC_READ | DELETE)
            .open(path)
    };
    let file = locked(ini).map_err(|e| e.to_string())?;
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
        locked(&dll)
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
    let mut bytes = config(plugin)?;
    if disconnect {
        return detach(retail, &ini, &bytes);
    }
    let dll = retail.join("dinput8.dll");
    // Keep an existing loader locked against replacement until the INI is complete.
    let repair = connected(retail, plugin) && !mods::exists(&dll)?;
    let loader = prepare(retail, plugin, repair)?;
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
}
