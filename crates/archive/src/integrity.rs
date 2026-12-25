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
