//! The launcher owns match history. The plugin only publishes files by rename.
use super::{Entry, integrity::Evidence, publish};
use mkx_record::{Meta, Mkxr, Replay, match_data::MatchData};
use rusqlite::{Connection, ErrorCode, OptionalExtension, TransactionBehavior, params};
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

const APP_ID: i32 = 0x4d4b5852; // MKXR
pub(super) const VERSION: i32 = 6;
const DB: &str = "archive.db";
const FILES: [&str; 4] = [DB, "archive.db-wal", "archive.db-shm", "archive.db-journal"];
pub(super) type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Debug)]
pub struct Snapshot {
    /// Playable recordings in the selected directory.
    pub entries: Vec<Entry>,
    pub unavailable: Vec<Entry>,
    pub refreshed: usize,
    pub skipped: usize,
    pub recovered: bool,
}

impl Snapshot {
    pub fn into_history(mut self) -> Vec<Entry> {
        if !self.unavailable.is_empty() {
            self.entries.append(&mut self.unavailable);
            self.entries
                .sort_by_key(|e| std::cmp::Reverse(e.meta.saved_unix));
        }
        self.entries
    }
}

pub(super) fn version(db: &Connection) -> Result<i32> {
    let id: i32 = db.query_row("PRAGMA application_id", [], |r| r.get(0))?;
    let version: i32 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if id != APP_ID
        && (id != 0
            || version != 0
            || db.query_row("SELECT count(*) FROM sqlite_schema", [], |r| {
                r.get::<_, i64>(0)
            })? != 0)
    {
        return Err("unrelated database".into());
    }
    if !(0..=VERSION).contains(&version) || (version == 0 && id == APP_ID) {
        return Err("unsupported index version".into());
    }
    Ok(version)
}

fn backup(db: &Connection, home: &Path, old: i32) -> Result<()> {
    // SQLite's backup API includes committed WAL pages. Never overwrite an earlier backup.
    let path = tempfile::Builder::new()
        .prefix("archive.db.before-v6-")
        .suffix(".bak")
        .tempfile_in(home)?
        .into_temp_path();
    db.backup(rusqlite::MAIN_DB, &path, rusqlite::backup::NO_PROGRESS)?;
    let copy = Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    copy.pragma_update(None, "trusted_schema", false)?;
    if copy.query_row("PRAGMA journal_mode=DELETE", [], |r| r.get::<_, String>(0))? != "delete"
        || version(&copy)? != old
        || copy.query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0))? != "ok"
    {
        return Err("failed to verify archive backup".into());
    }
    drop(copy);
    path.keep()?;
    Ok(())
}

pub(super) fn write<T>(home: &Path, action: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
    transact(home, true, action)
}

// Wrap a single SELECT in SQLite's implicit read transaction. Never hold a
// writer lock while calculating statistics from the current library.
pub(super) fn read<T>(home: &Path, action: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
    check_path(home, false)?;
    #[cfg(windows)]
    let db = if super::integrity::active(home) {
        super::integrity::open_read(home)?
    } else {
        Connection::open(home.join(DB))?
    };
    #[cfg(not(windows))]
    let db = Connection::open(home.join(DB))?;
    configure(&db)?;
    db.pragma_update(None, "query_only", true)?;
    if version(&db)? != VERSION {
        return Err("history needs migration".into());
    }
    action(&db)
}

fn check_path(home: &Path, migrate: bool) -> Result<()> {
    if migrate {
        fs::create_dir_all(home)?;
    } else if !home.join(DB).is_file() {
        return Err("no existing history".into());
    }
    if home.is_symlink() || FILES.iter().any(|name| home.join(name).is_symlink()) {
        return Err("redirected index".into());
    }
    Ok(())
}

pub(super) fn configure(db: &Connection) -> Result<()> {
    db.busy_timeout(Duration::from_secs(3))?;
    db.pragma_update(None, "trusted_schema", false)?;
    db.pragma_update(None, "foreign_keys", true)?;
    Ok(())
}

pub(super) fn transact<T>(
    home: &Path,
    migrate: bool,
    action: impl FnOnce(&Connection) -> Result<T>,
) -> Result<T> {
    change(home, migrate, false, |tx, _| action(tx))
}

pub(super) fn change<T>(
    home: &Path,
    migrate: bool,
    force: bool,
    action: impl FnOnce(&Connection, &mut dyn Evidence) -> Result<T>,
) -> Result<T> {
    check_path(home, migrate)?;
    #[cfg(windows)]
    if super::integrity::active(home) {
        return super::integrity::write(home, migrate, force, action);
    }
    #[cfg(not(windows))]
    let _ = force;
    let mut db = Connection::open(home.join(DB))?;
    configure(&db)?;
    let old = version(&db)?;
    if !migrate && old != VERSION {
        return Err("cannot migrate an inaccessible folder".into());
    }
    let mode: String = db.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))?;
    if mode != "wal" {
        return Err("WAL unavailable".into());
    }
    let revision =
        |db: &Connection| db.query_row("PRAGMA data_version", [], |r| r.get::<_, i64>(0));
    let before = revision(&db)?;
    if old > 0 && old < VERSION {
        // A failure in the temporary copy is not evidence that the source is corrupt.
        backup(&db, home, old).map_err(|e| format!("archive backup failed: {e}"))?;
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if old < VERSION {
        if version(&tx)? != old || revision(&tx)? != before {
            return Err("archive changed during migration".into());
        }
        migrate_schema(&tx, old)?;
    }
    let result = action(&tx, &mut ())?;
    tx.commit()?;
    Ok(result)
}

pub(super) fn migrate_schema(tx: &Connection, old: i32) -> Result<()> {
    if old < 4 {
        // Only versions 1..3 contained a disposable file cache. Re-read the files
        // inside this transaction so a failed scan also rolls back the migration.
        if old > 0 {
            tx.execute("DROP TABLE recordings", [])?;
        }
        tx.execute_batch(
            "CREATE TABLE matches (
                id INTEGER PRIMARY KEY,
                game_hash BLOB UNIQUE CHECK(length(game_hash)=32),
                game_len INTEGER NOT NULL,
                saved INTEGER NOT NULL,
                meta BLOB NOT NULL,
                mtch BLOB,
                origin TEXT NOT NULL
            ) STRICT;
            CREATE INDEX match_time ON matches(saved DESC, id);
            CREATE TABLE recordings (
                folder BLOB NOT NULL CHECK(length(folder)=32),
                filename TEXT NOT NULL,
                match_id INTEGER NOT NULL REFERENCES matches(id) ON DELETE RESTRICT,
                size INTEGER NOT NULL,
                modified_ns INTEGER NOT NULL,
                favorite INTEGER NOT NULL,
                players BLOB,
                evidence BLOB,
                saved INTEGER NOT NULL,
                PRIMARY KEY(folder,filename)
            ) STRICT, WITHOUT ROWID;
            CREATE INDEX copies ON recordings(match_id);",
        )?;
        tx.pragma_update(None, "application_id", APP_ID)?;
    }
    if old < 5 {
        super::profiles::migrate(tx)?;
    }
    tx.pragma_update(None, "user_version", VERSION)?;
    Ok(())
}

pub(super) fn match_data(bytes: Option<Vec<u8>>) -> Result<Option<MatchData>> {
    Ok(bytes.as_deref().map(MatchData::parse).transpose()?)
}

// Distinguish an edited outcome or inferred mode from a star change on an
// older copy. Keep only the changing evidence, not a second match summary.
fn evidence(file: &Mkxr) -> Option<[u8; 4]> {
    let data = file.match_data.as_ref()?;
    let b = data.bytes();
    (b[0] == 1).then(|| {
        let [a, c] = result_key(data).unwrap_or([b[8], b[9]]);
        [b[2], b[6], a, c]
    })
}

// Keep the existing two-byte index key. A single 255 cannot occur in a
// round score: both bytes are 255 when unknown and neither is 255 otherwise.
fn result_key(data: &MatchData) -> Option<[u8; 2]> {
    data.quitality_winner()
        .map(|winner| [255, winner])
        .or_else(|| data.result().map(|(_, score)| score))
}

#[derive(Clone, Copy)]
struct Cached {
    size: i64,
    modified: i64,
    previous: Previous,
}

#[derive(Clone, Copy)]
pub(super) struct Previous {
    id: i64,
    evidence: Option<[u8; 4]>,
}

impl Previous {
    fn score_changed(self, incoming: &MatchData) -> bool {
        // Playback never rewrites an equal score. Editing the mode or
        // source of an old copy is not a correction.
        incoming.from_playback()
            && result_key(incoming)
                .is_some_and(|key| self.evidence.is_none_or(|old| old[2..] != key))
    }

    pub(super) fn for_removal(
        tx: &Connection,
        folder: [u8; 32],
        name: &str,
    ) -> Result<Option<Self>> {
        Ok(tx
            .query_row(
                "SELECT match_id,evidence FROM recordings WHERE folder=?1 AND filename=?2",
                params![folder, name],
                |r| {
                    Ok(Self {
                        id: r.get(0)?,
                        evidence: r.get(1)?,
                    })
                },
            )
            .optional()?)
    }
}

/// A file proves neither participation nor the identity of the current viewer.
pub(super) fn store_match(
    tx: &Connection,
    file: &Mkxr,
    cached: Option<Previous>,
    ledger: &mut dyn Evidence,
) -> Result<(i64, Meta)> {
    let digest = publish::hash(&file.game);
    let known = tx
        .prepare_cached("SELECT id,meta,mtch,origin FROM matches WHERE game_hash=?1")?
        .query_row([digest], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, Vec<u8>>(1)?,
                row.get(2)?,
                row.get::<_, String>(3)?,
            ))
        })
        .optional()?;
    if let Some((id, raw, data, origin)) = known {
        let observed = origin == "live";
        let mut meta: Meta = serde_json::from_slice(&raw)?;
        let mut result = match_data(data)?;
        let previous = result.clone();
        let original = meta.clone();
        if !observed {
            meta.fill_missing(&file.meta);
        }
        // Mode enrichment is reversible. Undo inferred data only when the
        // original slot is updated and the outcome remains identical.
        let prior = cached.filter(|copy| copy.id == id);
        if prior
            .and_then(|copy| copy.evidence)
            .is_some_and(|e| matches!(e[0], 2 | 3))
            && result
                .as_ref()
                .is_some_and(|r| r.bytes()[0] == 1 && matches!(r.bytes()[2], 2 | 3))
            && file
                .match_data
                .as_ref()
                .is_none_or(|m| m.bytes()[0] == 1 && m.mode().is_none())
            && result.as_ref().and_then(result_key) == file.match_data.as_ref().and_then(result_key)
            && result.as_ref().map_or(0, MatchData::outcome)
                == file.match_data.as_ref().map_or(0, MatchData::outcome)
        {
            result.clone_from(&file.match_data);
        }
        if let Some(incoming) = &file.match_data {
            match &mut result {
                // A score correction made on the same active recording may supersede
                // its old result. A new copy must not replace a known outcome.
                Some(existing)
                    if prior.is_some_and(|copy| copy.score_changed(incoming))
                        && result_key(incoming) != result_key(existing) =>
                {
                    *existing = existing.with_playback_result(incoming)?;
                }
                Some(_) if observed => {}
                Some(existing) => existing.fill_missing(incoming),
                None => result = Some(incoming.clone()),
            }
        }
        if observed && result != previous {
            // Preserve the exact observed metadata, including its original encoding.
            tx.execute(
                "UPDATE matches SET mtch=?1 WHERE id=?2",
                params![result.as_ref().map(MatchData::bytes), id],
            )?;
            ledger.correct(tx, id, previous.as_ref().map(MatchData::bytes))?;
        } else if !observed && (result != previous || meta != original) {
            tx.execute(
                "UPDATE matches SET meta=?1,mtch=?2,saved=?3 WHERE id=?4",
                params![
                    serde_json::to_vec(&meta)?,
                    result.as_ref().map(MatchData::bytes),
                    meta.saved_unix,
                    id
                ],
            )?;
        }
        return Ok((id, meta));
    }
    insert_file(tx, file, digest, "file")
}

fn insert_file(
    tx: &Connection,
    file: &Mkxr,
    digest: [u8; 32],
    origin: &str,
) -> Result<(i64, Meta)> {
    let mut meta = file.meta.clone();
    meta.favorite = false;
    meta.recorder = None;
    tx.prepare_cached(
        "INSERT INTO matches(game_hash,game_len,saved,meta,mtch,origin)
        VALUES(?1,?2,?3,?4,?5,?6)",
    )?
    .execute(params![
        digest,
        u32::try_from(file.game.len())?,
        meta.saved_unix,
        serde_json::to_vec(&meta)?,
        file.match_data.as_ref().map(MatchData::bytes),
        origin
    ])?;
    Ok((tx.last_insert_rowid(), meta))
}

/// Keep the folder watcher from interpreting an imported playback score as
/// a correction from a local viewing. The archive lock is already held.
pub(super) fn publish_import(
    home: &Path,
    dir: &Path,
    file: &Mkxr,
    digest: [u8; 32],
    persist: impl FnOnce() -> Result<super::Saved>,
) -> Result<super::Saved> {
    let mut pending = Some(persist);
    let mut published = None;
    let result = write(home, |tx| {
        let folder = super::trash::folder_id(dir)?;
        super::trash::ensure(tx)?;
        let saved = pending.take().expect("single transaction")()?;
        let name = saved
            .path()
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_owned);
        let added = matches!(saved, super::Saved::Added(_));
        published = Some(saved);
        let name = name.ok_or("invalid recording name")?;
        // A newly published file can reuse the previous filename before
        // the watcher has seen its removal. Discard only its cached evidence.
        tx.execute(
            "DELETE FROM recordings WHERE folder=?1 AND filename=?2",
            params![folder, name],
        )?;
        if added {
            let known = tx
                .query_row("SELECT id FROM matches WHERE game_hash=?1", [digest], |r| {
                    r.get::<_, i64>(0)
                })
                .optional()?;
            let id = match known {
                Some(id) => id,
                None => insert_file(tx, file, digest, "import")?.0,
            };
            tx.execute(
                "INSERT OR IGNORE INTO file_history(match_id) VALUES(?)",
                [id],
            )?;
        }
        Ok(())
    });
    // Preserve file-only operation if the DB cannot be opened. Once a rename
    // has succeeded never repeat it, even on a failed commit.
    if let Some(persist) = pending {
        return persist();
    }
    if let Some(saved) = published {
        return Ok(saved);
    }
    result?;
    Err("recording was not published".into())
}

fn reconcile(home: &Path, dir: &Path, rebuild: bool) -> Result<Snapshot> {
    let folder = super::trash::folder_id(dir)?;
    change(home, true, rebuild, |tx, evidence| {
        scan(tx, dir, folder, rebuild, evidence)
    })
}

fn scan(
    tx: &Connection,
    dir: &Path,
    folder: [u8; 32],
    rebuild: bool,
    ledger: &mut dyn Evidence,
) -> Result<Snapshot> {
    super::trash::ensure(tx)?;
    let mut previous = HashMap::new();
    {
        let mut query = tx.prepare(
            "SELECT filename,size,modified_ns,match_id,evidence FROM recordings WHERE folder=?1",
        )?;
        let rows = query.query_map([folder], |r| {
            Ok((
                r.get::<_, String>(0)?,
                Cached {
                    size: r.get(1)?,
                    modified: r.get(2)?,
                    previous: Previous {
                        id: r.get(3)?,
                        evidence: r.get(4)?,
                    },
                },
            ))
        })?;
        for row in rows {
            let (name, stamp) = row?;
            previous.insert(name, stamp);
        }
    }
    let mut refreshed = 0;
    let mut skipped = 0;
    for file in fs::read_dir(dir)? {
        let file = file?;
        let path = file.path();
        if !path
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("mkxr"))
            || !file.file_type()?.is_file()
        {
            continue;
        }
        let name = file
            .file_name()
            .into_string()
            .map_err(|_| "invalid filename")?;
        let metadata = file.metadata()?;
        let size = i64::try_from(metadata.len())?;
        let modified = i64::try_from(metadata.modified()?.duration_since(UNIX_EPOCH)?.as_nanos())?;
        let cached = previous.get(&name).copied();
        if !rebuild && cached.is_some_and(|c| (c.size, c.modified) == (size, modified)) {
            previous.remove(&name);
            continue;
        }
        let Some(record) = Replay::read_bytes(&path)
            .ok()
            .and_then(|b| publish::indexed_file(&b).ok())
        else {
            skipped += 1;
            continue;
        };
        previous.remove(&name);
        let evidence = evidence(&record);
        let (id, meta) = store_match(tx, &record, cached.map(|c| c.previous), ledger)?;
        tx.prepare_cached("INSERT OR IGNORE INTO file_history(match_id) VALUES(?1)")?
            .execute([id])?;
        let players = (record.meta.players != meta.players)
            .then(|| serde_json::to_vec(&record.meta.players))
            .transpose()?;
        tx.prepare_cached(
            "INSERT OR REPLACE INTO recordings(folder,filename,match_id,size,modified_ns,favorite,players,saved,evidence)
            VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)")?.execute(
            params![folder,name,id,size,modified,record.meta.favorite,players,record.meta.saved_unix,evidence])?;
        refreshed += 1;
    }
    for missing in previous.keys() {
        tx.prepare_cached("DELETE FROM recordings WHERE folder=?1 AND filename=?2")?
            .execute(params![folder, missing])?;
    }
    let mut entries = Vec::new();
    let mut query = tx.prepare(
        "SELECT r.filename,m.meta,m.mtch,m.game_len,m.game_hash,r.favorite,r.players,m.id,m.origin
        FROM recordings r JOIN matches m ON m.id=r.match_id
        WHERE r.folder=?1 ORDER BY m.saved DESC,r.saved DESC,r.filename",
    )?;
    let mut rows = query.query([folder])?;
    while let Some(row) = rows.next()? {
        let name: String = row.get(0)?;
        if Path::new(&name).file_name() != Some(name.as_ref())
            || !Path::new(&name)
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("mkxr"))
        {
            return Err("invalid cached recording name".into());
        }
        let mut meta: Meta = serde_json::from_slice(row.get_ref(1)?.as_blob()?)?;
        meta.favorite = row.get(5)?;
        let origin = crate::MatchOrigin::read(row.get_ref(8)?.as_str()?);
        if origin != crate::MatchOrigin::Observed
            && let Some(players) = row.get::<_, Option<Vec<u8>>>(6)?
        {
            let copy: [mkx_record::Player; 2] = serde_json::from_slice(&players)?;
            for (known, incoming) in meta.players.iter_mut().zip(copy) {
                if known.steam_id == incoming.steam_id
                    && incoming.name.as_deref().is_some_and(|s| !s.is_empty())
                {
                    known.name = incoming.name;
                }
            }
        }
        entries.push((
            Entry {
                duplicates: Vec::new(),
                aliases: Vec::new(),
                game_len: row.get(3)?,
                recording: super::Recording::Available(dir.join(name)),
                match_id: Some(row.get(7)?),
                origin,
                hill_side: None,
                meta,
                match_data: match_data(row.get(2)?)?,
            },
            row.get(4)?,
        ));
    }
    let mut entries = super::unique(entries);
    let mut unavailable = super::trash::unavailable(tx, Some((dir, folder)))?;
    hill_sides(tx, entries.iter_mut().chain(&mut unavailable))?;
    Ok(Snapshot {
        entries,
        unavailable,
        refreshed,
        skipped,
        recovered: false,
    })
}

/// A spectator can see two valid Steam IDs without playing either side.
/// Resolve the same receipts as personal statistics once per archive snapshot.
pub(super) fn hill_sides<'a>(
    tx: &Connection,
    entries: impl Iterator<Item = &'a mut Entry>,
) -> Result<()> {
    let mut pending: HashMap<_, _> = entries
        .filter(|e| {
            e.origin == crate::MatchOrigin::Observed
                && mkx_record::match_data::is_room(e.match_data.as_ref().and_then(MatchData::mode))
        })
        .filter_map(|e| Some((e.match_id?, e)))
        .collect();
    if pending.is_empty() {
        return Ok(());
    }
    let mut query = tx.prepare(
        "SELECT o.match_id,p.steam_id FROM observations o JOIN profiles p ON p.id=o.profile_id
         WHERE o.profile_id IS NOT NULL",
    )?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        let id: i64 = row.get(0)?;
        let Some(entry) = pending.get_mut(&id) else {
            continue;
        };
        let side = u64::try_from(row.get::<_, i64>(1)?)
            .ok()
            .and_then(|id| mkx_record::history::SteamId::try_from(id).ok())
            .and_then(|owner| owner.side(&entry.meta.players))
            .map(|slot| slot as u8);
        if side.is_none() || (entry.hill_side.is_some() && entry.hill_side != side) {
            // Conflicting receipts must not silently switch a group's owner.
            entry.hill_side = None;
            pending.remove(&id);
        } else {
            entry.hill_side = side;
        }
    }
    Ok(())
}

/// Use when recordings and history share a directory.
pub fn sync(dir: &Path, rebuild: bool) -> Result<Snapshot> {
    fs::create_dir_all(dir)?;
    sync_in(dir, dir, rebuild)
}

/// Never adopt a database found in a selected external directory.
pub fn sync_in(home: &Path, dir: &Path, rebuild: bool) -> Result<Snapshot> {
    match reconcile(home, dir, rebuild) {
        Ok(snapshot) => Ok(snapshot),
        Err(error) => {
            #[cfg(windows)]
            if super::integrity::active(home) {
                // SQLCipher also reports NotADatabase for a wrong key. Never
                // move or recreate an encrypted database on that signal.
                return Err(error);
            }
            let sqlite = error
                .downcast_ref::<rusqlite::Error>()
                .and_then(|e| e.sqlite_error_code());
            if !matches!(
                sqlite,
                Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
            ) {
                if !rebuild
                    && (error.is::<serde_json::Error>()
                        || error.is::<mkx_record::mkxr::MkxrError>())
                {
                    return reconcile(home, dir, true);
                }
                return Err(error);
            }
            // Connection has closed. Preserve the original and sidecars in a fresh directory.
            let stamp = std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)?
                .as_nanos();
            let backup = home.join(format!("archive.db.damaged-{stamp}"));
            fs::create_dir(&backup)?;
            for name in FILES {
                let from = home.join(name);
                if from.try_exists()? {
                    fs::rename(from, backup.join(name))?;
                }
            }
            let mut snapshot = reconcile(home, dir, true)?;
            snapshot.recovered = true;
            Ok(snapshot)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mkx_record::Mkxr;
    use std::path::PathBuf;

    struct Folder(PathBuf);
    impl Folder {
        fn new() -> Self {
            use std::sync::atomic::{AtomicUsize, Ordering};
            // Parallel tests can share a clock tick on Windows.
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let serial = NEXT.fetch_add(1, Ordering::Relaxed);
            let time = std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir = std::env::temp_dir()
                .join(format!("mkx-index-{}-{time}-{serial}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn sample() -> Mkxr {
        let mut file =
            Mkxr::from_bytes(include_bytes!("../../record/testdata/v1.0-result.mkxr")).unwrap();
        file.meta.players[0].steam_id = Some("123".into());
        file
    }

    #[test]
    fn reconcile_and_restore_mixed_library() {
        let folder = Folder::new();
        let dir = &folder.0;
        let first = dir.join("Первый.MKXR");
        let second = dir.join("second.mkxr");
        let mut file = sample();
        fs::write(&first, file.to_bytes()).unwrap();
        let data = file.match_data.clone();
        file.match_data = None;
        file.game.push(42);
        file.meta.saved_unix += 1;
        fs::write(&second, file.to_bytes()).unwrap();
        fs::write(dir.join("ignore.mkxr.part"), b"temp").unwrap();

        let check = |snapshot: Snapshot| {
            assert_eq!(snapshot.entries.len(), 2);
            assert_eq!(snapshot.entries[0].path().unwrap(), second);
            assert!(snapshot.entries[0].match_data.is_none());
            let item = &snapshot.entries[1];
            assert_eq!(item.path().unwrap(), first);
            assert_eq!(item.meta.players[0].steam_id.as_deref(), Some("123"));
            assert_eq!(item.meta.players[0].name.as_deref(), Some("A"));
            assert_eq!(item.match_data, data);
            assert_eq!(
                item.match_data.as_ref().unwrap().result(),
                Some((2, [1, 2]))
            );
        };
        check(sync(dir, false).unwrap());
        assert_eq!(sync(dir, false).unwrap().refreshed, 0);
        let rebuilt = sync(dir, true).unwrap();
        assert_eq!(rebuilt.refreshed, 2);
        check(rebuilt);
        fs::remove_file(dir.join(DB)).unwrap();
        check(sync(dir, false).unwrap());
        fs::write(dir.join(DB), b"broken index").unwrap();
        let recovered = sync(dir, false).unwrap();
        assert!(recovered.recovered);
        check(recovered);
        let backup = fs::read_dir(dir)
            .unwrap()
            .flatten()
            .find(|f| {
                f.file_name()
                    .to_string_lossy()
                    .starts_with("archive.db.damaged-")
            })
            .unwrap();
        assert_eq!(fs::read(backup.path().join(DB)).unwrap(), b"broken index");
        file.meta.players[0].name = Some("Updated".into());
        fs::write(&second, file.to_bytes()).unwrap();
        let update = sync(dir, false).unwrap();
        assert_eq!(update.refreshed, 1);
        assert_eq!(update.entries[0].meta.players, file.meta.players);
        fs::remove_file(&second).unwrap();
        assert_eq!(sync(dir, false).unwrap().entries.len(), 1);
        fs::write(&first, b"partial").unwrap();
        let invalid = sync(dir, false).unwrap();
        assert!(invalid.entries.is_empty());
        assert_eq!(invalid.skipped, 1);
    }

    #[test]
    fn same_size_replacement_and_mirror_repair() {
        let folder = Folder::new();
        let dir = &folder.0;
        let path = dir.join("match.mkxr");
        let mut file = sample();
        file.meta.info.fighters = vec!["test_a".into()];
        file.game = include_bytes!("../../record/testdata/native-mirror.bin").to_vec();
        fs::write(&path, file.to_bytes()).unwrap();
        let entry = sync(dir, false).unwrap().entries.pop().unwrap();
        assert_eq!(entry.meta.info.fighters, ["test_a", "test_a"]);
        let editor = crate::Editor::open(dir, &path).unwrap();
        assert_eq!(editor.meta.info, entry.meta.info);
        assert_eq!(editor.match_data, entry.match_data);
        assert_eq!(fs::read(&path).unwrap(), file.to_bytes());
        file.meta.players[0].name = Some("B".into());
        fs::write(&path, file.to_bytes()).unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::from_secs(12345))
            .unwrap();
        let changed = sync(dir, false).unwrap();
        assert_eq!(changed.refreshed, 1);
        assert_eq!(
            changed.entries[0].meta.players[0].name.as_deref(),
            Some("B")
        );
    }

    #[test]
    #[ignore = "requires MKX_ARCHIVE_DIR with real recordings"]
    fn rebuild_on_private_copies() {
        let folder = Folder::new();
        let dir = &folder.0;
        let source = std::env::var_os("MKX_ARCHIVE_DIR").unwrap();
        let mut count = 0;
        for entry in fs::read_dir(source).unwrap().flatten() {
            if entry
                .path()
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("mkxr"))
            {
                fs::copy(entry.path(), dir.join(format!("{count}.mkxr"))).unwrap();
                count += 1;
            }
        }
        assert!(count > 0);
        let fresh = sync(dir, false).unwrap();
        assert_eq!(fresh.entries.len(), count);
        assert_eq!(fresh.refreshed, count);
        let cached = sync(dir, false).unwrap();
        assert_eq!(cached.refreshed, 0);
        fs::remove_file(dir.join(DB)).unwrap();
        let restored = sync(dir, false).unwrap();
        assert_eq!(restored.refreshed, count);
        for snapshot in [cached, restored] {
            assert_eq!(snapshot.entries.len(), count);
            use crate::search::{Filters, SearchIndex, date_label};
            let search = SearchIndex::build(&snapshot.entries).unwrap();
            let mut totals = std::collections::HashMap::<&str, usize>::new();
            for entry in &fresh.entries {
                let ids = entry
                    .meta
                    .players
                    .iter()
                    .filter_map(|p| p.steam_id.as_deref())
                    .filter(|id| id.starts_with("7656") && id.len() == 17)
                    .collect::<std::collections::HashSet<_>>();
                for id in ids {
                    *totals.entry(id).or_default() += 1;
                }
            }
            let hints = search.players("7656").collect::<Vec<_>>();
            assert_eq!(hints.len(), totals.len());
            for hint in hints {
                assert_eq!(hint.matches, totals[hint.steam_id.as_str()]);
                assert_eq!(
                    search
                        .select(&Filters {
                            player: &hint.steam_id,
                            ..Default::default()
                        })
                        .unwrap()
                        .len(),
                    hint.matches
                );
            }
            let mut days = std::collections::BTreeMap::new();
            for (i, e) in fresh.entries.iter().enumerate() {
                if let Some(date) = date_label(e).get(..10) {
                    days.entry(date.to_owned()).or_insert_with(Vec::new).push(i);
                }
            }
            for (date, indices) in days {
                assert_eq!(
                    search
                        .select(&Filters {
                            from: &date,
                            until: &date,
                            ..Default::default()
                        })
                        .unwrap(),
                    indices
                );
            }
            for side in [1, 2] {
                let expected: Vec<_> = fresh
                    .entries
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| {
                        e.match_data
                            .as_ref()
                            .is_some_and(|m| i32::from(m.outcome()) == side)
                    })
                    .map(|(i, _)| i)
                    .collect();
                assert_eq!(
                    search
                        .select(&Filters {
                            outcome: 1,
                            perspective: side,
                            ..Default::default()
                        })
                        .unwrap(),
                    expected
                );
            }
            for f in mkx_record::names::ROSTER {
                for n in 0..=3 {
                    let key = if n == 0 {
                        f.script.to_owned()
                    } else {
                        format!("{}{n}", f.script)
                    };
                    let expected: Vec<_> = fresh
                        .entries
                        .iter()
                        .enumerate()
                        .filter(|(_, e)| {
                            let info = &e.meta.info;
                            info.fighters
                                .iter()
                                .any(|name| mkx_record::names::fighter_script(name) == f.script)
                                && (n == 0 || info.variations.contains(&key))
                        })
                        .map(|(i, _)| i)
                        .collect();
                    assert_eq!(
                        search
                            .select(&Filters {
                                fighter_key: &key,
                                ..Default::default()
                            })
                            .unwrap(),
                        expected,
                        "{key}"
                    );
                }
            }
            for (a, b) in snapshot.entries.iter().zip(&fresh.entries) {
                assert_eq!(a.path(), b.path());
                assert!(a.meta == b.meta && a.match_data == b.match_data);
                assert_eq!(a.meta.info.fighters.len(), 2);
            }
        }
    }

    #[test]
    fn replay_score_correction_survives_a_star_on_an_older_copy() {
        let root = Folder::new();
        let dir = &root.0;
        let path = dir.join("a.mkxr");
        let copy = dir.join("b.mkxr");
        let mut file = sample();
        file.match_data = None;
        let scored = |winner| {
            let mut rounds = mkx_record::match_data::LiveRounds::default();
            for n in 1..=2 {
                rounds.observe(n, winner, if winner == 1 { [n, 0] } else { [0, n] }, n == 2);
            }
            Mkxr::with_playback_score(&file.to_bytes(), rounds)
                .unwrap()
                .unwrap()
        };
        fs::write(&path, scored(1)).unwrap();
        sync(dir, false).unwrap();
        fs::write(&copy, scored(1)).unwrap();
        sync(dir, false).unwrap();
        fs::write(&path, scored(2)).unwrap();
        let corrected = sync(dir, true).unwrap();
        assert_eq!(
            corrected.entries[0].match_data.as_ref().unwrap().result(),
            Some((2, [0, 2]))
        );
        crate::Editor::open(dir, &copy).unwrap().save(true).unwrap();
        let latest = sync(dir, false).unwrap();
        assert!(latest.entries[0].meta.favorite);
        assert_eq!(
            latest.entries[0].match_data,
            corrected.entries[0].match_data
        );
        assert_eq!(counts(dir), (1, 2));
    }

    fn legacy_db(dir: &Path) -> Connection {
        let db = Connection::open(dir.join(DB)).unwrap();
        db.pragma_update(None, "application_id", APP_ID).unwrap();
        db.pragma_update(None, "user_version", 3).unwrap();
        db.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;
           CREATE TABLE recordings(filename TEXT PRIMARY KEY, game_hash BLOB);
           INSERT INTO recordings VALUES('before.mkxr', NULL);",
        )
        .unwrap();
        db
    }

    fn counts(dir: &Path) -> (i64, i64) {
        let db = Connection::open(dir.join(DB)).unwrap();
        assert_eq!(
            db.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r
                .get::<_, i64>(
                0
            ))
            .unwrap(),
            0
        );
        db.query_row(
            "SELECT (SELECT count(*) FROM matches), count(*) FROM recordings",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
    }

    #[test]
    fn v3_backup_includes_wal_and_migration_is_atomic() {
        let root = Folder::new();
        let dir = &root.0;
        let db = legacy_db(dir);
        assert!(dir.join("archive.db-wal").metadata().unwrap().len() > 0);
        let recording = sample().to_bytes();
        let path = dir.join("before.mkxr");
        fs::write(&path, &recording).unwrap();
        // Fail after DDL and data changes. The old schema and its contents must survive.
        assert!(
            write::<()>(dir, |tx| {
                store_match(tx, &sample(), None, &mut ())?;
                Err("simulated failure".into())
            })
            .is_err()
        );
        assert_eq!(version(&db).unwrap(), 3);
        assert_eq!(
            db.query_row("SELECT filename FROM recordings", [], |r| r
                .get::<_, String>(0))
                .unwrap(),
            "before.mkxr"
        );
        assert_eq!(sync(dir, false).unwrap().refreshed, 1);
        assert_eq!(version(&db).unwrap(), VERSION);
        assert_eq!(sync(dir, false).unwrap().refreshed, 0);
        assert_eq!(counts(dir), (1, 1));
        assert_eq!(fs::read(path).unwrap(), recording);
        let copies: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|f| f.path())
            .filter(|p| p.extension().is_some_and(|s| s == "bak"))
            .collect();
        assert_eq!(copies.len(), 2);
        for copy in copies {
            let backup = Connection::open(copy).unwrap();
            assert_eq!(version(&backup).unwrap(), 3);
            assert_eq!(
                backup
                    .query_row("SELECT filename FROM recordings", [], |r| r
                        .get::<_, String>(0))
                    .unwrap(),
                "before.mkxr"
            );
        }
    }

    #[test]
    fn history_survives_removal_rebuild_and_reimport_under_another_profile() {
        let root = Folder::new();
        let dir = &root.0;
        let path = dir.join("before.mkxr");
        let mut file = sample();
        let saved = file.meta.saved_unix;
        let score = file.match_data.clone();
        file.meta.recorder = Some("123".into());
        fs::write(&path, file.to_bytes()).unwrap();
        crate::Editor::open(dir, &path).unwrap().remove().unwrap();
        assert!(sync(dir, true).unwrap().entries.is_empty());
        assert_eq!(counts(dir), (1, 0));
        file.meta.saved_unix += 909;
        file.meta.recorder = Some("456".into());
        file.meta.favorite = true;
        file.match_data = None;
        fs::write(dir.join("return.mkxr"), file.to_bytes()).unwrap();
        let snapshot = sync(dir, false).unwrap();
        assert_eq!(counts(dir), (1, 1));
        let item = &snapshot.entries[0];
        assert_eq!(item.meta.saved_unix, saved);
        assert!(item.meta.recorder.is_none());
        assert!(item.meta.favorite);
        assert_eq!(item.match_data, score);
        let db = Connection::open(dir.join(DB)).unwrap();
        assert_eq!(
            db.query_row("SELECT id,origin FROM matches", [], |r| Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?
            )))
            .unwrap(),
            (1, "file".into())
        );
    }

    #[test]
    fn ft10_survives_trash_cleanup_rebuild_and_import() {
        use crate::{
            Editor,
            search::{Filters, SearchIndex},
            sets::Sets,
        };
        let folder = Folder::new();
        let dir = &folder.0;
        let path = |i| dir.join(format!("game-{i}.mkxr"));
        for i in 0u8..25 {
            let mut file = sample();
            file.meta.saved_unix = 1_735_689_500 + i64::from(i) * 120;
            file.meta.info.frames = 3600;
            if i == 21 {
                file.game = include_bytes!("../../record/testdata/native-mirror.bin").to_vec();
                file.meta.info = mkx_record::Replay::parse(&file.game)
                    .unwrap()
                    .info()
                    .clone();
            } else {
                file.game.push(i);
            }
            let opponent = if matches!(i, 2 | 22) {
                "76561198000000003"
            } else {
                "76561198000000002"
            };
            file.meta.players[0].steam_id = Some("76561198000000001".into());
            file.meta.players[1].steam_id = Some(opponent.into());
            file.match_data =
                Some(MatchData::parse(&[1, 2, 0, 0, 2 - i % 2, 0, 1, 0, 255, 255, 0, 0]).unwrap());
            fs::write(path(i), file.to_bytes()).unwrap();
        }
        let check = |rebuild, recorded| {
            let history = sync(dir, rebuild).unwrap().into_history();
            assert_eq!(history.len(), 25);
            let sets = Sets::build(&history);
            for (i, len) in [(0, 2), (3, 19), (23, 2)] {
                assert_eq!(sets.get(i).unwrap().games.len(), len);
            }
            assert!(sets.get(2).is_none() && sets.get(22).is_none());
            let set = sets.get(3).unwrap();
            assert_eq!(set.wins, [10, 9]);
            assert_eq!(set.badge(false), "FT10");
            let search = SearchIndex::build(&history).unwrap();
            let ids = search
                .select(&Filters {
                    recorded: true,
                    ..Default::default()
                })
                .unwrap();
            let results = sets.project(ids, true, true);
            assert_eq!(results.found(&sets, 3), recorded);
        };
        check(false, 19);
        let deciding = fs::read(path(21)).unwrap();
        for i in [21, 22] {
            Editor::open(dir, &path(i)).unwrap().remove().unwrap();
        }
        check(false, 18);
        fs::remove_dir_all(dir.join("deleted")).unwrap();
        check(true, 18);
        crate::import(dir, &deciding).unwrap();
        check(false, 19);
    }

    #[test]
    fn external_directory_cannot_replace_history_or_redirect_a_removal() {
        let root = Folder::new();
        let home = &root.0;
        let external = Folder::new();
        let dir = &external.0;
        let path = dir.join("a.mkxr");
        let mut file = sample();
        fs::write(home.join("a.mkxr"), file.to_bytes()).unwrap();
        sync(home, false).unwrap();
        file.game.push(42);
        fs::write(&path, file.to_bytes()).unwrap();
        fs::write(dir.join(DB), b"foreign database").unwrap();
        assert_eq!(sync_in(home, dir, false).unwrap().entries.len(), 1);
        assert_eq!(counts(home), (2, 2));
        assert_eq!(sync(home, false).unwrap().refreshed, 0);
        assert!(sync_in(home, &dir.join("offline"), true).is_err());
        assert_eq!(counts(home), (2, 2));
        let editor = crate::Editor::open(dir, &path).unwrap();
        let db = Connection::open(home.join(DB)).unwrap();
        db.pragma_update(None, "user_version", VERSION + 1).unwrap();
        assert!(
            editor
                .remove_in(home)
                .unwrap_err()
                .is::<super::super::HistoryUnavailable>()
        );
        assert_eq!(fs::read(&path).unwrap(), file.to_bytes());
        db.pragma_update(None, "user_version", VERSION).unwrap();
        editor.remove_in(home).unwrap();
        assert!(sync_in(home, dir, true).unwrap().entries.is_empty());
        assert_eq!(counts(home), (2, 1));
        assert_eq!(fs::read(dir.join(DB)).unwrap(), b"foreign database");
        fs::copy(home.join("a.mkxr"), &path).unwrap();
        assert_eq!(sync_in(home, dir, true).unwrap().entries.len(), 1);
        assert_eq!(counts(home), (2, 2));
    }

    #[test]
    #[ignore = "requires MKX_ARCHIVE_DIR with a closed v3 archive"]
    #[allow(clippy::print_stderr)] // Explicit benchmark output, no names or paths.
    fn migrate_v3_on_private_copies() {
        use std::time::Instant;
        let source = PathBuf::from(std::env::var_os("MKX_ARCHIVE_DIR").unwrap());
        assert!(!source.join("archive.db-wal").exists());
        let root = Folder::new();
        let dir = &root.0;
        fs::copy(source.join(DB), dir.join(DB)).unwrap();
        assert_eq!(
            version(&Connection::open(dir.join(DB)).unwrap()).unwrap(),
            3
        );
        let mut originals = Vec::new();
        for entry in fs::read_dir(&source).unwrap().flatten() {
            if entry
                .path()
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("mkxr"))
            {
                let dest = dir.join(entry.file_name());
                fs::copy(entry.path(), &dest).unwrap();
                originals.push((entry.path(), dest));
            }
        }
        let start = Instant::now();
        let fresh = sync(dir, false).unwrap();
        let migrated = start.elapsed();
        let start = Instant::now();
        let cached = sync(dir, false).unwrap();
        let warm = start.elapsed();
        let start = Instant::now();
        let index = crate::search::SearchIndex::build(&cached.entries).unwrap();
        let indexed = start.elapsed();
        let start = Instant::now();
        let _ = index.players("7656").collect::<Vec<_>>();
        eprintln!(
            "{} files, {} unique, migration {migrated:?}, warm {warm:?}, search index {indexed:?}, players {:?}, db {} bytes",
            originals.len(),
            fresh.entries.len(),
            start.elapsed(),
            dir.join(DB).metadata().unwrap().len()
        );
        assert_eq!(fresh.refreshed, originals.len());
        assert_eq!(cached.refreshed, 0);
        assert_eq!(fresh.skipped, 0);
        let expected = (fresh.entries.len() as i64, originals.len() as i64);
        assert_eq!(counts(dir), expected);
        for (src, dst) in &originals {
            assert_eq!(fs::read(src).unwrap(), fs::read(dst).unwrap());
            fs::remove_file(dst).unwrap();
        }
        assert!(sync(dir, true).unwrap().entries.is_empty());
        assert_eq!(counts(dir), (expected.0, 0));
        for (src, dst) in &originals {
            fs::copy(src, dst).unwrap();
        }
        assert_eq!(sync(dir, false).unwrap().entries.len(), fresh.entries.len());
        assert_eq!(counts(dir), expected);
    }

    #[test]
    fn v1_upgrade_hashes_even_single_recordings() {
        let folder = Folder::new();
        let dir = &folder.0;
        let db = Connection::open(dir.join(DB)).unwrap();
        db.pragma_update(None, "application_id", APP_ID).unwrap();
        db.pragma_update(None, "user_version", 1).unwrap();
        db.execute_batch("CREATE TABLE recordings(filename TEXT PRIMARY KEY, size INTEGER)")
            .unwrap();
        drop(db);
        let file = sample().to_bytes();
        fs::write(dir.join("a.mkxr"), &file).unwrap();
        assert_eq!(sync(dir, false).unwrap().refreshed, 1);
        let hashes = || {
            Connection::open(dir.join(DB))
                .unwrap()
                .query_row("SELECT count(game_hash) FROM matches", [], |r| {
                    r.get::<_, i64>(0)
                })
                .unwrap()
        };
        assert_eq!(hashes(), 1);
        fs::write(dir.join("b.mkxr"), &file).unwrap();
        let updated = sync(dir, false).unwrap();
        assert_eq!(updated.entries.len(), 1);
        assert_eq!(updated.refreshed, 1);
        assert_eq!(hashes(), 1);
        assert_eq!(sync(dir, false).unwrap().refreshed, 0);
        assert_eq!(fs::read(dir.join("a.mkxr")).unwrap(), file);
    }

    #[test]
    fn wal_schema_and_unknown_version() {
        let folder = Folder::new();
        let dir = &folder.0;
        sync(dir, false).unwrap();
        let db = Connection::open(dir.join(DB)).unwrap();
        assert_eq!(
            db.query_row("PRAGMA journal_mode", [], |r| r.get::<_, String>(0))
                .unwrap(),
            "wal"
        );
        write(dir, |tx| {
            assert_eq!(
                tx.query_row("PRAGMA busy_timeout", [], |r| r.get::<_, i64>(0))?,
                3000
            );
            assert!(tx.query_row("PRAGMA foreign_keys", [], |r| r.get::<_, bool>(0))?);
            Ok(())
        })
        .unwrap();
        assert_eq!(
            db.query_row("PRAGMA user_version", [], |r| r.get::<_, i32>(0))
                .unwrap(),
            VERSION
        );
        db.pragma_update(None, "user_version", VERSION + 1).unwrap();
        assert!(sync(dir, true).is_err());
        assert_eq!(
            db.query_row("PRAGMA user_version", [], |r| r.get::<_, i32>(0))
                .unwrap(),
            VERSION + 1
        );
    }

    #[test]
    fn unrelated_sqlite_is_left_alone() {
        let folder = Folder::new();
        let dir = &folder.0;
        let db = Connection::open(dir.join(DB)).unwrap();
        db.execute_batch("CREATE TABLE unrelated(a); INSERT INTO unrelated VALUES(42);")
            .unwrap();
        assert!(sync(dir, true).is_err());
        assert_eq!(
            db.query_row("SELECT a FROM unrelated", [], |r| r.get::<_, i32>(0))
                .unwrap(),
            42
        );
    }
}
