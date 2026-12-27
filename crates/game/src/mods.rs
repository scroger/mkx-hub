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
    if f.metadata()?.len() != len as u64 {
        return Ok(false);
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
    Ok(bytes.map(|b| format!("{b:02x}")).concat() == hash)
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

#[cfg(test)]
mod tests {
    use super::*;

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
