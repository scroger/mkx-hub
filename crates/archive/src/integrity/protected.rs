use super::{Evidence, Head, Result, journal, storage, vault::Vault};
use crate::index;
use rusqlite::{Connection, TransactionBehavior};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// Readable but unverified history is distinct from an inaccessible database.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    Key,
    Storage,
    Integrity,
    Checkpoint,
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "history protection: {self:?}")
    }
}
impl std::error::Error for Problem {}

#[derive(Default)]
struct Trust {
    verified: Option<Head>,
    issue: Option<Problem>,
}

struct Installation {
    home: PathBuf,
    writes: Mutex<Trust>,
}

static INSTALL: OnceLock<Installation> = OnceLock::new();

/// Select the one desktop history before starting any background worker.
/// No disk I/O or key setup is done on this thread.
pub fn enable(home: PathBuf) {
    let store = INSTALL.get_or_init(|| Installation {
        home: home.clone(),
        writes: Mutex::default(),
    });
    assert_eq!(store.home, home);
}

pub(crate) fn active(home: &Path) -> bool {
    INSTALL.get().is_some_and(|s| s.home == home)
}

/// Called by the library worker, never from the render loop.
pub fn problem() -> Option<Problem> {
    let store = INSTALL.get()?;
    match store.writes.lock() {
        Ok(state) => state.issue,
        Err(_) => Some(Problem::Storage),
    }
}

pub(crate) fn open_read(home: &Path) -> Result<Connection> {
    // A read must never set up an empty database or replace a missing key.
    let (db, _) = storage::open(home, false)?;
    Ok(db)
}

struct Chain<'a> {
    key: &'a Vault,
    head: Head,
}

impl Evidence for Chain<'_> {
    fn record(&mut self, tx: &Connection, id: i64) -> Result<()> {
        self.head = journal::record(tx, self.key, self.head, id)?;
        Ok(())
    }
    fn correct(&mut self, tx: &Connection, id: i64, old: Option<&[u8]>) -> Result<()> {
        self.head = journal::correct(tx, self.key, self.head, id, old)?;
        Ok(())
    }
}

impl Trust {
    fn check(
        &self,
        tx: &Connection,
        vault: &Vault,
        anchor: Option<Head>,
        force: bool,
    ) -> Result<Head> {
        let marker = anchor.unwrap_or_default();
        let tip = journal::tip(tx)?;
        if !force && self.issue.is_none() && self.verified == Some(tip) && marker == tip {
            return Ok(tip);
        }
        // A crash after COMMIT can leave a signed suffix beyond the marker.
        // Validate that suffix and its ancestry before advancing the marker.
        if self
            .verified
            .is_some_and(|old| old.seq > tip.seq || (old.seq == tip.seq && old != tip))
        {
            return Err(Problem::Integrity.into());
        }
        journal::verify(tx, vault, marker)
    }
}

pub(crate) fn write<T>(
    home: &Path,
    migrate: bool,
    force: bool,
    action: impl FnOnce(&Connection, &mut dyn Evidence) -> Result<T>,
) -> Result<T> {
    let store = INSTALL.get().ok_or(Problem::Storage)?;
    // The installation already has a single desktop owner. Serialize the
    // SQLite commit and the following checkpoint across its worker threads.
    let mut state = store.writes.lock().map_err(|_| Problem::Storage)?;
    let result = transaction(home, migrate, force, &mut state, action);
    if let Err(e) = &result {
        if let Some(kind) = e.downcast_ref::<Problem>() {
            state.issue = Some(*kind);
        } else if let Some(sql) = e.downcast_ref::<rusqlite::Error>()
            && matches!(
                sql.sqlite_error_code(),
                Some(rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase)
            )
        {
            state.issue = Some(Problem::Storage);
        }
    }
    result
}

fn transaction<T>(
    home: &Path,
    migrate: bool,
    force: bool,
    state: &mut Trust,
    action: impl FnOnce(&Connection, &mut dyn Evidence) -> Result<T>,
) -> Result<T> {
    // A vanished key or database must not turn a running installation
    // back into a first run while the process still owns its state.
    let may_create = migrate && state.verified.is_none();
    let (mut db, vault) = storage::open(home, may_create).map_err(|err| {
        err.downcast_ref::<Problem>()
            .copied()
            .unwrap_or(Problem::Storage)
    })?;
    index::configure(&db)?;
    let old = index::version(&db).map_err(|_| Problem::Storage)?;
    let marker = vault.anchor(home);
    if state.verified.is_some()
        && matches!(marker, Ok(None))
        && state.issue != Some(Problem::Checkpoint)
    {
        state.issue = Some(Problem::Integrity);
    }
    if old < index::VERSION && (!migrate || !matches!(marker, Ok(None)) || state.verified.is_some())
    {
        return Err(Problem::Integrity.into());
    }
    let wal: String = db.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))?;
    if wal != "wal" {
        return Err(Problem::Storage.into());
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if index::version(&tx)? != old {
        return Err(Problem::Storage.into());
    }
    let initial = old < index::VERSION;
    let anchored = marker.as_ref().ok().copied().flatten();
    let head = if initial {
        index::migrate_schema(&tx, old)?;
        journal::initialize(&tx, &vault).map_err(|_| Problem::Storage)?
    } else {
        let verified = match marker {
            Ok(None) if state.issue == Some(Problem::Integrity) => Err(Problem::Integrity.into()),
            Ok(saved) => state.check(&tx, &vault, saved, force),
            Err(_) => Err(Problem::Integrity.into()),
        };
        match verified {
            Ok(head) => head,
            Err(_) => {
                // Keep local history usable. Never re-sign altered rows,
                // or replace the last known good checkpoint.
                state.issue = Some(Problem::Integrity);
                let result = action(&tx, &mut ())?;
                tx.commit()?;
                return Ok(result);
            }
        }
    };
    let mut chain = Chain { key: &vault, head };
    let value = action(&tx, &mut chain)?;
    tx.commit()?;
    state.verified = Some(chain.head);
    state.issue = if anchored != Some(chain.head) && vault.checkpoint(home, chain.head).is_err() {
        Some(Problem::Checkpoint)
    } else if anchored.is_none() && !initial {
        // A successful full signature check cannot prove the last known
        // position if the external checkpoint itself has been lost.
        Some(Problem::Integrity)
    } else {
        None
    };
    Ok(value)
}
