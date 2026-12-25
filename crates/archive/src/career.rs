//! Offline snapshots of the game's own statistics. A save is never evidence
//! that the person who owns it is currently playing.
use crate::index::{self, Result};
use mkx_record::{
    career::{Career, MAX_BYTES},
    history::SteamId,
};
use rusqlite::{OptionalExtension, params};
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    time::SystemTime,
};

pub mod boards;
#[cfg(test)]
mod tests;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    owner: SteamId,
    pub updated: i64,
    pub career: Career,
}

impl Snapshot {
    pub fn owner(&self) -> SteamId {
        self.owner
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Refresh {
    Updated,
    Unchanged,
    Unavailable,
    Superseded,
}

fn slot(name: &str) -> bool {
    let Some(tag) = name
        .strip_prefix("MK10PSET_")
        .and_then(|s| s.strip_suffix(".save"))
    else {
        return false;
    };
    if tag.len() != 13 || !tag.is_ascii() || tag.as_bytes()[10] != b'_' {
        return false;
    }
    let date = &tag.as_bytes()[..10];
    date[4] == b'-'
        && date[7] == b'-'
        && tag
            .bytes()
            .enumerate()
            .all(|(i, b)| matches!(i, 4 | 7 | 10) || b.is_ascii_digit())
        && jiff::civil::Date::strptime("%Y-%m-%d", &tag[..10]).is_ok_and(|d| d.year() > 0)
        && tag[11..].parse::<u8>().is_ok_and(|h| h < 24)
}

fn redirected(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    meta.file_type().is_symlink()
}

fn directory(root: &Path, owner: SteamId) -> io::Result<PathBuf> {
    if !root.is_absolute() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let path = root
        .join("userdata")
        .join((owner.get() as u32).to_string())
        .join("307780/remote/user");
    for parent in path.ancestors() {
        let meta = parent.symlink_metadata()?;
        if !meta.is_dir() || redirected(&meta) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
    }
    Ok(path)
}

#[derive(Debug, PartialEq, Eq)]
struct Stamp(u64, SystemTime);
fn stamp(meta: &fs::Metadata) -> io::Result<Stamp> {
    if !meta.is_file() || redirected(meta) || meta.len() > MAX_BYTES as u64 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(Stamp(meta.len(), meta.modified()?))
}

fn read_slot(path: &Path) -> io::Result<Option<Career>> {
    let before = stamp(&path.symlink_metadata()?)?;
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Don't follow a reparse point installed after the directory scan.
        options.custom_flags(0x0020_0000);
    }
    let file = options.open(path)?;
    if stamp(&file.metadata()?)? != before {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    let mut raw = Vec::with_capacity(before.0 as usize);
    (&file).take(before.0 + 1).read_to_end(&mut raw)?;
    let parsed = Career::parse(&raw);
    if raw.len() as u64 != before.0
        || stamp(&file.metadata()?)? != before
        || stamp(&path.symlink_metadata()?)? != before
    {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(parsed)
}

fn candidates(root: &Path, owner: SteamId) -> io::Result<Vec<PathBuf>> {
    let dir = directory(root, owner)?;
    let mut paths = Vec::new();
    for (n, item) in fs::read_dir(dir)?.enumerate() {
        if n >= 4096 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let item = item?;
        if item.file_name().to_str().is_some_and(slot) && item.file_type()?.is_file() {
            paths.push(item.path());
        }
    }
    paths.sort_unstable_by(|a, b| b.cmp(a));
    paths.truncate(32);
    Ok(paths)
}

/// Never holds a database lock while reading the game or parsing a save.
/// The caller retries a changing slot later, without publishing an older one.
pub fn refresh(
    home: &Path,
    steam: &Path,
    owner: SteamId,
    active: impl Fn() -> bool,
) -> Result<Refresh> {
    if !active() {
        return Ok(Refresh::Superseded);
    }
    let paths = match candidates(steam, owner) {
        Ok(paths) => paths,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Refresh::Unavailable),
        Err(e) => return Err(e.into()),
    };
    for path in paths {
        if !active() {
            return Ok(Refresh::Superseded);
        }
        let data = match read_slot(&path) {
            Ok(Some(data)) => data,
            Ok(None) => continue,
            Err(e) if e.kind() == io::ErrorKind::InvalidData => continue,
            Err(e) => return Err(e.into()),
        };
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("invalid slot")?;
        let now = i64::try_from(
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)?
                .as_secs(),
        )?;
        return publish(home, owner, name, now, &data, active);
    }
    Ok(Refresh::Unavailable)
}

fn ensure_snapshots(db: &rusqlite::Connection) -> Result<()> {
    // Optional extension of schema 5. Never create an account from a file.
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS career_snapshots(
            profile_id INTEGER NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
            source TEXT NOT NULL, slot TEXT NOT NULL, updated INTEGER NOT NULL,
            payload BLOB NOT NULL CHECK(length(payload)<=32768),
            PRIMARY KEY(profile_id,source)
        ) STRICT, WITHOUT ROWID;",
    )?;
    Ok(())
}

fn publish(
    home: &Path,
    owner: SteamId,
    name: &str,
    now: i64,
    data: &Career,
    active: impl Fn() -> bool,
) -> Result<Refresh> {
    if !slot(name) || !data.valid() || now <= 0 {
        return Err("invalid snapshot".into());
    }
    if !active() {
        return Ok(Refresh::Superseded);
    }
    let payload = serde_json::to_vec(data)?;
    let status = index::write(home, |tx| {
        ensure_snapshots(tx)?;
        let changed = tx.execute(
            "INSERT INTO career_snapshots(profile_id,source,slot,updated,payload)
            SELECT id,'save',?2,?3,?4 FROM profiles WHERE steam_id=?1
            ON CONFLICT(profile_id,source) DO UPDATE SET slot=excluded.slot,
              updated=excluded.updated,payload=excluded.payload
            WHERE excluded.slot>slot OR (excluded.slot=slot AND excluded.updated>=updated
              AND excluded.payload<>payload)",
            params![i64::try_from(owner.get())?, name, now, payload],
        )?;
        if !active() {
            return Err("superseded snapshot".into());
        }
        Ok(if changed == 1 {
            Refresh::Updated
        } else {
            Refresh::Unchanged
        })
    });
    if !active() {
        return Ok(Refresh::Superseded);
    }
    status
}

/// The last good result remains readable after Steam or the game exits.
pub fn cached(home: &Path, owner: SteamId) -> Result<Option<Snapshot>> {
    index::read(home, |db| {
        if !db.table_exists(None, "career_snapshots")? {
            return Ok(None);
        }
        let row = db
            .query_row(
                "SELECT s.updated,s.payload FROM career_snapshots s
            JOIN profiles p ON p.id=s.profile_id
            WHERE p.steam_id=?1 AND s.source='save' AND s.updated>0 AND length(s.payload)<=32768",
                [i64::try_from(owner.get())?],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?)),
            )
            .optional()?;
        let Some((updated, payload)) = row else {
            return Ok(None);
        };
        let career: Career = serde_json::from_slice(&payload)?;
        if !career.valid() {
            return Err("invalid career snapshot".into());
        }
        Ok(Some(Snapshot {
            owner,
            updated,
            career,
        }))
    })
}

impl crate::statistics::History {
    pub fn profile_roster(&self, snapshot: Option<&Snapshot>) -> crate::statistics::Roster {
        let matching = snapshot.filter(|s| s.owner == self.owner());
        self.roster(|script| Some(matching?.career.fighter(script)?.online.played()))
    }
}

impl From<mkx_record::career::Totals> for crate::statistics::Record {
    fn from(t: mkx_record::career::Totals) -> Self {
        Self {
            wins: t.wins as usize,
            losses: t.losses as usize,
            ..Default::default()
        }
    }
}
