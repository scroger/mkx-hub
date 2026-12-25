//! Change archive folders without rewriting container data or trusting the index.
use crate::publish::{hash, lock_file, stage};
use mkx_locale::tr;
use mkx_record::{Mkxr, Replay};
use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub moved: usize,
    /// Verified in both folders, but the original could not be removed.
    pub copied: usize,
    /// Invalid or no longer verified. Never count these as copies.
    pub remaining: usize,
}

fn read(path: &Path) -> io::Result<Vec<u8>> {
    if !path.symlink_metadata()?.is_file() {
        return Err(io::Error::other(tr!(
            "Ожидался обычный файл записи.",
            "expected regular recording"
        )));
    }
    Replay::read_bytes(path).map_err(io::Error::other)
}

// Reuse verified copies from an interrupted transfer. Different annotations
// or unknown chunks are separate physical copies, even with identical GAME.
fn copy(src: &Path, dst: &Path, raw: &[u8], used: &HashSet<PathBuf>) -> io::Result<PathBuf> {
    let mut path = dst.join(src.file_name().unwrap());
    for n in 1..=10000 {
        if !path.try_exists()? {
            stage(dst, raw)?
                .persist_noclobber(&path)
                .map_err(|e| e.error)?;
            if read(&path)? != raw {
                return Err(io::Error::other(tr!(
                    "Не удалось подтвердить целостность копии.",
                    "archive copy verification failed"
                )));
            }
            return Ok(path);
        }
        if !used.contains(&path) && read(&path).is_ok_and(|bytes| bytes == raw) {
            return Ok(path);
        }
        let mut name = src.file_stem().unwrap().to_owned();
        name.push(format!("-{n}.mkxr"));
        path = dst.join(name);
    }
    Err(io::Error::other(tr!(
        "Слишком много совпадающих имён файлов.",
        "too many filename collisions"
    )))
}

/// The caller commits both launcher and plugin settings. If it fails, leave
/// sources intact. Verified destination files are safe to reuse on retry.
pub fn change(
    old: &Path,
    new: &Path,
    game: Option<&Path>,
    transfer: bool,
    commit: impl FnOnce() -> io::Result<()>,
) -> io::Result<Report> {
    let dst = new.canonicalize()?;
    if let Some(game) = game
        && dst.starts_with(game.canonicalize()?)
    {
        return Err(io::Error::other(tr!(
            "Выберите папку вне каталога игры.",
            "Choose a folder outside the game directory."
        )));
    }
    let source = match old.canonicalize() {
        Ok(src) if src == dst => {
            return Err(io::Error::other(tr!(
                "Эта папка уже выбрана.",
                "This folder is already selected."
            )));
        }
        Ok(src) if transfer => Some(src),
        Err(e) if transfer => return Err(e),
        _ => None,
    };
    // Probe writability even for an empty archive.
    tempfile::NamedTempFile::new_in(&dst)?.close()?;
    let Some(src) = source else {
        commit()?;
        return Ok(Report::default());
    };
    let source_lock = lock_file(&src)?;
    let target_lock = lock_file(&dst)?;
    source_lock.try_lock()?;
    target_lock.try_lock()?;
    let mut used = HashSet::new();
    let mut report = Report::default();
    let mut copies = Vec::new();
    let mut entries = fs::read_dir(&src)?.collect::<io::Result<Vec<_>>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        if !path
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("mkxr"))
            || !entry.file_type()?.is_file()
        {
            continue;
        }
        let raw = read(&path).map_err(|error| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let mut short: String = name.chars().take(48).collect();
            if short.len() < name.len() {
                short.push('…');
            }
            if entry.metadata().is_ok_and(|m| m.len() > mkx_record::MAX_FILE_SIZE as u64) {
                return io::Error::other(format!("{short} — {error}"));
            }
            io::Error::other(tr!(
                format,
                "Не удалось прочитать «{short}». Закройте файл в других программах, проверьте доступ и повторите перенос.",
                "Could not read “{short}”. Close the file in other apps, check permissions and try again."
            ))
        })?;
        if Mkxr::from_bytes(&raw).is_err() {
            report.remaining += 1;
            continue;
        }
        let target = copy(&path, &dst, &raw, &used)?;
        used.insert(target.clone());
        copies.push((path, target, hash(&raw)));
    }
    commit()?;
    for (from, to, digest) in copies {
        if read(&to).is_ok_and(|b| hash(&b) == digest)
            && read(&from).is_ok_and(|b| hash(&b) == digest)
        {
            if fs::remove_file(from).is_ok() {
                report.moved += 1;
            } else {
                report.copied += 1;
            }
        } else {
            report.remaining += 1;
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    const SAMPLE: &[u8] = include_bytes!("../../record/testdata/v1.0-result.mkxr");

    #[test]
    fn collisions_retry_and_physical_copies() {
        let old = tempfile::tempdir().unwrap();
        let new = tempfile::tempdir().unwrap();
        let (src, dst) = (old.path(), new.path());
        for name in ["a.mkxr", "a-1.mkxr"] {
            fs::write(src.join(name), SAMPLE).unwrap();
        }
        fs::write(dst.join("a.mkxr"), b"unrelated").unwrap();
        fs::write(src.join("bad.MKXR"), b"broken").unwrap();
        fs::write(src.join("archive.db"), b"cache").unwrap();
        assert!(change(src, dst, None, true, || Err(io::Error::other("settings"))).is_err());
        assert_eq!(read(&src.join("a.mkxr")).unwrap(), SAMPLE);
        let count = || fs::read_dir(dst).unwrap().count();
        let first = count();
        let result = change(src, dst, None, true, || Ok(())).unwrap();
        assert_eq!(
            result,
            Report {
                moved: 2,
                copied: 0,
                remaining: 1
            }
        );
        assert_eq!(count(), first);
        assert_eq!(read(&dst.join("a.mkxr")).unwrap(), b"unrelated");
        assert_eq!(read(&dst.join("a-1.mkxr")).unwrap(), SAMPLE);
        assert_eq!(read(&dst.join("a-2.mkxr")).unwrap(), SAMPLE);
        assert_eq!(read(&src.join("bad.MKXR")).unwrap(), b"broken");
        assert_eq!(read(&src.join("archive.db")).unwrap(), b"cache");
        assert!(!src.join("a.mkxr").exists());
    }

    #[test]
    fn refuse_game_same_folder_or_busy_archive_and_allow_switch_only() {
        let old = tempfile::tempdir().unwrap();
        let new = tempfile::tempdir().unwrap();
        let (src, dst) = (old.path(), new.path());
        fs::write(src.join("file.mkxr"), SAMPLE).unwrap();
        let game_dir = dst.join("Asset");
        fs::create_dir(&game_dir).unwrap();
        assert!(change(src, &game_dir, Some(dst), false, || panic!()).is_err());
        assert!(change(src, src, None, true, || panic!()).is_err());
        let locked = lock_file(src).unwrap();
        locked.lock().unwrap();
        assert!(change(src, dst, None, true, || panic!()).is_err());
        drop(locked);
        let mut committed = false;
        change(src, dst, None, false, || {
            committed = true;
            Ok(())
        })
        .unwrap();
        assert!(committed);
        assert!(!dst.join("file.mkxr").exists());
        assert_eq!(read(&src.join("file.mkxr")).unwrap(), SAMPLE);
    }

    #[test]
    fn keep_sources_changed_during_transfer_or_with_lost_destinations() {
        let old = tempfile::tempdir().unwrap();
        let new = tempfile::tempdir().unwrap();
        let (src, dst) = (old.path(), new.path());
        for name in ["a.mkxr", "b.mkxr"] {
            fs::write(src.join(name), SAMPLE).unwrap();
        }
        let result = change(src, dst, None, true, || {
            fs::write(src.join("a.mkxr"), b"later")?;
            fs::remove_file(dst.join("b.mkxr"))
        })
        .unwrap();
        assert_eq!(result.remaining, 2);
        assert_eq!(result.copied, 0);
        assert_eq!(read(&src.join("a.mkxr")).unwrap(), b"later");
        assert_eq!(read(&src.join("b.mkxr")).unwrap(), SAMPLE);
    }

    #[test]
    #[ignore = "requires MKX_ARCHIVE_DIR, operates on temporary copies"]
    fn transfer_library_copies() {
        let old = tempfile::tempdir().unwrap();
        let new = tempfile::tempdir().unwrap();
        let (src, dst) = (old.path(), new.path());
        let mut expected = Vec::new();
        for entry in fs::read_dir(std::env::var_os("MKX_ARCHIVE_DIR").unwrap()).unwrap() {
            let path = entry.unwrap().path();
            if path
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("mkxr"))
            {
                let name = path.file_name().unwrap().to_owned();
                fs::copy(&path, src.join(&name)).unwrap();
                expected.push((name, hash(&read(&path).unwrap())));
            }
        }
        assert!(!expected.is_empty());
        let result = change(src, dst, None, true, || Ok(())).unwrap();
        assert_eq!(result.moved, expected.len());
        assert_eq!(crate::sync(dst, false).unwrap().skipped, 0);
        for (name, digest) in expected {
            assert_eq!(hash(&read(&dst.join(&name)).unwrap()), digest);
            assert!(!src.join(name).exists());
        }
    }
}
