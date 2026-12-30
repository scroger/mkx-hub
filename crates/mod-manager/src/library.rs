//! SQLite indexes the local library. A row is never permission to copy a
//! file into the game. Descriptions and content are checked independently.
use crate::{
    Package, Status,
    catalog::{self, File as Expected, Recipe},
    files::{self, invalid},
    source::Source,
};
#[cfg(windows)]
use mkx_archive as _;
use rusqlite::{Connection, OpenFlags, params};
use serde::Serialize;
use std::{
    fs,
    io::{self, ErrorKind, Read},
    path::{Path, PathBuf},
    time::Duration,
};

const APP_ID: i64 = 0x4d4b584d;
const INDEX_FILES: [&str; 4] = ["mods.db", "mods.db-wal", "mods.db-shm", "mods.db-journal"];

fn index(library: &Path) -> io::Result<Connection> {
    for name in INDEX_FILES {
        let path = library.join(name);
        if files::regular(&path)?.is_some() {
            files::read(&path)?;
        }
    }
    let path = library.join("mods.db");
    let new = !path.exists();
    let db = Connection::open_with_flags(
        &path,
        OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_NOFOLLOW
            | OpenFlags::SQLITE_OPEN_CREATE,
    )
    .map_err(io::Error::other)?;
    db.busy_timeout(Duration::from_secs(2))
        .map_err(io::Error::other)?;
    db.execute_batch("PRAGMA trusted_schema=OFF;PRAGMA foreign_keys=ON;")
        .map_err(io::Error::other)?;
    let id: i64 = db
        .query_row("PRAGMA application_id", [], |row| row.get(0))
        .map_err(io::Error::other)?;
    let version: i64 = db
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(io::Error::other)?;
    if new {
        db.execute_batch("BEGIN IMMEDIATE;
             CREATE TABLE packages(id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, loader_sha256 TEXT) STRICT;
             CREATE TABLE targets(id TEXT NOT NULL REFERENCES packages(id) ON DELETE CASCADE,
                 relative_path TEXT NOT NULL,size INTEGER NOT NULL,sha256 TEXT NOT NULL,
                 PRIMARY KEY(id,relative_path)) STRICT;
             PRAGMA user_version=1;").map_err(io::Error::other)?;
        db.pragma_update(None, "application_id", APP_ID)
            .map_err(io::Error::other)?;
        db.execute_batch("COMMIT").map_err(io::Error::other)?;
    } else if id != APP_ID || version != 1 {
        return Err(invalid());
    }
    db.execute_batch("PRAGMA journal_mode=WAL")
        .map_err(io::Error::other)?;
    Ok(db)
}

#[derive(Serialize)]
struct Manifest<'a> {
    version: u8,
    id: &'a str,
    files: Vec<(String, u64, &'a str)>,
    loader: Option<&'a str>,
}

fn description(recipe: &Recipe, loader: Option<Expected>) -> io::Result<Vec<u8>> {
    let v = Manifest {
        version: 1,
        id: recipe.id,
        files: recipe
            .files
            .iter()
            .filter(|&&f| !recipe.dependency(f))
            .map(|&f| (recipe.raw(f), f.1, f.2))
            .collect(),
        loader: loader.map(|f| f.2),
    };
    serde_json::to_vec_pretty(&v).map_err(io::Error::other)
}

pub(super) fn folder(library: &Path, recipe: &Recipe) -> PathBuf {
    library.join("library").join(recipe.id)
}

pub(super) fn payload(library: &Path, recipe: &Recipe, file: Expected) -> PathBuf {
    let source = if recipe.dependency(file) {
        catalog::find("raiden-red").expect("known dependency")
    } else {
        recipe
    };
    folder(library, source).join("files").join(source.raw(file))
}

fn loader_path(library: &Path, loader: Expected) -> PathBuf {
    library.join("loaders").join(format!("{}.dll", loader.2))
}

// A previous version could leave the two descriptors but lose some
// payloads. Treat only *absent* files as repairable. A modified file,
// unknown descriptor, broken dependency or link still fails verification.
fn inspect(library: &Path, recipe: &Recipe) -> io::Result<(Package, Vec<Expected>)> {
    let mut missing = Vec::new();
    let mut raw = Vec::new();
    files::read(&folder(library, recipe).join("manifest.json"))?
        .take(64 * 1024)
        .read_to_end(&mut raw)?;
    let mut package = recipe.package(Status::Ready);
    if raw == description(recipe, None)? {
        package.loader = None;
    } else if let Some(old) = recipe.legacy_replay()
        && raw == description(&old, None)?
    {
        return Err(io::Error::new(ErrorKind::InvalidData, "frame-ini-missing"));
    } else if let Some(loader) = recipe.loader
        && raw == description(recipe, Some(loader))?
    {
        files::check(&loader_path(library, loader), loader)?;
    } else {
        return Err(invalid());
    }
    for &file in &recipe.files {
        if !recipe.dependency(file) {
            let path = payload(library, recipe, file);
            if files::regular(&path)?.is_none() {
                missing.push(file);
            } else {
                files::check(&path, file)?;
            }
        }
    }
    if !missing.is_empty() {
        package.status = Status::Incomplete;
        let dir = folder(library, recipe);
        if files::regular(&dir.join("mkxmod.json"))?.is_some() {
            crate::package::portable::check(&dir, &recipe.portable()?, &mut Vec::new())?;
        }
    }
    Ok((package, missing))
}

pub(super) fn inspect_copy(library: &Path, recipe: &Recipe) -> io::Result<Package> {
    inspect(library, recipe).map(|(p, _)| p)
}

pub(super) fn verify(library: &Path, recipe: &Recipe) -> io::Result<Package> {
    let package = inspect_copy(library, recipe)?;
    if package.status == Status::Incomplete {
        return Err(ErrorKind::NotFound.into());
    }
    Ok(package)
}

/// Caller holds the library lock and has checked every file in the game.
/// Repair only missing leaves of this exact copy, never replace an existing
/// file and never use a backup of another version with the same game path.
pub(super) fn save_manual(game: &Path, library: &Path, r: &Recipe) -> io::Result<()> {
    if files::directory(&folder(library, r), false)? {
        let (_, missing) = inspect(library, r)?;
        for f in missing {
            files::copy_new(files::read(&game.join(f.0))?, &payload(library, r, f), f)?;
        }
    }
    // store verifies existing copies again before indexing them.
    store(library, &[(r, None)], |f, dest| {
        files::copy_new(files::read(&game.join(f.0))?, dest, f)
    })
}

fn record(tx: &Connection, r: &Recipe, loader: Option<Expected>) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT OR REPLACE INTO packages(id,name,loader_sha256) VALUES (?1,?2,?3)",
        params![r.id, r.name, loader.map(|l| l.2)],
    )?;
    for &f in &r.files {
        let final_file = r.installed(f);
        tx.execute(
            "INSERT INTO targets(id,relative_path,size,sha256) VALUES (?1,?2,?3,?4)",
            params![r.id, f.0, final_file.1 as i64, final_file.2],
        )?;
    }
    Ok(())
}

pub(super) fn store(
    library: &Path,
    recipes: &[(&Recipe, Option<Expected>)],
    mut extract: impl FnMut(Expected, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let base = library.join("library");
    files::directory(&base, true)?;
    let mut db = index(library)?;
    let tx = db.transaction().map_err(io::Error::other)?;
    let mut staged = vec![];
    for &(r, loader) in recipes {
        let dest = folder(library, r);
        let upgrade = if files::directory(&dest, false)?
            && let Some(old) = r.legacy_replay()
        {
            verify(library, &old).is_ok() && !crate::install::in_use(library, r)?
        } else {
            false
        };
        if !upgrade && files::directory(&dest, false)? {
            let item = verify(library, r)?;
            record(&tx, r, r.loader.filter(|_| item.loader.is_some())).map_err(io::Error::other)?;
            continue;
        }
        let tmp = tempfile::Builder::new()
            .prefix("import-")
            .tempdir_in(&base)?;
        for &f in &r.files {
            if !r.dependency(f) {
                extract(f, &tmp.path().join("files").join(r.raw(f)))?;
            }
        }
        if let Some(loader) = loader {
            let path = loader_path(library, loader);
            if files::regular(&path)?.is_none() {
                extract(loader, &path)?;
            }
            files::check(&path, loader)?;
        }
        files::bytes_new(&tmp.path().join("manifest.json"), &description(r, loader)?)?;
        crate::package::portable::write(tmp.path(), &r.portable()?)?;
        staged.push((tmp, dest, upgrade, r));
        record(&tx, r, loader).map_err(io::Error::other)?;
    }
    // A power loss can leave a verified package outside the index. The next
    // inventory discovers it by its catalog directory and does not activate it.
    for (tmp, dest, upgrade, r) in staged {
        if upgrade {
            let old = r.legacy_replay().ok_or_else(invalid)?;
            verify(library, &old)?;
            let backup = library.join("backups");
            files::directory(&backup, true)?;
            let saved = tempfile::Builder::new()
                .prefix("previous-replay-")
                .tempdir_in(backup)?
                .keep()
                .join(r.id);
            fs::rename(&dest, &saved)?;
            if let Err(e) = fs::rename(tmp.path(), &dest) {
                if !dest.try_exists()? {
                    fs::rename(saved, &dest)?;
                }
                return Err(e);
            }
        } else {
            if files::directory(&dest, false)? {
                return Err(ErrorKind::AlreadyExists.into());
            }
            fs::rename(tmp.path(), dest)?;
        }
    }
    tx.commit().map_err(io::Error::other)
}

pub fn import_zip(archive: &Path, library: &Path) -> io::Result<Vec<Package>> {
    import_source(Source::open(archive)?, library)
}

/// Reopen after confirmation, compare the exact package list and extract
/// from the same handle. An exchanged archive cannot change the approved set.
pub fn import_reviewed(
    archive: &Path,
    library: &Path,
    expected: &[Package],
) -> io::Result<Vec<Package>> {
    let source = Source::open(archive)?;
    if source.packages() != expected {
        return Err(ErrorKind::InvalidData.into());
    }
    import_source(source, library)
}

fn import_source(mut source: Source, library: &Path) -> io::Result<Vec<Package>> {
    let _guard = files::lock(library)?;
    let recipes: Vec<_> = source
        .recipes
        .iter()
        .map(|&r| (r, r.loader.filter(|f| source.contains(*f))))
        .collect();
    store(library, &recipes, |f, target| source.extract(f, target))?;
    recipes.iter().map(|(r, _)| verify(library, r)).collect()
}

/// Delete only a verified, inactive package. Shared loaders, dependencies
/// and backups live outside the package and are never part of this list.
pub fn remove(library: &Path, id: &str) -> io::Result<()> {
    let r = catalog::find(id)?;
    let _guard = files::lock(library)?;
    if crate::install::in_use(library, r)? {
        return Err(ErrorKind::WouldBlock.into());
    }
    let (_, absent) = inspect(library, r)?;
    let mut db = index(library)?;
    let tx = db.transaction().map_err(io::Error::other)?;
    tx.execute("DELETE FROM packages WHERE id=?1", [id])
        .map_err(io::Error::other)?;
    let mut expected = Vec::with_capacity(r.files.len() + 2);
    let mut missing = Vec::new();
    for &file in &r.files {
        if !r.dependency(file) {
            let relative = Path::new("files").join(r.raw(file));
            if absent.contains(&file) {
                missing.push(relative);
            } else {
                expected.push(relative);
            }
        }
    }
    let dir = folder(library, r);
    // Older catalog copies predate the portable manifest.
    if files::regular(&dir.join("mkxmod.json"))?.is_some() {
        crate::package::portable::check(&dir, &r.portable()?, &mut expected)?;
    }
    expected.push("manifest.json".into());
    // A previous manual install may still have a recovery receipt. Never
    // re-import that old copy on the next scan after explicit deletion.
    crate::purge::catalog_copy(&dir, &expected, &missing, || {
        let dismissed = library.join("dismissed").join(r.id);
        if files::regular(&dismissed)?.is_none() {
            files::directory(dismissed.parent().ok_or_else(invalid)?, true)?;
            files::bytes_new(&dismissed, b"1")?;
        }
        Ok(())
    })?;
    tx.commit().map_err(io::Error::other)
}

/// Rebuild only on explicit request. Unknown/corrupt indexes are preserved.
pub fn rebuild(library: &Path) -> io::Result<()> {
    let _guard = files::lock(library)?;
    let mut items = vec![];
    for r in catalog::all() {
        if files::directory(&folder(library, r), false)? {
            let p = verify(library, r)?;
            items.push((r, r.loader.filter(|_| p.loader.is_some())));
        }
    }
    let mut existing = Vec::new();
    for name in INDEX_FILES {
        let path = library.join(name);
        if files::regular(&path)?.is_some() {
            files::read(&path)?;
            existing.push((path, name));
        }
    }
    if !existing.is_empty() {
        let saved = tempfile::Builder::new()
            .prefix("index-backup-")
            .tempdir_in(library)?
            .keep();
        for (path, name) in existing {
            fs::rename(path, saved.join(name))?;
        }
    }
    store(library, &items, |_, _| Err(invalid()))
}
