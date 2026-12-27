//! Read-only discovery of Steam slots and recordings in a selected folder.
use crate::{Saved, import_in};
use mkx_record::{Replay, mkxr::MAGIC};
use std::fs;
use std::io;
use std::path::Path;

#[derive(Default, Debug, PartialEq, Eq)]
pub struct Report {
    pub added: usize,
    pub existing: usize,
    pub updated: usize,
    pub errors: usize,
}

fn slot(name: &str) -> bool {
    name.split_at_checked("RecentRecording".len())
        .is_some_and(|(prefix, n)| {
            prefix.eq_ignore_ascii_case("RecentRecording")
                && n.len() == 1
                && n.as_bytes()[0].is_ascii_digit()
        })
}

fn account(path: &Path, visit: &mut impl FnMut(io::Result<Vec<u8>>)) -> io::Result<()> {
    let slots = match fs::read_dir(path.join("307780/remote/user")) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        result => result?,
    };
    for file in slots {
        let file = match file {
            Ok(file) => file,
            Err(error) => {
                visit(Err(error));
                continue;
            }
        };
        if !file.file_name().to_str().is_some_and(slot) {
            continue;
        }
        let result = file
            .file_type()
            .ok()
            .filter(|kind| kind.is_file())
            .and_then(|_| Replay::read_bytes(&file.path()).ok())
            // A renamed launcher container is not a native Steam slot.
            .filter(|raw| !raw.starts_with(MAGIC))
            .ok_or(io::ErrorKind::InvalidData.into());
        visit(result);
    }
    Ok(())
}

/// Scan every account independently. Neither the active profile nor a slot's
/// owner identifies either player, and Steam sync times are not match dates.
fn visit_slots(steam: &Path, mut visit: impl FnMut(io::Result<Vec<u8>>)) -> io::Result<()> {
    for entry in fs::read_dir(steam.join("userdata"))? {
        let result = entry.and_then(|entry| {
            let name = entry.file_name();
            if name
                .to_str()
                .is_some_and(|s| s.bytes().all(|b| b.is_ascii_digit()))
                && entry.file_type()?.is_dir()
            {
                account(&entry.path(), &mut visit)?;
            }
            Ok(())
        });
        if let Err(error) = result {
            visit(Err(error));
        }
    }
    Ok(())
}

/// Read-only estimate. Only open library files whose GAME length matches a slot.
pub fn available(steam: &Path, known: &[(u32, std::path::PathBuf)]) -> io::Result<(usize, usize)> {
    let mut games = std::collections::HashSet::new();
    let mut sizes = std::collections::HashSet::new();
    let mut errors = 0;
    visit_slots(steam, |slot| {
        if let Ok(raw) = slot
            && Replay::parse(&raw).and_then(|r| r.check_version()).is_ok()
        {
            sizes.insert(raw.len() as u32);
            games.insert(crate::publish::hash(&raw));
        } else {
            errors += 1;
        }
    })?;
    for (size, path) in known {
        if games.is_empty() {
            break;
        }
        if sizes.contains(size)
            && let Some(key) = crate::game_hash(path)
        {
            games.remove(&key);
        }
    }
    Ok((games.len(), errors))
}

pub fn import_all(steam: &Path, archive: &Path) -> io::Result<Report> {
    import_all_in(steam, archive, archive)
}

pub fn import_all_in(steam: &Path, home: &Path, archive: &Path) -> io::Result<Report> {
    let mut report = Report::default();
    visit_slots(steam, |slot| {
        report.record(
            slot.ok()
                .and_then(|bytes| import_in(home, archive, &bytes).ok()),
        )
    })?;
    Ok(report)
}

impl Report {
    fn record(&mut self, saved: Option<Saved>) {
        match saved {
            Some(Saved::Added(_)) => self.added += 1,
            Some(Saved::Existing(_)) => self.existing += 1,
            Some(Saved::Updated(_)) => self.updated += 1,
            None => self.errors += 1,
        }
    }
}

/// Import only direct children. Never walk into backups, trash, or directory links.
/// Keep one bounded recording in memory and use the single-file validation path.
pub fn import_folder_in(source: &Path, home: &Path, archive: &Path) -> io::Result<Report> {
    let source = source.canonicalize()?;
    if archive.canonicalize().is_ok_and(|dir| dir == source) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut report = Report::default();
    for item in fs::read_dir(source)? {
        let Ok(item) = item else {
            report.errors += 1;
            continue;
        };
        let name = item.file_name();
        if !Path::new(&name)
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("mkxr"))
            && !name.to_str().is_some_and(slot)
        {
            continue;
        }
        let Ok(metadata) = item.metadata() else {
            report.errors += 1;
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
            if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                continue;
            }
        }
        report.record(
            Replay::read_bytes(&item.path())
                .ok()
                .and_then(|bytes| crate::publish::import_selected(home, archive, &bytes).ok()),
        );
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mkx_record::Mkxr;

    const NATIVE: &[u8] = include_bytes!("../../record/testdata/native-mirror.bin");

    #[test]
    fn folder_import_is_shallow_repeatable_and_keeps_good_files_after_a_bad_one() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("data");
        let archive = tmp.path().join("library");
        let source = tmp.path().join("incoming");
        fs::create_dir_all(source.join("backup")).unwrap();
        fs::create_dir_all(&home).unwrap();
        let add = || import_folder_in(&source, &home, &archive).unwrap();
        assert_eq!(add(), Report::default());
        let file = source.join("Матч.MKXR");
        let valid = include_bytes!("../../record/testdata/native-preview.bin");
        let mut sample =
            Mkxr::from_bytes(include_bytes!("../../record/testdata/v1.0-result.mkxr")).unwrap();
        sample.game = valid.to_vec();
        sample.meta.info = Replay::parse(valid).unwrap().info().clone();
        let bytes = &sample.to_bytes();
        fs::write(&file, bytes).unwrap();
        fs::write(source.join("copy.mkxr"), bytes).unwrap();
        fs::write(source.join("bad.mkxr"), b"broken").unwrap();
        fs::write(source.join("ignore.mkxr.bak"), bytes).unwrap();
        fs::write(source.join("backup/game.mkxr"), bytes).unwrap();
        fs::create_dir(source.join("folder.mkxr")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&file, source.join("link.mkxr")).unwrap();
        assert_eq!(
            add(),
            Report {
                added: 1,
                existing: 1,
                errors: 1,
                ..Default::default()
            }
        );
        assert_eq!(
            add(),
            Report {
                existing: 2,
                errors: 1,
                ..Default::default()
            }
        );
        assert_eq!(&fs::read(&file).unwrap(), bytes);
        assert!(import_folder_in(&archive, &home, &archive).is_err());
        let entries = crate::sync_in(&home, &archive, false).unwrap().entries;
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].origin, crate::MatchOrigin::Imported);
        fs::write(source.join("RecentRecording0"), valid).unwrap();
        fs::write(source.join("RecentRecording1"), NATIVE).unwrap();
        let report = add();
        assert_eq!(report.errors, 2);
        assert_eq!(report.added + report.existing + report.updated, 3);
        assert_eq!(fs::read(source.join("RecentRecording0")).unwrap(), valid);
    }

    #[test]
    fn all_accounts_ignore_backups_and_preserve_sources() {
        let tmp = tempfile::tempdir().unwrap();
        let steam = tmp.path();
        let archive = steam.join("archive");
        assert!(import_all(steam, &archive).is_err());
        let user = |id: &str| steam.join("userdata").join(id).join("307780/remote/user");
        for id in ["123", "456", "backup"] {
            fs::create_dir_all(user(id)).unwrap();
            fs::write(user(id).join("RecentRecording0"), NATIVE).unwrap();
        }
        fs::create_dir(steam.join("userdata/789")).unwrap();
        for name in [
            "RecentRecording0.bak",
            "RecentRecording10",
            "RecentRecording",
            "Other",
        ] {
            fs::write(user("123").join(name), NATIVE).unwrap();
        }
        fs::write(
            user("456").join("recentrecording9"),
            &NATIVE[..NATIVE.len() - 1],
        )
        .unwrap();
        fs::write(
            user("456").join("RecentRecording2"),
            include_bytes!("../../record/testdata/v1.0-result.mkxr"),
        )
        .unwrap();
        assert_eq!(available(steam, &[]).unwrap(), (1, 2));
        assert!(!archive.exists());
        assert_eq!(
            import_all(steam, &archive).unwrap(),
            Report {
                added: 1,
                existing: 1,
                updated: 0,
                errors: 2
            }
        );
        assert_eq!(
            import_all(steam, &archive).unwrap(),
            Report {
                added: 0,
                existing: 2,
                updated: 0,
                errors: 2
            }
        );
        let entries = crate::sync(&archive, false).unwrap().entries;
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].origin, crate::MatchOrigin::Imported);
        assert_eq!(
            available(
                steam,
                &[(entries[0].game_len, entries[0].path().unwrap().to_owned())]
            )
            .unwrap(),
            (0, 2)
        );
        let saved = Mkxr::from_bytes(&fs::read(entries[0].path().unwrap()).unwrap()).unwrap();
        assert_eq!(saved.game, NATIVE);
        assert_eq!(saved.meta.saved_unix, 0);
        assert_eq!(
            saved.meta.players,
            [mkx_record::Player::default(), mkx_record::Player::default()]
        );
        for id in ["123", "456"] {
            assert_eq!(fs::read(user(id).join("RecentRecording0")).unwrap(), NATIVE);
        }
    }
}
