//! Snapshot the loader on disk outside the UI and crash paths. Never load the DLL.
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;
use std::sync::Mutex;

pub const SIZE: usize = 2_558_176;
pub const SHA256: &str = "f85af01776718fada6c3fb555b47d85239c3e81e0221f4af479983e5afa85776";
const LIMIT: u64 = 32 * 1024 * 1024;
static CURRENT: Mutex<(u64, Option<String>)> = Mutex::new((0, None));

#[derive(Debug, Clone, Copy)]
pub enum Origin {
    Installed,
    Preexisting,
    Unknown,
}

impl Origin {
    fn label(self) -> &'static str {
        match self {
            Self::Installed => "launcher",
            Self::Preexisting => "preexisting",
            Self::Unknown => "unknown",
        }
    }
}

fn describe(path: &Path, origin: impl FnOnce(&File) -> Origin) -> io::Result<String> {
    let mut options = File::options();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };
        options
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .share_mode(FILE_SHARE_READ);
    }
    let file = options.open(path)?;
    let md = file.metadata()?;
    if !md.is_file() {
        return Ok("unavailable".into());
    }
    let size = md.len();
    if size > u32::MAX as u64 {
        return Ok("oversize".into());
    }
    if size > LIMIT {
        return Ok(format!("oversize bytes={size}"));
    }
    let source = origin(&file).label();
    let mut input = file.take(size + 1);
    let mut buf = [0; 16384];
    let mut digest = Sha256::new();
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        digest.update(&buf[..n]);
    }
    if input.limit() != 1 {
        return Ok("unavailable".into());
    }
    let hash = digest
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let source = if hash == SHA256 { source } else { "unknown" };
    let kind = if hash == SHA256 {
        "ual-10.1.2-x64"
    } else {
        "unknown"
    };
    Ok(format!("{kind} bytes={size} sha256={hash} origin={source}"))
}

pub fn refresh(
    path: Option<std::path::PathBuf>,
    origin: impl FnOnce(&File) -> Origin + Send + 'static,
) {
    let generation = {
        let Ok(mut state) = CURRENT.lock() else {
            return;
        };
        state.0 = state.0.wrapping_add(1);
        state.1 = None;
        state.0
    };
    let Some(path) = path else { return };
    let _ = std::thread::Builder::new()
        .name("loader-info".into())
        .spawn(move || {
            let line = describe(&path, origin).unwrap_or_else(|e| match e.kind() {
                io::ErrorKind::NotFound => "missing".into(),
                _ => "unavailable".into(),
            });
            if let Ok(mut state) = CURRENT.lock()
                && state.0 == generation
            {
                state.1 = Some(line.clone());
                drop(state);
                crate::log!("loader={line}");
            }
        });
}

pub(super) fn append(text: &mut String) {
    if let Ok(state) = CURRENT.try_lock()
        && let Some(line) = &state.1
    {
        text.push_str("\nloader=");
        text.push_str(line);
    }
}

pub(super) fn valid(line: &str) -> bool {
    if matches!(line, "missing" | "unavailable" | "oversize") {
        return true;
    }
    let Some((kind, rest)) = line.split_once(" bytes=") else {
        return false;
    };
    if kind == "oversize" {
        return rest
            .parse::<u64>()
            .is_ok_and(|v| v > LIMIT && v <= u32::MAX as u64 && v.to_string() == rest);
    }
    let Some((len, rest)) = rest.split_once(" sha256=") else {
        return false;
    };
    let Some((hash, origin)) = rest.split_once(" origin=") else {
        return false;
    };
    let Ok(size) = len.parse::<u64>() else {
        return false;
    };
    size <= LIMIT
        && size.to_string() == len
        && hash.len() == 64
        && hash
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        && matches!(origin, "unknown" | "preexisting" | "launcher")
        && if hash == SHA256 {
            kind == "ual-10.1.2-x64" && size == SIZE as u64
        } else {
            kind == "unknown"
        }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn loader_fields_are_bounded_and_do_not_disclose_paths() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("private-name.dll");
        std::fs::write(&path, b"abc").unwrap();
        let text = describe(&path, |_| Origin::Unknown).unwrap();
        assert_eq!(
            text,
            "unknown bytes=3 sha256=ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad origin=unknown"
        );
        assert!(valid(&text));
        assert!(valid(&format!(
            "ual-10.1.2-x64 bytes={SIZE} sha256={SHA256} origin=launcher"
        )));
        for bad in [
            text.replace("origin=unknown", "origin=Ivan"),
            text.replace("bytes=3", "bytes=-3"),
            text.replace("ba78", "PATH"),
            text.replace("unknown bytes", "ual-10.1.2-x64 bytes"),
        ] {
            assert!(!valid(&bad));
        }
        File::create(&path).unwrap().set_len(LIMIT + 1).unwrap();
        let large = describe(&path, |_| panic!("must skip large files")).unwrap();
        assert_eq!(large, "oversize bytes=33554433");
        assert!(valid(&large));
    }
}
