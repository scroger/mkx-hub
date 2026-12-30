//! User-supplied packages are isolated from the built-in catalog. Import is
//! never authorization to run code. A host must show the exact contents and an
//! unverified-code warning before enabling a custom ASI.
use crate::{
    CodeFile, Kind, Package, Snapshot, Status, catalog,
    files::{self, invalid},
    install,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    io::{self, ErrorKind, Read},
    path::{Path, PathBuf},
};

#[path = "custom_asset.rs"]
mod asset;
#[path = "discovery.rs"]
mod discovery;
#[path = "custom_input.rs"]
mod input;
#[path = "package.rs"]
pub mod package;
#[path = "custom_session.rs"]
mod session;
pub use discovery::{Discovery, refresh};
pub(crate) use session::{restore, tracked};
#[cfg(test)]
#[path = "reconcile_tests.rs"]
mod reconcile_tests;
#[cfg(test)]
#[path = "custom_tests.rs"]
mod tests;

pub use asset::{asset_error, check_asset};
pub use session::{active_code, disable, disable_external, enable, recover, restore_all};

const MAX_FILE: u64 = 512 << 20;
const MAX_INI: u64 = 1 << 20;
const MAX_PACKAGES: usize = 256;

// Older library copies use numbered files. Select one layout for the whole
// copy, never from the editable mkxmod.json or by falling back per file.
#[derive(Clone, Copy)]
enum Layout {
    Indexed,
    Files,
}

impl Layout {
    fn read(dir: &Path) -> io::Result<Self> {
        Ok(if files::directory(&dir.join("files"), false)? {
            Self::Files
        } else {
            Self::Indexed
        })
    }

    fn relative(self, index: usize, name: &str) -> PathBuf {
        match self {
            Self::Indexed => PathBuf::from(index.to_string()),
            Self::Files => Path::new("files").join(name),
        }
    }
}

fn staging_file(dir: &Path, name: &str) -> io::Result<PathBuf> {
    crate::source::normalized(name)?;
    let dest = dir.join("files").join(name);
    files::directory(dest.parent().ok_or_else(invalid)?, true)?;
    Ok(dest)
}

fn hash(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| matches!(c,b'0'..=b'9'|b'a'..=b'f'))
}

/// A custom ID commits to every target, byte count and hash in the review.
/// It is never a directory name supplied by an archive.
pub fn is_custom(id: &str) -> bool {
    id.strip_prefix("custom-").is_some_and(hash)
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Part {
    target: String,
    size: u64,
    sha: String,
}

impl Part {
    fn check(&self, path: &Path) -> io::Result<()> {
        let mut f = files::read(path)?;
        if f.metadata()?.len() != self.size
            || files::measure(&mut f, self.size, &mut io::sink())?.1 != self.sha
        {
            return Err(invalid());
        }
        Ok(())
    }

    fn stage(&self, mut input: impl Read, target: &Path) -> io::Result<tempfile::NamedTempFile> {
        let parent = target.parent().ok_or_else(invalid)?;
        if !files::directory(parent, false)? {
            return Err(ErrorKind::NotFound.into());
        }
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        let (size, digest) = files::measure(&mut input, self.size, &mut temp)?;
        if size != self.size || digest != self.sha {
            return Err(invalid());
        }
        temp.as_file().sync_all()?;
        Ok(temp)
    }

    fn publish(
        &self,
        temp: tempfile::NamedTempFile,
        target: &Path,
        idle: &impl Fn() -> bool,
    ) -> io::Result<()> {
        let parent = target.parent().ok_or_else(invalid)?;
        if !idle() {
            return Err(ErrorKind::WouldBlock.into());
        }
        if files::regular(target)?.is_some() || !files::directory(parent, false)? {
            return Err(ErrorKind::AlreadyExists.into());
        }
        temp.persist_noclobber(target).map_err(|e| e.error)?;
        self.check(target)
    }
    fn copy(&self, input: impl Read, target: &Path, idle: &impl Fn() -> bool) -> io::Result<()> {
        self.publish(self.stage(input, target)?, target, idle)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Bundle {
    version: u8,
    parts: Vec<Part>,
    /// For display only. Loader content is never published in the library.
    loader: Option<String>,
}

impl Bundle {
    fn import_key(&self) -> io::Result<String> {
        // A bundled loader is not part of a custom installation.
        let mut canonical = self.clone();
        canonical.loader = None;
        for p in &mut canonical.parts {
            p.target.make_ascii_lowercase();
        }
        canonical.parts.sort_by(|a, b| a.target.cmp(&b.target));
        canonical.id()
    }

    fn id(&self) -> io::Result<String> {
        let raw = serde_json::to_vec(self).map_err(io::Error::other)?;
        Ok(format!("custom-{}", files::digest(&Sha256::digest(raw))))
    }

    fn skin(&self) -> bool {
        self.parts[0].target.starts_with("Asset/")
    }

    fn describe(&self) -> io::Result<Package> {
        self.validate()?;
        let first = &self.parts[0];
        let name = first.target.rsplit('/').next().ok_or_else(invalid)?;
        Ok(Package {
            id: self.id()?,
            name: format!("{name} · {}", &first.sha[..8]),
            kind: if self.skin() {
                Kind::Skin
            } else {
                Kind::Unknown
            },
            status: Status::Ready,
            files: self.parts.iter().map(|f| f.target.clone()).collect(),
            conflicts: vec![],
            size: self.parts.iter().map(|f| f.size).sum(),
            sha256: first.sha.clone(),
            online: Default::default(),
            compatibility_note: String::new(),
            naming: crate::names::Naming::Automatic,
            attribution: Default::default(),
            requires: vec![],
            runtimes: package::inferred_runtimes(self.parts.iter().map(|p| p.target.as_str())),
            import_key: self.import_key()?,
            loader: self.loader.clone(),
        })
    }

    fn read(path: &Path, id: &str) -> io::Result<Self> {
        let bundle: Self = read_sealed(&path.join("manifest"))?;
        bundle.validate()?;
        if bundle.id()? != id {
            return Err(invalid());
        }
        Ok(bundle)
    }

    fn verify(&self, dir: &Path) -> io::Result<()> {
        let layout = Layout::read(dir)?;
        for (i, p) in self.parts.iter().enumerate() {
            p.check(&dir.join(layout.relative(i, &p.target)))?;
        }
        Ok(())
    }

    fn stage_copy(
        &self,
        dir: &Path,
        mut copy: impl FnMut(usize, &Part, &Path) -> io::Result<()>,
    ) -> io::Result<()> {
        self.validate()?;
        for (i, part) in self.parts.iter().enumerate() {
            let dest = staging_file(dir, &part.target)?;
            copy(i, part, &dest)?;
            if self.skin() {
                asset::layout(&dest)?;
            }
        }
        write_sealed(&dir.join("manifest"), self)?;
        package::portable::write(dir, &self.portable()?)
    }
}

fn write_sealed(path: &Path, data: &impl Serialize) -> io::Result<()> {
    let raw = serde_json::to_vec(data).map_err(io::Error::other)?;
    if raw.len() > 4096 {
        return Err(invalid());
    }
    files::bytes_new(path, &install::seal(&raw)?)
}

fn read_sealed<T: serde::de::DeserializeOwned>(path: &Path) -> io::Result<T> {
    let mut raw = Vec::new();
    files::read(path)?.take(16385).read_to_end(&mut raw)?;
    if raw.len() > 16384 {
        return Err(invalid());
    }
    serde_json::from_slice(&install::unseal(&raw).map_err(|_| invalid())?).map_err(|_| invalid())
}

fn root(library: &Path, category: &str) -> PathBuf {
    library.join("custom").join(category)
}

pub(crate) fn directory(library: &Path, category: &str, id: &str) -> io::Result<PathBuf> {
    if !is_custom(id) {
        return Err(ErrorKind::InvalidInput.into());
    }
    Ok(root(library, category).join(id))
}

fn ids(library: &Path, category: &str) -> io::Result<BTreeSet<String>> {
    let dir = root(library, category);
    let mut ids = BTreeSet::new();
    if files::directory(&dir, false)? {
        for f in fs::read_dir(dir)? {
            let item = f?;
            let id = item.file_name().into_string().map_err(|_| invalid())?;
            if !is_custom(&id)
                || !files::directory(&item.path(), false)?
                || ids.len() >= MAX_PACKAGES
            {
                return Err(invalid());
            }
            ids.insert(id);
        }
    }
    Ok(ids)
}

fn staging(library: &Path) -> io::Result<tempfile::TempDir> {
    let dir = root(library, "staging");
    files::directory(&dir, true)?;
    tempfile::Builder::new().prefix("build-").tempdir_in(dir)
}

/// Inspect a ZIP or unpacked folder. Do not reinterpret a malformed archive
/// after a failed validation. Only an unsupported recipe gets a second pass.
pub fn inspect(source: &Path) -> io::Result<Vec<Package>> {
    input::inspect(source)
}

/// Re-read and compare the complete review, including sidecars. Neither import
/// route activates a module or writes any file into the game.
pub fn import_reviewed(
    source: &Path,
    library: &Path,
    expected: &[Package],
) -> io::Result<Vec<Package>> {
    input::import_reviewed(source, library, expected)
}

/// Multiple independent resources selected in one file dialog.
pub fn inspect_files(paths: &[PathBuf]) -> io::Result<Vec<Package>> {
    input::inspect_files(paths)
}

pub fn import_files(
    paths: &[PathBuf],
    library: &Path,
    expected: &[Package],
) -> io::Result<Vec<Package>> {
    input::import_files(paths, library, expected)
}

/// Ready and active personal packages only. The catalog scan is independent.
pub fn scan(game: &Path, library: &Path) -> io::Result<Snapshot> {
    files::separate(game, library)?;
    let mut result = Snapshot::default();
    let packages = ids(library, "library")?;
    let sessions = ids(library, "sessions")?;
    let mut used = install::active_paths(library)?;
    match active_paths(library) {
        Ok(paths) => used.extend(paths),
        Err(_) => result.pending = true,
    }
    for id in packages.union(&sessions) {
        let dir = directory(library, "library", id)?;
        let bundle = Bundle::read(&dir, id);
        let mut p = match &bundle {
            Ok(b) => b.describe()?,
            Err(_) => Package {
                id: id.clone(),
                name: id.clone(),
                kind: Kind::Unknown,
                status: Status::Changed,
                files: vec!["manifest".to_owned()],
                conflicts: vec![],
                size: 0,
                sha256: String::new(),
                online: Default::default(),
                compatibility_note: String::new(),
                naming: Default::default(),
                attribution: Default::default(),
                requires: vec![],
                runtimes: vec![],
                import_key: String::new(),
                loader: None,
            },
        };
        let active = sessions.contains(id);
        let valid = bundle.as_ref().is_ok_and(|b| {
            if active {
                // A cached display digest is not evidence that a copy will
                // be available after the user confirms a rollback.
                b.verify(&dir).is_ok()
            } else {
                discovery::verified_display(b, &dir)
            }
        });
        if let Ok(b) = bundle
            && valid
        {
            if active {
                p.status = if session::complete(game, library, id, &b).is_ok() {
                    Status::Active
                } else {
                    Status::Changed
                };
            } else {
                p.conflicts = session::conflicts(game, &b, &used)?;
            }
        } else if active {
            if let Ok(description) = session::description(game, library, id) {
                p = description;
            }
            crate::reconcile::missing_copy(&mut p);
        } else {
            p.status = Status::Changed;
        }
        result.pending |= active && p.status != Status::Active;
        result.library.push(p);
    }
    Ok(result)
}

/// Extend a catalog inventory. Hide duplicate loose rows only when the exact
/// target has been verified as part of a complete, active custom session.
pub fn merge(game: &Path, library: &Path, snapshot: &mut Snapshot) -> io::Result<()> {
    let extra = scan(game, library)?;
    let active: BTreeSet<_> = extra
        .library
        .iter()
        .filter(|p| p.status == Status::Active)
        .flat_map(|p| p.files.iter().map(|s| s.to_ascii_lowercase()))
        .collect();
    snapshot.installed.retain(|p| {
        p.kind != Kind::Unknown
            || p.files.len() != 1
            || !active.contains(&p.files[0].to_ascii_lowercase())
    });
    snapshot.library.extend(extra.library);
    snapshot.pending |= extra.pending;
    Ok(())
}

pub fn has_session(library: &Path) -> io::Result<bool> {
    Ok(!ids(library, "sessions")?.is_empty())
}

pub(super) fn active_paths(library: &Path) -> io::Result<Vec<String>> {
    let mut paths = session::paths(library)?;
    paths.extend(package::active_paths(library)?);
    Ok(paths)
}

pub fn remove(library: &Path, id: &str) -> io::Result<()> {
    let dir = directory(library, "library", id)?;
    let _guard = files::lock(library)?;
    if files::directory(&directory(library, "sessions", id)?, false)? {
        return Err(ErrorKind::WouldBlock.into());
    }
    let bundle = Bundle::read(&dir, id)?;
    bundle.verify(&dir)?;
    let layout = Layout::read(&dir)?;
    let mut expected: Vec<_> = bundle
        .parts
        .iter()
        .enumerate()
        .map(|(i, part)| layout.relative(i, &part.target))
        .collect();
    if matches!(layout, Layout::Files) {
        package::portable::check(&dir, &bundle.portable()?, &mut expected)?;
    }
    expected.push("manifest".into());
    crate::purge::package(&dir, &expected)
}
