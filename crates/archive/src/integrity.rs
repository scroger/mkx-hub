//! Only the desktop owns the protected database. The ASI supplies observations,
//! never a key, a signature or a database connection.
use crate::index::Result;
use rusqlite::Connection;

#[cfg(any(windows, test))]
mod journal;
#[cfg(windows)]
mod storage;
#[cfg(windows)]
mod vault;

#[cfg(any(windows, test))]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
struct Head {
    seq: i64,
    hash: [u8; 32],
}

#[cfg(any(windows, test))]
trait Signer {
    fn public(&self) -> [u8; 64];
    fn sign(&self, digest: &[u8; 32]) -> std::io::Result<[u8; 64]>;
    fn verify(&self, digest: &[u8; 32], signature: &[u8; 64]) -> bool;
}

/// Mutations to observed matches must pass through the same transaction as
/// their evidence. File imports never enter this path.
pub(super) trait Evidence {
    fn record(&mut self, tx: &Connection, id: i64) -> Result<()>;
    fn correct(&mut self, tx: &Connection, id: i64, old: Option<&[u8]>) -> Result<()>;
}

// Portable library/fixture operations without an installed Windows profile.
impl Evidence for () {
    fn record(&mut self, _: &Connection, _: i64) -> Result<()> {
        Ok(())
    }
    fn correct(&mut self, _: &Connection, _: i64, _: Option<&[u8]>) -> Result<()> {
        Ok(())
    }
}

#[cfg(windows)]
mod protected;
#[cfg(windows)]
pub use protected::{Problem, enable, problem};
#[cfg(windows)]
pub(super) use protected::{active, open_read, write};

/// Check a staged beta.1 library before publishing it. Only folder references
/// move. The journal and the original installation stay unchanged.
#[cfg(windows)]
pub fn verify_migration(
    staged: &std::path::Path,
    old: &std::path::Path,
    target: &std::path::Path,
) -> Result<()> {
    let (mut db, key) = storage::open(staged, false)?;
    crate::index::configure(&db)?;
    if crate::index::version(&db)? != crate::index::VERSION {
        return Err(Problem::Storage.into());
    }
    let marker = key.anchor(staged)?.ok_or(Problem::Integrity)?;
    let tx = db.transaction()?;
    journal::verify(&tx, &key, marker)?;
    let check: String = tx.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
    if check != "ok" {
        return Err(Problem::Storage.into());
    }
    let old_id = crate::trash::folder_id(old)?;
    let new_id = crate::publish::hash(target.as_os_str().as_encoded_bytes());
    tx.execute(
        "UPDATE recordings SET folder=?1 WHERE folder=?2",
        (&new_id, &old_id),
    )?;
    if tx.table_exists(None, "deleted_copies")? {
        tx.execute(
            "UPDATE deleted_copies SET folder=?1 WHERE folder=?2",
            (&new_id, &old_id),
        )?;
    }
    tx.commit()?;
    db.close().map_err(|(_, err)| err)?;
    Ok(())
}
