//! Optional, user-approved launch of the desktop companion by the game module.
//! The record is not a game session, a capture permission or a command line.
use crate::history_key::{ensure_single_file, protect, unprotect};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::path::{Component, Path, PathBuf, Prefix};
use windows_sys::Win32::{
    Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
    Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
    },
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

const MAGIC: &[u8] = b"MKX Hub game launch v1\0";
const HUB: &str = "MKX-Hub.exe";
const PLUGIN: &str = "MKX-Hub.asi";
const LIMIT: u64 = 64 * 1024 * 1024;
type Hash = [u8; 32];

fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

fn regular_user() -> io::Result<()> {
    let mut handle = std::ptr::null_mut();
    // SAFETY: the pseudo handle refers to this process, output is writable.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut handle) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: successful OpenProcessToken transferred one real handle to us.
    let _guard = unsafe { OwnedHandle::from_raw_handle(handle) };
    let mut elevation = TOKEN_ELEVATION::default();
    let mut size = 0;
    let capacity = size_of::<TOKEN_ELEVATION>() as u32;
    // SAFETY: the handle is held above; the output buffer has exactly capacity bytes.
    if unsafe {
        GetTokenInformation(
            handle,
            TokenElevation,
            (&raw mut elevation).cast(),
            capacity,
            &mut size,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    if size != capacity || elevation.TokenIsElevated != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

fn checked_path(exe: &Path) -> io::Result<&str> {
    let text = exe.to_str().ok_or_else(invalid)?;
    let Some(Component::Prefix(prefix)) = exe.components().next() else {
        return Err(invalid());
    };
    let Prefix::Disk(_) = prefix.kind() else {
        return Err(invalid());
    };
    if !exe.is_absolute()
        || exe.file_name() != Some(HUB.as_ref())
        || text[2..].contains([':', '/', '\0', '\n', '\r'])
        || text.split('\\').any(|p| matches!(p, "." | ".."))
    {
        return Err(invalid());
    }
    if !crate::storage::local_drive(exe) {
        return Err(invalid());
    }
    for path in exe.ancestors().skip(1) {
        let m = fs::symlink_metadata(path)?;
        if !m.is_dir() || m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(invalid());
        }
    }
    Ok(text)
}

fn fingerprint(path: &Path, limit: u64) -> io::Result<(File, Hash)> {
    let mut file = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    ensure_single_file(&file)?;
    let len = file.metadata()?.len();
    if len == 0 || len > limit {
        return Err(invalid());
    }
    let mut hash = Sha256::new();
    let mut buf = [0u8; 32768];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok((file, hash.finalize().into()))
}

// Only the running executable can nominate itself. No arguments, environment
// overrides, shortcuts, registry commands or shell strings are accepted.
pub fn consent(retail: &Path) -> io::Result<Vec<u8>> {
    regular_user()?;
    seal(&std::env::current_exe()?, retail)
}

fn seal(exe: &Path, retail: &Path) -> io::Result<Vec<u8>> {
    let path = checked_path(exe)?;
    let mut record = MAGIC.to_vec();
    record.extend(fingerprint(exe, LIMIT)?.1);
    record.extend(fingerprint(&exe.with_file_name(PLUGIN), LIMIT)?.1);
    record.extend(fingerprint(&retail.join("dinput8.ini"), 8192)?.1);
    record.extend(retail.to_str().ok_or_else(invalid)?.as_bytes());
    record.push(0);
    record.extend(path.as_bytes());
    protect(&record)
}

fn take_hash(data: &mut &[u8]) -> io::Result<Hash> {
    let (a, b) = data.split_first_chunk().ok_or_else(invalid)?;
    *data = b;
    Ok(*a)
}

struct Consent {
    exe: PathBuf,
    retail: PathBuf,
    image: Hash,
    plugin: Hash,
    config: Hash,
}
fn decode(sealed: &[u8]) -> io::Result<Consent> {
    let bytes = unprotect(sealed)?;
    let mut data = bytes.strip_prefix(MAGIC).ok_or_else(invalid)?;
    let image = take_hash(&mut data)?;
    let plugin = take_hash(&mut data)?;
    let config = take_hash(&mut data)?;
    let (retail, exe) = std::str::from_utf8(data)
        .ok()
        .and_then(|s| s.split_once('\0'))
        .ok_or_else(invalid)?;
    Ok(Consent {
        exe: exe.into(),
        retail: retail.into(),
        image,
        plugin,
        config,
    })
}

/// True only for the hub and game that the user chose.
pub fn selected(sealed: &[u8], retail: &Path, module: &Path) -> bool {
    checked_target(sealed, retail, module)
        .is_ok_and(|(path, _)| std::env::current_exe().is_ok_and(|p| p == path))
}

fn checked_target(sealed: &[u8], retail: &Path, module: &Path) -> io::Result<(PathBuf, File)> {
    let c = decode(sealed)?;
    // Steam starts MK10 in Binaries\retail while discovery uses Binaries\Retail.
    // Require Windows to resolve both spellings to the same directory, including
    // on NTFS installations that opt in to case-sensitive directory names.
    if module.file_name() != Some(PLUGIN.as_ref())
        || (c.retail != retail
            && (!c
                .retail
                .as_os_str()
                .eq_ignore_ascii_case(retail.as_os_str())
                || c.retail.canonicalize()? != retail.canonicalize()?))
    {
        return Err(invalid());
    }
    checked_path(&c.exe)?;
    let (guard, image) = fingerprint(&c.exe, LIMIT)?;
    if image != c.image
        || fingerprint(module, LIMIT)?.1 != c.plugin
        || fingerprint(&c.exe.with_file_name(PLUGIN), LIMIT)?.1 != c.plugin
        || fingerprint(&retail.join("dinput8.ini"), 8192)?.1 != c.config
    {
        return Err(invalid());
    }
    Ok((c.exe, guard))
}

// A direct child of MK10 keeps the game running in Steam after exit. Ask
// the user's desktop to open the verified copy as a separate application.
fn open_on_desktop(path: &str, directory: &str) -> windows::core::Result<()> {
    use windows::Win32::{
        System::{
            Com::{
                CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize, IDispatch, IServiceProvider,
            },
            Variant::VARIANT,
        },
        UI::Shell::{
            IShellBrowser, IShellDispatch2, IShellFolderViewDual, IShellWindows,
            SID_STopLevelBrowser, SVGIO_BACKGROUND, SWC_DESKTOP, SWFO_NEEDDISPATCH, ShellWindows,
        },
    };
    use windows::core::{BSTR, Interface};

    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: exactly one successful initialization on this worker.
            unsafe { CoUninitialize() };
        }
    }

    // SAFETY: this worker owns the COM apartment, all interfaces and string
    // arguments remain on this thread and are released before CoUninitialize.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let _apartment = Apartment;
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
        let empty = VARIANT::default();
        let mut hwnd = 0;
        let desktop =
            windows.FindWindowSW(&empty, &empty, SWC_DESKTOP, &mut hwnd, SWFO_NEEDDISPATCH)?;
        let provider: IServiceProvider = desktop.cast()?;
        let browser: IShellBrowser = provider.QueryService(&SID_STopLevelBrowser)?;
        // Explorer exposes the background automation object as IDispatch.
        // Request the folder view interface on that object, not on the view.
        let dispatch: IDispatch = browser
            .QueryActiveShellView()?
            .GetItemObject(SVGIO_BACKGROUND)?;
        let folder: IShellFolderViewDual = dispatch.cast()?;
        let shell: IShellDispatch2 = folder.Application()?.cast()?;
        shell.ShellExecute(
            &BSTR::from(path),
            &VARIANT::from("--autostart"),
            &VARIANT::from(directory),
            &VARIANT::from("open"),
            &empty,
        )
    }
}

/// Retain the verified image guard until the desktop session responds.
pub fn launch(sealed: &[u8], retail: &Path, module: &Path) -> io::Result<File> {
    regular_user()?;
    let (exe, guard) = checked_target(sealed, retail, module)?;
    let path = exe.to_str().ok_or_else(invalid)?;
    let directory = exe.parent().and_then(Path::to_str).ok_or_else(invalid)?;
    open_on_desktop(path, directory).map_err(|_| io::Error::other("desktop launch unavailable"))?;
    Ok(guard)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_pair_and_game_binding_are_required() {
        let t = tempfile::tempdir().unwrap();
        let retail = t.path().join("Retail");
        fs::create_dir(&retail).unwrap();
        let exe = t.path().join(HUB);
        let module = t.path().join(PLUGIN);
        let ini = retail.join("dinput8.ini");
        fs::write(&exe, b"hub").unwrap();
        fs::write(&module, b"plugin").unwrap();
        fs::write(&ini, b"settings").unwrap();
        let mut grant = seal(&exe, &retail).unwrap();
        assert_eq!(checked_target(&grant, &retail, &module).unwrap().0, exe);
        let steam_path = t.path().join("retail");
        if steam_path.is_dir() {
            assert!(checked_target(&grant, &steam_path, &module).is_ok());
        } else {
            fs::create_dir(&steam_path).unwrap();
            fs::copy(&ini, steam_path.join("dinput8.ini")).unwrap();
            assert!(checked_target(&grant, &steam_path, &module).is_err());
        }
        let other = t.path().join("other");
        fs::create_dir(&other).unwrap();
        fs::copy(&ini, other.join("dinput8.ini")).unwrap();
        assert!(checked_target(&grant, &other, &module).is_err());
        assert!(checked_target(&grant, t.path(), &module).is_err());
        for path in [&exe, &module, &ini] {
            let original = fs::read(path).unwrap();
            fs::write(path, b"replaced").unwrap();
            assert!(checked_target(&grant, &retail, &module).is_err());
            fs::write(path, &original).unwrap();
        }
        grant[0] ^= 1;
        assert!(checked_target(&grant, &retail, &module).is_err());
    }
    #[test]
    fn paths_must_be_local_ordinary_executables() {
        for path in [
            r"relative\MKX-Hub.exe",
            r"\\server\app\MKX-Hub.exe",
            r"C:\..\MKX-Hub.exe",
            r"C:\other.exe",
            r"C:\ok:bad\MKX-Hub.exe",
        ] {
            assert!(checked_path(Path::new(path)).is_err());
        }
    }
}
