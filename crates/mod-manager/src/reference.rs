//! Match the installed depot first. Local Steam metadata can change between
//! launches and is not authority to replace files or to expand writable paths.
use crate::{catalog::File, files, steam};
use sha1::{Digest, Sha1};
use sha2::Sha256;
use std::{
    cell::RefCell,
    io::{self, Read},
    path::{Path, PathBuf},
};

#[derive(Default, Debug, Clone, Eq, PartialEq)]
pub struct Report {
    pub build: u64,
    pub depots: usize,
    pub cached: usize,
    pub entries: usize,
    pub steam_checked: usize,
    pub fallback_checked: usize,
    pub different: usize,
}

struct View {
    game: PathBuf,
    index: steam::Index,
    report: Report,
}

// One manager job owns a read-only snapshot of its installation. No static
// file list is shared across games. Restore previous scope even on unwind.
thread_local! {
    static VIEW: RefCell<Option<View>>=const {RefCell::new(None)};
}
struct Guard(Option<View>);
impl Drop for Guard {
    fn drop(&mut self) {
        VIEW.with(|v| v.replace(self.0.take()));
    }
}

pub fn with_steam<T>(game: &Path, steam_root: Option<&Path>, work: impl FnOnce() -> T) -> T {
    let index = steam::load(game, steam_root).unwrap_or_default();
    scoped(game, index, work)
}

fn scoped<T>(game: &Path, index: steam::Index, work: impl FnOnce() -> T) -> T {
    let report = Report {
        build: index.build,
        depots: index.depots,
        cached: index.cached,
        entries: index.iter().count(),
        ..Default::default()
    };
    let view = View {
        game: game.to_owned(),
        index,
        report,
    };
    let _guard = Guard(VIEW.with(|v| v.replace(Some(view))));
    work()
}

pub fn report(game: &Path) -> Report {
    VIEW.with(|v| {
        v.borrow()
            .as_ref()
            .filter(|s| s.game == game)
            .map(|s| s.report.clone())
            .unwrap_or_default()
    })
}

pub(crate) fn entry(game: &Path, target: &str) -> Option<(u64, [u8; 20])> {
    VIEW.with(|v| {
        let s = v.borrow();
        let e = s
            .as_ref()
            .filter(|s| s.game == game)?
            .index
            .lookup(target)?;
        Some((e.size, e.sha1))
    })
}

// Bulk diagnostics only. Local cache entries never provide a write path.
// Ignore live logs, web caches and downloaded billboards.
pub(crate) fn sizes(game: &Path) -> Vec<(String, u64)> {
    VIEW.with(|v| {
        let bound = v.borrow();
        let Some(s) = bound.as_ref().filter(|s| s.game == game) else {
            return Vec::new();
        };
        let mut paths = s
            .index
            .iter()
            .filter_map(|row| {
                let lower = row.path.to_ascii_lowercase();
                if lower.starts_with("logs/")
                    || lower.starts_with("billboards/")
                    || lower.ends_with(".cache")
                {
                    return None;
                }
                let name = crate::stock::lookup(&row.path).map_or(row.path.as_str(), |v| v.0);
                Some((name.to_owned(), row.size))
            })
            .collect::<Vec<_>>();
        if !paths.is_empty() && s.index.cached < s.index.depots {
            paths.extend(
                crate::stock::originals()
                    .iter()
                    .filter(|(p, _, _)| s.index.lookup(p).is_none())
                    .map(|(p, n, _)| ((*p).to_owned(), *n)),
            );
        }
        paths
    })
}

/// The view cache may skip unchanged files only if Steam has not changed
/// the reference or added/removed a depot since the previous scan.
pub(crate) fn cache_key(game: &Path, target: &str, h: &mut Sha256) {
    if let Some((size, sha)) = entry(game, target) {
        h.update([1]);
        h.update(size.to_le_bytes());
        h.update(sha);
    } else {
        h.update([0]);
    }
}

fn checksum(path: &Path, size: u64, expected: [u8; 20]) -> io::Result<bool> {
    let mut input = files::read(path)?;
    if input.metadata()?.len() != size {
        return Ok(false);
    }
    let mut sha = Sha1::new();
    let mut read = 0u64;
    let mut buf = [0u8; 65536];
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        read += n as u64;
        if read > size {
            return Ok(false);
        }
        sha.update(&buf[..n]);
    }
    Ok(read == size && <[u8; 20]>::from(sha.finalize()) == expected)
}

/// Compare an already authorized path. Never join a cache-supplied path.
pub(crate) fn observed(game: &Path, path: &Path, stock: File, actual: u64) -> io::Result<bool> {
    let reference = entry(game, stock.0);
    let same = if let Some((size, sha)) = reference {
        size == actual && size <= 512 << 20 && checksum(path, size, sha)?
    } else {
        actual == stock.1 && files::check(path, stock).is_ok()
    };
    VIEW.with(|v| {
        if let Some(s) = v.borrow_mut().as_mut().filter(|s| s.game == game) {
            if reference.is_some() {
                s.report.steam_checked += 1;
            } else {
                s.report.fallback_checked += 1;
            }
            if !same {
                s.report.different += 1;
            }
        }
    });
    Ok(same)
}

/// A Steam match is enough to recognize an installed file for display. It
/// cannot authorize a different baseline for an existing patch or backup.
/// Once made, verified backups remain recoverable without the Steam cache.
pub(crate) fn check(game: &Path, path: &Path, expected: File) -> io::Result<()> {
    let Some((size, sha)) = entry(game, expected.0) else {
        return files::check(path, expected);
    };
    if size != expected.1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "different-baseline",
        ));
    }
    let mut file = files::read(path)?;
    if file.metadata()?.len() != size {
        return Err(files::invalid());
    }
    let mut digest = Sha1::new();
    let (len, hash) =
        files::measure_with(&mut file, size, &mut io::sink(), |part| digest.update(part))?;
    if len != size || <[u8; 20]>::from(digest.finalize()) != sha {
        return Err(files::invalid());
    }
    if hash != expected.2 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "different-baseline",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;
    const BASE: File = File(
        "Asset/Demo.xxx",
        3,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    );
    fn reference(bytes: &[u8]) -> steam::Index {
        steam::Index::fixture(steam::Entry {
            path: BASE.0.to_owned(),
            size: bytes.len() as u64,
            sha1: Sha1::digest(bytes).into(),
        })
    }
    #[test]
    fn prefer_the_local_version_for_detection_but_keep_backup_and_patch_checks() -> io::Result<()> {
        let dir = tempdir()?;
        let root = dir.path();
        let path = root.join("sample");
        std::fs::write(&path, b"abc")?;
        scoped(root, reference(b"xyz"), || -> io::Result<()> {
            assert!(!observed(root, &path, BASE, 3)?);
            assert!(check(root, &path, BASE).is_err());
            assert!(check(&root.join("other"), &path, BASE).is_ok());
            std::fs::write(&path, b"xyz")?;
            assert!(observed(root, &path, BASE, 3)?);
            assert_eq!(
                check(root, &path, BASE).unwrap_err().to_string(),
                "different-baseline"
            );
            assert_eq!(report(root).steam_checked, 2);
            assert_eq!(report(root).different, 1);
            Ok(())
        })?;
        assert!(!observed(root, &path, BASE, 3)?);
        std::fs::write(&path, b"abc")?;
        scoped(root, steam::Index::default(), || {
            assert!(observed(root, &path, BASE, 3).unwrap());
            assert_eq!(report(root).fallback_checked, 1);
        });
        scoped(root, reference(b"abc"), || check(root, &path, BASE))?;
        Ok(())
    }
}

#[cfg(test)]
mod installed {
    use super::*;
    #[test]
    #[ignore = "read-only local Steam depot and original resource check"]
    fn check_steam_files_and_fallback() -> io::Result<()> {
        let game = PathBuf::from(std::env::var_os("MKX_TOC_ROOT").unwrap());
        let index = steam::load(&game, None)?;
        assert_eq!(index.cached, 21);
        scoped(&game, index, || -> io::Result<()> {
            let report = crate::toc::check(&game);
            assert_eq!(report.sources.entries, 3855);
            let sizes = report.sizes.unwrap();
            assert_eq!(sizes.listed, 3811);
            assert_eq!(
                sizes.missing + sizes.different + sizes.unreadable,
                0,
                "{sizes:?}"
            );
            let mut verified = 0;
            let source = PathBuf::from(std::env::var_os("MKX_STOCK_ROOT").unwrap());
            for &(target, size, sha) in crate::stock::assets() {
                let file = source.join(target);
                if !file.is_file() {
                    continue;
                }
                assert!(entry(&game, target).is_some());
                let stock = File(target, size, sha);
                assert!(observed(&game, &file, stock, size)?, "{target}");
                if verified < 3 {
                    check(&game, &file, stock)?;
                }
                verified += 1;
            }
            assert_eq!(verified, 252);
            assert_eq!(super::report(&game).steam_checked, 252);
            Ok(())
        })
    }
}
