//! Persistent installations. A completed transaction is a record of what was
//! published, never a request to reinstall files that disappeared afterwards.
use crate::{Package, Snapshot, Status, catalog, custom, files, install, package};
use std::{
    fs,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
};

// Like requires/ and conflict/, this diagnostic is never used as a path.
// Each inventory already validates its own library format. Keep that
// result independent from the state of the game's files and the journal.
const COPY_UNAVAILABLE: &str = "library/unavailable";

pub(crate) fn missing_copy(p: &mut Package) {
    p.status = Status::Changed;
    p.conflicts.push(COPY_UNAVAILABLE.into());
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Slot {
    path: String,
    size: u64,
    sha: String,
    original: Option<(catalog::File, PathBuf)>,
}

impl Slot {
    pub(crate) fn new(
        path: &str,
        size: u64,
        sha: &str,
        original: Option<(catalog::File, PathBuf)>,
    ) -> Self {
        Self {
            path: path.into(),
            size,
            sha: sha.into(),
            original,
        }
    }

    fn observe(&self, game: &Path) -> io::Result<Observed> {
        let path = game.join(&self.path);
        let Some(meta) = files::regular(&path)? else {
            return Ok(Observed::Missing);
        };
        let (size, sha) = files::measure(
            &mut files::read(&path)?,
            meta.len().min(512 << 20),
            &mut io::sink(),
        )?;
        Ok(if size == self.size && sha == self.sha {
            Observed::Installed
        } else if self
            .original
            .as_ref()
            .is_some_and(|(b, _)| size == b.1 && sha == b.2)
        {
            Observed::Original
        } else {
            Observed::Other(sha)
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Tracked {
    dir: PathBuf,
    slots: Vec<Slot>,
}

impl Tracked {
    pub(crate) fn new(dir: PathBuf, slots: Vec<Slot>) -> io::Result<Self> {
        if slots.is_empty() || files::regular(&dir.join("restoring"))?.is_some() {
            return Err(files::invalid());
        }
        Ok(Self { dir, slots })
    }

    // Only retire the receipt. Keep the library, original backups and the
    // transaction evidence. Never walk or delete a directory in the game.
    fn retire(&self, lib: &Path, id: &str) -> io::Result<()> {
        let past = lib.join("backups");
        files::directory(&past, true)?;
        let archive = tempfile::Builder::new()
            .prefix("external-")
            .tempdir_in(past)?
            .keep();
        fs::rename(&self.dir, archive.join(id))
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Observed {
    Installed,
    Missing,
    Original,
    Other(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Problem {
    id: String,
    library_missing: bool,
    // Interrupted or unreadable receipts can only use explicit recovery.
    installation: Option<Tracked>,
    observed: Vec<Observed>,
}

impl Problem {
    fn inspect(game: &Path, lib: &Path, package: &Package) -> io::Result<Option<Self>> {
        let id = &package.id;
        let dir = if package::is_package(id) {
            package::folder(lib, "sessions", id)?
        } else if custom::is_custom(id) {
            custom::directory(lib, "sessions", id)?
        } else {
            install::session(lib, catalog::find(id)?)
        };
        if !files::directory(&dir, false)? {
            return Ok(None);
        }
        let installation = if package::is_package(id) {
            package::tracked(game, lib, id)
        } else if custom::is_custom(id) {
            custom::tracked(game, lib, id)
        } else {
            install::tracked(game, lib, id)
        }
        .ok();
        let observed = installation
            .iter()
            .flat_map(|t| &t.slots)
            .map(|s| s.observe(game))
            .collect::<io::Result<_>>()?;
        Ok(Some(Self {
            id: id.into(),
            library_missing: package.conflicts.iter().any(|v| v == COPY_UNAVAILABLE),
            installation,
            observed,
        }))
    }

    fn slots(&self) -> impl Iterator<Item = (&Slot, &Observed)> {
        self.installation
            .iter()
            .flat_map(|t| &t.slots)
            .zip(&self.observed)
    }

    fn already_removed(&self) -> bool {
        self.installation.is_some()
            && self.slots().all(|(s, observed)| {
                *observed == Observed::Original
                    || (*observed == Observed::Missing && s.original.is_none())
            })
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    /// The library copy is absent, incomplete or could not be verified.
    /// A valid installation receipt still permits a confirmed rollback.
    pub fn library_missing(&self) -> bool {
        self.library_missing
    }

    pub fn files_intact(&self) -> bool {
        self.installation.is_some() && self.observed.iter().all(|v| *v == Observed::Installed)
    }

    pub fn missing(&self) -> impl Iterator<Item = &str> {
        self.slots()
            .filter(|(_, v)| **v == Observed::Missing)
            .map(|(s, _)| s.path.as_str())
    }

    pub fn changed(&self) -> impl Iterator<Item = &str> {
        self.slots()
            .filter(|(_, v)| matches!(v, Observed::Other(_)))
            .map(|(s, _)| s.path.as_str())
    }

    pub fn restored(&self) -> impl Iterator<Item = &str> {
        self.slots()
            .filter(|(_, v)| **v == Observed::Original)
            .map(|(s, _)| s.path.as_str())
    }

    fn resolve(&self, game: &Path, lib: &Path, idle: &impl Fn() -> bool) -> io::Result<()> {
        let id = self.id();
        if self.changed().next().is_some() {
            // The previous package no longer owns these paths. Keep every
            // existing file, including sidecars. Restore only absent bases.
            for (s, v) in self.slots() {
                if *v == Observed::Missing
                    && let Some((base, saved)) = &s.original
                {
                    let path = game.join(&s.path);
                    files::copy_new_when(files::read(saved)?, &path, *base, idle)?;
                    files::check(&path, *base)?;
                }
            }
            if !idle() {
                return Err(ErrorKind::WouldBlock.into());
            }
            return self
                .installation
                .as_ref()
                .ok_or_else(files::invalid)?
                .retire(lib, id);
        }
        if package::is_package(id) {
            package::restore(game, lib, id, idle, true)
        } else if custom::is_custom(id) {
            custom::restore(game, lib, id, idle, true)
        } else {
            install::restore(game, lib, catalog::find(id)?, idle, true)
        }
    }
}

fn scan(game: &Path, lib: &Path) -> io::Result<Snapshot> {
    let mut data = crate::scan(game, lib)?;
    custom::merge(game, lib, &mut data)?;
    package::merge(game, lib, &mut data)?;
    Ok(data)
}

/// Scanning never writes to the game. A missing file by itself is not proof
/// of removal: all additions must be gone and every replacement reverted.
pub fn inventory(
    game: &Path,
    lib: &Path,
    idle: impl Fn() -> bool,
) -> io::Result<(Snapshot, Vec<Problem>)> {
    let mut data = scan(game, lib)?;
    let mut problems = Vec::new();
    if data.pending {
        let _lock = files::lock(lib)?;
        let mut retired = false;
        for p in data.library.iter().filter(|p| p.status == Status::Changed) {
            let Some(problem) = Problem::inspect(game, lib, p)? else {
                continue;
            };
            if problem.already_removed() && idle() {
                problem
                    .installation
                    .as_ref()
                    .ok_or_else(files::invalid)?
                    .retire(lib, &p.id)?;
                retired = true;
            } else {
                problems.push(problem);
            }
        }
        if retired {
            data = scan(game, lib)?;
        }
        // A verified, still-installed ASI is already shown on the affected
        // package. Never hide a different file which now occupies that path.
        data.installed.retain(|p| {
            !(p.id.is_empty()
                && p.files.len() == 1
                && problems.iter().any(|issue| {
                    issue.slots().any(|(slot, observed)| {
                        *observed == Observed::Installed
                            && slot.path.eq_ignore_ascii_case(&p.files[0])
                            && slot.sha == p.sha256
                    })
                }))
        });
        // A missing library copy is not a game-file conflict. Expose it
        // solely through the corresponding reviewed problem.
        for item in &mut data.library {
            item.conflicts.retain(|v| v != COPY_UNAVAILABLE);
        }
    }
    Ok((data, problems))
}

/// Use only the affected installations from the confirmation dialog. A
/// second edit, a different installation, or a stale dialog requires rescan.
pub fn repair(
    game: &Path,
    lib: &Path,
    reviewed: &[Problem],
    idle: impl Fn() -> bool,
) -> io::Result<()> {
    files::separate(game, lib)?;
    let _lock = files::lock(lib)?;
    let current = scan(game, lib)?;
    for problem in reviewed {
        if !idle() {
            return Err(ErrorKind::WouldBlock.into());
        }
        let package = current
            .library
            .iter()
            .find(|p| p.id == problem.id && p.status == Status::Changed)
            .ok_or_else(|| io::Error::new(ErrorKind::InvalidData, "different-set"))?;
        if Problem::inspect(game, lib, package)?.as_ref() != Some(problem) {
            return Err(io::Error::new(ErrorKind::InvalidData, "different-set"));
        }
    }
    for problem in reviewed {
        if !idle() {
            return Err(ErrorKind::WouldBlock.into());
        }
        problem.resolve(game, lib, &idle)?;
    }
    Ok(())
}
