//! Standard directories of the supported ASI loader. Both sides check them:
//! a mod could have appeared after the launcher was opened.
use std::fs;
use std::io;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

pub const DIRS: [&str; 3] = ["scripts", "plugins", "update"];

fn plain_directory(dir: &Path) -> io::Result<bool> {
    let metadata = match fs::symlink_metadata(dir) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::other(format!(
            "{}: reparse point",
            dir.display()
        )));
    }
    if !metadata.is_dir() {
        return Err(io::ErrorKind::NotADirectory.into());
    }
    Ok(true)
}

fn collect(dir: &Path, descend: bool, files: &mut Vec<PathBuf>) -> io::Result<()> {
    if !plain_directory(dir)? {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("asi"))
        {
            files.push(path);
        } else if descend {
            let meta = entry.metadata()?;
            if meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                collect(&path, false, files)?;
            }
        }
    }
    Ok(())
}

pub fn local_plugins(retail: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files = vec![];
    collect(retail, false, &mut files)?;
    for dir in DIRS {
        collect(&retail.join(dir), true, &mut files)?;
    }
    files.sort();
    Ok(files)
}

/// Recognize a single release of Frame Lab by both executable files.
/// Settings, runtime copies and logs are not identity evidence.
pub fn frame_lab(retail: &Path) -> bool {
    lab_files(retail, None)
}

pub fn matches_release(path: &Path, len: usize, hash: &str) -> io::Result<bool> {
    Ok(file_digest(path, Some(len))?.as_deref() == Some(hash))
}

fn file_digest(path: &Path, len: Option<usize>) -> io::Result<Option<String>> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ};

    let mut f = fs::File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    crate::history_key::ensure_single_file(&f)?;
    let size = f.metadata()?.len();
    if len.is_some_and(|len| size != len as u64) || size > 128 * 1024 * 1024 {
        return Ok(None);
    }
    let mut buf = [0u8; 32768];
    let mut digest = Sha256::new();
    loop {
        let count = f.read(&mut buf)?;
        if count == 0 {
            break;
        }
        digest.update(&buf[..count]);
    }
    let bytes: [u8; 32] = digest.finalize().into();
    Ok(Some(bytes.map(|b| format!("{b:02x}")).concat()))
}

/// Known legacy loaders are kept in place. Never accept one as our bundled
/// loader, for automatic setup, or for deletion during disconnect.
#[cfg(feature = "mod-manager")]
pub fn legacy_loader(size: u64, digest: &str) -> bool {
    matches!(
        (size, digest),
        (
            236544,
            "d47f9bab7cb4897dc6457905ee2f4fa25d1f675684451eb6e0da7807ae3bb418"
        ) | (
            272896,
            "a494b8200179f3fd5b089c5ce24f42cac7400ea390f062fbdc4d779321585792"
        )
    )
}

/// Only an exact set approved by the open desktop can share a launch.
/// Hash once at setup. Do not poll these files during play.
#[cfg(feature = "mod-manager")]
pub fn mod_set(retail: &Path) -> io::Result<String> {
    use sha2::{Digest, Sha256};
    use std::os::windows::ffi::OsStrExt;
    let invalid = || io::Error::from(io::ErrorKind::InvalidData);
    check_libraries(retail)?;
    let mut files = local_plugins(retail)?;
    if files.is_empty() || files.len() > 128 {
        return Err(invalid());
    }
    for name in [
        "dinput8.dll",
        "MKXFrameLab_core.dll",
        "MKXFrameLab.ini",
        "MKXHook.ini",
        "d3dx.ini",
    ] {
        let file = retail.join(name);
        match fs::symlink_metadata(&file) {
            Ok(_) => files.push(file),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
    }
    let mut sum = Sha256::new();
    sum.update(b"MKX Hub local mods v1");
    for file in files {
        let name = file
            .strip_prefix(retail)
            .map_err(|_| invalid())?
            .as_os_str();
        let path: Vec<_> = name.encode_wide().flat_map(u16::to_le_bytes).collect();
        sum.update((path.len() as u64).to_le_bytes());
        sum.update(path);
        sum.update(file_digest(&file, None)?.ok_or_else(invalid)?);
    }
    let bytes: [u8; 32] = sum.finalize().into();
    Ok(bytes.map(|b| format!("{b:02x}")).concat())
}

fn lab_files(retail: &Path, loader: Option<(usize, &str)>) -> bool {
    if let Some((size, hash)) = loader
        && !matches_release(&retail.join("dinput8.dll"), size, hash).unwrap_or(false)
    {
        return false;
    }
    matches_release(
        &retail.join("MKXFrameLab.asi"),
        201216,
        "4faf8d91416023a84d09c338d848075e350f6bab2876d119decc40032fedde91",
    )
    .unwrap_or(false)
        && (native_frame_lab(retail)
            || matches_release(
                &retail.join("MKXFrameLab_core.dll"),
                2245632,
                "73bf0803b3b8840248712089874f8cd89289cb72e7398d24d620a72611352c0d",
            )
            .unwrap_or(false))
}

pub fn native_frame_lab(retail: &Path) -> bool {
    matches_release(
        &retail.join("MKXFrameLab_core.dll"),
        1352192,
        "8402a2675f894e4973f89dd23859f1382e0ff5582733b8e1d630dec56d6d8497",
    )
    .unwrap_or(false)
}

pub fn only_frame_lab(retail: &Path, size: usize, hash: &str) -> bool {
    local_plugins(retail).is_ok_and(|files| {
        files.len() == 1
            && files[0]
                .as_os_str()
                .eq_ignore_ascii_case(retail.join("MKXFrameLab.asi").as_os_str())
    }) && lab_files(retail, Some((size, hash)))
}

pub fn check_libraries(retail: &Path) -> io::Result<()> {
    // A dangling link still occupies the name. Never probe its target or
    // look for global.ini through a redirected loader directory.
    let reject = |name: &str| match fs::symlink_metadata(retail.join(name)) {
        Ok(_) => Err(io::Error::other(name.to_owned())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    };
    if !plain_directory(retail)? {
        return Err(io::ErrorKind::NotFound.into());
    }
    for name in [
        "dxgi.dll",
        "d3d11.dll",
        "d3d9.dll",
        "winmm.dll",
        "version.dll",
        "dsound.dll",
        "xinput1_3.dll",
        "xinput9_1_0.dll",
        "global.ini",
    ] {
        reject(name)?;
    }
    for dir in DIRS {
        if plain_directory(&retail.join(dir))? {
            reject(&format!("{dir}/global.ini"))?;
        }
    }
    Ok(())
}

pub fn frame_lab_keys(retail: &Path) -> [u8; 5] {
    use std::{fs::File, io::Read, os::windows::fs::OpenOptionsExt};
    use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
    let mut keys = [0x71u8, 0x72, 0x73, 0x74, 0x75];
    let mut config = String::new();
    if let Ok(file) = File::options()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(retail.join("MKXFrameLab.ini"))
        && crate::history_key::ensure_single_file(&file).is_ok()
        && file.take(16384).read_to_string(&mut config).is_ok()
    {
        let mut general = false;
        for line in config.lines().map(str::trim) {
            if line.starts_with('[') {
                general = line.eq_ignore_ascii_case("[General]");
            }
            if !general {
                continue;
            }
            let Some((name, value)) = line.split_once('=') else {
                continue;
            };
            let Some(index) = ["MenuKey", "BoxesKey", "MeterKey", "PauseKey", "StepKey"]
                .iter()
                .position(|k| k.eq_ignore_ascii_case(name.trim()))
            else {
                continue;
            };
            let value = value.split(';').next().unwrap_or("").trim();
            if let Ok(key) = value
                .strip_prefix("0x")
                .or_else(|| value.strip_prefix("0X"))
                .map_or_else(|| value.parse(), |hex| u8::from_str_radix(hex, 16))
            {
                keys[index] = key;
            }
        }
    }
    keys
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(feature = "mod-manager")]
    fn reviewed_mods_are_an_exact_set_for_one_launch() {
        let tmp = tempfile::tempdir().unwrap();
        let r = tmp.path();
        assert!(mod_set(r).is_err());
        fs::write(r.join("example.asi"), b"local test fixture").unwrap();
        let original = mod_set(r).unwrap();
        assert_eq!(original, mod_set(r).unwrap());
        fs::write(r.join("MKXHook.ini"), b"changed").unwrap();
        assert_ne!(original, mod_set(r).unwrap());
        fs::remove_file(r.join("MKXHook.ini")).unwrap();
        fs::write(r.join("dinput8.dll"), b"other").unwrap();
        assert_ne!(original, mod_set(r).unwrap());
        fs::remove_file(r.join("dinput8.dll")).unwrap();
        fs::create_dir(r.join("plugins")).unwrap();
        fs::write(r.join("plugins/second.asi"), b"other").unwrap();
        assert_ne!(original, mod_set(r).unwrap());
        fs::remove_file(r.join("plugins/second.asi")).unwrap();
        assert_eq!(original, mod_set(r).unwrap());
        fs::write(r.join("example.asi"), b"other test fixture").unwrap();
        assert_ne!(original, mod_set(r).unwrap());
    }

    #[test]
    fn original_lab_ini_accepts_hex_and_decimal_without_rewriting() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        assert_eq!(frame_lab_keys(dir), [0x71, 0x72, 0x73, 0x74, 0x75]);
        let input=b"[general]\r\nMenuKey=0x70\r\nPauseKey=49 ; custom\r\nStepKey = 0X32\r\n[Other]\r\nMeterKey=3";
        let ini = dir.join("MKXFrameLab.ini");
        std::fs::write(&ini, input).unwrap();
        assert_eq!(frame_lab_keys(dir), [0x70, 0x72, 0x73, 49, 50]);
        assert_eq!(std::fs::read(&ini).unwrap(), input);
    }
    #[test]
    fn loader_directories_must_be_unambiguous() {
        let root = tempfile::tempdir().unwrap();
        let retail = root.path();
        assert!(check_libraries(retail).is_ok());
        for dir in DIRS {
            let path = retail.join(dir);
            fs::write(&path, b"foreign").unwrap();
            assert!(check_libraries(retail).is_err());
            assert_eq!(fs::read(&path).unwrap(), b"foreign");
            fs::remove_file(&path).unwrap();
            fs::create_dir(&path).unwrap();
            let config = path.join("global.ini");
            fs::write(&config, b"settings").unwrap();
            assert!(check_libraries(retail).is_err());
            assert_eq!(fs::read(&config).unwrap(), b"settings");
            fs::remove_file(config).unwrap();
            assert!(check_libraries(retail).is_ok());
        }
    }
}
