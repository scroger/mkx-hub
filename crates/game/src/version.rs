//! Supported MK10.exe builds.
//!
//! Verify the complete file independently during discovery and plugin startup.
//! Header fields are a cheap rejection filter, not proof of compatibility.

use sha2::{Digest, Sha256};
use std::io::{self, Read};
use std::path::Path;

/// Identity of one MK10.exe build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExeId {
    /// `IMAGE_FILE_HEADER.TimeDateStamp`.
    pub timestamp: u32,
    /// `IMAGE_OPTIONAL_HEADER64.SizeOfImage`.
    pub size_of_image: u32,
}

/// A supported build and what we know about it.
#[derive(Debug, Clone, Copy)]
pub struct Build {
    pub id: ExeId,
    /// Human-readable name for logs and the UI.
    pub name: &'static str,
    pub file_size: u64,
    /// SHA-256 of the file on disk (hex).
    pub sha256: &'static str,
}

/// The last Steam build (app 307780, depot build 5780873), November 2020.
pub const STEAM_FINAL: Build = Build {
    id: ExeId {
        timestamp: 0x5fa2_0e8d,
        size_of_image: 0x03ba_a000,
    },
    name: "Steam, final (2020-11-04)",
    file_size: 56_004_608,
    sha256: "769de6179d1d564e1980cdca0de47c3472d335bbcca106937ec0a51d83601cd8",
};

/// All builds the address table is valid for.
pub const SUPPORTED: &[Build] = &[STEAM_FINAL];

/// Finds the supported build with this identity.
pub fn find(id: ExeId) -> Option<&'static Build> {
    SUPPORTED.iter().find(|b| b.id == id)
}

/// Hash only plausible candidates. Keep the header and body on one handle.
/// A missing or unreadable file is distinct from an unsupported version.
pub fn verify(path: &Path) -> io::Result<Option<&'static Build>> {
    verify_file(path, SUPPORTED)
}

/// The supported SteamUserStats011 / SteamUtils007 ABI is tied to this DLL.
/// Never include a library in the list of supported game executables.
pub fn supported_steam_api(path: &Path) -> bool {
    const STEAM_API: &[Build] = &[Build {
        id: ExeId {
            timestamp: 0x5355_a7fb,
            size_of_image: 0x22000,
        },
        file_size: 119488,
        name: "Steam API x64",
        sha256: "d103ecc2a6f862daf08d7a47cb732697ba0512aba2f757336d48cbee32b19f5f",
    }];
    matches!(verify_file(path, STEAM_API), Ok(Some(_)))
}

fn verify_file(path: &Path, builds: &'static [Build]) -> io::Result<Option<&'static Build>> {
    let mut options = std::fs::File::options();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ);
    }
    let file = options.open(path)?;
    let len = file.metadata()?.len();
    if !builds.iter().any(|b| b.file_size == len) {
        return Ok(None);
    }
    verify_bytes(file, len, builds)
}

fn verify_bytes(mut file: impl Read, len: u64, builds: &[Build]) -> io::Result<Option<&Build>> {
    if len < 4096 {
        return Ok(None);
    }
    let mut buf = vec![0u8; 64 * 1024];
    let header = &mut buf[..4096];
    file.read_exact(header)?;
    let Some(id) = exe_id(header) else {
        return Ok(None);
    };
    if !builds.iter().any(|b| b.id == id && b.file_size == len) {
        return Ok(None);
    }
    let mut digest = Sha256::new();
    digest.update(header);
    let mut remaining = len - 4096;
    while remaining > 0 {
        let n = remaining.min(buf.len() as u64) as usize;
        file.read_exact(&mut buf[..n])?;
        digest.update(&buf[..n]);
        remaining -= n as u64;
    }
    if file.read(&mut buf[..1])? != 0 {
        return Ok(None);
    }
    let hash = digest
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    Ok(builds
        .iter()
        .find(|b| b.id == id && b.file_size == len && b.sha256 == hash))
}

/// Reads [`ExeId`] from the beginning of a PE image (in memory or on disk).
pub fn exe_id(image: &[u8]) -> Option<ExeId> {
    let u16_at = |o: usize| {
        image
            .get(o..o + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
    };
    let u32_at = |o: usize| {
        image
            .get(o..o + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    if image.get(0..2)? != b"MZ" {
        return None;
    }
    let pe = u32_at(0x3c)? as usize;
    if image.get(pe..pe + 4)? != b"PE\0\0" {
        return None;
    }
    let optional = pe + 24;
    if u16_at(optional)? != 0x20b {
        return None; // not PE32+
    }
    Some(ExeId {
        timestamp: u32_at(pe + 8)?,
        size_of_image: u32_at(optional + 56)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(timestamp: u32, size_of_image: u32) -> Vec<u8> {
        let mut h = vec![0u8; 0x200];
        h[0..2].copy_from_slice(b"MZ");
        h[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        h[0x80..0x84].copy_from_slice(b"PE\0\0");
        h[0x88..0x8c].copy_from_slice(&timestamp.to_le_bytes());
        h[0x98..0x9a].copy_from_slice(&0x20bu16.to_le_bytes());
        h[0x98 + 56..0x98 + 60].copy_from_slice(&size_of_image.to_le_bytes());
        h
    }

    #[test]
    fn identifies_final_steam_build() {
        let id = exe_id(&header(0x5fa2_0e8d, 0x03ba_a000)).unwrap();
        assert_eq!(find(id).unwrap().name, STEAM_FINAL.name);
    }

    #[test]
    fn header_alone_does_not_authorize_a_build() {
        let mut bytes = header(STEAM_FINAL.id.timestamp, STEAM_FINAL.id.size_of_image);
        let mut file = tempfile::NamedTempFile::new().unwrap();
        std::io::Write::write_all(&mut file, &bytes).unwrap();
        let path = file.into_temp_path();
        assert!(verify(&path).unwrap().is_none());
        bytes.resize(4096 + 65536 + 3, 0);
        let len = bytes.len() as u64;
        let builds = [Build {
            file_size: len,
            sha256: "fd0eb2a03ffa76b139d56f487107e33d731baf52a1811a6decdbae7173dc5592",
            ..STEAM_FINAL
        }];
        assert!(verify_bytes(&bytes[..], len, &builds).unwrap().is_some());
        assert!(verify_bytes(&bytes[..bytes.len() - 1], len, &builds).is_err());
        bytes.push(1);
        assert!(verify_bytes(&bytes[..], len, &builds).unwrap().is_none());
        bytes.pop();
        *bytes.last_mut().unwrap() ^= 1;
        assert!(verify_bytes(&bytes[..], len, &builds).unwrap().is_none());
    }

    #[test]
    fn rejects_other_builds_and_garbage() {
        let id = exe_id(&header(0x1234_5678, 0x03ba_a000)).unwrap();
        assert!(find(id).is_none());
        assert!(exe_id(b"not a pe").is_none());
        assert!(exe_id(&[]).is_none());
    }
}
