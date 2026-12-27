//! Preserve file provenance separately from the durable match summary.
//! A deletion ticket is committed before the rename. A playable copy always wins.
use super::{
    Entry,
    index::{self, Result},
    publish,
};
use mkx_locale::tr;
use mkx_record::{Mkxr, Replay};
use rusqlite::{Connection, params};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone)]
pub enum Recording {
    Available(PathBuf),
    NotSaved,
    Missing,
    Offline,
    Deleted,
    Trash(Restore),
}

impl Recording {
    pub fn status(&self) -> &'static str {
        match self {
            Self::Available(_) => "",
            Self::NotSaved => tr!("Без записи", "Not recorded"),
            Self::Offline => tr!("Нет доступа", "Offline"),
            Self::Missing => tr!("Файл не найден", "File not found"),
            Self::Deleted => tr!("Файл удалён", "File deleted"),
            Self::Trash(_) => tr!("В корзине", "In trash"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Restore {
    folder: [u8; 32],
    token: String,
    name: String,
    digest: [u8; 32],
    game: [u8; 32],
}

pub(super) fn folder_id(dir: &Path) -> Result<[u8; 32]> {
    Ok(publish::hash(
        fs::canonicalize(dir)?.as_os_str().as_encoded_bytes(),
    ))
}

pub(super) fn ensure(tx: &Connection) -> Result<()> {
    if !tx
        .prepare_cached("SELECT 1 FROM sqlite_schema WHERE name='file_history'")?
        .exists([])?
    {
        tx.execute_batch(
            "CREATE TABLE file_history(
            match_id INTEGER PRIMARY KEY REFERENCES matches(id)
        ) STRICT;
        CREATE TABLE deleted_copies(
            id INTEGER PRIMARY KEY, match_id INTEGER NOT NULL REFERENCES file_history(match_id),
            folder BLOB NOT NULL, token TEXT NOT NULL, filename TEXT NOT NULL, digest BLOB NOT NULL
        ) STRICT;
        CREATE INDEX deleted_match ON deleted_copies(match_id, folder, id DESC);
        INSERT OR IGNORE INTO file_history(match_id) SELECT match_id FROM recordings;",
        )?;
    }
    Ok(())
}

#[derive(Debug)]
pub struct HistoryUnavailable;

impl std::fmt::Display for HistoryUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("could not commit match history before removing the recording")
    }
}
impl std::error::Error for HistoryUnavailable {}

pub(super) fn remember(
    home: &Path,
    dir: &Path,
    file: &Mkxr,
    dest: &Path,
    digest: [u8; 32],
) -> Result<()> {
    let folder = folder_id(dir)?;
    let name = dest
        .file_name()
        .and_then(|v| v.to_str())
        .ok_or("invalid filename")?;
    let token = dest
        .parent()
        .and_then(Path::file_name)
        .and_then(|v| v.to_str())
        .ok_or("invalid location")?;
    index::change(home, true, false, |tx, evidence| {
        ensure(tx)?;
        // A confirmed playback update may have won the archive lock just
        // before removal, before the directory watcher could index it.
        let prior = index::Previous::for_removal(tx, folder, name)?;
        let (id, _) = index::store_match(tx, file, prior, evidence)?;
        tx.execute(
            "INSERT OR IGNORE INTO file_history(match_id) VALUES(?)",
            [id],
        )?;
        tx.execute(
            "INSERT INTO deleted_copies(match_id,folder,token,filename,digest) VALUES(?,?,?,?,?)",
            params![id, folder, token, name, digest],
        )?;
        Ok(())
    })
}

impl Restore {
    fn source(&self, dir: &Path) -> Option<PathBuf> {
        // Treat the catalog as untrusted. Never accept paths, streams or redirected folders.
        if !self.token.starts_with(".tmp")
            || self.token.len() < 5
            || !self.token[4..].bytes().all(|c| c.is_ascii_alphanumeric())
            || self.name.contains(['/', '\\', ':', '\0'])
            || !Path::new(&self.name)
                .extension()?
                .eq_ignore_ascii_case("mkxr")
        {
            return None;
        }
        let root = dir.join("deleted");
        let slot = root.join(&self.token);
        let path = slot.join(&self.name);
        (fs::symlink_metadata(root).ok()?.is_dir()
            && fs::symlink_metadata(slot).ok()?.is_dir()
            && fs::symlink_metadata(&path).ok()?.is_file())
        .then_some(path)
    }

    pub fn restore(&self, dir: &Path) -> Result<PathBuf> {
        let _lock = publish::archive_lock(dir)?;
        if folder_id(dir)? != self.folder {
            return Err("folder changed".into());
        }
        let source = self.source(dir).ok_or("file missing")?;
        let bytes = Replay::read_bytes(&source)?;
        if publish::hash(&bytes) != self.digest
            || publish::hash(&publish::indexed_file(&bytes)?.game) != self.game
        {
            return Err("file changed".into());
        }
        let base = Path::new(&self.name)
            .file_stem()
            .and_then(|v| v.to_str())
            .ok_or("invalid filename")?;
        let restored = publish::save_new(dir, base, publish::stage(dir, &bytes)?, || Ok(()))?;
        // Never remove a changed backup. A leftover copy is harmless after a crash.
        if self.source(dir).as_ref() == Some(&source)
            && Replay::read_bytes(&source).is_ok_and(|b| b == bytes)
            && fs::remove_file(&source).is_ok()
        {
            let _ = fs::remove_dir(dir.join("deleted").join(&self.token));
        }
        Ok(restored)
    }
}

/// Keep history visible without expiring cached files from an inaccessible drive.
pub fn disconnected(home: &Path) -> Result<Vec<Entry>> {
    index::transact(home, false, |tx| {
        ensure(tx)?;
        let mut entries = unavailable(tx, None)?;
        index::hill_sides(tx, entries.iter_mut())?;
        Ok(entries)
    })
}

pub(super) fn unavailable(
    tx: &Connection,
    location: Option<(&Path, [u8; 32])>,
) -> Result<Vec<Entry>> {
    let mut query = tx.prepare(
        "SELECT m.id,m.game_len,m.meta,m.mtch,m.origin,h.match_id,d.id,d.token,d.filename,d.digest,m.game_hash
         FROM matches m LEFT JOIN file_history h ON h.match_id=m.id
         LEFT JOIN deleted_copies d ON d.match_id=m.id AND d.folder=?1
         WHERE NOT EXISTS (SELECT 1 FROM recordings r WHERE r.match_id=m.id AND r.folder=?1)
         ORDER BY m.saved DESC,m.id,d.id DESC",
    )?;
    let mut rows = query.query([location.map(|(_, folder)| folder)])?;
    let mut entries: Vec<Entry> = Vec::new();
    while let Some(row) = rows.next()? {
        let id = Some(row.get(0)?);
        // Prefer the newest surviving copy in this folder, even if a newer
        // deletion was interrupted or someone emptied part of the trash.
        let previous = entries.last_mut().filter(|e| e.match_id == id);
        if previous
            .as_ref()
            .is_some_and(|e| matches!(e.recording, Recording::Trash(_)))
        {
            continue;
        }
        let origin = crate::MatchOrigin::read(row.get_ref(4)?.as_str()?);
        let recording = if let Some((dir, folder)) = location
            && row.get::<_, Option<i64>>(6)?.is_some()
        {
            let ticket = Restore {
                folder,
                token: row.get(7)?,
                name: row.get(8)?,
                digest: row.get(9)?,
                game: row.get(10)?,
            };
            if ticket.source(dir).is_some() {
                Recording::Trash(ticket)
            } else {
                Recording::Deleted
            }
        } else if row.get::<_, Option<i64>>(5)?.is_none() && origin == crate::MatchOrigin::Observed
        {
            Recording::NotSaved
        } else if location.is_none() {
            Recording::Offline
        } else {
            Recording::Missing
        };
        if let Some(entry) = previous {
            entry.recording = recording;
            continue;
        }
        entries.push(Entry {
            match_id: id,
            origin,
            hill_side: None,
            game_len: row.get(1)?,
            meta: serde_json::from_slice(row.get_ref(2)?.as_blob()?)?,
            match_data: index::match_data(row.get(3)?)?,
            recording,
            aliases: Vec::new(),
            duplicates: Vec::new(),
        });
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Editor, sync_in};

    const RAW: &[u8] = include_bytes!("../../record/testdata/v1.0-result.mkxr");

    fn ticket(home: &Path, dir: &Path) -> (Restore, Option<i64>) {
        let snapshot = sync_in(home, dir, false).unwrap();
        assert!(snapshot.entries.is_empty());
        let mut history = snapshot.into_history();
        assert_eq!(history.len(), 1);
        let entry = history.pop().unwrap();
        assert!(entry.path().is_none());
        let Recording::Trash(t) = entry.recording else {
            panic!("missing restore action")
        };
        (t, entry.match_id)
    }

    #[test]
    fn restore_never_overwrites_or_counts_the_match_twice() {
        let home = tempfile::tempdir().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let (home, dir) = (home.path(), dir.path());
        let path = dir.join("Пример.mkxr");
        fs::write(&path, RAW).unwrap();
        Editor::open(dir, &path).unwrap().remove_in(home).unwrap();
        let (t, id) = ticket(home, dir);
        assert!(id.is_some());
        assert!(t.restore(home).is_err());
        assert!(matches!(
            sync_in(home, home, true).unwrap().unavailable[0].recording,
            Recording::Missing
        ));
        fs::write(&path, b"do not replace").unwrap();
        let saved = t.restore(dir).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"do not replace");
        assert_eq!(fs::read(&saved).unwrap(), RAW);
        assert!(t.restore(dir).is_err());
        let history = sync_in(home, dir, true).unwrap().into_history();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].match_id, id);
        assert_eq!(history[0].path(), Some(saved.as_path()));
    }

    #[test]
    fn deleting_multiple_copies_uses_the_last_surviving_backup() {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path();
        let first = dir.join("first.mkxr");
        let last = dir.join("last.mkxr");
        for file in [&first, &last] {
            fs::write(file, RAW).unwrap();
        }
        Editor::open(dir, &first).unwrap().remove().unwrap();
        let snapshot = crate::sync(dir, false).unwrap();
        assert_eq!(snapshot.entries.len(), 1);
        assert!(snapshot.unavailable.is_empty());
        Editor::open(dir, &last).unwrap().remove().unwrap();
        let (t, id) = ticket(dir, dir);
        assert_eq!(t.name, "last.mkxr");
        fs::remove_file(t.source(dir).unwrap()).unwrap();
        let (older, other_id) = ticket(dir, dir);
        assert_eq!(id, other_id);
        assert_eq!(older.restore(dir).unwrap(), first);
        assert_eq!(crate::sync(dir, false).unwrap().into_history().len(), 1);
    }

    #[test]
    fn tampered_or_purged_trash_cannot_be_restored_and_reimport_remains_possible() {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path();
        let path = dir.join("test.mkxr");
        fs::write(&path, RAW).unwrap();
        Editor::open(dir, &path).unwrap().remove().unwrap();
        let (mut t, id) = ticket(dir, dir);
        let source = t.source(dir).unwrap();
        let mut changed = Mkxr::from_bytes(RAW).unwrap();
        changed.meta.favorite ^= true;
        fs::write(&source, changed.to_bytes()).unwrap();
        assert!(t.restore(dir).is_err());
        assert!(!path.exists());
        t.name = "../unsafe.mkxr".into();
        assert!(t.source(dir).is_none());
        fs::remove_file(source).unwrap();
        assert!(matches!(
            crate::sync(dir, true).unwrap().unavailable[0].recording,
            Recording::Deleted
        ));
        fs::write(path, RAW).unwrap();
        let history = crate::sync(dir, false).unwrap().into_history();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].match_id, id);
    }

    #[test]
    fn interrupted_move_keeps_the_playable_copy_and_a_failed_scan_keeps_the_index() {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path();
        let path = dir.join("kept.mkxr");
        fs::write(&path, RAW).unwrap();
        let file = Mkxr::from_bytes(RAW).unwrap();
        remember(
            dir,
            dir,
            &file,
            &dir.join("deleted/.tmp12345/kept.mkxr"),
            publish::hash(RAW),
        )
        .unwrap();
        let list = crate::sync(dir, false).unwrap();
        assert_eq!(list.entries.len(), 1);
        assert!(list.unavailable.is_empty());
        assert!(sync_in(dir, &dir.join("missing"), false).is_err());
        assert!(matches!(
            disconnected(dir).unwrap()[0].recording,
            Recording::Offline
        ));
        assert_eq!(crate::sync(dir, false).unwrap().refreshed, 0);
    }

    #[test]
    fn locked_database_refuses_deletion_and_retains_the_original() {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path();
        let path = dir.join("keep.mkxr");
        fs::write(&path, RAW).unwrap();
        let id = crate::sync(dir, false).unwrap().entries[0].match_id;
        let db = Connection::open(dir.join("archive.db")).unwrap();
        db.execute_batch("BEGIN IMMEDIATE").unwrap();
        let err = Editor::open(dir, &path).unwrap().remove().unwrap_err();
        assert!(err.is::<HistoryUnavailable>());
        assert_eq!(fs::read(path).unwrap(), RAW);
        db.execute_batch("ROLLBACK").unwrap();
        let list = crate::sync(dir, false).unwrap().into_history();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].match_id, id);
        assert!(list[0].path().is_some());
    }

    #[cfg(unix)]
    #[test]
    fn replacing_trash_directory_with_link_after_listing_never_moves_external_files() {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path();
        let path = dir.join("copy.mkxr");
        fs::write(&path, RAW).unwrap();
        Editor::open(dir, &path).unwrap().remove().unwrap();
        let entry = crate::sync(dir, false).unwrap().unavailable.pop().unwrap();
        let Recording::Trash(t) = entry.recording else {
            panic!("missing restore action")
        };
        let moved = dir.join("elsewhere");
        fs::rename(dir.join("deleted"), &moved).unwrap();
        std::os::unix::fs::symlink(&moved, dir.join("deleted")).unwrap();
        assert!(t.restore(dir).is_err());
        assert!(!path.exists());
        assert_eq!(fs::read(moved.join(t.token).join(t.name)).unwrap(), RAW);
    }
}
