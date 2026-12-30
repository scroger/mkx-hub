//! Atomic per-file publication with a durable, independent recovery journal.
use super::*;

const FX: &str = "Binaries/Retail/ShaderFixes";
const ENGINE: &str = "Binaries/Retail/z_3dmigoto.asi";
const CONFIG: &str = "Binaries/Retail/d3dx.ini";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    game: String,
    doc: Document,
    published: Vec<Part>,
    created_fx: bool,
}

fn idle(check: &impl Fn() -> bool) -> io::Result<()> {
    if check() {
        Ok(())
    } else {
        Err(ErrorKind::WouldBlock.into())
    }
}

fn code(target: &str) -> bool {
    let t = target.to_ascii_lowercase();
    t.ends_with(".asi") || t.ends_with(".dll")
}

fn file<'a>(doc: &'a Document, target: &str) -> Option<&'a Part> {
    doc.files
        .iter()
        .find(|f| f.data.target.eq_ignore_ascii_case(target))
        .map(|m| &m.data)
}

fn shader(doc: &Document) -> bool {
    doc.files
        .iter()
        .any(|m| m.data.target.starts_with("Binaries/Retail/ShaderFixes/"))
}

fn deployment(lib: &Path, id: &str, recover: bool) -> io::Result<Receipt> {
    let dir = folder(lib, "sessions", id)?;
    let receipt: Receipt = match read_doc(&dir.join("receipt")) {
        Err(e) if recover && matches!(e.kind(), ErrorKind::NotFound | ErrorKind::InvalidData) => {
            read_doc(&dir.join("proof"))?
        }
        value => value?,
    };
    let doc = &receipt.doc;
    doc.validate()?;
    if doc.id()? != id
        || !hash(&receipt.game)
        || receipt.published.len() < doc.files.len()
        || receipt.published.len() > doc.files.len() + 1
    {
        return Err(invalid());
    }
    for (n, item) in receipt.published.iter().enumerate() {
        if !hash(&item.sha) || item.size == 0 || item.size > MAX_FILE {
            return Err(invalid());
        }
        match doc.files.get(n) {
            Some(m) if m.action == Action::Patch && item.target == m.data.target => {}
            Some(m) if m.data == *item => {}
            None if item.target == ENGINE && shader(doc) && file(doc, ENGINE).is_none() => {}
            _ => return Err(invalid()),
        }
    }
    Ok(receipt)
}

pub fn has_session(lib: &Path) -> io::Result<bool> {
    Ok(!list(lib, "sessions")?.is_empty())
}

pub fn active_paths(lib: &Path) -> io::Result<Vec<String>> {
    let mut paths = Vec::new();
    for id in list(lib, "sessions")? {
        paths.extend(
            deployment(lib, &id, false)?
                .published
                .into_iter()
                .map(|p| p.target),
        );
    }
    Ok(paths)
}

fn backup(lib: &Path, original: catalog::File) -> PathBuf {
    lib.join("backups/originals").join(original.2)
}

pub(crate) fn tracked(game: &Path, lib: &Path, id: &str) -> io::Result<crate::reconcile::Tracked> {
    use crate::reconcile::{Slot, Tracked};
    let dir = folder(lib, "sessions", id)?;
    let r = deployment(lib, id, false)?;
    if r.game != install::identity(game)? || read_doc::<String>(&dir.join("active"))? != id {
        return Err(invalid());
    }
    let slots = r
        .published
        .iter()
        .map(|p| {
            let original = catalog::original(&p.target).map(|base| (base, backup(lib, base)));
            Slot::new(&p.target, p.size, &p.sha, original)
        })
        .collect();
    Tracked::new(dir, slots)
}

fn verify(game: &Path, lib: &Path, id: &str, r: &Receipt) -> io::Result<()> {
    let dir = folder(lib, "sessions", id)?;
    if r.game != install::identity(game)?
        || files::regular(&dir.join("restoring"))?.is_some()
        || read_doc::<String>(&dir.join("active"))? != id
    {
        return Err(invalid());
    }
    for p in &r.published {
        p.check(&game.join(&p.target))?;
        if let Some(base) = catalog::original(&p.target) {
            files::check(&backup(lib, base), base)?;
        }
    }
    Ok(())
}

fn dependency_present(game: &Path, id: &str, declared: impl FnOnce() -> bool) -> bool {
    if let Some(plugin) = known_plugin(id) {
        matches!(install::loader(game), Ok(Some(_)))
            && plugin
                .files
                .iter()
                .all(|f| plugin.user_settings(*f) || files::check(&game.join(f.0), *f).is_ok())
    } else {
        declared()
    }
}

pub(crate) fn require_unused(lib: &Path, id: &str) -> io::Result<()> {
    if known_plugin(id).is_none() {
        return Ok(());
    }
    for other in list(lib, "sessions")? {
        let d = deployment(lib, &other, false)?;
        if d.doc.requires.iter().any(|need| need == id) {
            return Err(io::Error::new(ErrorKind::WouldBlock, "dependent-active"));
        }
    }
    Ok(())
}

// A manually removed dependency can break a whole chain. Only consider
// packages reachable from verified roots when checking the active set.
fn usable<'a>(game: &Path, active: &'a [Receipt]) -> BTreeSet<&'a str> {
    let mut present = BTreeSet::new();
    // Never rehash an installed plugin for every link in a dependency chain.
    let mut plugins = BTreeMap::new();
    loop {
        let count = present.len();
        for r in active {
            if r.doc.requires.iter().all(|id| {
                if known_plugin(id).is_some() {
                    *plugins
                        .entry(id.as_str())
                        .or_insert_with(|| dependency_present(game, id, || false))
                } else {
                    present.contains(id.as_str())
                }
            }) {
                present.insert(r.doc.slug.as_str());
            }
        }
        if count == present.len() {
            return present;
        }
    }
}

fn verified_set(game: &Path, lib: &Path) -> io::Result<Vec<Receipt>> {
    let mut active = Vec::new();
    for id in list(lib, "sessions")? {
        let r = deployment(lib, &id, false)?;
        r.doc.verify(&folder(lib, "library", &id)?)?;
        verify(game, lib, &id, &r)?;
        active.push(r);
    }
    if usable(game, &active).len() != active.len() {
        return Err(io::Error::new(ErrorKind::NotFound, "saved-set-changed"));
    }
    Ok(active)
}

pub fn verify_active(game: &Path, lib: &Path) -> io::Result<()> {
    files::separate(game, lib)?;
    let active = verified_set(game, lib)?;
    if active
        .iter()
        .any(|r| r.doc.required_runtimes().contains(&Runtime::AsiLoader))
        && !matches!(install::loader(game), Ok(Some(_)))
    {
        return Err(io::Error::new(ErrorKind::NotFound, "loader"));
    }
    Ok(())
}

// An effects package without its own engine can borrow only an identical
// configuration's unique ASI from the local library. No downloads or synthesis.
fn provider(lib: &Path, doc: &Document) -> io::Result<Option<(PathBuf, Part)>> {
    if !shader(doc) || file(doc, ENGINE).is_some() {
        return Ok(None);
    }
    let wanted = file(doc, CONFIG).ok_or_else(invalid)?;
    let mut result: Option<(PathBuf, Part)> = None;
    for id in list(lib, "library")? {
        let dir = folder(lib, "library", &id)?;
        let Ok(other) = Document::from_dir(&dir, &id) else {
            continue;
        };
        if !shader(&other) || file(&other, CONFIG) != Some(wanted) {
            continue;
        }
        if let Some((i, part)) = other
            .files
            .iter()
            .enumerate()
            .find(|(_, m)| m.data.target.eq_ignore_ascii_case(ENGINE))
        {
            if result.as_ref().is_some_and(|(_, p)| p.sha != part.data.sha) {
                return Err(unsupported());
            }
            let src = dir.join(Layout::read(&dir)?.relative(i, &part.payload_name()));
            part.data.check(&src)?;
            result = Some((src, part.data.clone()));
        }
    }
    result
        .map(Some)
        .ok_or_else(|| io::Error::new(ErrorKind::NotFound, "shader-runtime"))
}

fn conflicts(
    game: &Path,
    lib: &Path,
    doc: &Document,
    held: &BTreeSet<String>,
    others: &[Receipt],
) -> io::Result<Vec<String>> {
    let mut bad = vec![];
    for m in &doc.files {
        let f = &m.data;
        let path = game.join(&f.target);
        let occupied = held.contains(&f.target.to_ascii_lowercase());
        let mismatch = if m.action == Action::Add {
            files::regular(&path)?.is_some()
        } else {
            let base = catalog::original(&f.target).ok_or_else(invalid)?;
            crate::reference::check(game, &path, base).is_err()
        };
        if occupied || mismatch {
            bad.push(f.target.clone())
        }
    }
    for id in &doc.requires {
        if !dependency_present(game, id, || others.iter().any(|r| &r.doc.slug == id)) {
            bad.push(format!("requires/{id}"))
        }
    }
    for other in others {
        if other.doc.slug == doc.slug
            || doc.conflicts.contains(&other.doc.slug)
            || other.doc.conflicts.contains(&doc.slug)
        {
            bad.push(format!("conflict/{}", other.doc.name));
        }
    }
    if shader(doc) && file(doc, ENGINE).is_none() {
        if files::regular(&game.join(ENGINE))?.is_some() {
            bad.push(ENGINE.into())
        }
        if provider(lib, doc).is_err() {
            bad.push("requires/shader-runtime".into())
        }
    }
    if doc.required_runtimes().contains(&Runtime::AsiLoader)
        && !matches!(install::loader(game), Ok(Some(_)))
    {
        bad.push(catalog::LOADER.into());
    }
    Ok(bad)
}

fn all_paths(lib: &Path) -> io::Result<BTreeSet<String>> {
    Ok(install::active_paths(lib)?
        .into_iter()
        .chain(super::super::active_paths(lib)?)
        .map(|p| p.to_ascii_lowercase())
        .collect())
}

// Recognize a user-installed copy of a reviewed package by every target.
// A partial match is never enough to infer ownership or offer a removal.
fn matches_manual(game: &Path, doc: &Document, held: &BTreeSet<String>) -> bool {
    (!shader(doc) || file(doc, ENGINE).is_some())
        && doc.files.iter().all(|m| {
            m.action != Action::Patch
                && !held.contains(&m.data.target.to_ascii_lowercase())
                && !catalog::original(&m.data.target).is_some_and(|base| base.2 == m.data.sha)
                && m.data.check(&game.join(&m.data.target)).is_ok()
        })
}

pub fn detach(game: &Path, lib: &Path, id: &str, check: impl Fn() -> bool) -> io::Result<()> {
    files::separate(game, lib)?;
    idle(&check)?;
    let _guard = files::lock(lib)?;
    let dir = folder(lib, "library", id)?;
    let doc = Document::from_dir(&dir, id)?;
    doc.verify(&dir)?;
    if !matches_manual(game, &doc, &all_paths(lib)?) {
        return Err(invalid());
    }
    for member in &doc.files {
        if member.action == Action::Replace {
            let target = &member.data.target;
            let source = crate::originals::find(game, lib, target)?
                .ok_or_else(|| io::Error::new(ErrorKind::NotFound, "original-needed"))?;
            crate::originals::save_locked(game, lib, target, &source)?;
        }
    }
    let published = doc.files.iter().map(|m| m.data.clone()).collect();
    let r = Receipt {
        game: install::identity(game)?,
        doc,
        published,
        created_fx: false,
    };
    let tmp = staging(lib)?;
    write_doc(&tmp.path().join("proof"), &r)?;
    write_doc(&tmp.path().join("receipt"), &r)?;
    idle(&check)?;
    files::directory(&layer(lib, "sessions"), true)?;
    let dest = folder(lib, "sessions", id)?;
    if files::directory(&dest, false)? {
        return Err(invalid());
    }
    fs::rename(tmp.path(), dest)?;
    restore(game, lib, id, &check, false)
}

pub(super) fn merge(game: &Path, lib: &Path, data: &mut Snapshot) -> io::Result<()> {
    let packages = list(lib, "library")?;
    let sessions = list(lib, "sessions")?;
    if packages.is_empty() && sessions.is_empty() {
        return Ok(());
    }
    let mut active = Vec::new();
    let mut owned = BTreeSet::new();
    for id in &sessions {
        let result = deployment(lib, id, false).and_then(|r| {
            verify(game, lib, id, &r)?;
            Ok(r)
        });
        match result {
            Ok(r) => {
                owned.extend(r.published.iter().map(|p| p.target.to_ascii_lowercase()));
                active.push(r);
            }
            Err(_) => data.pending = true,
        }
    }
    let present = usable(game, &active);
    data.installed.retain(|p| {
        !p.files
            .iter()
            .any(|t| owned.contains(&t.to_ascii_lowercase()))
    });
    let held = all_paths(lib).unwrap_or_else(|_| {
        data.pending = true;
        BTreeSet::new()
    });
    for id in packages.union(&sessions) {
        let dir = folder(lib, "library", id)?;
        let Ok(doc) = Document::from_dir(&dir, id) else {
            data.pending |= sessions.contains(id);
            let mut item = Package {
                id: id.clone(),
                name: id.clone(),
                kind: Kind::Unknown,
                status: Status::Changed,
                files: vec!["package".into()],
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
            };
            if sessions.contains(id) {
                if let Ok(r) = deployment(lib, id, false)
                    && r.game == install::identity(game)?
                {
                    item = r.doc.describe()?;
                }
                crate::reconcile::missing_copy(&mut item);
            }
            data.library.push(item);
            continue;
        };
        let mut item = doc.describe()?;
        if doc.verify(&dir).is_err() {
            if sessions.contains(id) {
                crate::reconcile::missing_copy(&mut item);
            } else {
                item.status = Status::Changed;
            }
            data.pending |= sessions.contains(id);
        } else if sessions.contains(id) {
            item.status =
                if active.iter().any(|r| r.doc == doc) && present.contains(doc.slug.as_str()) {
                    Status::Active
                } else {
                    data.pending = true;
                    item.conflicts.extend(
                        doc.requires
                            .iter()
                            .filter(|slug| {
                                !dependency_present(game, slug, || present.contains(slug.as_str()))
                            })
                            .map(|slug| format!("requires/{slug}")),
                    );
                    Status::Changed
                };
        } else if matches_manual(game, &doc, &held) {
            item.status = Status::Installed;
            for m in &doc.files {
                if m.action == Action::Replace
                    && crate::originals::find(game, lib, &m.data.target)?.is_none()
                {
                    item.conflicts.push(m.data.target.clone());
                }
            }
            data.installed
                .retain(|p| !p.files.iter().all(|target| file(&doc, target).is_some()));
            data.installed.push(item);
            continue;
        } else {
            item.conflicts = conflicts(game, lib, &doc, &held, &active)?;
        }
        data.library.push(item);
    }
    Ok(())
}

fn prepare(
    game: &Path,
    lib: &Path,
    id: &str,
    doc: Document,
    check: &impl Fn() -> bool,
) -> io::Result<Receipt> {
    let src = folder(lib, "library", id)?;
    let layout = Layout::read(&src)?;
    let dir = staging(lib)?;
    let mut published = Vec::new();
    for (n, m) in doc.files.iter().enumerate() {
        idle(check)?;
        let p = &m.data;
        let path = game.join(&p.target);
        let payload = src.join(layout.relative(n, &m.payload_name()));
        if m.action != Action::Add {
            let base = catalog::original(&p.target).ok_or_else(invalid)?;
            crate::reference::check(game, &path, base)?;
            if files::regular(&backup(lib, base))?.is_none() {
                files::copy_new_when(files::read(&path)?, &backup(lib, base), base, check)?;
            }
            files::check(&backup(lib, base), base)?;
            if m.action == Action::Patch {
                let origin = files::read_known(&path, base)?;
                let mut delta = vec![];
                files::read(&payload)?
                    .take((32 << 20) + 1)
                    .read_to_end(&mut delta)?;
                if files::digest(&Sha256::digest(&delta)) != p.sha {
                    return Err(invalid());
                }
                let bytes = patch::apply(&origin, &delta, 256 << 20)?;
                let item = Part {
                    size: bytes.len() as u64,
                    target: p.target.clone(),
                    sha: files::digest(&Sha256::digest(&bytes)),
                };
                if m.result.as_ref().is_some_and(|sha| sha != &item.sha) {
                    return Err(invalid());
                }
                let output = dir.path().join(n.to_string());
                item.copy(&bytes[..], &output, check)?;
                asset::compatible(&path, &output)?;
                published.push(item);
                continue;
            }
            if p.target.to_ascii_lowercase().ends_with(".xxx") {
                asset::compatible(&path, &payload)?;
            }
        }
        published.push(p.clone());
    }
    if let Some((path, part)) = provider(lib, &doc)? {
        part.copy(
            files::read(&path)?,
            &dir.path().join(published.len().to_string()),
            check,
        )?;
        published.push(part);
    }
    let created_fx = shader(&doc) && !files::directory(&game.join(FX), false)?;
    let receipt = Receipt {
        game: install::identity(game)?,
        doc,
        published,
        created_fx,
    };
    write_doc(&dir.path().join("proof"), &receipt)?;
    write_doc(&dir.path().join("receipt"), &receipt)?;
    idle(check)?;
    let dest = folder(lib, "sessions", id)?;
    files::directory(&layer(lib, "sessions"), true)?;
    if files::directory(&dest, false)? {
        return Err(invalid());
    }
    fs::rename(dir.path(), dest)?;
    Ok(receipt)
}

fn priority(path: &str) -> u8 {
    if path.ends_with(".asi") {
        4
    } else if path.eq_ignore_ascii_case("X64TOC.txt") {
        3
    } else if path.starts_with("Config/") || path.starts_with("Localization/") {
        2
    } else if code(path) {
        1
    } else {
        0
    }
}

fn apply(
    game: &Path,
    lib: &Path,
    id: &str,
    r: &Receipt,
    check: &impl Fn() -> bool,
) -> io::Result<()> {
    let session = folder(lib, "sessions", id)?;
    let dir = folder(lib, "library", id)?;
    let layout = Layout::read(&dir)?;
    let mut ordered: Vec<_> = r.published.iter().enumerate().collect();
    ordered.sort_by_key(|(_, p)| priority(&p.target));
    if r.created_fx {
        files::directory(&game.join(FX), true)?;
    }
    for (i, p) in ordered {
        idle(check)?;
        let data = if let Some(m) = r.doc.files.get(i).filter(|m| m.action != Action::Patch) {
            dir.join(layout.relative(i, &m.payload_name()))
        } else {
            session.join(i.to_string())
        };
        let dest = game.join(&p.target);
        let staged = p.stage(files::read(&data)?, &dest)?;
        if let Some(base) = catalog::original(&p.target) {
            install::park_verified(
                &dest,
                check,
                |f| {
                    files::check(&backup(lib, base), base)?;
                    files::check(f, base)
                },
                Some(staged),
            )?;
            p.check(&dest)?;
        } else {
            p.publish(staged, &dest, check)?;
        }
    }
    idle(check)?;
    write_doc(&session.join("active"), &id)?;
    verify(game, lib, id, r)
}

pub fn enable(game: &Path, lib: &Path, id: &str, check: impl Fn() -> bool) -> io::Result<()> {
    files::separate(game, lib)?;
    let _guard = files::lock(lib)?;
    idle(&check)?;
    let dir = folder(lib, "library", id)?;
    let doc = Document::from_dir(&dir, id)?;
    doc.verify(&dir)?;
    let held = all_paths(lib)?;
    let others = verified_set(game, lib)?;
    if let Some(path) = conflicts(game, lib, &doc, &held, &others)?.first() {
        return Err(io::Error::new(ErrorKind::AlreadyExists, path.clone()));
    }
    let r = prepare(game, lib, id, doc, &check)?;
    if let Err(e) = apply(game, lib, id, &r, &check) {
        if check() {
            restore(game, lib, id, &check, false)?;
        }
        return Err(e);
    }
    Ok(())
}

pub(crate) fn restore(
    game: &Path,
    lib: &Path,
    id: &str,
    check: &impl Fn() -> bool,
    emergency: bool,
) -> io::Result<()> {
    let dir = folder(lib, "sessions", id)?;
    let r = deployment(lib, id, emergency)?;
    if r.game != install::identity(game)? {
        return Err(invalid());
    }
    idle(check)?;
    if files::regular(&dir.join("restoring"))?.is_none() {
        files::bytes_new(&dir.join("restoring"), b"1")?;
    }
    let mut order: Vec<_> = r.published.iter().collect();
    order.sort_by_key(|p| std::cmp::Reverse(priority(&p.target)));
    for p in order {
        idle(check)?;
        let dest = game.join(&p.target);
        let present = files::regular(&dest)?.is_some();
        if let Some(base) = catalog::original(&p.target) {
            if present && files::check(&dest, base).is_ok() {
                continue;
            }
            let saved = backup(lib, base);
            let original = files::prepared(files::read(&saved)?, &dest, base)?;
            if present {
                install::park_verified(&dest, check, |f| p.check(f), Some(original))?;
            } else {
                idle(check)?;
                original.persist_noclobber(&dest).map_err(|e| e.error)?;
            }
            files::check(&dest, base)?;
        } else if present {
            install::remove_verified(&dest, check, |f| p.check(f))?;
        }
    }
    if r.created_fx
        && files::directory(&game.join(FX), false)?
        && fs::read_dir(game.join(FX))?.next().is_none()
    {
        fs::remove_dir(game.join(FX))?;
    }
    let past = lib.join("backups");
    files::directory(&past, true)?;
    let location = tempfile::Builder::new()
        .prefix("package-")
        .tempdir_in(past)?
        .keep();
    fs::rename(dir, location.join(id))
}

pub fn disable(game: &Path, lib: &Path, id: &str, check: impl Fn() -> bool) -> io::Result<()> {
    files::separate(game, lib)?;
    let _guard = files::lock(lib)?;
    let r = deployment(lib, id, false)?;
    for other in list(lib, "sessions")? {
        if other != id
            && deployment(lib, &other, false)?
                .doc
                .requires
                .contains(&r.doc.slug)
        {
            return Err(io::Error::new(ErrorKind::WouldBlock, "dependent-active"));
        }
    }
    restore(game, lib, id, &check, false)
}
pub fn restore_all(
    game: &Path,
    lib: &Path,
    check: impl Fn() -> bool,
    emergency: bool,
) -> io::Result<()> {
    files::separate(game, lib)?;
    let sessions = list(lib, "sessions")?;
    if sessions.is_empty() {
        return Ok(());
    }
    let _guard = files::lock(lib)?;
    let mut error = None;
    for id in sessions {
        idle(&check)?;
        if let Err(e) = restore(game, lib, &id, &check, emergency) {
            error.get_or_insert(e);
        }
    }
    error.map_or(Ok(()), Err)
}
