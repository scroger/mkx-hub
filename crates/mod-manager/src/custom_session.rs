//! Durable, game-bound receipts. Recovery does not trust or need the library
//! package. An existing ASI, companion or INI is never overwritten or adopted.
use super::*;
use crate::install::identity;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    game: String,
    bundle: Bundle,
    original: Option<Part>,
}

fn receipt(library: &Path, id: &str) -> io::Result<Receipt> {
    load_receipt(library, id, false)
}

/// Recover labels only from a validated receipt for this game. The files
/// cannot be declared usable without the separately verified library copy.
pub(super) fn description(game: &Path, library: &Path, id: &str) -> io::Result<Package> {
    let data = receipt(library, id)?;
    if data.game != identity(game)? {
        return Err(invalid());
    }
    data.bundle.describe()
}

fn load_receipt(library: &Path, id: &str, emergency: bool) -> io::Result<Receipt> {
    let dir = directory(library, "sessions", id)?;
    // The fallback is only for a separately confirmed restore, never for
    // declaring an active module or accepting a different installation.
    let data: Receipt = match read_sealed(&dir.join("receipt")) {
        Err(e) if emergency && matches!(e.kind(), ErrorKind::InvalidData | ErrorKind::NotFound) => {
            read_sealed(&dir.join("rollback-proof"))?
        }
        result => result?,
    };
    data.bundle.validate()?;
    if data.bundle.id()? != id || !hash(&data.game) || data.bundle.skin() != data.original.is_some()
    {
        return Err(invalid());
    }
    if let Some(base) = &data.original {
        let item = &data.bundle.parts[0];
        if base.target != item.target
            || !hash(&base.sha)
            || base.size == 0
            || base.size > MAX_FILE
            || base.sha == item.sha
        {
            return Err(invalid());
        }
    }
    Ok(data)
}

pub(super) fn paths(library: &Path) -> io::Result<Vec<String>> {
    let mut list = vec![];
    for id in ids(library, "sessions")? {
        list.extend(
            receipt(library, &id)?
                .bundle
                .parts
                .into_iter()
                .map(|p| p.target),
        );
    }
    Ok(list)
}

fn idle(check: &impl Fn() -> bool) -> io::Result<()> {
    if check() {
        Ok(())
    } else {
        Err(ErrorKind::WouldBlock.into())
    }
}

fn require_loader(game: &Path) -> io::Result<()> {
    if install::loader(game)?.is_none() {
        return Err(io::Error::new(ErrorKind::NotFound, catalog::LOADER));
    }
    Ok(())
}

// One verified full copy per distinct source, shared with catalog skins.
// The only variable path component is the validated SHA-256 from the receipt.
fn backup(library: &Path, base: &Part) -> PathBuf {
    library.join("backups").join("originals").join(&base.sha)
}

pub(super) fn conflicts(game: &Path, b: &Bundle, used: &[String]) -> io::Result<Vec<String>> {
    let mut bad = vec![];
    if !b.skin() && require_loader(game).is_err() {
        bad.push(catalog::LOADER.to_owned());
    }
    for p in &b.parts {
        let path = game.join(&p.target);
        let occupied = used.iter().any(|a| a.eq_ignore_ascii_case(&p.target));
        let present = files::regular(&path)?.is_some();
        let no_reference = b.skin() && catalog::original(&p.target).is_none();
        if occupied || b.skin() != present || no_reference {
            bad.push(p.target.clone());
        }
    }
    Ok(bad)
}

pub(crate) fn tracked(
    game: &Path,
    library: &Path,
    id: &str,
) -> io::Result<crate::reconcile::Tracked> {
    use crate::reconcile::{Slot, Tracked};
    let dir = directory(library, "sessions", id)?;
    let data = receipt(library, id)?;
    if data.game != identity(game)? || read_sealed::<String>(&dir.join("active"))? != id {
        return Err(invalid());
    }
    let mut slots = Vec::new();
    for p in &data.bundle.parts {
        let base = if let Some(b) = &data.original {
            let original = catalog::original(&p.target).ok_or_else(invalid)?;
            if b.size != original.1 || b.sha != original.2 {
                return Err(invalid());
            }
            Some((original, backup(library, b)))
        } else {
            None
        };
        slots.push(Slot::new(&p.target, p.size, &p.sha, base));
    }
    Tracked::new(dir, slots)
}

pub(super) fn complete(game: &Path, library: &Path, id: &str, b: &Bundle) -> io::Result<()> {
    let dir = directory(library, "sessions", id)?;
    let data = receipt(library, id)?;
    if data.game != identity(game)?
        || files::regular(&dir.join("restoring"))?.is_some()
        || read_sealed::<String>(&dir.join("active"))? != id
    {
        return Err(invalid());
    }
    if let Some(base) = data.original {
        base.check(&backup(library, &base))?;
    } else {
        require_loader(game)?;
    }
    for p in &b.parts {
        let path = game.join(&p.target);
        if p.target.ends_with(".ini") {
            if files::read(&path)?.metadata()?.len() > MAX_INI {
                return Err(invalid());
            }
        } else {
            p.check(&path)?;
        }
    }
    Ok(())
}

/// Only enumerate code already enabled through a reviewed session. A caller
/// must still apply its own explicit launch authorization and mode policy.
pub fn active_code(game: &Path, library: &Path) -> io::Result<Vec<CodeFile>> {
    files::separate(game, library)?;
    let mut out = vec![];
    let mut seen = BTreeSet::new();
    for id in ids(library, "sessions")? {
        let dir = directory(library, "library", &id)?;
        let b = Bundle::read(&dir, &id)?;
        b.verify(&dir)?;
        complete(game, library, &id, &b)?;
        for p in b.parts {
            if p.target.ends_with(".asi") || p.target.ends_with(".dll") {
                if !seen.insert(p.target.to_ascii_lowercase()) {
                    return Err(invalid());
                }
                out.push(CodeFile {
                    path: p.target,
                    size: p.size,
                    sha256: p.sha,
                });
            }
        }
    }
    Ok(out)
}

fn measured(path: &Path, target: &str, limit: u64) -> io::Result<Part> {
    let (size, sha) = files::measure(&mut files::read(path)?, limit, &mut io::sink())?;
    Ok(Part {
        target: target.to_owned(),
        size,
        sha,
    })
}

fn prepare(
    game: &Path,
    library: &Path,
    id: &str,
    b: Bundle,
    check: &impl Fn() -> bool,
) -> io::Result<Receipt> {
    let original = if b.skin() {
        let item = &b.parts[0];
        let path = game.join(&item.target);
        let dir = directory(library, "library", id)?;
        let candidate = dir.join(Layout::read(&dir)?.relative(0, &item.target));
        asset::compatible(&path, &candidate)?;
        let stock = catalog::original(&item.target).ok_or_else(invalid)?;
        let base = Part {
            size: stock.1,
            sha: stock.2.into(),
            target: item.target.clone(),
        };
        if base.sha == item.sha || crate::reference::check(game, &path, stock).is_err() {
            return Err(ErrorKind::AlreadyExists.into());
        }
        let saved = backup(library, &base);
        if files::regular(&saved)?.is_none() {
            files::directory(saved.parent().ok_or_else(invalid)?, true)?;
            base.copy(files::read(&path)?, &saved, check)?;
        } else {
            base.check(&saved)?;
        }
        Some(base)
    } else {
        None
    };
    publish_receipt(game, library, id, b, original, check)
}

fn publish_receipt(
    game: &Path,
    library: &Path,
    id: &str,
    b: Bundle,
    original: Option<Part>,
    check: &impl Fn() -> bool,
) -> io::Result<Receipt> {
    let session = directory(library, "sessions", id)?;
    let dir = staging(library)?;
    let data = Receipt {
        game: identity(game)?,
        bundle: b,
        original,
    };
    write_sealed(&dir.path().join("rollback-proof"), &data)?;
    write_sealed(&dir.path().join("receipt"), &data)?;
    idle(check)?;
    files::directory(&root(library, "sessions"), true)?;
    if files::directory(&session, false)? {
        return Err(ErrorKind::AlreadyExists.into());
    }
    fs::rename(dir.path(), session)?;
    Ok(data)
}

fn apply(
    game: &Path,
    library: &Path,
    id: &str,
    data: &Receipt,
    check: &impl Fn() -> bool,
) -> io::Result<()> {
    let dir = directory(library, "sessions", id)?;
    let src = directory(library, "library", id)?;
    let layout = Layout::read(&src)?;
    // The ASI is always first in the receipt. Install it last.
    for (i, p) in data.bundle.parts.iter().enumerate().rev() {
        idle(check)?;
        let path = game.join(&p.target);
        // Verify bytes and available space on the game volume before
        // detaching an original. Publication never replaces a racing file.
        let next = p.stage(
            files::read(&src.join(layout.relative(i, &p.target)))?,
            &path,
        )?;
        if let Some(base) = &data.original {
            install::park_verified(
                &path,
                check,
                |file| {
                    base.check(&backup(library, base))?;
                    base.check(file)
                },
                Some(next),
            )?;
            p.check(&path)?;
            continue;
        }
        if p.target.ends_with(".asi") {
            require_loader(game)?;
            for part in &data.bundle.parts[1..] {
                part.check(&game.join(&part.target))?;
            }
        }
        p.publish(next, &path, check)?;
    }
    idle(check)?;
    write_sealed(&dir.join("active"), &id)?;
    complete(game, library, id, &data.bundle)
}

/// Caller must present a separate unverified code warning before enabling
/// every user ASI. An ID is bound to the exact reviewed content.
pub fn enable(game: &Path, library: &Path, id: &str, check: impl Fn() -> bool) -> io::Result<()> {
    idle(&check)?;
    files::separate(game, library)?;
    let dir = directory(library, "library", id)?;
    let _guard = files::lock(library)?;
    let b = Bundle::read(&dir, id)?;
    b.verify(&dir)?;
    let mut used = install::active_paths(library)?;
    for r in catalog::all() {
        if install::in_use(library, r)? && !install::complete(game, library, r) {
            return Err(ErrorKind::WouldBlock.into());
        }
    }
    for other in ids(library, "sessions")? {
        let current = receipt(library, &other)?;
        complete(game, library, &other, &current.bundle)?;
    }
    used.extend(super::active_paths(library)?);
    let blocked = conflicts(game, &b, &used)?;
    if let Some(path) = blocked.first() {
        return Err(io::Error::new(ErrorKind::AlreadyExists, path.clone()));
    }
    let data = prepare(game, library, id, b, &check)?;
    if let Err(e) = apply(game, library, id, &data, &check) {
        if check() {
            restore(game, library, id, &check, false)?;
        }
        return Err(e);
    }
    Ok(())
}

pub(crate) fn restore(
    game: &Path,
    library: &Path,
    id: &str,
    check: &impl Fn() -> bool,
    emergency: bool,
) -> io::Result<()> {
    let dir = directory(library, "sessions", id)?;
    if !files::directory(&dir, false)? {
        return Ok(());
    }
    let data = load_receipt(library, id, emergency)?;
    if data.game != identity(game)? {
        return Err(invalid());
    }
    let active = files::regular(&dir.join("active"))?.is_some()
        && read_sealed::<String>(&dir.join("active")).is_ok_and(|s| s == id);
    if files::regular(&dir.join("restoring"))?.is_none() {
        files::bytes_new(&dir.join("restoring"), b"1")?;
    }
    // Remove the entry point first. Preserve any user-modified INI.
    for p in &data.bundle.parts {
        idle(check)?;
        let path = game.join(&p.target);
        let exists = files::regular(&path)?.is_some();
        if let Some(base) = &data.original {
            let original = backup(library, base);
            base.check(&original)?;
            if exists && base.check(&path).is_ok() {
                continue;
            }
            let temp = base.stage(files::read(&original)?, &path)?;
            if exists {
                install::park_verified(&path, check, |f| p.check(f), Some(temp))?;
                base.check(&path)?;
            } else {
                base.publish(temp, &path, check)?;
            }
            continue;
        }
        if exists {
            if active && p.target.ends_with(".ini") {
                let changed = measured(&path, &p.target, MAX_INI)?;
                let saved = dir.join(format!("settings-{}", changed.sha));
                if changed != *p && files::regular(&saved)?.is_none() {
                    changed.copy(files::read(&path)?, &saved, check)?;
                }
                install::remove_verified(&path, check, |f| {
                    if changed != *p {
                        changed.check(&saved)?;
                    }
                    changed.check(f)
                })?;
            } else {
                install::remove_verified(&path, check, |f| p.check(f))?;
            }
        }
    }
    idle(check)?;
    let past = library.join("backups");
    files::directory(&past, true)?;
    let saved = tempfile::Builder::new()
        .prefix("custom-")
        .tempdir_in(past)?
        .keep();
    fs::rename(dir, saved.join(id))
}

/// Explicitly take a verified, previously unmanaged installation out of
/// the game. Scanning alone never creates this transaction. Publishing the
/// receipt first lets normal crash recovery finish a partial disable.
pub fn disable_external(
    game: &Path,
    library: &Path,
    id: &str,
    check: impl Fn() -> bool,
) -> io::Result<()> {
    idle(&check)?;
    files::separate(game, library)?;
    let _guard = files::lock(library)?;
    let dir = directory(library, "library", id)?;
    let b = Bundle::read(&dir, id)?;
    b.verify(&dir)?;
    let mut occupied = install::active_paths(library)?;
    occupied.extend(paths(library)?);
    if b.parts
        .iter()
        .any(|p| occupied.iter().any(|s| p.target.eq_ignore_ascii_case(s)))
    {
        return Err(ErrorKind::AlreadyExists.into());
    }
    let item = &b.parts[0];
    let actual = input::bundle_from_game(game, &item.target)?;
    if actual.parts != b.parts {
        return Err(ErrorKind::AlreadyExists.into());
    }
    let original = if b.skin() {
        let stock = catalog::original(&item.target).ok_or_else(invalid)?;
        if stock.2 == item.sha {
            return Err(invalid());
        }
        let source = crate::originals::find(game, library, &item.target)?
            .ok_or_else(|| io::Error::new(ErrorKind::NotFound, "original-needed"))?;
        crate::originals::save_locked(game, library, &item.target, &source)?;
        Some(Part {
            target: item.target.clone(),
            size: stock.1,
            sha: stock.2.into(),
        })
    } else {
        None
    };
    publish_receipt(game, library, id, b, original, &check)?;
    restore(game, library, id, &check, false)
}

pub fn disable(game: &Path, library: &Path, id: &str, check: impl Fn() -> bool) -> io::Result<()> {
    idle(&check)?;
    files::separate(game, library)?;
    let _guard = files::lock(library)?;
    restore(game, library, id, &check, false)
}

pub fn restore_all(game: &Path, library: &Path, check: impl Fn() -> bool) -> io::Result<()> {
    restore_sessions(game, library, check, false)
}

/// Explicit recovery only. A second sealed receipt can restore the same
/// installation. Without either receipt no file ownership is inferred.
pub fn recover(game: &Path, library: &Path, check: impl Fn() -> bool) -> io::Result<()> {
    restore_sessions(game, library, check, true)
}

fn restore_sessions(
    game: &Path,
    library: &Path,
    check: impl Fn() -> bool,
    emergency: bool,
) -> io::Result<()> {
    idle(&check)?;
    files::separate(game, library)?;
    if !has_session(library)? {
        return Ok(());
    }
    let _guard = files::lock(library)?;
    for id in ids(library, "sessions")? {
        restore(game, library, &id, &check, emergency)?;
    }
    Ok(())
}
