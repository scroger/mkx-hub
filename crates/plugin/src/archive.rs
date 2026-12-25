//! Writing a saved match recording into the archive as `.mkxr`.

use crate::account::Account;
use mkx_log::local_time;
use mkx_record::{Meta, Mkxr, Player, decode_save_file, mkxr::META_SCHEMA, parse_recording};
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};
use std::time::Duration;
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};

/// Plugin settings in `MKX-Hub.cfg` under the shared data root (`key = value` lines),
/// written by the launcher.
const CONFIG_FILE: &str = "MKX-Hub.cfg";

static ARCHIVE_DIR: RwLock<Option<PathBuf>> = RwLock::new(None);

static CONFIG_PATH: OnceLock<PathBuf> = OnceLock::new();

pub(crate) fn load_config(plugin_dir: &Path) {
    let _ = CONFIG_PATH.set(plugin_dir.join(CONFIG_FILE));
    let dir = configured_dir().unwrap_or_else(|| plugin_dir.join("records"));
    if let Ok(mut d) = ARCHIVE_DIR.write() {
        *d = Some(dir);
    }
}

fn configured_dir() -> Option<PathBuf> {
    if let Ok(text) = std::fs::read_to_string(CONFIG_PATH.get()?) {
        for line in text.lines() {
            if let Some((k, v)) = line.split_once('=')
                && k.trim() == "archive_dir"
                && !v.trim().is_empty()
            {
                return Some(PathBuf::from(v.trim()));
            }
        }
    }
    None
}

pub(crate) fn archive_dir() -> PathBuf {
    ARCHIVE_DIR
        .read()
        .ok()
        .and_then(|d| d.clone())
        .unwrap_or_default()
}

/// Switches the archive folder (command from the launcher).
pub(crate) fn set_archive_dir(dir: PathBuf) -> Result<(), String> {
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    if let Ok(mut d) = ARCHIVE_DIR.write() {
        *d = Some(dir);
    }
    Ok(())
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Steam install folder from the registry (`HKCU\Software\Valve\Steam\SteamPath`).
fn steam_path() -> Option<PathBuf> {
    let (key, value) = (wide(r"Software\Valve\Steam"), wide("SteamPath"));
    let mut buf = [0u16; 512];
    let mut len = (buf.len() * 2) as u32;
    // SAFETY: valid NUL-terminated strings and a writable buffer of `len` bytes.
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            core::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut len,
        )
    };
    if rc != 0 {
        return None;
    }
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(PathBuf::from(String::from_utf16_lossy(&buf[..n])))
}

/// Keep the original account even if the desktop user changes while names
/// are pending. A missing file never permits searching other user folders.
pub(crate) fn read_slot(account: Account, slot: &str, body_size: u32) -> Result<Vec<u8>, String> {
    let steam = steam_path().ok_or("Steam folder unavailable")?;
    let want = mkx_record::save::HEADER_LEN as u64 + u64::from(body_size);
    if want > mkx_record::MAX_FILE_SIZE as u64 {
        return Err("recording exceeds 64 MiB".into());
    }
    for attempt in 0..20 {
        let path = account
            .recording(&steam, slot)
            .ok_or("invalid or redirected recording slot")?;
        if let Ok(file) = std::fs::File::open(path)
            && file
                .metadata()
                .is_ok_and(|m| m.is_file() && m.len() == want)
        {
            use std::io::Read;
            let mut raw = Vec::new();
            if file.take(want + 1).read_to_end(&mut raw).is_ok() && raw.len() as u64 == want {
                return Ok(raw);
            }
        }
        if attempt < 19 {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    Err(format!("{slot} unavailable for the current game account"))
}

fn safe_part(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect()
}

pub(crate) fn summary(
    slot: String,
    raw: Option<Vec<u8>>,
    players: [Player; 2],
    match_data: Option<mkx_record::match_data::MatchData>,
    saved_unix: i64,
) -> Mkxr {
    let decoded = raw.and_then(|bytes| {
        let body = decode_save_file(&bytes).ok()?;
        let info = parse_recording(&body).ok()?;
        Some((bytes, info))
    });
    let (game, info) = decoded.unwrap_or_default();
    Mkxr {
        meta: Meta {
            schema: META_SCHEMA,
            writer: format!("MKX Hub plugin {}", env!("CARGO_PKG_VERSION")),
            saved_unix,
            source: slot,
            players,
            info,
            ..Default::default()
        },
        game,
        match_data,
    }
}

pub(crate) fn store(
    capture: &mkx_archive::Capture<'_>,
    info: &mkx_record::RecInfo,
    allowed: impl Fn() -> bool,
) -> Result<PathBuf, String> {
    let t = local_time();
    let file_name = format!(
        "{:04}-{:02}-{:02}_{:02}-{:02}-{:02}_{}_{}.mkxr",
        t.wYear,
        t.wMonth,
        t.wDay,
        t.wHour,
        t.wMinute,
        t.wSecond,
        info.fighters
            .iter()
            .map(|f| safe_part(f))
            .collect::<Vec<_>>()
            .join("_vs_"),
        safe_part(&info.arena),
    );
    // A transfer can finish while this background writer waits on archive.lock.
    // Recheck the committed path under that lock, even if the IPC update was missed.
    let current = || configured_dir().unwrap_or_else(archive_dir);
    let mut dir = current();
    for _ in 0..2 {
        let result = capture.save(&dir, &file_name, || allowed() && current() == dir);
        match result {
            Ok(saved) => return Ok(saved.path().to_owned()),
            Err(e) => {
                let next = current();
                if next == dir || !allowed() {
                    return Err(e.to_string());
                }
                dir = next;
            }
        }
    }
    Err("archive folder changed repeatedly".into())
}
