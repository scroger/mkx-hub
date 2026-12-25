//! Per-user Explorer integration. Never write Explorer's protected UserChoice.
use std::io;
use std::path::Path;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW,
    RegGetValueW, RegSetKeyValueW,
};
use windows_sys::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};

const CLASSES: &str = r"Software\Classes";
const CHOICE: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\.mkxr\UserChoice";
const EXT: &str = ".mkxr";
const ID: &str = "MKXHub.Replay";
const CMD: &str = r"MKXHub.Replay\shell\open\command";
const ICON: &str = r"MKXHub.Replay\DefaultIcon";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Status {
    Off,
    On,
    Moved,
    Other,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn check(code: u32) -> io::Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code as i32))
    }
}

fn read(root: HKEY, key: &str, name: &str) -> io::Result<Option<String>> {
    let mut buf = vec![0u16; 32768];
    let mut len = size_of_val(buf.as_slice()) as u32;
    // SAFETY: strings are terminated and len is the writable byte count.
    let code = unsafe {
        RegGetValueW(
            root,
            wide(key).as_ptr(),
            wide(name).as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut len,
        )
    };
    if matches!(code, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) {
        return Ok(None);
    }
    check(code)?;
    let Some((&0, text)) = buf[..len as usize / 2].split_last() else {
        return Err(io::ErrorKind::InvalidData.into());
    };
    if text.contains(&0) || !len.is_multiple_of(2) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    String::from_utf16(text)
        .map(Some)
        .map_err(|_| io::ErrorKind::InvalidData.into())
}

struct Classes<'a>(&'a str);

impl Classes<'_> {
    fn get(&self, key: &str) -> io::Result<Option<String>> {
        read(HKEY_CURRENT_USER, &format!(r"{}\{key}", self.0), "")
    }

    fn set(&self, key: &str, value: Option<&str>) -> io::Result<()> {
        let path = wide(&format!(r"{}\{key}", self.0));
        // SAFETY: only the unnamed value under this per-user path. Buffers
        // include their terminators and remain valid throughout each call.
        unsafe {
            if let Some(value) = value {
                let data = wide(value);
                check(RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    path.as_ptr(),
                    null(),
                    REG_SZ,
                    data.as_ptr().cast(),
                    size_of_val(data.as_slice()) as u32,
                ))
            } else {
                check(RegDeleteKeyValueW(HKEY_CURRENT_USER, path.as_ptr(), null()))
            }
        }
    }

    fn inspect(&self, exe: &Path) -> io::Result<Status> {
        let ext = self.get(EXT)?;
        let cmd = self.get(CMD)?;
        let icon = self.get(ICON)?;
        let title = self.get(ID)?;
        if ext.is_none() && cmd.is_none() && icon.is_none() && title.is_none() {
            return Ok(Status::Off);
        }
        let Some(old) = cmd
            .as_deref()
            .and_then(|s| s.strip_prefix('"'))
            .and_then(|s| s.strip_suffix(r#"" "%1""#))
        else {
            return Ok(Status::Other);
        };
        if ext.as_deref() != Some(ID)
            || title.as_deref() != Some("MKXR Replay")
            || icon != Some(format!(r#""{old}",0"#))
            || old.contains('"')
        {
            return Ok(Status::Other);
        }
        let old = Path::new(old);
        if old == exe {
            return Ok(Status::On);
        }
        if old.is_absolute()
            && old.file_name() == exe.file_name()
            && matches!(old.components().next(), Some(std::path::Component::Prefix(p))
                if matches!(p.kind(), std::path::Prefix::Disk(_)))
            && matches!(old.try_exists(), Ok(false))
        {
            return Ok(Status::Moved);
        }
        Ok(Status::Other)
    }

    fn change(&self, exe: &Path, enabled: bool) -> io::Result<()> {
        let path = exe
            .to_str()
            .filter(|s| exe.is_absolute() && !s.contains(['"', '%', '\0']))
            .ok_or(io::ErrorKind::InvalidInput)?;
        let command = format!(r#""{path}" "%1""#);
        let icon = format!(r#""{path}",0"#);
        let entries = [
            (ID, "MKXR Replay"),
            (ICON, icon.as_str()),
            (CMD, command.as_str()),
            (EXT, ID),
        ];
        let state = self.inspect(exe)?;
        let changes = match (state, enabled) {
            (Status::Off, true) => &entries[..],
            (Status::Moved, true) => &entries[1..3],
            (Status::On, false) => &entries[..],
            _ => return Err(io::ErrorKind::AlreadyExists.into()),
        };
        let previous = changes
            .iter()
            .map(|(key, _)| self.get(key))
            .collect::<io::Result<Vec<_>>>()?;
        if self.inspect(exe)? != state {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        let mut applied = Vec::new();
        for index in 0..changes.len() {
            let i = if enabled {
                index
            } else {
                changes.len() - 1 - index
            };
            let (key, value) = changes[i];
            let next = enabled.then_some(value);
            let result = self.get(key).and_then(|prev| {
                if prev != previous[i] {
                    return Err(io::ErrorKind::AlreadyExists.into());
                }
                self.set(key, next)?;
                applied.push((key, prev, next));
                Ok(())
            });
            if let Err(e) = result {
                for (key, prev, written) in applied.into_iter().rev() {
                    if self.get(key).is_ok_and(|v| v.as_deref() == written) {
                        let _ = self.set(key, prev.as_deref());
                    }
                }
                return Err(e);
            }
        }
        Ok(())
    }
}

pub(crate) fn status() -> io::Result<Status> {
    let state = Classes(CLASSES).inspect(&std::env::current_exe()?)?;
    if state != Status::On
        && (read(HKEY_CURRENT_USER, CHOICE, "ProgId")?.is_some_and(|s| !s.eq_ignore_ascii_case(ID))
            || read(HKEY_CLASSES_ROOT, EXT, "")?.is_some_and(|s| !s.eq_ignore_ascii_case(ID)))
    {
        return Ok(Status::Other);
    }
    Ok(state)
}

pub(crate) fn change(enabled: bool) -> io::Result<()> {
    if status()? == Status::Other {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    Classes(CLASSES).change(&std::env::current_exe()?, enabled)?;
    // SAFETY: association changes take no item pointers.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, null(), null()) };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Registry::RegDeleteTreeW;

    #[test]
    fn register_move_and_remove_in_isolated_key() {
        let dir = tempfile::tempdir().unwrap();
        let base = format!(
            r"Software\MKXHub.AssociationTest.{}",
            dir.path().file_name().unwrap().to_string_lossy()
        );
        let keys = Classes(&base);
        let old = dir.path().join("Мои игры").join("Launcher.exe");
        let new = dir.path().join("Launcher.exe");
        std::fs::create_dir(old.parent().unwrap()).unwrap();
        std::fs::write(&old, []).unwrap();
        assert_eq!(keys.inspect(&old).unwrap(), Status::Off);
        assert!(keys.change(Path::new("relative.exe"), true).is_err());
        keys.change(&old, true).unwrap();
        assert_eq!(keys.inspect(&old).unwrap(), Status::On);
        assert_eq!(
            keys.get(CMD).unwrap().unwrap(),
            format!(r#""{}" "%1""#, old.display())
        );
        assert_eq!(
            keys.get(ICON).unwrap().unwrap(),
            format!(r#""{}",0"#, old.display())
        );
        assert!(keys.change(&new, true).is_err());
        assert!(keys.change(&new, false).is_err());
        std::fs::rename(&old, &new).unwrap();
        assert_eq!(keys.inspect(&new).unwrap(), Status::Moved);
        keys.change(&new, true).unwrap();
        assert_eq!(keys.inspect(&new).unwrap(), Status::On);
        keys.set(EXT, Some("Another.App")).unwrap();
        assert!(keys.change(&new, false).is_err());
        assert!(keys.change(&new, true).is_err());
        assert_eq!(keys.get(EXT).unwrap().as_deref(), Some("Another.App"));
        keys.set(EXT, Some(ID)).unwrap();
        keys.change(&new, false).unwrap();
        assert_eq!(keys.inspect(&new).unwrap(), Status::Off);
        // SAFETY: this unique test subtree is outside Software\Classes.
        check(unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, wide(&base).as_ptr()) }).unwrap();
    }
}
