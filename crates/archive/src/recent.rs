//! Explicit, read-only discovery of MKX's local Steam save slots.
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
        match slot
            .ok()
            .and_then(|raw| import_in(home, archive, &raw).ok())
        {
            Some(Saved::Added(_)) => report.added += 1,
            Some(Saved::Existing(_)) => report.existing += 1,
            Some(Saved::Updated(_)) => report.updated += 1,
            None => report.errors += 1,
        }
    })?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mkx_record::Mkxr;

    const NATIVE: &[u8] = include_bytes!("../../record/testdata/native-mirror.bin");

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
