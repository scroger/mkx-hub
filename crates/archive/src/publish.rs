//! Shared by manual import and auto-recording. No database access in the game.
use mkx_locale::tr;
use mkx_record::{
    Meta, Mkxr, Replay,
    mkxr::{MAGIC, META_SCHEMA},
};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::SystemTime;
use tempfile::NamedTempFile;

#[derive(Debug)]
pub enum Saved {
    Added(PathBuf),
    Updated(PathBuf),
    Existing(PathBuf),
}

impl Saved {
    pub fn path(&self) -> &Path {
        match self {
            Self::Added(p) | Self::Updated(p) | Self::Existing(p) => p,
        }
    }
}

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type Sizes = HashMap<PathBuf, (u64, SystemTime, u32)>;
static SIZES: LazyLock<Mutex<Sizes>> = LazyLock::new(Default::default);

pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        write!(out, "{b:02x}").unwrap();
    }
    out
}

pub(crate) fn hash(game: &[u8]) -> [u8; 32] {
    Sha256::digest(game).into()
}

// Size is only a negative filter. A candidate is always opened and verified again.
fn candidates(dir: &Path, len: usize) -> Result<Vec<PathBuf>> {
    let mut previous = SIZES
        .lock()
        .map_err(|_| tr!("Кеш записей недоступен.", "unavailable recording cache"))?;
    let mut current = Sizes::new();
    let mut found = Vec::new();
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
        let stat = file.metadata()?;
        let stamp = (stat.len(), stat.modified()?);
        let game_len = match previous.get(&path) {
            Some(&(size, time, n)) if (size, time) == stamp => n,
            _ => {
                let mut reader = BufReader::new(File::open(&path)?);
                let Ok(summary) = Mkxr::read_index(&mut reader, stamp.0) else {
                    continue;
                };
                summary.game_len
            }
        };
        if game_len as usize == len {
            found.push(path.clone());
        }
        current.insert(path, (stamp.0, stamp.1, game_len));
    }
    *previous = current;
    found.sort();
    Ok(found)
}

pub(crate) fn stage(dir: &Path, bytes: &[u8]) -> std::io::Result<NamedTempFile> {
    let mut file = NamedTempFile::new_in(dir)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    Ok(file)
}

/// Import an explicitly selected file. Retain the entire original container.
pub fn import(dir: &Path, raw: &[u8]) -> Result<Saved> {
    import_in(dir, dir, raw)
}

/// Keep origin in the launcher's database, even for an external recording folder.
pub fn import_in(home: &Path, dir: &Path, raw: &[u8]) -> Result<Saved> {
    import_decoded(home, dir, raw, Replay::parse(raw)?)
}

/// A folder has no per-file preview. Apply the same playback checks before saving.
pub(super) fn import_selected(home: &Path, dir: &Path, raw: &[u8]) -> Result<Saved> {
    import_decoded(home, dir, raw, Replay::preview(raw)?)
}

fn import_decoded(home: &Path, dir: &Path, raw: &[u8], replay: Replay) -> Result<Saved> {
    replay.check_version()?;
    let incoming = if raw.starts_with(MAGIC) {
        indexed_file(raw)?
    } else {
        Mkxr {
            meta: Meta {
                schema: META_SCHEMA,
                writer: format!("MKX Hub {}", env!("CARGO_PKG_VERSION")),
                info: replay.info().clone(),
                ..Default::default()
            },
            match_data: None,
            game: raw.to_vec(),
        }
    };
    drop(replay);
    let digest = hash(&incoming.game);
    publish(
        dir,
        &incoming,
        digest,
        Origin::Import(raw.starts_with(MAGIC).then_some(raw)),
        || true,
        |pending| {
            super::index::publish_import(home, dir, &incoming, digest, || {
                pending.commit(dir, digest, || Ok(()))
            })
        },
    )
}

/// The plugin already decoded and validated the complete save when constructing this match.
pub fn capture(
    dir: &Path,
    recording: &Mkxr,
    filename: &str,
    allowed: impl Fn() -> bool,
) -> Result<Saved> {
    Capture::new(recording).save(dir, filename, allowed)
}

/// Borrow a validated save so observation and optional publication share one digest.
#[derive(Debug)]
pub struct Capture<'a> {
    recording: &'a Mkxr,
    digest: [u8; 32],
}

impl<'a> Capture<'a> {
    pub fn new(recording: &'a Mkxr) -> Self {
        Self {
            recording,
            digest: hash(&recording.game),
        }
    }
    pub fn fingerprint(&self) -> mkx_record::history::Fingerprint {
        mkx_record::history::Fingerprint {
            sha256: self.digest,
            len: self.recording.game.len() as u32,
        }
    }
    pub fn save(&self, dir: &Path, filename: &str, allowed: impl Fn() -> bool) -> Result<Saved> {
        publish(
            dir,
            self.recording,
            self.digest,
            Origin::Capture(filename),
            &allowed,
            |pending| pending.commit(dir, self.digest, || check_allowed(&allowed)),
        )
    }
}

pub(crate) fn lock_file(dir: &Path) -> std::io::Result<File> {
    File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("archive.lock"))
}

pub(crate) fn archive_lock(dir: &Path) -> Result<File> {
    let lock = lock_file(dir)?;
    lock.lock()?;
    Ok(lock)
}

pub(crate) fn indexed_file(bytes: &[u8]) -> Result<Mkxr> {
    let mut file = Mkxr::from_bytes(bytes)?;
    // Older writers collapsed identical costumes in mirror matches.
    if file.meta.info.fighters.len() == 1
        && let Ok(replay) = Replay::parse(&file.game)
        && replay.meta().is_none()
    {
        file.meta.info = replay.info().clone();
    }
    Ok(file)
}

/// Snapshot of the physical file chosen in the editor, independent of list updates.
#[derive(Debug)]
pub struct Editor {
    path: PathBuf,
    digest: [u8; 32],
    pub meta: Meta,
    pub match_data: Option<mkx_record::match_data::MatchData>,
}

impl Editor {
    pub fn open(dir: &Path, path: &Path) -> Result<Self> {
        if path.parent() != Some(dir)
            || !path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("mkxr"))
            || !fs::symlink_metadata(path)?.is_file()
        {
            return Err("invalid archive path".into());
        }
        let bytes = Replay::read_bytes(path)?;
        let file = indexed_file(&bytes)?;
        Ok(Self {
            path: path.to_owned(),
            digest: hash(&bytes),
            meta: file.meta,
            match_data: file.match_data,
        })
    }

    fn unchanged(&self) -> Result<Vec<u8>> {
        let bytes = Replay::read_bytes(&self.path)?;
        if !fs::symlink_metadata(&self.path)?.is_file() || hash(&bytes) != self.digest {
            return Err("recording changed".into());
        }
        Ok(bytes)
    }

    /// A row is starred if any copy is starred. Adding needs only the primary
    /// file. Clearing must also clear any stars inherited from other copies.
    pub fn set_row_favorite(
        dir: &Path,
        path: &Path,
        copies: &[PathBuf],
        value: bool,
    ) -> Result<()> {
        for file in
            std::iter::once(path).chain(copies.iter().filter(|_| !value).map(PathBuf::as_path))
        {
            let editor = Self::open(dir, file)?;
            if editor.meta.favorite != value {
                editor.save(value)?;
            }
        }
        Ok(())
    }

    pub fn save(&self, favorite: bool) -> Result<()> {
        let dir = self.path.parent().unwrap();
        let _lock = archive_lock(dir)?;
        let original = self.unchanged()?;
        let updated = Mkxr::with_favorite(&original, favorite)?;
        if original != updated {
            let tmp = stage(dir, &updated)?;
            self.unchanged()?;
            tmp.persist(&self.path)?;
        }
        Ok(())
    }

    pub fn verify(&self) -> Result<()> {
        self.unchanged().map(|_| ())
    }

    /// Remove only this copy from the library. Keep its original name for restoration.
    pub fn remove(&self) -> Result<()> {
        self.remove_in(self.path.parent().unwrap())
    }

    /// Keep a durable match even when removing the last file before the first scan.
    pub fn remove_in(&self, home: &Path) -> Result<()> {
        let dir = self.path.parent().unwrap();
        let _lock = archive_lock(dir)?;
        let deleted = dir.join("deleted");
        if deleted.is_symlink() {
            return Err("redirected folder".into());
        }
        fs::create_dir_all(&deleted)?;
        let folder = tempfile::tempdir_in(deleted)?;
        let dest = folder.path().join(self.path.file_name().unwrap());
        let file = indexed_file(&self.unchanged()?)?;
        super::trash::remember(home, dir, &file, &dest, self.digest)
            .map_err(|_| super::HistoryUnavailable)?;
        self.unchanged()?;
        fs::rename(&self.path, dest)?;
        let _ = folder.keep();
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum Origin<'a> {
    Import(Option<&'a [u8]>),
    Capture(&'a str),
}

fn check_allowed(allowed: impl Fn() -> bool) -> std::result::Result<(), &'static str> {
    allowed().then_some(()).ok_or("recording disabled")
}

// Shared file operations stay independent of the desktop database.
enum Pending<'a> {
    New(&'a str, NamedTempFile),
    Update(PathBuf, &'a [u8], &'a [u8]),
}

impl Pending<'_> {
    fn commit(
        self,
        dir: &Path,
        digest: [u8; 32],
        check: impl Fn() -> std::result::Result<(), &'static str>,
    ) -> Result<Saved> {
        match self {
            Self::New(base, tmp) => save_new(dir, base, tmp, check).map(Saved::Added),
            Self::Update(path, old, new) => {
                replace_verified(dir, &path, old, new, digest, check)?;
                Ok(Saved::Updated(path))
            }
        }
    }
}

fn publish(
    dir: &Path,
    incoming: &Mkxr,
    digest: [u8; 32],
    origin: Origin<'_>,
    allowed: impl Fn() -> bool,
    store: impl FnOnce(Pending<'_>) -> Result<Saved>,
) -> Result<Saved> {
    let check = || check_allowed(&allowed);
    check()?;
    let base = match origin {
        Origin::Import(_) => format!("Replay-{}", hex(&digest[..8])),
        Origin::Capture(s)
            if Path::new(s).file_name() == Some(s.as_ref()) && s.ends_with(".mkxr") =>
        {
            s[..s.len() - 5].to_owned()
        }
        _ => return Err("invalid recording filename".into()),
    };
    fs::create_dir_all(dir)?;
    let _lock = archive_lock(dir)?;
    check()?;
    for path in candidates(dir, incoming.game.len())? {
        check()?;
        let original = Replay::read_bytes(&path)?;
        let Ok(current) = Mkxr::from_bytes(&original) else {
            continue;
        };
        if hash(&current.game) != digest {
            continue;
        }
        let merged = match origin {
            Origin::Capture(_) => Mkxr::with_local_capture(&original, incoming)?,
            Origin::Import(_) => Mkxr::enriched(&original, incoming)?,
        };
        let Some(updated) = merged else {
            return Ok(Saved::Existing(path));
        };
        return store(Pending::Update(path, &original, &updated));
    }
    let bytes = if let Origin::Import(Some(raw)) = origin {
        std::borrow::Cow::Borrowed(raw)
    } else {
        std::borrow::Cow::Owned(incoming.to_bytes())
    };
    if bytes.len() > mkx_record::MAX_FILE_SIZE {
        return Err(tr!("Файл записи слишком большой.", "recording too large").into());
    }
    store(Pending::New(&base, stage(dir, &bytes)?))
}

fn replace_verified(
    dir: &Path,
    path: &Path,
    original: &[u8],
    updated: &[u8],
    digest: [u8; 32],
    check: impl Fn() -> std::result::Result<(), &'static str>,
) -> Result<()> {
    let tmp = stage(dir, updated)?;
    let verified = Mkxr::from_bytes(&Replay::read_bytes(tmp.path())?)?;
    if hash(&verified.game) != digest {
        return Err(tr!(
            "Запись не прошла проверку.",
            "recording verification failed"
        )
        .into());
    }
    check()?;
    let backup = dir.join("backups");
    if backup.is_symlink() {
        return Err(tr!(
            "Папка резервных копий перенаправлена.",
            "redirected backup folder"
        )
        .into());
    }
    fs::create_dir_all(&backup)?;
    let backup_name = format!("{}.mkxr", hex(&hash(original)));
    let copy = backup.join(backup_name);
    if !copy.try_exists()? {
        stage(&backup, original)?.persist_noclobber(&copy)?;
    }
    if Replay::read_bytes(&copy)? != original || Replay::read_bytes(path)? != original {
        return Err(tr!(
            "Записи изменились перед обновлением.",
            "recordings changed before update"
        )
        .into());
    }
    check()?;
    tmp.persist(path)?;
    Ok(())
}

/// Identity comes from the exact bytes queued for playback. Never create an
/// archive entry implicitly or write to the source of an external preview.
#[derive(Debug, Clone)]
pub struct PlaybackTarget {
    dir: PathBuf,
    file: Option<PathBuf>,
    digest: [u8; 32],
    len: usize,
}

impl PlaybackTarget {
    /// Only the destination in the archive, never the external preview source.
    pub fn destination(&self) -> &Path {
        self.file.as_deref().unwrap_or(&self.dir)
    }

    pub fn new(dir: PathBuf, path: &Path, raw: &[u8]) -> Option<Self> {
        if dir.as_os_str().is_empty() {
            return None;
        }
        let container = if raw.starts_with(MAGIC) {
            Some(Mkxr::from_bytes(raw).ok()?)
        } else {
            None
        };
        let game = container.as_ref().map_or(raw, |m| m.game.as_slice());
        let file =
            (path.parent() == Some(dir.as_path()) && container.is_some()).then(|| path.to_owned());
        Some(Self {
            dir,
            file,
            digest: hash(game),
            len: game.len(),
        })
    }

    pub fn save(
        self,
        rounds: mkx_record::match_data::LiveRounds,
        allowed: impl Fn(&Path) -> bool,
    ) -> Result<bool> {
        let dir = &self.dir;
        let check = || {
            if allowed(dir) {
                Ok(())
            } else {
                Err("inactive replay session")
            }
        };
        check()?;
        let _lock = archive_lock(dir)?;
        check()?;
        let paths = match self.file {
            Some(file) => vec![file],
            None => candidates(dir, self.len)?,
        };
        for path in paths {
            if !path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("mkxr"))
                || !fs::symlink_metadata(&path)?.is_file()
            {
                continue;
            }
            let original = Replay::read_bytes(&path)?;
            let Ok(container) = Mkxr::from_bytes(&original) else {
                continue;
            };
            if hash(&container.game) != self.digest {
                continue;
            }
            let Some(updated) = Mkxr::with_playback_score(&original, rounds)? else {
                return Ok(false);
            };
            replace_verified(dir, &path, &original, &updated, self.digest, check)?;
            return Ok(true);
        }
        Ok(false)
    }
}

pub(super) fn save_new(
    dir: &Path,
    base: &str,
    mut tmp: NamedTempFile,
    check: impl Fn() -> std::result::Result<(), &'static str>,
) -> Result<PathBuf> {
    for n in 0u32.. {
        let filename = if n == 0 {
            format!("{base}.mkxr")
        } else {
            format!("{base}-{n}.mkxr")
        };
        let path = dir.join(filename);
        check()?;
        match tmp.persist_noclobber(&path) {
            Ok(_) => return Ok(path),
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => tmp = e.file,
            Err(e) => return Err(e.into()),
        }
    }
    Err(tr!(
        "Не удалось подобрать свободное имя файла.",
        "no available recording filename"
    )
    .into())
}

#[cfg(test)]
mod tests {
    use super::*;
    const NATIVE: &[u8] = include_bytes!("../../record/testdata/native-mirror.bin");

    fn rich() -> Mkxr {
        let mut file =
            Mkxr::from_bytes(include_bytes!("../../record/testdata/v1.0-result.mkxr")).unwrap();
        file.game = NATIVE.to_vec();
        file.meta.info = Replay::parse(NATIVE).unwrap().info().clone();
        file
    }

    fn two_rounds(side: u8) -> mkx_record::match_data::LiveRounds {
        let mut r = mkx_record::match_data::LiveRounds::default();
        for n in 1..=2 {
            r.observe(n, side, if side == 1 { [n, 0] } else { [0, n] }, n == 2);
        }
        r
    }

    #[test]
    fn playback_updates_missing_or_different_scores_only() {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path();
        let path = dir.join("one.mkxr");
        let mut m = rich();
        m.meta.favorite = true;
        m.match_data = two_rounds(1).finish(Some(true), Some("GM_PLAYER_MATCH_ON_1V1"));
        let original = m.to_bytes();
        fs::write(&path, &original).unwrap();
        let target = PlaybackTarget::new(dir.into(), &path, &original).unwrap();
        assert!(!target.clone().save(two_rounds(1), |_| true).unwrap());
        assert_eq!(fs::read(&path).unwrap(), original);
        assert!(!dir.join("backups").exists());
        assert!(target.clone().save(two_rounds(2), |_| true).unwrap());
        let after = fs::read(&path).unwrap();
        let result = Mkxr::from_bytes(&after).unwrap();
        assert_eq!(result.meta, m.meta);
        assert_eq!(result.game, m.game);
        let data = result.match_data.unwrap();
        assert_eq!(data.mode(), Some("GM_PLAYER_MATCH_ON_1V1"));
        assert_eq!(data.result(), Some((2, [0, 2])));
        assert!(data.from_playback());
        assert!(!target.clone().save(two_rounds(2), |_| true).unwrap());
        assert_eq!(fs::read_dir(dir.join("backups")).unwrap().count(), 1);
        assert_eq!(
            crate::sync(dir, false).unwrap().entries[0]
                .match_data
                .as_ref()
                .unwrap()
                .result(),
            data.result()
        );
        m.match_data = None;
        fs::write(&path, m.to_bytes()).unwrap();
        assert!(target.clone().save(two_rounds(1), |_| true).unwrap());
        assert_eq!(
            Mkxr::from_bytes(&fs::read(&path).unwrap())
                .unwrap()
                .match_data
                .unwrap()
                .result(),
            Some((1, [2, 0]))
        );
        m.game.push(4);
        fs::write(&path, m.to_bytes()).unwrap();
        assert!(!target.save(two_rounds(2), |_| true).unwrap());
        assert_eq!(fs::read(&path).unwrap(), m.to_bytes());
    }

    #[test]
    fn revoking_a_replay_during_backup_keeps_the_original_score() {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path();
        let path = dir.join("one.mkxr");
        let raw = rich().to_bytes();
        fs::write(&path, &raw).unwrap();
        let target = PlaybackTarget::new(dir.into(), &path, &raw).unwrap();
        let backup = dir
            .join("backups")
            .join(format!("{}.mkxr", hex(&hash(&raw))));
        assert!(target.save(two_rounds(1), |_| !backup.exists()).is_err());
        assert_eq!(fs::read(backup).unwrap(), raw);
        assert_eq!(fs::read(path).unwrap(), raw);
    }

    #[test]
    fn external_preview_changes_only_an_existing_identical_archive_copy() {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path();
        let target = PlaybackTarget::new(dir.into(), Path::new("source.rec"), NATIVE).unwrap();
        assert!(!target.clone().save(two_rounds(2), |_| true).unwrap());
        let mut m = rich();
        m.match_data = None;
        let path = dir.join("one.mkxr");
        fs::write(&path, m.to_bytes()).unwrap();
        assert!(target.clone().save(two_rounds(2), |_| false).is_err());
        assert_eq!(fs::read(&path).unwrap(), m.to_bytes());
        assert!(target.save(two_rounds(2), |_| true).unwrap());
    }

    #[test]
    fn favorite_inherited_from_a_duplicate_can_be_cleared_in_one_action() {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path();
        let primary = dir.join("a.mkxr");
        let copy = dir.join("b.mkxr");
        let raw = rich().to_bytes();
        fs::write(&primary, &raw).unwrap();
        fs::write(&copy, &raw).unwrap();
        Editor::open(dir, &copy).unwrap().save(true).unwrap();
        let entries = crate::sync(dir, false).unwrap().entries;
        let row = &entries[0];
        assert!(row.meta.favorite);
        Editor::set_row_favorite(dir, row.path().unwrap(), &row.duplicates, false).unwrap();
        assert!(!crate::sync(dir, false).unwrap().entries[0].meta.favorite);
        assert_eq!(fs::read(primary).unwrap(), raw);
    }

    #[test]
    fn edit_rebuild_and_remove_one_copy() {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path();
        let first = dir.join("a.mkxr");
        let second = dir.join("b.mkxr");
        let raw = rich().to_bytes();
        fs::write(&first, &raw).unwrap();
        fs::write(&second, &raw).unwrap();
        let entries = crate::sync(dir, false).unwrap().entries;
        assert_eq!(entries[0].duplicates, std::slice::from_ref(&second));
        let editor = Editor::open(dir, &second).unwrap();
        editor.save(true).unwrap();
        assert_eq!(fs::read(&first).unwrap(), raw);
        assert!(editor.save(false).is_err());
        assert!(editor.remove().is_err());
        assert!(crate::sync(dir, false).unwrap().entries[0].meta.favorite);
        fs::remove_file(dir.join("archive.db")).unwrap();
        let restored = crate::sync(dir, false).unwrap();
        assert_eq!(restored.entries.len(), 1);
        assert!(restored.entries[0].meta.favorite);
        let fresh = Editor::open(dir, &second).unwrap();
        let edited = fs::read(&second).unwrap();
        fresh.remove().unwrap();
        let remaining = crate::sync(dir, false).unwrap().entries;
        assert_eq!(remaining.len(), 1);
        assert!(!remaining[0].meta.favorite);
        assert!(remaining[0].duplicates.is_empty());
        assert!(!second.exists());
        let trash = fs::read_dir(dir.join("deleted"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert_eq!(fs::read(trash.join("b.mkxr")).unwrap(), edited);
        Editor::open(dir, &first).unwrap().remove().unwrap();
        assert!(crate::sync(dir, false).unwrap().entries.is_empty());
    }

    #[test]
    fn editor_rejects_external_and_native_files() {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path();
        let nested = dir.join("sub");
        fs::create_dir(&nested).unwrap();
        for path in [nested.join("a.mkxr"), dir.join("RecentRecording0")] {
            fs::write(&path, rich().to_bytes()).unwrap();
            assert!(Editor::open(dir, &path).is_err());
        }
    }

    #[test]
    fn original_then_container_updates_once() {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path();
        let first = import(dir, NATIVE).unwrap();
        let raw = fs::read(first.path()).unwrap();
        let plain = Mkxr::from_bytes(&raw).unwrap();
        assert_eq!(plain.game, NATIVE);
        assert_eq!(plain.meta.saved_unix, 0);
        assert_eq!(plain.meta.players, Meta::default().players);
        let incoming = rich();
        let result = capture(dir, &incoming, "renamed.mkxr", || true).unwrap();
        assert!(matches!(result, Saved::Updated(_)));
        assert_eq!(result.path(), first.path());
        let updated = fs::read(first.path()).unwrap();
        let parsed = Mkxr::from_bytes(&updated).unwrap();
        assert_eq!(parsed.meta.players, incoming.meta.players);
        assert_eq!(parsed.game, NATIVE);
        assert_eq!(parsed.match_data, incoming.match_data);
        assert!(matches!(import(dir, NATIVE).unwrap(), Saved::Existing(_)));
        assert_eq!(fs::read(first.path()).unwrap(), updated);
        let mut backups = fs::read_dir(dir.join("backups")).unwrap();
        assert_eq!(
            fs::read(backups.next().unwrap().unwrap().path()).unwrap(),
            raw
        );
        assert!(backups.next().is_none());
        assert_eq!(crate::sync(dir, true).unwrap().entries.len(), 1);
    }

    #[test]
    fn existing_copies_group_without_writes_and_different_games_survive() {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path();
        let mut file = rich();
        let a = file.to_bytes();
        file.match_data = None;
        file.meta.players[0].name = None;
        file.meta.saved_unix += 1;
        let b = file.to_bytes();
        fs::write(dir.join("A.mkxr"), &a).unwrap();
        fs::write(dir.join("B.mkxr"), &b).unwrap();
        // Both outer container checksums are valid. Equal GAME lengths alone do not match.
        file.game[0] ^= 1;
        fs::write(dir.join("C.mkxr"), file.to_bytes()).unwrap();
        for list in [
            crate::scan(dir),
            crate::sync(dir, false).unwrap().entries,
            crate::sync(dir, false).unwrap().entries,
            crate::sync(dir, true).unwrap().entries,
        ] {
            assert_eq!(list.len(), 2);
            let one = list
                .iter()
                .find(|e| e.path().unwrap().ends_with("B.mkxr"))
                .unwrap();
            assert_eq!(one.meta.players[0].name.as_deref(), Some("A"));
            assert_eq!(one.match_data, rich().match_data);
        }
        assert_eq!(fs::read(dir.join("A.mkxr")).unwrap(), a);
        assert_eq!(fs::read(dir.join("B.mkxr")).unwrap(), b);
    }

    #[test]
    fn import_keeps_container_and_rejects_modified_save() {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path();
        let mut file = rich();
        let raw = file.to_bytes();
        let first = import(dir, &raw).unwrap();
        assert_eq!(fs::read(first.path()).unwrap(), raw);
        file.meta.favorite = true;
        let repeated = import(dir, &file.to_bytes()).unwrap();
        assert!(matches!(repeated, Saved::Existing(_)));
        file.game[20] ^= 1;
        assert!(import(dir, &file.to_bytes()).is_err());
        assert_eq!(fs::read(first.path()).unwrap(), raw);
    }

    #[test]
    fn only_a_local_match_can_supersede_a_playback_result() {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path();
        let live = rich();
        let mut replay = live.clone();
        let mut data = live.match_data.as_ref().unwrap().bytes().to_vec();
        let rounds = 12 + usize::from(data[3]);
        data[4] = 3 - data[4];
        data[6] = 2;
        data.swap(8, 9);
        for pair in data[rounds..].as_chunks_mut::<2>().0 {
            pair[0] = 3 - pair[0];
        }
        replay.match_data = Some(mkx_record::match_data::MatchData::parse(&data).unwrap());
        replay.meta.favorite = true;
        let old = replay.to_bytes();
        let file = import(dir, &old).unwrap();
        assert!(matches!(
            import(dir, &live.to_bytes()).unwrap(),
            Saved::Existing(_)
        ));
        assert_eq!(fs::read(file.path()).unwrap(), old);
        assert!(matches!(
            capture(dir, &live, "live.mkxr", || true).unwrap(),
            Saved::Updated(_)
        ));
        let updated = fs::read(file.path()).unwrap();
        let saved = Mkxr::from_bytes(&updated).unwrap();
        assert_eq!(saved.match_data, live.match_data);
        assert_eq!(saved.game, replay.game);
        assert!(saved.meta.favorite);
        assert_eq!(
            fs::read(
                dir.join("backups")
                    .join(format!("{}.mkxr", hex(&hash(&old))))
            )
            .unwrap(),
            old
        );
        assert!(matches!(import(dir, &old).unwrap(), Saved::Existing(_)));
        assert_eq!(fs::read(file.path()).unwrap(), updated);
    }

    #[test]
    fn abort_before_replacement_keeps_original() {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path();
        let first = import(dir, NATIVE).unwrap();
        let plain = fs::read(first.path()).unwrap();
        let result = capture(dir, &rich(), "example.mkxr", || {
            !dir.join("backups").exists()
        });
        assert!(result.is_err());
        assert_eq!(fs::read(first.path()).unwrap(), plain);
    }

    #[test]
    fn competing_writers_do_not_overwrite_or_duplicate() {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path();
        fs::write(dir.join("taken.mkxr"), b"unrelated").unwrap();
        std::thread::scope(|scope| {
            let jobs: Vec<_> = (0..4)
                .map(|_| scope.spawn(move || capture(dir, &rich(), "taken.mkxr", || true).unwrap()))
                .collect();
            let saved = jobs
                .into_iter()
                .map(|j| j.join().unwrap())
                .collect::<Vec<_>>();
            assert_eq!(
                saved
                    .iter()
                    .filter(|s| matches!(s, Saved::Added(_)))
                    .count(),
                1
            );
            assert!(saved.iter().all(|s| s.path().ends_with("taken-1.mkxr")));
        });
        assert_eq!(fs::read(dir.join("taken.mkxr")).unwrap(), b"unrelated");
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires exclusive launcher session on Windows"]
    fn interrupted_capture_does_not_resume() {
        use mkx_game::session::{Desktop, MatchStart, Session};
        use std::process::{Command, Stdio};
        use std::time::{Duration, Instant};

        const CHILD: &str = "MKX_TEST_RECORDING_OWNER";
        if let Some(dir) = std::env::var_os(CHILD) {
            let mut desktop = Desktop::reserve().unwrap();
            desktop.activate(Path::new(&dir)).unwrap();
            desktop.configure(Some(false)).unwrap();
            std::io::copy(&mut std::io::stdin(), &mut std::io::sink()).unwrap();
            return;
        }

        for crash in [false, true] {
            let folder = tempfile::tempdir().unwrap();
            let dir = folder.path();
            let mut child = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--ignored",
                    "--exact",
                    "publish::tests::interrupted_capture_does_not_resume",
                ])
                .env(CHILD, dir)
                .stdin(Stdio::piped())
                .spawn()
                .unwrap();
            let deadline = Instant::now() + Duration::from_secs(10);
            let grant = loop {
                if let Some(grant) = MatchStart::now().grant(dir, true) {
                    break grant;
                }
                assert!(child.try_wait().unwrap().is_none() && Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(10));
            };
            let queued = MatchStart::now();
            assert!(queued.observation(dir).is_some());
            let raw = rich().to_bytes();
            let path = dir.join("next.mkxr");
            let stale = PlaybackTarget::new(dir.into(), &path, &raw).unwrap();
            let lock = archive_lock(dir).unwrap();
            let (tx, rx) = std::sync::mpsc::channel();
            let _next = std::thread::scope(|scope| {
                let job = scope.spawn(move || {
                    capture(dir, &rich(), "old.mkxr", || {
                        let valid = grant.valid();
                        tx.send(valid).unwrap();
                        valid
                    })
                    .is_err()
                });
                assert!(rx.recv_timeout(Duration::from_secs(5)).unwrap());
                if crash {
                    child.kill().unwrap();
                }
                drop(child.stdin.take());
                assert_eq!(child.wait().unwrap().success(), !crash);
                assert!(Session::current(dir).is_none());
                let mut next = Desktop::reserve().unwrap();
                next.activate(dir).unwrap();
                next.configure(Some(false)).unwrap();
                assert!(queued.grant(dir, true).is_none());
                drop(lock);
                assert!(job.join().unwrap());
                assert!(!rx.recv().unwrap());
                next
            });
            assert!(crate::scan(dir).is_empty());
            let fresh = MatchStart::now().grant(dir, true).unwrap();
            assert!(matches!(
                capture(dir, &rich(), "next.mkxr", || fresh.valid()).unwrap(),
                Saved::Added(_)
            ));
            assert_eq!(crate::scan(dir).len(), 1);
            assert!(
                stale
                    .save(two_rounds(1), |_| queued.observation(dir).is_some())
                    .is_err()
            );
            assert_eq!(fs::read(&path).unwrap(), raw);
            let retry = PlaybackTarget::new(dir.into(), &path, &raw).unwrap();
            let request = MatchStart::now();
            assert!(
                retry
                    .save(two_rounds(1), |_| request.observation(dir).is_some())
                    .unwrap()
            );
        }
    }

    #[test]
    fn revoked_grant_cannot_publish() {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path();
        let checks = std::cell::Cell::new(0);
        let result = capture(dir, &rich(), "example.mkxr", || {
            checks.set(checks.get() + 1);
            checks.get() < 3
        });
        assert!(result.is_err());
        assert!(crate::scan(dir).is_empty());
    }
}
