//! Build the library from actual game files. This is the only inventory
//! pass that may import data. It never writes to the game, starts code or
//! creates a session. Destructive operations re-read the bytes independently.
use super::*;
use crate::{SavedInstall, originals, stock};
use std::collections::BTreeMap;
use std::sync::{LazyLock, Mutex};
use std::time::SystemTime;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Discovery {
    /// A later operation only needs known packages and changed files.
    Current,
    /// Inspect all supported targets when a game is first selected.
    Initial,
    /// The player requested a full rescan, ignoring display caches.
    Rescan,
}

struct Stamp {
    len: u64,
    time: SystemTime,
    sha: String,
}

static SEEN: LazyLock<Mutex<BTreeMap<PathBuf, Stamp>>> = LazyLock::new(Default::default);

/// Cache only large read-only UI checks in memory. An explicit rescan,
/// install, detach, original selection or restoration always verifies bytes.
fn digest(path: &Path, mode: Discovery) -> io::Result<Option<String>> {
    let Some(meta) = files::regular(path)? else {
        return Ok(None);
    };
    let time = meta.modified()?;
    if mode != Discovery::Rescan
        && meta.len() >= 1 << 20
        && let Ok(table) = SEEN.lock()
        && let Some(s) = table.get(path)
        && s.len == meta.len()
        && s.time == time
    {
        return Ok(Some(s.sha.clone()));
    }
    if meta.len() > MAX_FILE {
        return Err(invalid());
    }
    let mut f = files::read(path)?;
    let (len, sha) = files::measure(&mut f, MAX_FILE, &mut io::sink())?;
    if len != meta.len() || f.metadata()?.modified()? != time {
        return Err(invalid());
    }
    if len >= 1 << 20
        && let Ok(mut table) = SEEN.lock()
    {
        if table.len() > 2048 {
            table.clear()
        }
        table.insert(
            path.into(),
            Stamp {
                len,
                time,
                sha: sha.clone(),
            },
        );
    }
    Ok(Some(sha))
}

pub(super) fn verified_display(b: &Bundle, dir: &Path) -> bool {
    let Ok(layout) = Layout::read(dir) else {
        return false;
    };
    b.parts.iter().enumerate().all(|(i, f)| {
        digest(&dir.join(layout.relative(i, &f.target)), Discovery::Current)
            .is_ok_and(|sha| sha.as_deref() == Some(&f.sha))
    })
}

// A small, installation-bound list of last-write times for *confirmed*
// originals. Avoid re-reading the whole character roster at each startup.
// This is a display hint only. Apply, detach and recovery never use it.
struct Verified {
    path: PathBuf,
    bytes: Vec<u8>,
    prior: Vec<u8>,
}

impl Verified {
    fn open(game: &Path, library: &Path) -> io::Result<Self> {
        let mut h = Sha256::new();
        h.update(b"stock-view-v2");
        h.update(install::identity(game)?);
        for (target, _, sha) in stock::assets() {
            crate::reference::cache_key(game, target, &mut h);
            h.update(target);
            h.update(sha);
        }
        let mut bytes = h.finalize().to_vec();
        bytes.resize(32 + stock::assets().len() * 8, 0);
        let path = library.join("stock-view.bin");
        let prior = (|| -> io::Result<Vec<u8>> {
            let mut raw = Vec::new();
            files::read(&path)?.take(16385).read_to_end(&mut raw)?;
            if raw.len() > 16384 {
                return Err(invalid());
            }
            let raw = install::unseal(&raw)?;
            if raw.len() != bytes.len() || raw[..32] != bytes[..32] {
                return Err(invalid());
            }
            Ok(raw)
        })()
        .unwrap_or_default();
        Ok(Self { path, bytes, prior })
    }

    fn original(
        &mut self,
        game: &Path,
        i: usize,
        path: &Path,
        meta: &fs::Metadata,
        mode: Discovery,
    ) -> io::Result<bool> {
        let (target, size, sha) = stock::assets()[i];
        let current = crate::reference::entry(game, target).map_or(size, |v| v.0);
        let stamp = meta
            .modified()?
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos() as u64;
        let pos = 32 + i * 8;
        let time = stamp.to_le_bytes();
        let same = mode != Discovery::Rescan
            && stamp != 0
            && self.prior.get(pos..pos + 8) == Some(time.as_slice());
        if (same && meta.len() == current)
            || crate::reference::observed(game, path, catalog::File(target, size, sha), meta.len())?
        {
            self.bytes[pos..pos + 8].copy_from_slice(&time);
            return Ok(true);
        }
        Ok(false)
    }

    fn save(self, library: &Path) -> io::Result<()> {
        use std::io::Write;
        if self.bytes == self.prior || self.bytes[32..].iter().all(|v| *v == 0) {
            return Ok(());
        }
        let _guard = files::lock(library)?;
        let bytes = install::seal(&self.bytes)?;
        if files::regular(&self.path)?.is_none() {
            return files::bytes_new(&self.path, &bytes);
        }
        if self.prior.is_empty() {
            return Ok(());
        }
        let mut file = tempfile::NamedTempFile::new_in(library)?;
        file.write_all(&bytes)?;
        file.as_file().sync_all()?;
        install::park_verified(
            &self.path,
            &|| true,
            |source| {
                let mut raw = Vec::new();
                files::read(source)?.take(16385).read_to_end(&mut raw)?;
                if raw.len() > 16384 || install::unseal(&raw)? != self.prior {
                    return Err(invalid());
                }
                Ok(())
            },
            Some(file),
        )
    }
}

/// Copy a complete, validated bundle into its own immutable directory.
/// An existing directory must pass verification and is never replaced.
pub(super) fn remember(
    library: &Path,
    b: &Bundle,
    copy: impl FnMut(usize, &Part, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let id = b.id()?;
    let path = directory(library, "library", &id)?;
    let _guard = files::lock(library)?;
    if files::directory(&path, false)? {
        return Bundle::read(&path, &id)?.verify(&path);
    }
    if ids(library, "library")?.len() >= MAX_PACKAGES {
        return Err(invalid());
    }
    files::directory(&root(library, "library"), true)?;
    let tmp = staging(library)?;
    b.stage_copy(tmp.path(), copy)?;
    b.verify(tmp.path())?;
    if files::directory(&path, false)? {
        return Err(ErrorKind::AlreadyExists.into());
    }
    fs::rename(tmp.path(), path)
}

fn remember_catalog(
    game: &Path,
    library: &Path,
    data: &mut Snapshot,
    saved: &[SavedInstall],
) -> io::Result<()> {
    for p in &data.installed {
        if p.status != Status::Installed
            || crate::package::is_package(&p.id)
            || !p.conflicts.is_empty()
            || !matches!(
                p.kind,
                Kind::FrameLab | Kind::Hook | Kind::Hook60 | Kind::Shader
            )
            || data
                .library
                .iter()
                .any(|q| q.id == p.id && q.status != Status::Incomplete)
        {
            continue;
        }
        let r = catalog::find(&p.id)?;
        let _guard = files::lock(library)?;
        for &f in &r.files {
            files::check(&game.join(f.0), f)?
        }
        crate::library::save_manual(game, library, r)?;
        if let Some(copy) = data.library.iter_mut().find(|q| q.id == p.id) {
            copy.status = Status::Ready;
        }
    }
    if saved
        .iter()
        .any(|s| !data.library.iter().any(|q| q.id == s.package.id))
    {
        install::cache_moves(game, library)?;
    }
    Ok(())
}

fn record(game: &Path, library: &Path, b: Bundle, copy: bool) -> io::Result<Package> {
    let mut p = b.describe()?;
    let dir = directory(library, "library", &p.id)?;
    if copy && !files::directory(&dir, false)? {
        remember(library, &b, |_, part, dest| {
            part.copy(files::read(&game.join(&part.target))?, dest, &|| true)
        })?;
    }
    let stored = Bundle::read(&dir, &p.id)?;
    if stored.parts != b.parts || !verified_display(&stored, &dir) {
        return Err(invalid());
    }
    p.status = Status::Installed;
    if b.skin() {
        let target = &b.parts[0].target;
        let available = match originals::find(game, library, target)? {
            Some(original) => !copy || originals::save(game, library, target, &original).is_ok(),
            None => false,
        };
        if !available {
            p.conflicts.push(target.clone());
        }
    }
    Ok(p)
}

fn claimed(p: &Package, target: &str) -> bool {
    p.files.iter().any(|f| f.eq_ignore_ascii_case(target))
}

fn show_external(data: &mut Snapshot, p: Package) {
    // Remove only loose per-file observations superseded by this verified
    // bundle. A different edition which uses the same slot remains visible.
    data.installed
        .retain(|q| !q.files.iter().all(|path| claimed(&p, path)));
    data.installed.push(p);
}

/// Reconcile an already scanned snapshot. Never infer ownership of an active
/// deployment from a name, and never adopt files during recovery.
pub fn refresh(
    game: &Path,
    library: &Path,
    data: &mut Snapshot,
    saved: &[SavedInstall],
    mode: Discovery,
) -> io::Result<()> {
    files::separate(game, library)?;
    if data.pending {
        return Ok(());
    }
    let copy = mode != Discovery::Current;
    if mode == Discovery::Rescan
        && let Ok(mut seen) = SEEN.lock()
    {
        seen.retain(|p, _| !p.starts_with(game) && !p.starts_with(library));
    }
    if copy {
        remember_catalog(game, library, data, saved)?
    }
    let active: BTreeSet<_> = data
        .library
        .iter()
        .filter(|p| p.status == Status::Active)
        .chain(
            data.installed
                .iter()
                .filter(|p| crate::package::is_package(&p.id)),
        )
        .flat_map(|p| p.files.iter().map(|f| f.to_ascii_lowercase()))
        .collect();
    let loose: Vec<_> = data
        .installed
        .iter()
        .filter(|p| p.kind == Kind::Unknown)
        .flat_map(|p| p.files.iter())
        .filter(|path| path.starts_with("Binaries/Retail/") && path.ends_with(".asi"))
        .cloned()
        .collect();
    for target in loose {
        if active.contains(&target.to_ascii_lowercase()) {
            continue;
        }
        let Ok(b) = input::bundle_from_game(game, &target) else {
            continue;
        };
        if b.parts
            .iter()
            .any(|f| active.contains(&f.target.to_ascii_lowercase()))
        {
            continue;
        }
        match record(game, library, b, copy) {
            Ok(p) => show_external(data, p),
            Err(e) if !copy && e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    let mut verified = Verified::open(game, library)?;
    for (i, &(target, _, sha)) in stock::assets().iter().enumerate() {
        if active.contains(&target.to_ascii_lowercase()) {
            continue;
        }
        let path = game.join(target);
        let Some(meta) = files::regular(&path)? else {
            continue;
        };
        if verified.original(game, i, &path, &meta, mode)? {
            // The installed Steam version may differ from a static recipe.
            // Suppress only an unowned observation, never a recognized mod.
            data.installed.retain(|p| {
                !(p.id.is_empty()
                    && p.kind == Kind::Unknown
                    && p.status == Status::Changed
                    && claimed(p, target))
            });
            continue;
        }
        // A missing stock resource is not a custom costume. Keep malformed
        // or out-of-scope packages visible without giving them a write path.
        let result = input::bundle_from_game(game, target);
        if let Ok(b) = result {
            if b.parts[0].sha == sha {
                continue;
            }
            match record(game, library, b, copy) {
                Ok(p) => {
                    show_external(data, p);
                    continue;
                }
                Err(e) if !copy && e.kind() == ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
        if !data.installed.iter().any(|q| claimed(q, target)) {
            data.installed.push(Package {
                id: String::new(),
                kind: Kind::Unknown,
                status: Status::Changed,
                files: vec![target.to_owned()],
                name: target.trim_start_matches("Asset/").into(),
                size: meta.len(),
                sha256: String::new(),
                conflicts: vec![],
                online: Default::default(),
                compatibility_note: String::new(),
                naming: Default::default(),
                attribution: Default::default(),
                requires: vec![],
                runtimes: vec![],
                import_key: String::new(),
                loader: None,
            });
        }
    }
    if copy {
        // A missing cache may cost another scan, but cannot block recovery.
        let _ = verified.save(library);
    }
    for item in &mut data.library {
        if item.status != Status::Ready {
            continue;
        }
        for target in &item.files {
            if data
                .installed
                .iter()
                .any(|q| q.id != item.id && claimed(q, target))
                && !item
                    .conflicts
                    .iter()
                    .any(|f| f.eq_ignore_ascii_case(target))
            {
                item.conflicts.push(target.to_owned());
            }
        }
    }
    Ok(())
}
