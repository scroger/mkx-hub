//! Windows-only history credentials. The key stays with the database, while
//! the last accepted journal head stays with the launcher installation.
use super::{Head, Signer};
use mkx_game::history_key::{self, Key, ensure_single_file};
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path};
use tempfile::NamedTempFile;
use zeroize::Zeroizing;

pub(super) const KEY: &str = "archive.db.key";
pub(super) const PENDING: &str = "archive.db.key.pending";
pub(super) const ANCHOR: &str = "history.checkpoint";
const KEY_MAGIC: &[u8; 8] = b"MKXKey01";
const HEAD_MAGIC: &[u8; 8] = b"MKXLog01";
const MAX_FILE: u64 = 16 * 1024;
const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const BACKUP_SEMANTICS: u32 = 0x0200_0000;
const REPARSE_POINT: u32 = 0x400;
const SHARE_READ: u32 = 1;
const SHARE_WRITE: u32 = 2;
const SHARE_DELETE: u32 = 4;

fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

// Pin every directory from the volume down during each operation. Reject
// redirection on the actual handles and do not share deletion of a parent.
pub(super) fn pin(home: &Path) -> io::Result<Vec<File>> {
    if !home.is_absolute()
        || !home
            .file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case("records"))
        || home.components().any(|c| matches!(c, Component::ParentDir))
    {
        return Err(invalid());
    }
    let parts: Vec<_> = home.ancestors().collect();
    let mut held = Vec::with_capacity(parts.len());
    for path in parts.into_iter().rev().filter(|p| p.parent().is_some()) {
        let handle = OpenOptions::new()
            .read(true)
            .share_mode(SHARE_READ | SHARE_WRITE)
            .custom_flags(BACKUP_SEMANTICS | OPEN_REPARSE_POINT)
            .open(path)?;
        let meta = handle.metadata()?;
        if !meta.is_dir() || meta.file_attributes() & REPARSE_POINT != 0 {
            return Err(invalid());
        }
        held.push(handle);
    }
    Ok(held)
}

fn read(path: &Path) -> io::Result<Vec<u8>> {
    let file = OpenOptions::new()
        .read(true)
        .share_mode(SHARE_READ | SHARE_DELETE)
        .custom_flags(OPEN_REPARSE_POINT)
        .open(path)?;
    ensure_single_file(&file)?;
    let len = file.metadata()?.len();
    if !(1..=MAX_FILE).contains(&len) {
        return Err(invalid());
    }
    let mut raw = Vec::with_capacity(len as usize);
    file.take(MAX_FILE + 1).read_to_end(&mut raw)?;
    if raw.len() != len as usize {
        return Err(invalid());
    }
    Ok(raw)
}

// Only protected bytes ever enter a temporary file. The temporary file
// lives on the same volume and is synced before publishing by rename.
fn stage(dir: &Path, bytes: &[u8]) -> io::Result<NamedTempFile> {
    let mut temp = NamedTempFile::new_in(dir)?;
    ensure_single_file(temp.as_file())?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    Ok(temp)
}

fn publish(temp: NamedTempFile, path: &Path, replace: bool) -> io::Result<()> {
    let file = if replace {
        temp.persist(path)
    } else {
        temp.persist_noclobber(path)
    }
    .map_err(|e| e.error)?;
    ensure_single_file(&file)?;
    file.sync_all()
}

pub(super) struct Vault {
    database: Zeroizing<[u8; 32]>,
    signing: Key,
    public: [u8; 64],
    // Identifies this exact DPAPI envelope, including both keys.
    identity: [u8; 32],
}

impl Vault {
    pub(super) fn create(home: &Path) -> io::Result<Self> {
        Self::create_at(home, KEY)
    }

    pub(super) fn create_pending(home: &Path) -> io::Result<Self> {
        Self::create_at(home, PENDING)
    }

    fn create_at(home: &Path, name: &str) -> io::Result<Self> {
        let _held = pin(home)?;
        let key = home.join(name);
        let anchor = home.parent().ok_or_else(invalid)?.join(ANCHOR);
        for path in [&home.join(KEY), &home.join(PENDING), &anchor] {
            match path.symlink_metadata() {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
                Ok(_) => return Err(io::ErrorKind::AlreadyExists.into()),
            }
        }
        let database = Zeroizing::new(history_key::random_key()?);
        let signing = Key::generate()?;
        let public = signing.public()?;
        let wrapped = signing.protected()?;
        let mut data = Zeroizing::new(Vec::with_capacity(8 + 32 + wrapped.len()));
        data.extend_from_slice(KEY_MAGIC);
        data.extend_from_slice(&database[..]);
        data.extend_from_slice(&wrapped);
        let sealed = history_key::protect(&data)?;
        let identity = Sha256::digest(&sealed).into();
        publish(stage(home, &sealed)?, &key, false)?;
        Ok(Self {
            database,
            signing,
            public,
            identity,
        })
    }

    pub(super) fn load(home: &Path) -> io::Result<Self> {
        Self::load_at(home, KEY)
    }

    pub(super) fn load_pending(home: &Path) -> io::Result<Self> {
        Self::load_at(home, PENDING)
    }

    fn load_at(home: &Path, name: &str) -> io::Result<Self> {
        let _held = pin(home)?;
        let raw = read(&home.join(name))?;
        let identity = Sha256::digest(&raw).into();
        let data = Zeroizing::new(history_key::unprotect(&raw)?);
        let bytes = data.strip_prefix(KEY_MAGIC).ok_or_else(invalid)?;
        let (db, wrapped) = bytes.split_at_checked(32).ok_or_else(invalid)?;
        let mut database = Zeroizing::new([0; 32]);
        database.copy_from_slice(db);
        let signing = Key::from_protected(wrapped)?;
        let public = signing.public()?;
        Ok(Self {
            database,
            signing,
            public,
            identity,
        })
    }

    pub(super) fn database_key(&self) -> &[u8; 32] {
        &self.database
    }

    pub(super) fn anchor(&self, home: &Path) -> io::Result<Option<Head>> {
        let _held = pin(home)?;
        let path = home.parent().ok_or_else(invalid)?.join(ANCHOR);
        self.read_anchor(home, &path)
    }

    fn read_anchor(&self, home: &Path, path: &Path) -> io::Result<Option<Head>> {
        if Sha256::digest(read(&home.join(KEY))?)[..] != self.identity {
            return Err(invalid());
        }
        let bytes = match read(path) {
            Ok(raw) => raw,
            Err(e)
                if e.kind() == io::ErrorKind::NotFound
                    && path
                        .symlink_metadata()
                        .is_err_and(|e| e.kind() == io::ErrorKind::NotFound) =>
            {
                return Ok(None);
            }
            Err(e) => return Err(e),
        };
        let plain = history_key::unprotect(&bytes)?;
        if plain.len() != 80 || &plain[..8] != HEAD_MAGIC || plain[8..40] != self.identity {
            return Err(invalid());
        }
        let seq = i64::from_le_bytes(plain[40..48].try_into().unwrap());
        if seq <= 0 {
            return Err(invalid());
        }
        Ok(Some(Head {
            seq,
            hash: plain[48..].try_into().unwrap(),
        }))
    }

    /// The caller serializes writers and commits SQLite before advancing this
    /// checkpoint. Never replace a foreign, corrupt or newer checkpoint.
    pub(super) fn checkpoint(&self, home: &Path, head: Head) -> io::Result<()> {
        if head.seq <= 0 {
            return Err(invalid());
        }
        let _held = pin(home)?;
        let root = home.parent().ok_or_else(invalid)?;
        let path = root.join(ANCHOR);
        let previous = self.read_anchor(home, &path)?;
        if let Some(old) = previous {
            if old == head {
                return Ok(());
            }
            if old.seq >= head.seq {
                return Err(invalid());
            }
        }
        let mut plain = [0; 80];
        plain[..8].copy_from_slice(HEAD_MAGIC);
        plain[8..40].copy_from_slice(&self.identity);
        plain[40..48].copy_from_slice(&head.seq.to_le_bytes());
        plain[48..].copy_from_slice(&head.hash);
        let temp = stage(root, &history_key::protect(&plain)?)?;
        // A concurrent replacement during DPAPI or sync must not be overwritten.
        if self.read_anchor(home, &path)? != previous {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        publish(temp, &path, previous.is_some())
    }
}

impl Signer for Vault {
    fn public(&self) -> [u8; 64] {
        self.public
    }
    fn sign(&self, digest: &[u8; 32]) -> io::Result<[u8; 64]> {
        self.signing.sign(digest)
    }
    fn verify(&self, digest: &[u8; 32], signature: &[u8; 64]) -> bool {
        history_key::verify(&self.public, digest, signature)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf};
    use tempfile::{TempDir, tempdir};

    fn folder() -> (TempDir, PathBuf) {
        let root = tempdir().unwrap();
        let home = root.path().join("records");
        fs::create_dir(&home).unwrap();
        (root, home)
    }

    fn head(seq: i64) -> Head {
        Head {
            seq,
            hash: [seq as u8; 32],
        }
    }

    #[test]
    fn protected_keys_and_checkpoint_follow_the_installation() {
        let (root, home) = folder();
        let (copy, moved) = folder();
        let key = home.join(KEY);
        let path = root.path().join(ANCHOR);
        assert!(Vault::load(&home).is_err());
        assert!(!key.exists());
        let vault = Vault::create(&home).unwrap();
        let signature = vault.sign(&head(1).hash).unwrap();
        let raw = fs::read(&key).unwrap();
        assert!(!raw.windows(32).any(|s| s == vault.database_key()));
        assert!(Vault::create(&home).is_err());
        assert_eq!(fs::read(&key).unwrap(), raw);
        assert_eq!(vault.anchor(&home).unwrap(), None);
        assert!(vault.checkpoint(&home, head(0)).is_err());
        assert!(!path.exists());
        vault.checkpoint(&home, head(1)).unwrap();
        let first = fs::read(&path).unwrap();
        vault.checkpoint(&home, head(1)).unwrap();
        assert_eq!(first, fs::read(&path).unwrap());
        vault.checkpoint(&home, head(2)).unwrap();
        assert!(vault.checkpoint(&home, head(1)).is_err());
        assert!(
            vault
                .checkpoint(
                    &home,
                    Head {
                        seq: 2,
                        hash: [1; 32]
                    }
                )
                .is_err()
        );
        fs::copy(&key, moved.join(KEY)).unwrap();
        fs::copy(&path, copy.path().join(ANCHOR)).unwrap();
        let reopened = Vault::load(&moved).unwrap();
        assert_eq!(reopened.public(), vault.public());
        assert!(reopened.database_key() == vault.database_key());
        assert!(reopened.verify(&head(1).hash, &signature));
        assert_eq!(reopened.anchor(&moved).unwrap(), Some(head(2)));
    }

    #[test]
    fn invalid_or_foreign_state_is_never_replaced() {
        let (a, home) = folder();
        let (b, other) = folder();
        let first = Vault::create(&home).unwrap();
        let second = Vault::create(&other).unwrap();
        first.checkpoint(&home, head(1)).unwrap();
        second.checkpoint(&other, head(1)).unwrap();
        let path = a.path().join(ANCHOR);
        let key = home.join(KEY);
        fs::copy(b.path().join(ANCHOR), &path).unwrap();
        assert!(first.anchor(&home).is_err());
        assert!(first.checkpoint(&home, head(2)).is_err());
        assert!(first.checkpoint(&other, head(2)).is_err());
        fs::write(&path, b"broken").unwrap();
        assert!(first.anchor(&home).is_err());
        assert!(first.checkpoint(&home, head(2)).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"broken");
        fs::write(&key, vec![0; MAX_FILE as usize + 1]).unwrap();
        assert!(Vault::load(&home).is_err());
        assert!(Vault::create(&home).is_err());
        fs::remove_file(&key).unwrap();
        assert!(Vault::create(&home).is_err());
        assert!(!key.exists());
    }

    #[test]
    #[ignore = "requires Windows directory junction support"]
    fn redirected_parent_cannot_receive_an_installation_key() {
        let root = tempdir().unwrap();
        let target = root.path().join("elsewhere").join("records");
        fs::create_dir_all(&target).unwrap();
        let result = std::process::Command::new("cmd.exe")
            .current_dir(root.path())
            .args(["/d", "/c", "mklink", "/J", "app", "elsewhere"])
            .output()
            .unwrap();
        assert!(result.status.success());
        let home = root.path().join("app").join("records");
        assert!(home.is_dir());
        assert!(Vault::create(&home).is_err());
        assert!(!target.join(KEY).exists());
        Vault::create(&target).unwrap();
        assert!(Vault::load(&home).is_err());
    }

    #[test]
    fn linked_paths_and_blocked_writes_do_not_advance_the_checkpoint() {
        let (root, home) = folder();
        let vault = Vault::create(&home).unwrap();
        vault.checkpoint(&home, head(1)).unwrap();
        let path = root.path().join(ANCHOR);
        let key = home.join(KEY);
        let bad_link = home.join("alias");
        fs::hard_link(&key, &bad_link).unwrap();
        assert!(Vault::load(&home).is_err());
        fs::remove_file(&bad_link).unwrap();
        fs::hard_link(&path, &bad_link).unwrap();
        assert!(vault.anchor(&home).is_err());
        assert!(vault.checkpoint(&home, head(2)).is_err());
        fs::remove_file(&bad_link).unwrap();
        let hold = OpenOptions::new()
            .read(true)
            .share_mode(SHARE_READ)
            .open(&path)
            .unwrap();
        assert!(vault.checkpoint(&home, head(2)).is_err());
        drop(hold);
        assert_eq!(vault.anchor(&home).unwrap(), Some(head(1)));
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 2);
        vault.checkpoint(&home, head(2)).unwrap();
        assert_eq!(vault.anchor(&home).unwrap(), Some(head(2)));
    }
}
