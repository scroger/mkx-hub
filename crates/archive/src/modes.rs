//! Explicit, reversible batches of missing mode updates. The preview binds
//! the physical filenames, complete file contents and proposed evidence.
use crate::publish::{archive_lock, hash, hex, stage};
use mkx_record::{Mkxr, Replay, match_data::MatchData};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Clone, Copy, Debug)]
pub enum Source {
    Profile = 2,
    Index = 3,
}

#[derive(Debug, Default)]
pub struct Plan(BTreeMap<PathBuf, ([u8; 32], MatchData)>);

fn evidence(mode: &str, source: Source) -> Result<MatchData> {
    if !mode.starts_with("GM_") || !(4..=31).contains(&mode.len()) || mode == "GM_MATCH_REPLAY" {
        return Err("invalid mode".into());
    }
    let mut bytes = vec![
        1,
        0,
        source as u8,
        mode.len() as u8,
        0,
        0,
        0,
        0,
        255,
        255,
        0,
        0,
    ];
    bytes.extend_from_slice(mode.as_bytes());
    Ok(MatchData::parse(&bytes)?)
}

fn read(path: &Path) -> Result<Vec<u8>> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err("expected regular recording".into());
    }
    Ok(Replay::read_bytes(path)?)
}

fn enrich(raw: &[u8], data: &MatchData) -> Result<Vec<u8>> {
    let mut file = Mkxr::from_bytes(raw)?;
    if file
        .match_data
        .as_ref()
        .is_some_and(|m| m.bytes()[0] != 1 || m.mode().is_some())
    {
        return Err("mode already set or unknown revision".into());
    }
    let replay = Replay::parse(&file.game)?;
    replay.check_version()?;
    if replay.meta().is_some() {
        return Err("nested recording".into());
    }
    file.match_data = Some(data.clone());
    Mkxr::enriched(raw, &file)?.ok_or_else(|| "no change".into())
}

fn replace(path: &Path, current: &[u8], next: &[u8]) -> Result<()> {
    let temp = stage(path.parent().ok_or("missing archive")?, next)?;
    let checked = read(temp.path())?;
    if checked != next
        || hash(&Mkxr::from_bytes(&checked)?.game) != hash(&Mkxr::from_bytes(current)?.game)
    {
        return Err("staged recording failed verification".into());
    }
    if read(path)? != current {
        return Err("recording changed before replacement".into());
    }
    temp.persist(path)?;
    Ok(())
}

fn folder(dir: &Path, code: &str) -> Result<PathBuf> {
    if code.len() != 64 || !code.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("invalid batch code".into());
    }
    let path = dir.join(format!("mode-backup-{code}"));
    if path.is_symlink() || dir.join("archive.lock").is_symlink() {
        return Err("redirected archive path".into());
    }
    Ok(path)
}

fn batch(dir: &Path, action: impl FnOnce() -> Result<usize>) -> Result<usize> {
    let _lock = archive_lock(dir)?;
    crate::sync(dir, false)?;
    // A partial batch can be rolled back. Refresh even on a later failure.
    let result = action();
    crate::sync(dir, false)?;
    result
}

impl Plan {
    /// Pass exactly the bytes inspected when resolving the evidence.
    pub fn propose(&mut self, name: &Path, raw: &[u8], mode: &str, source: Source) -> Result<()> {
        if name.file_name() != Some(name.as_os_str())
            || name.to_str().is_none()
            || !name
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("mkxr"))
            || self.0.contains_key(name)
        {
            return Err("invalid or duplicate recording name".into());
        }
        let data = evidence(mode, source)?;
        self.0.insert(name.to_owned(), (hash(raw), data));
        Ok(())
    }

    pub fn code(&self) -> Option<String> {
        if self.0.is_empty() {
            return None;
        }
        let mut digest = Sha256::new();
        for (name, (before, data)) in &self.0 {
            let bytes = name.as_os_str().as_encoded_bytes();
            digest.update((bytes.len() as u64).to_le_bytes());
            digest.update(bytes);
            digest.update(before);
            digest.update(data.bytes());
        }
        Some(hex(&digest.finalize()))
    }

    pub fn apply(&self, dir: &Path, code: &str) -> Result<usize> {
        if self.code().as_deref() != Some(code) {
            return Err("preview changed or empty".into());
        }
        let canonical = fs::canonicalize(dir)?;
        let dir = canonical.as_path();
        let backup = folder(dir, code)?;
        batch(dir, || {
            fs::create_dir_all(&backup)?;
            for (name, (before, data)) in &self.0 {
                let path = dir.join(name);
                let raw = read(&path)?;
                if hash(&raw) != *before {
                    return Err("recording changed since preview".into());
                }
                let updated = enrich(&raw, data)?;
                let copy = backup.join(name);
                let mut sums = before.to_vec();
                sums.extend_from_slice(&hash(&updated));
                backup_file(&backup, &copy.with_extension("sha256"), &sums)?;
                backup_file(&backup, &copy, &raw)?;
                replace(&path, &raw, &updated)?;
            }
            Ok(self.0.len())
        })
    }
}

/// Restore only if adding the mode to the backup reproduces the entire
/// current file. Later edits must never be discarded.
pub fn undo(dir: &Path, code: &str) -> Result<usize> {
    let canonical = fs::canonicalize(dir)?;
    let dir = canonical.as_path();
    let backup = folder(dir, code)?;
    if !backup.is_dir() {
        return Err("missing backup".into());
    }
    batch(dir, || {
        let mut restored = 0;
        let mut skipped = 0;
        let mut first_error = None;
        for entry in fs::read_dir(&backup)? {
            let entry = entry?;
            let path = dir.join(entry.file_name());
            if !path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("mkxr"))
            {
                continue;
            }
            match restore_one(&path, &entry.path()) {
                Ok(true) => restored += 1,
                Ok(false) => {}
                Err(err) => {
                    skipped += 1;
                    first_error.get_or_insert(err);
                }
            }
        }
        if let Some(err) = first_error {
            return Err(
                format!("restored {restored}, skipped {skipped}. First error: {err}").into(),
            );
        }
        Ok(restored)
    })
}

fn backup_file(dir: &Path, path: &Path, bytes: &[u8]) -> Result<()> {
    if !path.try_exists()? {
        stage(dir, bytes)?.persist_noclobber(path)?;
    }
    if read(path)? != bytes {
        return Err("backup verification failed".into());
    }
    Ok(())
}

fn restore_one(path: &Path, copy: &Path) -> Result<bool> {
    let key = read(&copy.with_extension("sha256"))?;
    let original = read(copy)?;
    let current = read(path)?;

    if key.len() != 64 || key[..32] != hash(&original) {
        return Err("backup changed".into());
    }
    if current == original {
        return Ok(false);
    }
    if key[32..] != hash(&current) {
        return Err("recording changed since update".into());
    }
    let data = Mkxr::from_bytes(&current)?
        .match_data
        .ok_or("mode missing")?;
    let mode = data.mode().ok_or("mode changed")?;
    let source = match data.bytes()[2] {
        2 => Source::Profile,
        3 => Source::Index,
        _ => return Err("mode source changed".into()),
    };
    if enrich(&original, &evidence(mode, source)?)? != current {
        return Err("recording or backup changed since update".into());
    }
    replace(path, &current, &original)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    const NAME: &str = "test.mkxr";
    const MODE: &str = "GM_PRIVATE_MATCH_ON_1V1";

    fn sample() -> Vec<u8> {
        let mut file =
            Mkxr::from_bytes(include_bytes!("../../record/testdata/v1.0-basic.mkxr")).unwrap();
        file.game = include_bytes!("../../record/testdata/native-mirror.bin").to_vec();
        file.meta.info = Replay::parse(&file.game).unwrap().info().clone();
        file.match_data =
            Some(MatchData::parse(&[1, 2, 0, 0, 1, 1, 1, 2, 2, 0, 0, 0, 1, 1, 1, 2]).unwrap());
        file.to_bytes()
    }

    fn preview(raw: &[u8]) -> (Plan, String) {
        let mut plan = Plan::default();
        plan.propose(Path::new(NAME), raw, MODE, Source::Index)
            .unwrap();
        let code = plan.code().unwrap();
        (plan, code)
    }

    #[test]
    fn reversible_indexed_update_keeps_result_and_later_edits() {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path();
        let raw = sample();
        let path = dir.join(NAME);
        fs::write(&path, &raw).unwrap();
        let (plan, code) = preview(&raw);
        assert!(plan.apply(dir, "bad").is_err());
        assert_eq!(plan.apply(dir, &code).unwrap(), 1);
        let updated = read(&path).unwrap();
        let snapshot = crate::sync(dir, false).unwrap();
        assert_eq!(snapshot.refreshed, 0);
        let m = snapshot.entries[0].match_data.as_ref().unwrap();
        assert_eq!(m.mode(), Some(MODE));
        assert_eq!(m.bytes()[2], 3);
        assert_eq!(m.result(), Some((1, [2, 0])));
        assert!(plan.apply(dir, &code).is_err());
        let edited = Mkxr::with_favorite(&updated, true).unwrap();
        fs::write(&path, &edited).unwrap();
        assert!(undo(dir, &code).is_err());
        assert_eq!(read(&path).unwrap(), edited);
        fs::write(&path, &updated).unwrap();
        assert_eq!(undo(dir, &code).unwrap(), 1);
        assert_eq!(undo(dir, &code).unwrap(), 0);
        assert_eq!(read(&path).unwrap(), raw);
        assert_eq!(
            crate::sync(dir, false).unwrap().entries[0]
                .match_data
                .as_ref()
                .unwrap()
                .mode(),
            None
        );
    }

    #[test]
    fn partial_failure_can_be_undone_without_touching_changed_file() {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path();
        let raw = sample();
        let (mut plan, _) = preview(&raw);
        let other = Path::new("z.mkxr");
        plan.propose(other, &raw, MODE, Source::Profile).unwrap();
        let code = plan.code().unwrap();
        fs::write(dir.join(NAME), &raw).unwrap();
        fs::write(dir.join(other), b"changed").unwrap();
        assert!(plan.apply(dir, &code).is_err());
        assert_eq!(undo(dir, &code).unwrap(), 1);
        assert_eq!(read(&dir.join(NAME)).unwrap(), raw);
        assert_eq!(read(&dir.join(other)).unwrap(), b"changed");
    }

    #[test]
    fn one_changed_copy_does_not_block_the_rest_of_undo() {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path();
        let raw = sample();
        let (mut plan, _) = preview(&raw);
        let other = Path::new("other.mkxr");
        plan.propose(other, &raw, MODE, Source::Index).unwrap();
        let code = plan.code().unwrap();
        fs::write(dir.join(NAME), &raw).unwrap();
        fs::write(dir.join(other), &raw).unwrap();
        plan.apply(dir, &code).unwrap();
        fs::write(dir.join(other), b"edited").unwrap();
        assert!(undo(dir, &code).is_err());
        assert_eq!(read(&dir.join(NAME)).unwrap(), raw);
        assert_eq!(read(&dir.join(other)).unwrap(), b"edited");
    }

    #[test]
    fn long_paths_and_damaged_backup_checksums() {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path().join("archive".repeat(12));
        fs::create_dir(&dir).unwrap();
        let name = PathBuf::from(format!("{}.mkxr", "long-name".repeat(12)));
        let mut plan = Plan::default();
        let raw = sample();
        fs::write(dir.join(&name), &raw).unwrap();
        plan.propose(&name, &raw, MODE, Source::Profile).unwrap();
        let code = plan.code().unwrap();
        plan.apply(&dir, &code).unwrap();
        let updated = read(&dir.join(&name)).unwrap();
        let sums = super::folder(&dir, &code)
            .unwrap()
            .join(&name)
            .with_extension("sha256");
        let saved = read(&sums).unwrap();
        fs::write(&sums, b"bad").unwrap();
        assert!(undo(&dir, &code).is_err());
        assert_eq!(read(&dir.join(&name)).unwrap(), updated);
        fs::write(&sums, saved).unwrap();
        assert_eq!(undo(&dir, &code).unwrap(), 1);
        assert_eq!(read(&dir.join(&name)).unwrap(), raw);
    }

    #[test]
    fn reject_external_paths_unknown_revisions_and_playback() {
        let mut plan = Plan::default();
        let raw = sample();
        for name in ["../test.mkxr", "test.rec", "sub/test.mkxr", "./test.mkxr"] {
            assert!(
                plan.propose(Path::new(name), &raw, MODE, Source::Profile)
                    .is_err()
            );
        }
        assert!(evidence("GM_MATCH_REPLAY", Source::Index).is_err());
        let mut file = Mkxr::from_bytes(&raw).unwrap();
        let data = evidence(MODE, Source::Profile).unwrap();
        for m in [MatchData::parse(&[2, 0]).unwrap(), data.clone()] {
            file.match_data = Some(m);
            assert!(enrich(&file.to_bytes(), &data).is_err());
        }
    }
}
