//! Explicit switch from a known older loader. Recover the exact file instead
//! of replacing an unknown DLL or treating a user-owned INI as our own.
use crate::{
    catalog::{self, BUNDLED, File, LOADER},
    files::{self, invalid},
    install,
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, ErrorKind, Read},
    path::{Path, PathBuf},
};

const TARGET: &str = "Binaries/Retail/dinput8.ini";
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Prior {
    version: u8,
    game: String,
    sha: String,
    had_binding: bool,
}

fn folder(lib: &Path) -> PathBuf {
    lib.join("backups").join("previous-loader")
}

pub fn has_backup(lib: &Path) -> io::Result<bool> {
    files::directory(&folder(lib), false)
}

fn original(s: &str) -> io::Result<File> {
    catalog::all()
        .iter()
        .filter_map(|r| r.loader)
        .find(|f| f.2 == s && *f != BUNDLED)
        .ok_or_else(invalid)
}

fn read(game: &Path, dir: &Path, name: &str) -> io::Result<Prior> {
    let mut blob = Vec::new();
    files::read(&dir.join(name))?
        .take(16385)
        .read_to_end(&mut blob)?;
    if blob.len() > 16384 {
        return Err(invalid());
    }
    let prior: Prior = serde_json::from_slice(&install::unseal(&blob)?).map_err(|_| invalid())?;
    if prior.version != 1 || prior.game != install::identity(game)? {
        return Err(invalid());
    }
    files::check(&dir.join("original.bin"), original(&prior.sha)?)?;
    Ok(prior)
}

fn previous(game: &Path, dir: &Path) -> io::Result<Prior> {
    read(game, dir, "receipt").or_else(|_| read(game, dir, "rollback-proof"))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    Missing,
    Bundled,
    Legacy,
    Foreign,
    Replaced,
    Interrupted,
}

pub fn state(game: &Path, lib: &Path) -> io::Result<State> {
    files::separate(game, lib)?;
    let dir = folder(lib);
    let known = install::loader(game);
    if files::directory(&dir, false)? {
        return Ok(
            if known.is_ok_and(|f| f == Some(BUNDLED)) && previous(game, &dir).is_ok() {
                State::Replaced
            } else {
                State::Interrupted
            },
        );
    }
    Ok(match known {
        Ok(None) => State::Missing,
        Ok(Some(BUNDLED)) => State::Bundled,
        Ok(Some(_)) => State::Legacy,
        Err(e) if e.kind() == ErrorKind::InvalidData => State::Foreign,
        Err(e) => return Err(e),
    })
}

/// A missing hub loader and an external replacement require different
/// confirmations. Recovery must never swap a live loader under a working mod.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Change {
    Missing,
    Replaced(String),
}

pub fn review(game: &Path, lib: &Path) -> io::Result<Change> {
    files::separate(game, lib)?;
    let dir = folder(lib);
    previous(game, &dir)?;
    let target = game.join(LOADER);
    if files::regular(&target)?.is_none() {
        return Ok(Change::Missing);
    }
    let (_, hash) = files::measure(&mut files::read(&target)?, 64 << 20, &mut io::sink())?;
    if hash == BUNDLED.2 {
        return Err(io::Error::new(ErrorKind::InvalidData, "different-set"));
    }
    Ok(Change::Replaced(hash))
}

/// Recreate only a verified missing hub loader, or keep the manual change
/// and archive the previous loader's receipt without touching game files.
pub fn reconcile(
    game: &Path,
    lib: &Path,
    source: &Path,
    change: &Change,
    idle: impl Fn() -> bool,
) -> io::Result<()> {
    files::separate(game, lib)?;
    let _guard = files::lock(lib)?;
    if !idle() {
        return Err(ErrorKind::WouldBlock.into());
    }
    if &review(game, lib)? != change {
        return Err(io::Error::new(ErrorKind::InvalidData, "different-set"));
    }
    match change {
        Change::Missing => {
            let path = game.join(LOADER);
            files::copy_new_when(files::read(source)?, &path, BUNDLED, &idle)?;
            files::check(&path, BUNDLED)
        }
        Change::Replaced(_) => archive(&folder(lib)),
    }
}

fn archive(dir: &Path) -> io::Result<()> {
    let saved = tempfile::Builder::new()
        .prefix("returned-loader-")
        .tempdir_in(dir.parent().ok_or_else(invalid)?)?
        .keep();
    fs::rename(dir, saved.join("original"))
}

pub fn needs_disconnect(game: &Path, lib: &Path) -> io::Result<bool> {
    files::separate(game, lib)?;
    Ok(!previous(game, &folder(lib))?.had_binding && files::regular(&game.join(TARGET))?.is_some())
}

fn guard(game: &Path, lib: &Path, idle: &impl Fn() -> bool) -> io::Result<fs::File> {
    files::separate(game, lib)?;
    let lock = files::lock(lib)?;
    if !idle()
        || crate::has_session(lib)?
        || crate::custom::has_session(lib)?
        || crate::package::has_session(lib)?
    {
        return Err(ErrorKind::WouldBlock.into());
    }
    Ok(lock)
}

pub fn use_bundled(
    game: &Path,
    lib: &Path,
    source: &Path,
    idle: impl Fn() -> bool,
) -> io::Result<()> {
    let _guard = guard(game, lib, &idle)?;
    if state(game, lib)? != State::Legacy {
        return Err(invalid());
    }
    files::check(source, BUNDLED)?;
    let old = install::loader(game)?.ok_or_else(invalid)?;
    original(old.2)?;
    let dir = folder(lib);
    let base = dir.parent().ok_or_else(invalid)?;
    files::directory(base, true)?;
    let tmp = tempfile::Builder::new()
        .prefix("staging-loader-")
        .tempdir_in(base)?;
    let target = game.join(LOADER);
    files::copy_new(files::read(&target)?, &tmp.path().join("original.bin"), old)?;
    let prior = Prior {
        version: 1,
        game: install::identity(game)?,
        sha: old.2.to_string(),
        had_binding: files::regular(&game.join(TARGET))?.is_some(),
    };
    let raw = serde_json::to_vec(&prior).map_err(io::Error::other)?;
    for name in ["receipt", "rollback-proof"] {
        files::bytes_new(&tmp.path().join(name), &install::seal(&raw)?)?;
    }
    if !idle() || files::directory(&dir, false)? {
        return Err(ErrorKind::WouldBlock.into());
    }
    fs::rename(tmp.path(), &dir)?;
    install::replace_checked(&target, old, source, BUNDLED, &idle)
}

pub fn restore(game: &Path, lib: &Path, idle: impl Fn() -> bool) -> io::Result<()> {
    let _guard = guard(game, lib, &idle)?;
    let dir = folder(lib);
    let prior = previous(game, &dir)?;
    if !prior.had_binding && files::regular(&game.join(TARGET))?.is_some() {
        return Err(ErrorKind::WouldBlock.into());
    }
    let old = original(&prior.sha)?;
    let target = game.join(LOADER);
    let src = dir.join("original.bin");
    match install::loader(game)? {
        Some(BUNDLED) => install::replace_checked(&target, BUNDLED, &src, old, &idle)?,
        Some(f) if f == old => (),
        None => files::copy_new_when(files::read(&src)?, &target, old, &idle)?,
        _ => return Err(invalid()),
    }
    files::check(&target, old)?;
    archive(&dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn never_replace_an_unrecognized_loader() {
        let t = tempfile::tempdir().unwrap();
        let game = t.path().join("game");
        let lib = t.path().join("library");
        fs::create_dir_all(game.join(catalog::RETAIL)).unwrap();
        let dll = game.join(LOADER);
        assert_eq!(state(&game, &lib).unwrap(), State::Missing);
        fs::write(&dll, b"mine").unwrap();
        assert_eq!(state(&game, &lib).unwrap(), State::Foreign);
        assert!(use_bundled(&game, &lib, &dll, || true).is_err());
        assert!(restore(&game, &lib, || true).is_err());
        assert_eq!(fs::read(dll).unwrap(), b"mine");
    }
}
