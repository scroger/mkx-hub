//! Per-user login preference. Portable configuration never grants consent.
use mkx_locale::tr;
use std::io;
use std::path::Path;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND};
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows_sys::w;

pub(crate) const ARG: &str = "--autostart";
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const LIMIT: usize = 260;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Status {
    Off,
    On,
    Moved,
    Other,
}

fn command(exe: &Path) -> io::Result<String> {
    let path = exe.to_str().ok_or_else(|| {
        io::Error::other(tr!(
            "Проверьте путь к лаунчеру.",
            "Check the launcher path."
        ))
    })?;
    let value = format!("\"{path}\" {ARG}");
    if !exe.is_absolute() || path.contains(['"', '\0']) || value.encode_utf16().count() > LIMIT {
        return Err(io::Error::other(tr!(
            "Для автозапуска нужен более короткий путь к лаунчеру.",
            "Windows startup requires a shorter launcher path."
        )));
    }
    Ok(value)
}

fn classify(value: Option<&str>, exe: &Path) -> io::Result<Status> {
    let Some(value) = value else {
        return Ok(Status::Off);
    };
    if value == command(exe)? {
        return Ok(Status::On);
    }
    // A moved installation needs an explicit click. Never replace a live copy.
    if let Some(old) = value
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix("\" --autostart"))
    {
        let old = Path::new(old);
        if matches!(old.components().next(), Some(std::path::Component::Prefix(prefix))
            if matches!(prefix.kind(), std::path::Prefix::Disk(_)))
            && old.is_absolute()
            && old.file_name() == exe.file_name()
            && !old.as_os_str().to_string_lossy().contains('"')
            && matches!(old.try_exists(), Ok(false))
        {
            return Ok(Status::Moved);
        }
    }
    Ok(Status::Other)
}

fn check(code: u32) -> io::Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code as i32))
    }
}

struct Registration(Vec<u16>);

impl Registration {
    fn new(key: &str) -> Self {
        Self(key.encode_utf16().chain([0]).collect())
    }

    fn read(&self) -> io::Result<Option<String>> {
        let mut buf = [0u16; LIMIT + 1];
        let mut len = size_of_val(&buf) as u32;
        // SAFETY: strings are terminated, len is the writable byte count.
        let code = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                self.0.as_ptr(),
                w!("MKX Hub"),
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
        let units = &buf[..len as usize / 2];
        let Some((&0, text)) = units.split_last() else {
            return Err(io::ErrorKind::InvalidData.into());
        };
        if text.contains(&0) || !len.is_multiple_of(2) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        String::from_utf16(text)
            .map(Some)
            .map_err(|_| io::ErrorKind::InvalidData.into())
    }

    fn change(&self, exe: &Path, expected: Status, enable: bool) -> io::Result<()> {
        let actual = classify(self.read()?.as_deref(), exe)?;
        if actual != expected
            || !matches!(
                (actual, enable),
                (Status::Off | Status::Moved, true) | (Status::On, false)
            )
        {
            return Err(io::Error::other(tr!(
                "Параметры автозапуска изменились. Проверьте настройки.",
                "Startup configuration changed. Check settings."
            )));
        }
        if enable {
            let bytes: Vec<_> = command(exe)?.encode_utf16().chain([0]).collect();
            // SAFETY: REG_SZ includes its terminator. All pointers live through the call.
            check(unsafe {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    self.0.as_ptr(),
                    w!("MKX Hub"),
                    REG_SZ,
                    bytes.as_ptr().cast(),
                    size_of_val(bytes.as_slice()) as u32,
                )
            })
        } else {
            // SAFETY: both strings are terminated. Only remove the verified value.
            check(unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, self.0.as_ptr(), w!("MKX Hub")) })
        }
    }
}

pub(crate) fn status() -> io::Result<Status> {
    classify(
        Registration::new(RUN).read()?.as_deref(),
        &std::env::current_exe()?,
    )
}

pub(crate) fn change(expected: Status, enable: bool) -> io::Result<()> {
    Registration::new(RUN).change(&std::env::current_exe()?, expected, enable)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Registry::{
        KEY_QUERY_VALUE, KEY_SET_VALUE, REG_CREATED_NEW_KEY, REG_OPTION_VOLATILE, RegCloseKey,
        RegCreateKeyExW, RegDeleteKeyW,
    };

    #[test]
    fn do_not_claim_a_similarly_named_executable() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join(mkx_update::EXECUTABLE);
        let old = dir.path().join("MKXHub.exe");
        let text = command(&old).unwrap();
        assert_eq!(classify(Some(&text), &exe).unwrap(), Status::Other);
        assert_eq!(
            classify(
                Some(&text),
                &dir.path().join("other").join(mkx_update::EXECUTABLE)
            )
            .unwrap(),
            Status::Other
        );
        std::fs::write(&old, b"existing").unwrap();
        assert_eq!(classify(Some(&text), &exe).unwrap(), Status::Other);
    }

    #[test]
    fn exact_command_only() {
        let exe = Path::new(r"C:\Мои игры\MKX-Hub.exe");
        let text = command(exe).unwrap();
        assert_eq!(text, r#""C:\Мои игры\MKX-Hub.exe" --autostart"#);
        assert_eq!(classify(None, exe).unwrap(), Status::Off);
        assert_eq!(classify(Some(&text), exe).unwrap(), Status::On);
        for other in [
            "other",
            r#""C:\Other.exe" --autostart"#,
            &format!("{text} more"),
        ] {
            assert_eq!(classify(Some(other), exe).unwrap(), Status::Other);
        }
        assert!(command(Path::new("relative.exe")).is_err());
        assert!(command(Path::new(&format!(r"C:\{}\test.exe", "a".repeat(LIMIT)))).is_err());
    }

    #[test]
    fn registration_uses_only_an_isolated_volatile_key() {
        let dir = tempfile::tempdir().unwrap();
        let key = Registration::new(&format!(
            r"Software\MKXHub.Test.{}",
            dir.path().file_name().unwrap().to_string_lossy()
        ));
        let mut h = null_mut();
        let mut disposition = 0;
        // SAFETY: private volatile test key outside the login settings.
        check(unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                key.0.as_ptr(),
                0,
                std::ptr::null(),
                REG_OPTION_VOLATILE,
                KEY_QUERY_VALUE | KEY_SET_VALUE,
                std::ptr::null(),
                &mut h,
                &mut disposition,
            )
        })
        .unwrap();
        // SAFETY: RegCreateKeyExW succeeded.
        unsafe {
            RegCloseKey(h);
        }
        assert_eq!(disposition, REG_CREATED_NEW_KEY);
        struct Cleanup<'a>(&'a Registration);
        impl Drop for Cleanup<'_> {
            fn drop(&mut self) {
                // SAFETY: only delete the just-created, uniquely named test key.
                unsafe {
                    RegDeleteKeyW(HKEY_CURRENT_USER, self.0.0.as_ptr());
                }
            }
        }
        let _cleanup = Cleanup(&key);
        let old = dir.path().join("Игра 1.exe");
        let new = dir.path().join("New").join("Игра 1.exe");
        std::fs::write(&old, []).unwrap();
        key.change(&old, Status::Off, true).unwrap();
        assert_eq!(key.read().unwrap(), Some(command(&old).unwrap()));
        assert!(key.change(&new, Status::On, false).is_err());
        assert!(key.change(&new, Status::Off, true).is_err());
        assert!(key.change(&new, Status::Moved, true).is_err());
        std::fs::remove_file(&old).unwrap();
        assert_eq!(
            classify(key.read().unwrap().as_deref(), &new).unwrap(),
            Status::Moved
        );
        key.change(&new, Status::Moved, true).unwrap();
        assert_eq!(key.read().unwrap(), Some(command(&new).unwrap()));
        key.change(&new, Status::On, false).unwrap();
        assert_eq!(key.read().unwrap(), None);
    }
}
