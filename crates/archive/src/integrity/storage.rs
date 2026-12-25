//! Open the launcher's encrypted history. A plaintext migration is the one
//! time we read the whole archive, always off the UI and game threads.
use super::{
    Problem, Result,
    vault::{self, ANCHOR, KEY, PENDING, Vault},
};
use mkx_game::history_key::ensure_single_file;
use rusqlite::{Connection, OpenFlags, config::DbConfig, params, types::ValueRef};
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;
use std::time::Duration;
use tempfile::{NamedTempFile, TempPath};
use zeroize::Zeroizing;

const DB: &str = "archive.db";
const SIDECARS: [&str; 3] = ["archive.db-wal", "archive.db-shm", "archive.db-journal"];
const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const SHARE_READ: u32 = 1;
const SHARE_READ_WRITE: u32 = 3;
const SHARE_DELETE: u32 = 4;
const SQLITE: &[u8; 16] = b"SQLite format 3\0";

fn file(path: &Path, share: u32) -> io::Result<File> {
    let f = OpenOptions::new()
        .read(true)
        .share_mode(share)
        .custom_flags(OPEN_REPARSE_POINT)
        .open(path)?;
    ensure_single_file(&f)?;
    Ok(f)
}

fn exists(path: &Path) -> io::Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

// SQLCipher treats a binary slice as a passphrase unless encoded using its
// raw-key syntax. Use a fixed-size buffer and never put a key into SQL text.
fn encoded(vault: &Vault) -> Zeroizing<[u8; 67]> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = Zeroizing::new([b'\''; 67]);
    out[0] = b'x';
    for (pair, b) in out[2..66]
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .zip(vault.database_key())
    {
        pair[0] = HEX[usize::from(b >> 4)];
        pair[1] = HEX[usize::from(b & 15)];
    }
    out
}

fn connect(path: &Path, create: bool) -> Result<Connection> {
    let mut flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    if create {
        flags |= OpenFlags::SQLITE_OPEN_CREATE;
    }
    let db = Connection::open_with_flags(path, flags)?;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)?;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER, false)?;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_VIEW, false)?;
    db.busy_timeout(Duration::from_secs(3))?;
    Ok(db)
}

fn encrypted(path: &Path, key: &Vault) -> Result<Connection> {
    let _guard = file(path, SHARE_READ_WRITE)?;
    let db = connect(path, false)?;
    db.key(None::<&str>, &encoded(key)[..], false)
        .map_err(|_| Problem::Key)?;
    db.pragma_update(None, "temp_store", "MEMORY")?;
    let enabled: String = db.query_row("PRAGMA cipher_use_hmac", [], |row| row.get(0))?;
    if enabled != "1" {
        return Err(Problem::Storage.into());
    }
    // sqlite3_key_v2 only installs the codec. The first page read checks it.
    db.query_row("SELECT count(*) FROM sqlite_schema", [], |_| Ok(()))
        .map_err(|e| {
            if e.sqlite_error_code() == Some(rusqlite::ErrorCode::NotADatabase) {
                Problem::Key
            } else {
                Problem::Storage
            }
        })?;
    Ok(db)
}

pub(super) fn open(home: &Path, migrate: bool) -> Result<(Connection, Vault)> {
    let _parents = vault::pin(home)?;
    let path = home.join(DB);
    let anchor = home.parent().ok_or(Problem::Storage)?.join(ANCHOR);
    let anchored = exists(&anchor)?;
    let saved = exists(&home.join(KEY)).map_err(|_| Problem::Key)?;
    let pending = exists(&home.join(PENDING)).map_err(|_| Problem::Key)?;
    if (pending && saved) || (anchored && !saved) || (!migrate && !saved) {
        return Err(Problem::Key.into());
    }
    let mut src = if exists(&path)? {
        Some(file(&path, SHARE_READ_WRITE)?)
    } else {
        None
    };
    let empty = match &src {
        Some(f) => f.metadata()?.len() == 0,
        None => true,
    };
    for name in SIDECARS {
        let p = home.join(name);
        if exists(&p)? {
            if empty {
                return Err(Problem::Storage.into());
            }
            // SQLite may finish a checkpoint between metadata and open.
            if let Err(e) = file(&p, SHARE_READ_WRITE | SHARE_DELETE)
                && e.kind() != io::ErrorKind::NotFound
            {
                return Err(e.into());
            }
        }
    }
    if empty {
        if !migrate || anchored || pending {
            return Err(Problem::Key.into());
        }
        let vault = if saved {
            Vault::load(home)
        } else {
            Vault::create(home)
        }
        .map_err(|_| Problem::Key)?;
        if src.is_none() {
            let new = OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&path)?;
            ensure_single_file(&new)?;
        }
        return Ok((encrypted(&path, &vault)?, vault));
    }

    let mut header = [0; 16];
    src.as_mut()
        .ok_or(Problem::Storage)?
        .read_exact(&mut header)?;
    if &header == SQLITE {
        if !migrate || saved || anchored {
            return Err(Problem::Key.into());
        }
        drop(src);
        migrate_plain(home, pending)?;
    } else if saved {
        let vault = Vault::load(home).map_err(|_| Problem::Key)?;
        return Ok((encrypted(&path, &vault)?, vault));
    } else if !pending {
        return Err(Problem::Key.into());
    }

    // Crash between atomic replacement of the database and publication of
    // its key: recover the existing envelope only after a successful read.
    let pending_key = home.join(PENDING);
    let _key_pin = file(&pending_key, SHARE_READ | SHARE_DELETE).map_err(|_| Problem::Key)?;
    let vault = Vault::load_pending(home).map_err(|_| Problem::Key)?;
    let db = encrypted(&path, &vault)?;
    let mut stage = TempPath::try_from_path(pending_key)?;
    stage.disable_cleanup(true);
    stage
        .persist_noclobber(home.join(KEY))
        .map_err(|_| Problem::Key)?;
    vault.anchor(home).map_err(|_| Problem::Key)?;
    Ok((db, vault))
}

// sqlcipher_export replays CREATE statements. Only export the application's
// known legacy schema; reject arbitrary SQL, virtual tables and user indexes.
fn allowed(kind: &str, name: &str, sql: &str, version: i32) -> bool {
    if sql.len() > 4096 || !sql.is_ascii() {
        return false;
    }
    let expected = match (kind, name, version) {
        ("table", "recordings", 1) => {
            "CREATE TABLE recordings(filename TEXT PRIMARY KEY NOT NULL,size INTEGER NOT NULL,modified_ns INTEGER NOT NULL,saved INTEGER NOT NULL,meta BLOB NOT NULL,mtch BLOB,note TEXT) STRICT"
        }
        ("table", "recordings", 2) => {
            "CREATE TABLE recordings(game_len INTEGER NOT NULL,game_hash BLOB CHECK(length(game_hash)=32),filename TEXT PRIMARY KEY NOT NULL,size INTEGER NOT NULL,modified_ns INTEGER NOT NULL,saved INTEGER NOT NULL,meta BLOB NOT NULL,mtch BLOB,note TEXT) STRICT"
        }
        ("table", "recordings", 3) => {
            "CREATE TABLE recordings(game_len INTEGER NOT NULL,game_hash BLOB CHECK(length(game_hash)=32),filename TEXT PRIMARY KEY NOT NULL,size INTEGER NOT NULL,modified_ns INTEGER NOT NULL,saved INTEGER NOT NULL,meta BLOB NOT NULL,mtch BLOB) STRICT"
        }
        ("index", "newest", 1..=3) => "CREATE INDEX newest ON recordings(saved DESC,filename)",
        ("index", "game_size", 2..=3) => "CREATE INDEX game_size ON recordings(game_len)",
        ("table", "matches", 4..=5) => {
            "CREATE TABLE matches(id INTEGER PRIMARY KEY,game_hash BLOB UNIQUE CHECK(length(game_hash)=32),game_len INTEGER NOT NULL,saved INTEGER NOT NULL,meta BLOB NOT NULL,mtch BLOB,origin TEXT NOT NULL) STRICT"
        }
        ("table", "recordings", 4..=5) => {
            "CREATE TABLE recordings(folder BLOB NOT NULL CHECK(length(folder)=32),filename TEXT NOT NULL,match_id INTEGER NOT NULL REFERENCES matches(id) ON DELETE RESTRICT,size INTEGER NOT NULL,modified_ns INTEGER NOT NULL,favorite INTEGER NOT NULL,players BLOB,evidence BLOB,saved INTEGER NOT NULL,PRIMARY KEY(folder,filename)) STRICT, WITHOUT ROWID"
        }
        ("index", "match_time", 4..=5) => "CREATE INDEX match_time ON matches(saved DESC,id)",
        ("index", "copies", 4..=5) => "CREATE INDEX copies ON recordings(match_id)",
        ("table", "observations", 4) => {
            "CREATE TABLE observations(session BLOB NOT NULL CHECK(length(session)=16),started INTEGER NOT NULL,match_id INTEGER NOT NULL REFERENCES matches(id) ON DELETE RESTRICT,PRIMARY KEY(session,started)) STRICT, WITHOUT ROWID"
        }
        ("table", "observations", 5) => {
            "CREATE TABLE observations(session BLOB NOT NULL CHECK(length(session)=16),started INTEGER NOT NULL,match_id INTEGER NOT NULL REFERENCES matches(id) ON DELETE RESTRICT,profile_id INTEGER REFERENCES profiles(id) ON DELETE RESTRICT,PRIMARY KEY(session,started)) STRICT, WITHOUT ROWID"
        }
        ("table", "profiles", 5) => {
            "CREATE TABLE profiles(id INTEGER PRIMARY KEY,steam_id INTEGER NOT NULL UNIQUE,name TEXT,last_used INTEGER NOT NULL) STRICT"
        }
        ("index", "profile_matches", 5) => {
            "CREATE INDEX profile_matches ON observations(profile_id,match_id) WHERE profile_id IS NOT NULL"
        }
        ("table", "file_history", 4..=5) => {
            "CREATE TABLE file_history(match_id INTEGER PRIMARY KEY REFERENCES matches(id)) STRICT"
        }
        ("table", "deleted_copies", 4..=5) => {
            "CREATE TABLE deleted_copies(id INTEGER PRIMARY KEY,match_id INTEGER NOT NULL REFERENCES file_history(match_id),folder BLOB NOT NULL,token TEXT NOT NULL,filename TEXT NOT NULL,digest BLOB NOT NULL) STRICT"
        }
        ("index", "deleted_match", 4..=5) => {
            "CREATE INDEX deleted_match ON deleted_copies(match_id,folder,id DESC)"
        }
        ("table", "career_snapshots", 5) => {
            "CREATE TABLE career_snapshots(profile_id INTEGER NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,source TEXT NOT NULL,slot TEXT NOT NULL,updated INTEGER NOT NULL,payload BLOB NOT NULL CHECK(length(payload)<=32768),PRIMARY KEY(profile_id,source)) STRICT, WITHOUT ROWID"
        }
        ("table", "sqlite_sequence", 4..=5) => "CREATE TABLE sqlite_sequence(name,seq)",
        _ => return false,
    };
    let normalize = |s: &str| {
        s.split_ascii_whitespace()
            .collect::<String>()
            .to_ascii_lowercase()
    };
    let sql = normalize(sql);
    let expected = normalize(expected);
    sql == expected
        || (matches!(name, "matches" | "profiles" | "deleted_copies")
            && sql
                == expected.replacen(
                    "idintegerprimarykey,",
                    "idintegerprimarykeyautoincrement,",
                    1,
                ))
}

fn snapshot(db: &Connection) -> Result<(i32, [u8; 32])> {
    let v = crate::index::version(db)?;
    if !(1..=5).contains(&v) {
        return Err(Problem::Storage.into());
    }
    let mut h = Sha256::new();
    let mut tables = Vec::new();
    let mut q = db.prepare("SELECT type,name,sql,rootpage FROM sqlite_schema ORDER BY name")?;
    let mut rows = q.query([])?;
    while let Some(row) = rows.next()? {
        let kind = row.get_ref(0)?.as_str()?;
        let name = row.get_ref(1)?.as_str()?;
        if row.get::<_, i64>(3)? <= 0 {
            return Err(Problem::Storage.into());
        }
        let Some(sql) = row.get_ref(2)?.as_str_or_null()? else {
            if kind == "index" && name.starts_with("sqlite_autoindex_") {
                continue;
            }
            return Err(Problem::Storage.into());
        };
        if !allowed(kind, name, sql, v) {
            return Err(Problem::Storage.into());
        }
        h.update(name.as_bytes());
        h.update([0]);
        h.update([u8::from(sql.to_ascii_uppercase().contains("AUTOINCREMENT"))]);
        if kind == "table" {
            tables.push(name.to_owned());
        }
    }
    let has = |name: &str| tables.iter().any(|t| t == name);
    if !has("recordings")
        || (v >= 4 && !has("matches"))
        || (v == 5 && !(has("profiles") && has("observations")))
        || has("deleted_copies") != has("file_history")
        || db.query_row("PRAGMA integrity_check(1)", [], |r| r.get::<_, String>(0))? != "ok"
        || db.prepare("PRAGMA foreign_key_check")?.exists([])?
    {
        return Err(Problem::Storage.into());
    }
    for table in tables {
        let key = match table.as_str() {
            "recordings" if v < 4 => "filename",
            "recordings" | "career_snapshots" | "observations" => "1,2",
            _ => "1",
        };
        h.update(table.as_bytes());
        h.update([0]);
        let mut stmt = db.prepare(&format!("SELECT * FROM {table} ORDER BY {key}"))?;
        let count = stmt.column_count();
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            h.update([1]);
            for i in 0..count {
                match row.get_ref(i)? {
                    ValueRef::Null => h.update([0]),
                    ValueRef::Integer(n) => {
                        h.update([1]);
                        h.update(n.to_le_bytes());
                    }
                    value @ (ValueRef::Text(s) | ValueRef::Blob(s)) => {
                        h.update([if matches!(value, ValueRef::Text(_)) {
                            2
                        } else {
                            3
                        }]);
                        h.update((s.len() as u64).to_le_bytes());
                        h.update(s);
                    }
                    ValueRef::Real(_) => return Err(Problem::Storage.into()),
                }
            }
        }
        h.update([0]);
    }
    Ok((v, h.finalize().into()))
}

fn digest(mut f: &File) -> io::Result<[u8; 32]> {
    let mut sha = Sha256::new();
    let mut buffer = [0; 16384];
    loop {
        let n = f.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        sha.update(&buffer[..n]);
    }
    Ok(sha.finalize().into())
}

fn migrate_plain(home: &Path, pending: bool) -> Result<()> {
    let path = home.join(DB);
    // Refuse to start a migration while another connection has an open file.
    file(&path, 0)?;
    for side in SIDECARS {
        let s = home.join(side);
        if exists(&s)? {
            file(&s, 0)?;
        }
    }
    let guard = file(&path, SHARE_READ_WRITE)?;
    let source = connect(&path, true)?;
    // Let SQLite attach to an existing WAL index before taking its exclusive
    // lock. Otherwise it can bypass the shared memory and leave a stale SHM.
    // Do not checkpoint a foreign or rejected database on close.
    source.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
    source.query_row("PRAGMA main.user_version", [], |_| Ok(()))?;
    source.pragma_update(None, "locking_mode", "EXCLUSIVE")?;
    source.pragma_update(None, "temp_store", "MEMORY")?;
    source.execute_batch("BEGIN EXCLUSIVE")?;
    let expected = snapshot(&source)?;
    let key = if pending {
        Vault::load_pending(home)
    } else {
        Vault::create_pending(home)
    }
    .map_err(|_| Problem::Key)?;
    let _hold = file(&home.join(PENDING), SHARE_READ)?;
    let tmp = NamedTempFile::new_in(home)?;
    ensure_single_file(tmp.as_file())?;
    let temp = tmp.into_temp_path();
    let stage_guard = file(&temp, SHARE_READ_WRITE)?;
    let raw = encoded(&key);
    source
        .execute(
            "ATTACH DATABASE ?1 AS secured KEY ?2",
            params![
                temp.to_str().ok_or(Problem::Storage)?,
                std::str::from_utf8(&raw[..])?
            ],
        )
        .map_err(|_| Problem::Storage)?;
    source.query_row("SELECT sqlcipher_export('secured')", [], |_| Ok(()))?;
    // Export deliberately omits database-level metadata.
    let id: i32 = source.query_row("PRAGMA main.application_id", [], |r| r.get(0))?;
    source.execute_batch(&format!(
        "PRAGMA secured.application_id={id}; PRAGMA secured.user_version={};
         COMMIT; DETACH DATABASE secured",
        expected.0
    ))?;

    let copy = encrypted(&temp, &key)?;
    if snapshot(&copy)? != expected {
        return Err(Problem::Storage.into());
    }
    copy.close().map_err(|(_, err)| err)?;
    // Preserve a separate encrypted pre-upgrade copy, including all WAL data.
    let mut backup = tempfile::Builder::new()
        .prefix("archive.db.before-encryption-")
        .suffix(".bak")
        .tempfile_in(home)?;
    ensure_single_file(backup.as_file())?;
    let sealed = file(&temp, SHARE_READ)?;
    let hash = digest(&sealed)?;
    io::copy(&mut file(&temp, SHARE_READ)?, &mut backup)?;
    backup.as_file().sync_all()?;
    let backup = backup.into_temp_path();
    if digest(&file(&backup, SHARE_READ)?)? != hash {
        return Err(Problem::Storage.into());
    }
    backup.keep()?;
    source.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, false)?;
    // The exclusive connection remains in place until the plaintext WAL is
    // safely checkpointed. Record the exact bytes for the final race check.
    let busy: i32 = source.query_row("PRAGMA main.wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
    if busy != 0 {
        return Err(Problem::Storage.into());
    }
    let original = digest(&guard)?;
    source.close().map_err(|(_, err)| err)?;
    drop(guard);
    drop(sealed);
    drop(stage_guard);
    let dst = file(&path, SHARE_DELETE)?;
    let staged = file(&temp, SHARE_DELETE)?;
    if digest(&dst)? != original
        || digest(&staged)? != hash
        || exists(&home.join(KEY))?
        || exists(&home.parent().ok_or(Problem::Storage)?.join(ANCHOR))?
    {
        return Err(Problem::Storage.into());
    }
    for side in SIDECARS {
        if exists(&home.join(side))? {
            return Err(Problem::Storage.into());
        }
    }
    // Windows will not replace an open destination, even with delete
    // sharing. Release it only for the atomic rename; the staged file and
    // parent directories remain pinned. A new SQLite handle blocks it.
    drop(dst);
    temp.persist(&path).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn home() -> (tempfile::TempDir, std::path::PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("records");
        std::fs::create_dir(&dir).unwrap();
        (temp, dir)
    }
    const LEGACY: &str = "PRAGMA application_id=0x4d4b5852;PRAGMA user_version=1;
    CREATE TABLE recordings(filename TEXT PRIMARY KEY NOT NULL,size INTEGER NOT NULL,
    modified_ns INTEGER NOT NULL,saved INTEGER NOT NULL,meta BLOB NOT NULL,mtch BLOB,note TEXT) STRICT;
    CREATE INDEX newest ON recordings(saved DESC,filename);
    INSERT INTO recordings VALUES('sample', 12, 14, 11, x'0011', NULL, 'test');";
    #[test]
    fn plain_migration_preserves_rows_and_leaves_only_encrypted_backup() -> Result<()> {
        let (_temp, dir) = home();
        let path = dir.join(DB);
        let source = Connection::open(&path)?;
        source.execute_batch(LEGACY)?;
        let plain = std::fs::read(&path)?;
        assert!(open(&dir, true).is_err());
        drop(source);
        assert!(open(&dir, false).is_err());
        assert_eq!(std::fs::read(&path)?, plain);
        let (db, key) = open(&dir, true)?;
        assert_eq!(crate::index::version(&db)?, 1);
        assert_eq!(
            db.query_row("SELECT note FROM recordings", [], |row| row
                .get::<_, String>(0))?,
            "test"
        );
        assert!(!std::fs::read(&path)?.starts_with(SQLITE));
        let backup = std::fs::read_dir(&dir)?
            .flatten()
            .map(|e| e.path())
            .find(|p| p.extension().is_some_and(|x| x == "bak"))
            .unwrap();
        assert_eq!(std::fs::read(backup)?, std::fs::read(&path)?);
        assert!(open(&dir, false).is_ok());
        drop(db);
        std::fs::write(&path, &plain)?;
        assert!(open(&dir, true).is_err());
        assert_eq!(std::fs::read(&path)?, plain);
        assert!(key.anchor(&dir)?.is_none());
        Ok(())
    }

    #[test]
    fn pending_key_can_resume_on_either_side_of_the_atomic_rename() -> Result<()> {
        let (_temp, dir) = home();
        let path = dir.join(DB);
        let db = Connection::open(&path)?;
        db.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")?;
        db.execute_batch(LEGACY)?;
        let pending = Vault::create_pending(&dir)?;
        assert!(open(&dir, true).is_err());
        drop(db);
        assert!(dir.join("archive.db-wal").is_file());
        // Simulate process exit between database replacement and key promotion.
        migrate_plain(&dir, true)?;
        assert!(dir.join(PENDING).is_file() && !dir.join(KEY).exists());
        assert!(open(&dir, false).is_err());
        let (db, key) = open(&dir, true)?;
        assert!(pending.database_key() == key.database_key());
        assert!(dir.join(KEY).is_file() && !dir.join(PENDING).exists());
        assert_eq!(
            db.query_row("SELECT COUNT(*) FROM recordings", [], |r| r
                .get::<_, i64>(0))?,
            1
        );
        assert_eq!(crate::index::version(&db)?, 1);
        Ok(())
    }

    #[test]
    fn hard_linked_database_or_sidecar_never_migrates() -> Result<()> {
        let (temp, dir) = home();
        let path = dir.join(DB);
        Connection::open(&path)?.execute_batch(LEGACY)?;
        let link = temp.path().join("link");
        let before = std::fs::read(&path)?;
        std::fs::hard_link(&path, &link)?;
        assert!(open(&dir, true).is_err());
        std::fs::remove_file(&link)?;
        std::fs::write(&link, b"sentinel")?;
        std::fs::hard_link(&link, dir.join("archive.db-wal"))?;
        assert!(open(&dir, true).is_err());
        assert_eq!(std::fs::read(&path)?, before);
        assert_eq!(std::fs::read(&link)?, b"sentinel");
        assert!(!dir.join(KEY).exists() && !dir.join(PENDING).exists());
        Ok(())
    }

    #[test]
    fn reject_unknown_schema_and_missing_key() -> Result<()> {
        let (_temp, dir) = home();
        let path = dir.join(DB);
        let db = Connection::open(&path)?;
        db.execute_batch(LEGACY)?;
        db.execute_batch(
            "CREATE TRIGGER unwanted AFTER INSERT ON recordings BEGIN SELECT 1; END;",
        )?;
        drop(db);
        let plain = std::fs::read(&path)?;
        assert!(open(&dir, true).is_err());
        assert_eq!(std::fs::read(&path)?, plain);
        assert!(!dir.join(KEY).exists());
        let (_temp, dir) = home();
        let (db, _) = open(&dir, true)?;
        db.execute_batch("CREATE TABLE sample(id INTEGER);")?;
        drop(db);
        let path = dir.join(DB);
        let sealed = std::fs::read(&path)?;
        std::fs::remove_file(dir.join(KEY))?;
        assert!(open(&dir, true).is_err());
        assert_eq!(std::fs::read(&path)?, sealed);
        assert!(!dir.join(KEY).exists());
        Ok(())
    }
}
