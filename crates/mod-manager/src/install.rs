//! Changes to the game have a durable, independent receipt. No arbitrary
//! destination strings or unchecked ownership decisions enter recovery.
pub use crate::inventory::scan;
use crate::{
    Kind,
    catalog::{self, File, LOADER, Recipe},
    files::{self, invalid},
    library, patch,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, ErrorKind, Read},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
enum Action {
    /// An existing matching file belongs to someone else.
    Keep,
    /// The manager created a new file.
    Add,
    /// A known, hash-matched base resource must be restored.
    Replace,
    /// The two known Frame Lab distributions share one ASI. Only their
    /// verified cores can be exchanged, with an independent rollback copy.
    SwapCore,
    /// Move an existing known mod to the library at the user's request.
    Adopt,
}

const SHADER_DIRS: [&str; 2] = ["Binaries/Retail/ShaderFixes", "Binaries/Retail/ShaderCache"];

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    schema: u8,
    game: String,
    id: String,
    actions: Vec<Action>,
    /// False means the directory was absent before deployment. Receipts
    /// from old previews have no such proof, so their directories stay.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    shader_dirs: Option<[bool; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    runtime: Option<String>,
}

impl Receipt {
    fn recipe<'a>(&self, r: &'a Recipe) -> io::Result<std::borrow::Cow<'a, Recipe>> {
        if self.actions.len() == r.files.len() {
            return Ok(std::borrow::Cow::Borrowed(r));
        }
        let legacy = r
            .legacy_replay()
            .filter(|v| v.files.len() == self.actions.len());
        legacy.map(std::borrow::Cow::Owned).ok_or_else(invalid)
    }

    fn validate(&self, game: &Path, r: &Recipe) -> io::Result<()> {
        if self.schema != 1 || self.game != identity(game)? || self.id != r.id {
            return Err(invalid());
        }
        let r = self.recipe(r)?;
        let adoption = self.actions.contains(&Action::Adopt);
        if self.shader_dirs.is_some() && (r.kind != Kind::Shader || adoption) {
            return Err(invalid());
        }
        if self.runtime.is_some() && (r.kind != Kind::FrameLab || adoption) {
            return Err(invalid());
        }
        let swap = self.actions.contains(&Action::SwapCore);
        if self.actions.iter().all(|a| *a == Action::Keep) {
            return Err(invalid());
        }
        for (&action, &f) in self.actions.iter().zip(&r.files) {
            let allowed = if adoption {
                catalog::original(f.0).is_none()
                    && action
                        == if r.dependency(f) {
                            Action::Keep
                        } else {
                            Action::Adopt
                        }
            } else if swap {
                r.kind == Kind::FrameLab
                    && match action {
                        Action::Keep => r.user_settings(f) || f.0.ends_with(".asi"),
                        Action::Add => r.user_settings(f),
                        Action::SwapCore => r.other_core(f).is_some(),
                        _ => false,
                    }
            } else if catalog::original(f.0).is_some() {
                action == Action::Replace
            } else {
                matches!(action, Action::Keep | Action::Add)
            };
            if !allowed {
                return Err(invalid());
            }
        }
        Ok(())
    }
}

pub(super) fn identity(game: &Path) -> io::Result<String> {
    let path = game.canonicalize()?;
    let path = path.to_str().ok_or_else(invalid)?;
    Ok(files::digest(&Sha256::digest(path.as_bytes())))
}

pub(super) fn seal(plain: &[u8]) -> io::Result<Vec<u8>> {
    #[cfg(windows)]
    {
        mkx_game::history_key::protect(plain)
    }
    #[cfg(not(windows))]
    {
        // The shipping application uses DPAPI. In portable unit tests a
        // checksum detects torn writes, but it does not authenticate data.
        let mut bytes = Sha256::digest(plain).to_vec();
        bytes.extend_from_slice(plain);
        Ok(bytes)
    }
}

pub(super) fn unseal(bytes: &[u8]) -> io::Result<Vec<u8>> {
    #[cfg(windows)]
    {
        mkx_game::history_key::unprotect(bytes)
    }
    #[cfg(not(windows))]
    {
        let (hash, payload) = bytes.split_at_checked(32).ok_or_else(invalid)?;
        if hash != &Sha256::digest(payload)[..] {
            return Err(invalid());
        }
        Ok(payload.to_vec())
    }
}

fn write_receipt(
    dir: &Path,
    game: &Path,
    r: &Recipe,
    actions: &[Action],
    runtime: Option<String>,
) -> io::Result<()> {
    let data = Receipt {
        schema: 1,
        game: identity(game)?,
        id: r.id.to_owned(),
        actions: actions.to_vec(),
        runtime,
        shader_dirs: if r.kind == Kind::Shader && !actions.contains(&Action::Adopt) {
            Some([
                files::directory(&game.join(SHADER_DIRS[0]), false)?,
                files::directory(&game.join(SHADER_DIRS[1]), false)?,
            ])
        } else {
            None
        },
    };
    data.validate(game, r)?;
    let raw = serde_json::to_vec(&data).map_err(io::Error::other)?;
    // Both records are durable before the first change in the game. A
    // damaged main record never grants launch permission via this copy.
    files::bytes_new(&dir.join("rollback-proof"), &seal(&raw)?)?;
    files::bytes_new(&dir.join("receipt"), &seal(&raw)?)
}

fn read_receipt(path: &Path) -> io::Result<Receipt> {
    let mut raw = Vec::new();
    files::read(path)?.take(16385).read_to_end(&mut raw)?;
    if raw.len() > 16384 {
        return Err(invalid());
    }
    serde_json::from_slice(&unseal(&raw).map_err(|_| invalid())?).map_err(|_| invalid())
}

fn receipt(dir: &Path, game: &Path, r: &Recipe) -> io::Result<Receipt> {
    let data = read_receipt(&dir.join("receipt"))?;
    data.validate(game, r)?;
    Ok(data)
}

fn demand_idle(idle: &impl Fn() -> bool) -> io::Result<()> {
    if !idle() {
        return Err(ErrorKind::WouldBlock.into());
    }
    Ok(())
}

pub(super) fn session(library: &Path, r: &Recipe) -> PathBuf {
    library.join("sessions").join(r.id)
}

pub(super) fn in_use(library: &Path, r: &Recipe) -> io::Result<bool> {
    files::directory(&session(library, r), false)
}

/// Caller holds the common manager lock when using this for preflight.
/// A damaged session still owns its slots until recovery.
pub(super) fn active_paths(library: &Path) -> io::Result<Vec<String>> {
    let mut paths = Vec::new();
    for r in catalog::all() {
        if in_use(library, r)? {
            // The previous two-file preview did not own an INI. A broken
            // receipt conservatively reserves every known slot until recovery.
            let legacy = r.id == "frame-lab-replay"
                && read_receipt(&session(library, r).join("receipt"))
                    .is_ok_and(|d| d.actions.len() == 2);
            paths.extend(
                r.files
                    .iter()
                    .filter(|&&f| !legacy || f != catalog::FRAME_INI)
                    .map(|f| f.0.to_owned()),
            );
        }
    }
    Ok(paths)
}

fn committed(dir: &Path) -> bool {
    let Ok(mut file) = files::read(&dir.join("active")) else {
        return false;
    };
    let mut value = [0u8; 1];
    file.metadata().is_ok_and(|m| m.len() == 1)
        && file.read_exact(&mut value).is_ok()
        && value == *b"1"
}

pub(super) fn complete(game: &Path, library: &Path, r: &Recipe) -> bool {
    let dir = session(library, r);
    receipt(&dir, game, r).is_ok_and(|data| {
        !data.actions.contains(&Action::Adopt)
            && r.files
                .iter()
                .zip(&data.actions)
                .all(|(&f, &action)| match prior(r, f, action) {
                    Ok(Some(base)) => files::check(&previous(library, &dir, f), base).is_ok(),
                    Ok(None) => true,
                    Err(_) => false,
                })
    }) && committed(&dir)
        && files::regular(&dir.join("restoring")).is_ok_and(|v| v.is_none())
}

pub(super) fn loader(game: &Path) -> io::Result<Option<File>> {
    let path = game.join(LOADER);
    let Some(meta) = files::regular(&path)? else {
        return Ok(None);
    };
    for expected in
        std::iter::once(catalog::BUNDLED).chain(catalog::all().iter().filter_map(|r| r.loader))
    {
        if meta.len() == expected.1 && files::check(&path, expected).is_ok() {
            return Ok(Some(expected));
        }
    }
    Err(invalid())
}

fn require_loader(game: &Path, r: &Recipe) -> io::Result<()> {
    if r.files.iter().any(|f| f.0.ends_with(".asi")) && loader(game)?.is_none() {
        return Err(io::Error::new(ErrorKind::NotFound, LOADER));
    }
    Ok(())
}

fn preflight(game: &Path, library: &Path, r: &Recipe) -> io::Result<Vec<Action>> {
    require_loader(game, r)?;
    library::verify(library, r)?;
    if let Some(other) = r.alternate()
        && other
            .files
            .iter()
            .all(|&f| other.user_settings(f) || files::check(&game.join(f.0), f).is_ok())
    {
        crate::package::require_unused(library, other.id)?;
        // A manually installed, exactly recognized variant stays in place.
        // Do not assume that its INI is the one from the stock archive.
        return r
            .files
            .iter()
            .map(|&f| {
                if r.other_core(f).is_some() {
                    Ok(Action::SwapCore)
                } else if r.user_settings(f) && files::regular(&game.join(f.0))?.is_none() {
                    Ok(Action::Add)
                } else {
                    Ok(Action::Keep)
                }
            })
            .collect();
    }
    // A preexisting executable is not ours to adopt implicitly, even if
    // the only difference from the archive is a missing INI.
    if matches!(r.kind, Kind::FrameLab | Kind::Hook | Kind::Hook60) {
        for &f in &r.files {
            if !r.user_settings(f) && files::regular(&game.join(f.0))?.is_some() {
                return Err(io::Error::new(ErrorKind::AlreadyExists, f.0));
            }
        }
    }
    let mut actions = vec![];
    for &file in &r.files {
        let expected = r.installed(file);
        let path = game.join(file.0);
        let op = if let Some(original) = catalog::original(file.0) {
            crate::reference::check(game, &path, original)?;
            Action::Replace
        } else if files::regular(&path)?.is_some() {
            if files::check(&path, expected).is_err() {
                return Err(io::Error::new(ErrorKind::AlreadyExists, file.0));
            }
            Action::Keep
        } else {
            if r.dependency(file) {
                files::check(&library::payload(library, r, file), file)?;
            }
            Action::Add
        };
        actions.push(op);
    }
    if actions.iter().all(|a| *a == Action::Keep) {
        return Err(ErrorKind::AlreadyExists.into());
    }
    Ok(actions)
}

// Stock resources can be hundreds of MiB. Keep one verified original per
// digest, even for different skins replacing the same costume. A confirmed
// move of a user's own installed mod still gets a dedicated backup.
fn previous(library: &Path, dir: &Path, file: File) -> PathBuf {
    match catalog::original(file.0) {
        Some(base) => library.join("backups").join("originals").join(base.2),
        None => dir.join("previous").join(file.0),
    }
}

fn prior(r: &Recipe, file: File, action: Action) -> io::Result<Option<File>> {
    match action {
        Action::Replace => catalog::original(file.0).ok_or_else(invalid).map(Some),
        Action::SwapCore => r.other_core(file).ok_or_else(invalid).map(Some),
        Action::Adopt => Ok(Some(file)),
        _ => Ok(None),
    }
}

pub(crate) fn tracked(
    game: &Path,
    library: &Path,
    id: &str,
) -> io::Result<crate::reconcile::Tracked> {
    use crate::reconcile::{Slot, Tracked};
    let recipe = catalog::find(id)?;
    let dir = session(library, recipe);
    let data = receipt(&dir, game, recipe)?;
    if !committed(&dir) || data.actions.contains(&Action::Adopt) {
        return Err(invalid());
    }
    let r = data.recipe(recipe)?;
    let mut slots = Vec::new();
    for (&f, &action) in r.files.iter().zip(&data.actions) {
        if action != Action::Keep {
            let item = r.installed(f);
            let base = prior(&r, f, action)?.map(|b| (b, previous(library, &dir, f)));
            slots.push(Slot::new(item.0, item.1, item.2, base));
        }
    }
    Tracked::new(dir, slots)
}

fn make_journal(
    game: &Path,
    library: &Path,
    r: &Recipe,
    actions: &[Action],
    idle: &impl Fn() -> bool,
) -> io::Result<PathBuf> {
    let path = session(library, r);
    let parent = path.parent().ok_or_else(invalid)?;
    files::directory(parent, true)?;
    let dir = tempfile::Builder::new()
        .prefix("staging-")
        .tempdir_in(parent)?;
    for (&file, &action) in r.files.iter().zip(actions) {
        demand_idle(idle)?;
        if let Some(original) = prior(r, file, action)? {
            let backup = previous(library, dir.path(), file);
            if files::regular(&backup)?.is_none() {
                files::copy_new(files::read(&game.join(file.0))?, &backup, original)?;
            }
            files::check(&backup, original)?;
        }
        if matches!(action, Action::Replace | Action::SwapCore | Action::Add) {
            let input = library::payload(library, r, file);
            let output = dir.path().join("next").join(file.0);
            if r.kind == Kind::Patch {
                let base = catalog::original(file.0).ok_or_else(invalid)?;
                let original = files::read_known(&previous(library, dir.path(), file), base)?;
                let delta = files::read_known(&input, file)?;
                let result = patch::apply(&original, &delta, base.1 as usize)?;
                files::copy_new(result.as_slice(), &output, r.installed(file))?;
            } else {
                files::copy_new(files::read(&input)?, &output, file)?;
            }
        }
    }
    let runtime = if r.kind == Kind::FrameLab && !actions.contains(&Action::Adopt) {
        crate::lab_runtime::capture(game, dir.path(), r, idle)?
    } else {
        None
    };
    write_receipt(dir.path(), game, r, actions, runtime)?;
    demand_idle(idle)?;
    if files::directory(&path, false)? {
        return Err(ErrorKind::WouldBlock.into());
    }
    fs::rename(dir.path(), &path)?;
    Ok(path)
}

fn remove_checked(target: &Path, file: File, idle: &impl Fn() -> bool) -> io::Result<()> {
    remove_verified(target, idle, |p| files::check(p, file))
}

pub(super) fn remove_verified(
    target: &Path,
    idle: &impl Fn() -> bool,
    verify: impl Fn(&Path) -> io::Result<()>,
) -> io::Result<()> {
    park_verified(target, idle, verify, None)
}

pub(super) fn replace_checked(
    target: &Path,
    before: File,
    source: &Path,
    after: File,
    idle: &impl Fn() -> bool,
) -> io::Result<()> {
    let staged = files::prepared(files::read(source)?, target, after)?;
    park_verified(target, idle, |p| files::check(p, before), Some(staged))?;
    files::check(target, after)
}

pub(super) fn park_verified(
    target: &Path,
    idle: &impl Fn() -> bool,
    verify: impl Fn(&Path) -> io::Result<()>,
    staged: Option<tempfile::NamedTempFile>,
) -> io::Result<()> {
    verify(target)?;
    demand_idle(idle)?;
    // First park on the same volume. If a race changed the leaf between
    // verification and rename, never remove the unexpected bytes.
    let parent = target.parent().ok_or_else(invalid)?;
    files::directory(parent, false)?;
    let parked = tempfile::Builder::new()
        .prefix(".mkx-")
        .tempdir_in(parent)?
        .keep();
    let old = parked.join("hold");
    if let Err(e) = fs::rename(target, &old) {
        let _ = fs::remove_dir(&parked);
        return Err(e);
    }
    let commit = verify(&old).and_then(|_| {
        if let Some(next) = staged {
            next.persist_noclobber(target).map_err(|e| e.error)?;
        }
        Ok(())
    });
    if let Err(e) = commit {
        // A concurrent new target must survive, even on Unix where rename
        // would replace it. Keep the parked bytes on a collision.
        if files::regular(target).is_ok_and(|v| v.is_none()) && fs::hard_link(&old, target).is_ok()
        {
            let _ = fs::remove_file(&old);
        }
        let _ = fs::remove_dir(&parked);
        return Err(e);
    }
    fs::remove_file(old)?;
    fs::remove_dir(parked)
}

/// A mod may update a manager-created settings file while the game runs.
/// Preserve each distinct version without ever treating it as an installable
/// payload. The same bytes must still be present after parking on disk.
fn preserve_settings(
    library: &Path,
    r: &Recipe,
    file: File,
    path: &Path,
    idle: &impl Fn() -> bool,
) -> io::Result<()> {
    const LIMIT: u64 = 1 << 20;
    let mut bytes = vec![];
    let (size, hash) = files::measure(&mut files::read(path)?, LIMIT, &mut bytes)?;
    if size == file.1 && hash == file.2 {
        return remove_checked(path, file, idle);
    }
    let filename = Path::new(file.0).file_name().ok_or_else(invalid)?;
    let backup = library
        .join("backups")
        .join("settings")
        .join(r.id)
        .join(&hash)
        .join(filename);
    if files::regular(&backup)?.is_none() {
        files::bytes_new(&backup, &bytes)?;
    }
    let verify = |p: &Path| {
        let (n, got) = files::measure(&mut files::read(p)?, size, &mut io::sink())?;
        if n != size || got != hash {
            return Err(invalid());
        }
        Ok(())
    };
    remove_verified(path, idle, |p| {
        verify(&backup)?;
        verify(p)
    })
}

// Install entry points last and deactivate them first. An interruption
// should not expose an ASI with its DLL or configuration still missing.
fn order(r: &Recipe, actions: &[Action]) -> Vec<(File, Action)> {
    let removing = actions.contains(&Action::Adopt);
    let mut list: Vec<_> = r
        .files
        .iter()
        .copied()
        .zip(actions.iter().copied())
        .collect();
    list.sort_by_key(|(file, _)| {
        (
            file.0.ends_with(".asi") != removing,
            !r.user_settings(*file),
        )
    });
    list
}

fn execute(
    game: &Path,
    library: &Path,
    dir: &Path,
    r: &Recipe,
    actions: &[Action],
    idle: &impl Fn() -> bool,
) -> io::Result<()> {
    for (file, action) in order(r, actions) {
        demand_idle(idle)?;
        let path = game.join(file.0);
        match action {
            Action::Keep if r.user_settings(file) && actions.contains(&Action::SwapCore) => {
                // Only validate the path. Do not write to a preexisting INI.
                files::regular(&path)?;
            }
            Action::Keep => files::check(&path, r.installed(file))?,
            Action::Adopt => remove_checked(&path, file, idle)?,
            Action::Add | Action::Replace | Action::SwapCore => {
                if let Some(before) = prior(r, file, action)? {
                    files::check(&previous(library, dir, file), before)?;
                    replace_checked(
                        &path,
                        before,
                        &dir.join("next").join(file.0),
                        r.installed(file),
                        idle,
                    )?;
                    continue;
                }
                if file.0.ends_with(".asi") {
                    require_loader(game, r)?;
                }
                demand_idle(idle)?;
                let expected = r.installed(file);
                files::copy_new_when(
                    files::read(&dir.join("next").join(file.0))?,
                    &path,
                    expected,
                    idle,
                )?;
                files::check(&path, expected)?;
            }
        }
    }
    demand_idle(idle)?;
    files::bytes_new(&dir.join("active"), b"1")?;
    Ok(())
}

/// Save completed receipts outside the active journal. Preserve every old
/// original; never recursively delete a directory that could have new files.
fn finish(library: &Path, r: &Recipe, dir: &Path, preserve: bool) -> io::Result<()> {
    let backup = library.join("backups");
    files::directory(&backup, true)?;
    let archive = tempfile::Builder::new()
        .prefix("session-")
        .tempdir_in(backup)?
        .keep();
    let saved = archive.join(r.id);
    fs::rename(dir, &saved)?;
    if preserve {
        return Ok(());
    }
    // Drop only positively identified, temporary outputs. A completed
    // restoration never depends on deleting a stale staging file.
    for &file in &r.files {
        let next = saved.join("next").join(file.0);
        if files::check(&next, r.installed(file)).is_ok() {
            let _ = fs::remove_file(next);
        }
    }
    Ok(())
}

fn restore_plan(
    game: &Path,
    library: &Path,
    dir: &Path,
    r: &Recipe,
    emergency: bool,
) -> io::Result<(Receipt, bool)> {
    let data = match read_receipt(&dir.join("receipt")) {
        Ok(data) => {
            // A valid record for another installation is not a broken one.
            data.validate(game, r)?;
            return Ok((data, false));
        }
        Err(e) if emergency && matches!(e.kind(), ErrorKind::InvalidData | ErrorKind::NotFound) => {
            let proof = dir.join("rollback-proof");
            if files::regular(&proof)?.is_some() {
                read_receipt(&proof)?
            } else {
                // Legacy installations have no second signed record. Never
                // infer ownership of plugins, settings or absent files. The
                // old stage, known shipped originals and *current* game bytes
                // must independently identify the same asset replacement.
                if !matches!(r.kind, Kind::Patch | Kind::Skin) {
                    return Err(e);
                }
                for &f in &r.files {
                    let base = catalog::original(f.0).ok_or_else(invalid)?;
                    let installed = r.installed(f);
                    files::check(&previous(library, dir, f), base)?;
                    files::check(&dir.join("next").join(f.0), installed)?;
                    let target = game.join(f.0);
                    files::check(&target, installed).or_else(|_| files::check(&target, base))?;
                }
                Receipt {
                    schema: 1,
                    id: r.id.into(),
                    game: identity(game)?,
                    actions: vec![Action::Replace; r.files.len()],
                    shader_dirs: None,
                    runtime: None,
                }
            }
        }
        Err(e) => return Err(e),
    };
    data.validate(game, r)?;
    Ok((data, true))
}

pub(crate) fn restore(
    game: &Path,
    library: &Path,
    r: &Recipe,
    idle: &impl Fn() -> bool,
    emergency: bool,
) -> io::Result<()> {
    let dir = session(library, r);
    if !files::directory(&dir, false)? {
        return Ok(());
    }
    let (journal, preserve) = restore_plan(game, library, &dir, r, emergency)?;
    let effective = journal.recipe(r)?;
    let r = effective.as_ref();
    let activated = committed(&dir);
    demand_idle(idle)?;
    if files::regular(&dir.join("restoring"))?.is_none() {
        files::bytes_new(&dir.join("restoring"), b"1")?;
    }
    for (file, action) in order(r, &journal.actions).into_iter().rev() {
        if action == Action::Keep {
            continue;
        }
        demand_idle(idle)?;
        let path = game.join(file.0);
        let existed = files::regular(&path)?.is_some();
        let backup = previous(library, &dir, file);
        let prior = prior(r, file, action)?;
        if let Some(original) = prior {
            if existed && files::check(&path, original).is_ok() {
                continue;
            }
            files::check(&backup, original)?;
        }
        if existed {
            if action == Action::Adopt {
                return Err(ErrorKind::AlreadyExists.into());
            }
            if let Some(original) = prior {
                replace_checked(&path, r.installed(file), &backup, original, idle)?;
                continue;
            }
            if activated && action == Action::Add && r.user_settings(file) {
                preserve_settings(library, r, file, &path, idle)?;
            } else {
                remove_checked(&path, r.installed(file), idle)?;
            }
        }
        if let Some(original) = prior {
            demand_idle(idle)?;
            files::copy_new_when(files::read(&backup)?, &path, original, idle)?;
            files::check(&path, original)?;
        }
    }
    if let Some(existed) = journal.shader_dirs {
        for (relative, was_present) in SHADER_DIRS.iter().zip(existed) {
            let folder = game.join(relative);
            if !was_present && files::directory(&folder, false)? {
                demand_idle(idle)?;
                // Atomic empty-directory check. Never traverse the contents
                // or remove user/generated files, even in ShaderCache.
                match fs::remove_dir(&folder) {
                    Ok(()) => {}
                    Err(e)
                        if matches!(
                            e.kind(),
                            ErrorKind::DirectoryNotEmpty | ErrorKind::NotFound
                        ) => {}
                    Err(e) => return Err(e),
                }
            }
        }
    }
    if activated && r.kind == Kind::FrameLab && journal.runtime.is_some() {
        crate::lab_runtime::restore(game, &dir, r, journal.runtime.as_deref(), idle)?;
    }
    finish(library, r, &dir, preserve)
}

fn begin(
    game: &Path,
    library: &Path,
    r: &Recipe,
    idle: &impl Fn() -> bool,
) -> io::Result<fs::File> {
    demand_idle(idle)?;
    files::separate(game, library)?;
    let guard = files::lock(library)?;
    check_slots(game, library, r, None)?;
    Ok(guard)
}

fn check_slots(game: &Path, library: &Path, r: &Recipe, switching: Option<&str>) -> io::Result<()> {
    if in_use(library, r)? {
        return Err(ErrorKind::AlreadyExists.into());
    }
    let extra = crate::custom::active_paths(library)?;
    if let Some(path) = r
        .files
        .iter()
        .find(|f| extra.iter().any(|p| p.eq_ignore_ascii_case(f.0)))
    {
        return Err(io::Error::new(ErrorKind::AlreadyExists, path.0));
    }
    for other in catalog::all() {
        if in_use(library, other)?
            && (!complete(game, library, other)
                || library::verify(library, other).is_err()
                || require_loader(game, other).is_err()
                || other.files.iter().any(|&f| {
                    !other.user_settings(f)
                        && files::check(&game.join(f.0), other.installed(f)).is_err()
                })
                || (Some(other.id) != switching
                    && other
                        .files
                        .iter()
                        .any(|a| r.files.iter().any(|b| a.0.eq_ignore_ascii_case(b.0)))))
        {
            return Err(io::Error::new(ErrorKind::AlreadyExists, other.name));
        }
    }
    Ok(())
}

/// The caller must report false while MKX is running or a shutdown is
/// pending. A mid-install interruption retains its journal for restore_all.
pub fn enable(game: &Path, library: &Path, id: &str, idle: impl Fn() -> bool) -> io::Result<()> {
    let r = catalog::find(id)?;
    let _guard = begin(game, library, r, &idle)?;
    enable_locked(game, library, r, &idle)
}

fn enable_locked(
    game: &Path,
    library: &Path,
    r: &Recipe,
    idle: &impl Fn() -> bool,
) -> io::Result<()> {
    demand_idle(idle)?;
    let actions = preflight(game, library, r)?;
    let dir = make_journal(game, library, r, &actions, idle)?;
    if let Err(e) = execute(game, library, &dir, r, &actions, idle) {
        if idle() {
            restore(game, library, r, idle, false)?;
        }
        return Err(e);
    }
    Ok(())
}

pub fn disable(game: &Path, library: &Path, id: &str, idle: impl Fn() -> bool) -> io::Result<()> {
    demand_idle(&idle)?;
    files::separate(game, library)?;
    let r = catalog::find(id)?;
    let _guard = files::lock(library)?;
    crate::package::require_unused(library, id)?;
    restore(game, library, r, &idle, false)
}

/// Switch two *managed* variants under one lock. Switching back to a
/// preexisting, manually installed variant just restores its original core.
pub fn switch_frame_lab(
    game: &Path,
    library: &Path,
    from: &str,
    to: &str,
    idle: impl Fn() -> bool,
) -> io::Result<()> {
    let current = catalog::find(from)?;
    let target = current
        .alternate()
        .filter(|v| v.id == to)
        .ok_or(ErrorKind::InvalidInput)?;
    demand_idle(&idle)?;
    files::separate(game, library)?;
    let _guard = files::lock(library)?;
    crate::package::require_unused(library, from)?;
    let source = session(library, current);
    let actions = receipt(&source, game, current)?.actions;
    check_slots(game, library, target, Some(current.id))?;
    if actions.contains(&Action::SwapCore) {
        return restore(game, library, current, &idle, false);
    }
    // Validate both library copies before detaching the working variant.
    // If a non-settings file changed, check_slots has already stopped us.
    library::verify(library, current)?;
    library::verify(library, target)?;
    restore(game, library, current, &idle, false)?;
    if let Err(e) = enable_locked(game, library, target, &idle) {
        // Never start a second transaction over an interrupted first one.
        // If MKX appeared, stop and let the next safe recovery undo it.
        if idle() && !in_use(library, target)? {
            enable_locked(game, library, current, &idle)?;
        }
        return Err(e);
    }
    Ok(())
}

pub fn restore_all(game: &Path, library: &Path, idle: impl Fn() -> bool) -> io::Result<()> {
    restore_sessions(game, library, idle, false)
}

/// User-confirmed recovery. A broken deployment cannot be repaired on an
/// ordinary shutdown by guessing ownership from matching file names.
pub fn recover(game: &Path, library: &Path, idle: impl Fn() -> bool) -> io::Result<()> {
    restore_sessions(game, library, idle, true)
}

fn restore_sessions(
    game: &Path,
    library: &Path,
    idle: impl Fn() -> bool,
    emergency: bool,
) -> io::Result<()> {
    demand_idle(&idle)?;
    files::separate(game, library)?;
    if !files::directory(library, false)? {
        return Ok(());
    }
    let _guard = files::lock(library)?;
    let mut first_error = None;
    for r in catalog::all() {
        demand_idle(&idle)?;
        if let Err(e) = restore(game, library, r, &idle, emergency) {
            first_error.get_or_insert(e);
        }
    }
    first_error.map_or(Ok(()), Err)
}

/// Explicitly convert an installed mod into a disabled library package.
/// Existing game resources cannot be removed without the original bytes.
pub fn adopt(game: &Path, library: &Path, id: &str, idle: impl Fn() -> bool) -> io::Result<()> {
    let r = catalog::find(id)?;
    if !matches!(
        r.kind,
        Kind::Hook | Kind::Hook60 | Kind::FrameLab | Kind::Shader
    ) {
        return Err(ErrorKind::Unsupported.into());
    }
    let _guard = begin(game, library, r, &idle)?;
    crate::package::require_unused(library, id)?;
    for &file in &r.files {
        files::check(&game.join(file.0), file)?;
    }
    library::save_manual(game, library, r)?;
    let actions: Vec<_> = r
        .files
        .iter()
        .map(|&f| {
            if r.dependency(f) {
                Action::Keep
            } else {
                Action::Adopt
            }
        })
        .collect();
    let dir = make_journal(game, library, r, &actions, &idle)?;
    if let Err(e) = execute(game, library, &dir, r, &actions, &idle) {
        if idle() {
            restore(game, library, r, &idle, false)?;
        }
        return Err(e);
    }
    finish(library, r, &dir, false)
}

/// A completed adoption has its original, installation-bound receipt, a
/// successful commit marker, and no evidence of an attempted rollback.
/// Keep verified copies visible even when another version owns a destination.
/// Neither this projection nor a cached path authorizes a write.
#[derive(Clone, Debug)]
pub struct SavedInstall {
    pub package: crate::Package,
    /// Only a subset of files can be put back, e.g. a missing INI or an
    /// earlier two-file Replay copy. Do not treat this as a full package.
    pub restore_only: bool,
}

impl SavedInstall {
    pub fn can_restore(&self) -> bool {
        self.package.conflicts.is_empty()
    }
}

fn saved_install(
    game: &Path,
    saved: &Path,
    r: &Recipe,
    active: &[String],
) -> io::Result<(Receipt, SavedInstall)> {
    if !files::directory(&saved.join("previous"), false)?
        || !committed(saved)
        || files::regular(&saved.join("restoring"))?.is_some()
    {
        return Err(ErrorKind::NotFound.into());
    }
    let data = receipt(saved, game, r)?;
    if !data.actions.contains(&Action::Adopt) {
        return Err(invalid());
    }
    let effective = data.recipe(r)?;
    let mut package = effective.package(crate::Status::Ready);
    package.loader = None;
    let mut restore_only = effective.files.len() != r.files.len();
    let mut missing = false;
    for (&f, &action) in effective.files.iter().zip(&data.actions) {
        let target = game.join(f.0);
        if action == Action::Adopt {
            files::check(&saved.join("previous").join(f.0), f)?;
        }
        if active.iter().any(|p| p.eq_ignore_ascii_case(f.0)) {
            package.conflicts.push(f.0.to_owned());
            continue;
        }
        if action == Action::Adopt {
            if files::regular(&target)?.is_none() {
                missing = true;
                continue;
            }
            restore_only = true;
        }
        if files::check(&target, f).is_err() {
            package.conflicts.push(f.0.to_owned());
        }
    }
    if !missing && package.conflicts.is_empty() {
        return Err(ErrorKind::AlreadyExists.into());
    }
    Ok((
        data,
        SavedInstall {
            package,
            restore_only,
        },
    ))
}

fn adoptions(
    game: &Path,
    library: &Path,
) -> io::Result<std::collections::BTreeMap<&'static str, (PathBuf, SavedInstall)>> {
    files::separate(game, library)?;
    let mut matches = std::collections::BTreeMap::new();
    let backups = library.join("backups");
    if !files::directory(&backups, false)? {
        return Ok(matches);
    }
    let mut active = active_paths(library)?;
    active.extend(crate::custom::active_paths(library)?);
    for entry in fs::read_dir(backups)? {
        let entry = entry?;
        if !entry.file_name().to_string_lossy().starts_with("session-")
            || !entry.file_type()?.is_dir()
            || !files::directory(&entry.path(), false).unwrap_or(false)
        {
            continue;
        }
        // Restrict the candidate set to actual catalog IDs. Old previews
        // used randomized session folder names; these are never game paths.
        for package in fs::read_dir(entry.path())? {
            let package = package?;
            let Some(name) = package.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let Ok(r) = catalog::find(&name) else {
                continue;
            };
            if matches
                .get(&r.id)
                .is_some_and(|(_, item): &(PathBuf, SavedInstall)| {
                    item.can_restore() && !item.restore_only
                })
            {
                continue;
            }
            if let Ok((_, item)) = saved_install(game, &package.path(), r, &active)
                && (!matches.contains_key(r.id) || item.can_restore())
            {
                matches.insert(r.id, (package.path(), item));
            }
        }
    }
    Ok(matches)
}

/// Migrate complete pre-library copies without changing the game, loader,
/// or recovery receipts. Occupied destinations never prevent a safe import.
pub(crate) fn cache_moves(game: &Path, library: &Path) -> io::Result<()> {
    let _guard = files::lock(library)?;
    for (id, (saved, item)) in adoptions(game, library)? {
        let r = catalog::find(id)?;
        if item.package.files.len() != r.files.len()
            || files::regular(&library.join("dismissed").join(r.id))?.is_some()
            || files::directory(&library::folder(library, r), false)?
        {
            continue;
        }
        library::store(library, &[(r, None)], |f, dest| {
            files::copy_new(files::read(&saved.join("previous").join(f.0))?, dest, f)
        })?;
    }
    Ok(())
}

pub fn saved_installs(game: &Path, library: &Path) -> io::Result<Vec<SavedInstall>> {
    Ok(adoptions(game, library)?
        .into_values()
        .map(|(_, item)| item)
        .collect())
}

/// IDs from completed, reversible moves. This listing never consults SQLite
/// and remains available if a library package was subsequently removed.
pub fn adopted(game: &Path, library: &Path) -> io::Result<Vec<String>> {
    Ok(saved_installs(game, library)?
        .into_iter()
        .filter(SavedInstall::can_restore)
        .map(|s| s.package.id)
        .collect())
}

// Caller holds the library lock and has checked active slots with begin().
fn available_move(
    game: &Path,
    library: &Path,
    r: &Recipe,
) -> io::Result<(PathBuf, Receipt, SavedInstall)> {
    let (path, _) = adoptions(game, library)?
        .remove(r.id)
        .ok_or(ErrorKind::NotFound)?;
    let (receipt, item) = saved_install(game, &path, r, &[])?;
    if !item.can_restore() {
        return Err(ErrorKind::AlreadyExists.into());
    }
    Ok((path, receipt, item))
}

/// Reuse a verified, complete move for a regular install. Keep the
/// manual restore point intact and never fill gaps in a mod from other files.
pub fn enable_saved(
    game: &Path,
    library: &Path,
    id: &str,
    idle: impl Fn() -> bool,
) -> io::Result<()> {
    let r = catalog::find(id)?;
    let _guard = begin(game, library, r, &idle)?;
    let (saved, _, item) = available_move(game, library, r)?;
    if item.restore_only || files::directory(&library::folder(library, r), false)? {
        return Err(ErrorKind::AlreadyExists.into());
    }
    require_loader(game, r)?;
    library::store(library, &[(r, None)], |f, dest| {
        demand_idle(&idle)?;
        files::copy_new(files::read(&saved.join("previous").join(f.0))?, dest, f)
    })?;
    enable_locked(game, library, r, &idle)
}

/// Explicitly put an adopted package back in the game. The archived proof
/// and originals stay intact; a fresh rollback journal makes retries safe
/// after power loss, with ASIs always published last.
pub fn restore_adopted(
    game: &Path,
    library: &Path,
    id: &str,
    idle: impl Fn() -> bool,
) -> io::Result<()> {
    let r = catalog::find(id)?;
    let _guard = begin(game, library, r, &idle)?;
    let (saved, data, _) = available_move(game, library, r)?;
    let effective = data.recipe(r)?;
    let dest = session(library, r);
    let parent = dest.parent().ok_or_else(invalid)?;
    files::directory(parent, true)?;
    let tmp = tempfile::Builder::new()
        .prefix("staging-")
        .tempdir_in(parent)?;
    for (&file, &action) in effective.files.iter().zip(&data.actions) {
        demand_idle(&idle)?;
        if action == Action::Adopt {
            let input = files::read(&saved.join("previous").join(file.0))?;
            files::copy_new(input, &tmp.path().join("previous").join(file.0), file)?;
        }
    }
    write_receipt(tmp.path(), game, &effective, &data.actions, None)?;
    files::bytes_new(&tmp.path().join("restoring"), b"1")?;
    demand_idle(&idle)?;
    fs::rename(tmp.path(), dest)?;
    restore(game, library, r, &idle, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changed_settings_cannot_be_removed_on_a_race_or_size_overflow() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("MKXFrameLab.ini");
        let store = dir.path().join("library");
        let frame = catalog::find("frame-lab-1").unwrap();
        let file = *frame
            .files
            .iter()
            .find(|&&f| frame.user_settings(f))
            .unwrap();
        fs::write(&config, b"first").unwrap();
        let race = || {
            fs::write(&config, b"second").unwrap();
            true
        };
        assert!(preserve_settings(&store, frame, file, &config, &race).is_err());
        assert_eq!(fs::read(&config).unwrap(), b"second");
        fs::write(&config, vec![7; (1 << 20) + 1]).unwrap();
        assert!(preserve_settings(&store, frame, file, &config, &|| true).is_err());
        assert_eq!(fs::metadata(config).unwrap().len(), (1 << 20) + 1);
    }
}
