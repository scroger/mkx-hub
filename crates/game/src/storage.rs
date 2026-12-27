//! Common location for the desktop process and the game module.
use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use windows_sys::Win32::{
    System::Com::CoTaskMemFree,
    UI::Shell::{FOLDERID_LocalAppData, SHGetKnownFolderPath},
};

/// Renaming a running Windows image on a redirected filesystem can remove
/// its replacement on process exit. Never probe a UNC path by writing to it.
pub fn local_drive(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
        return false;
    };
    let root = [u16::from(letter), 58, 92, 0];
    const REMOVABLE: u32 = 2;
    const FIXED: u32 = 3;
    // SAFETY: root is a NUL-terminated drive designator.
    let drive = unsafe { GetDriveTypeW(root.as_ptr()) };
    path.is_absolute() && matches!(drive, REMOVABLE | FIXED)
}

/// A test build can use a separate library without changing the user profile.
pub fn data_root(program: &Path) -> io::Result<PathBuf> {
    if !program.is_absolute() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    match std::fs::symlink_metadata(program.join("MKX-Hub.test")) {
        Ok(m) if m.is_file() && m.len() == 0 => return Ok(program.to_owned()),
        Ok(_) => return Err(io::ErrorKind::InvalidData.into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let mut raw = std::ptr::null_mut();
    // SAFETY: the shell returns a task-allocated, terminated UTF-16 path for
    // the current user. Release its allocation on both success and failure.
    let result = unsafe {
        let hr = SHGetKnownFolderPath(&FOLDERID_LocalAppData, 0, std::ptr::null_mut(), &mut raw);
        let path = if hr >= 0 && !raw.is_null() {
            let mut len = 0;
            while *raw.add(len) != 0 {
                len += 1;
            }
            Some(PathBuf::from(OsString::from_wide(
                std::slice::from_raw_parts(raw, len),
            )))
        } else {
            None
        };
        CoTaskMemFree(raw.cast());
        path
    };
    result
        .filter(|p| p.is_absolute())
        .map(|p| p.join("MKX Hub").join("data"))
        .ok_or_else(|| io::ErrorKind::NotFound.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn copies_share_data_unless_explicitly_isolated() {
        let first = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let shared = data_root(first.path()).unwrap();
        assert_eq!(shared, data_root(other.path()).unwrap());
        std::fs::File::create_new(other.path().join("MKX-Hub.test")).unwrap();
        assert_eq!(data_root(other.path()).unwrap(), other.path());
        assert_ne!(shared, other.path());
    }
}
