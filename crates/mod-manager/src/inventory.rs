use crate::{
    Kind, Package, Snapshot, Status,
    catalog::{self, File, LOADER, RETAIL, Recipe},
    files::{self, invalid},
    install, library,
};
use std::collections::{BTreeMap, BTreeSet};
use std::{
    fs,
    io::{self, ErrorKind},
    path::Path,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CodeFile {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

/// Reviewed 3DMigoto presets include configuration from Retail/Mods. Only
/// inspect the top-level names. No recursion, file reads or execution.
pub fn extra_shader_files(game: &Path) -> io::Result<bool> {
    let dir = game.join(RETAIL).join("Mods");
    if !files::directory(&dir, false)? {
        return Ok(false);
    }
    for entry in fs::read_dir(dir)? {
        let name = entry?.file_name().to_string_lossy().to_ascii_lowercase();
        if name != "desktop.ini" && !name.starts_with("disabled") {
            return Ok(true);
        }
    }
    Ok(false)
}

fn code(file: &str) -> bool {
    file.ends_with(".asi") || file.ends_with(".dll")
}

/// Only catalogued code backed by an activated, game-bound session. The
/// launcher and plugin still check the loader, extra ASIs and other DLLs.
pub fn active_code(game: &Path, library: &Path) -> io::Result<Vec<CodeFile>> {
    files::separate(game, library)?;
    let mut list = BTreeMap::new();
    for r in catalog::all() {
        if !install::in_use(library, r)? {
            continue;
        }
        if !install::complete(game, library, r) {
            return Err(invalid());
        }
        library::verify(library, r)?;
        for &spec in &r.files {
            if !r.user_settings(spec) {
                files::check(&game.join(spec.0), r.installed(spec))?;
            }
            if !code(spec.0) {
                continue;
            }
            let info = CodeFile {
                path: spec.0.to_owned(),
                size: spec.1,
                sha256: spec.2.to_owned(),
            };
            if list
                .insert(spec.0, info.clone())
                .is_some_and(|old| old != info)
            {
                return Err(invalid());
            }
        }
    }
    if !list.is_empty() && install::loader(game)?.is_none() {
        return Err(io::Error::new(ErrorKind::NotFound, LOADER));
    }
    Ok(list.into_values().collect())
}

#[derive(Default)]
struct Inventory {
    files: BTreeMap<&'static str, Option<(u64, String)>>,
}

impl Inventory {
    fn build(game: &Path) -> io::Result<Self> {
        let mut inventory = Inventory::default();
        for r in catalog::all() {
            for f in &r.files {
                if inventory.files.contains_key(f.0) {
                    continue;
                }
                let path = game.join(f.0);
                let value = if let Some(meta) = files::regular(&path)? {
                    // Narrow first by the size of one of the known versions.
                    let len = meta.len();
                    let known = catalog::original(f.0).is_some_and(|b| b.1 == len)
                        || catalog::all().iter().any(|r| {
                            r.files
                                .iter()
                                .any(|s| s.0 == f.0 && r.installed(*s).1 == len)
                        });
                    if known {
                        Some(files::measure(
                            &mut files::read(&path)?,
                            len,
                            &mut io::sink(),
                        )?)
                    } else {
                        Some((len, String::new()))
                    }
                } else {
                    None
                };
                inventory.files.insert(f.0, value);
            }
        }
        Ok(inventory)
    }

    fn matches(&self, f: File) -> bool {
        self.files
            .get(f.0)
            .and_then(|v| v.as_ref())
            .is_some_and(|(len, hash)| *len == f.1 && hash == f.2)
    }

    fn exists(&self, path: &str) -> bool {
        self.files.get(path).is_some_and(Option::is_some)
    }

    fn identifies(&self, r: &Recipe) -> bool {
        r.files
            .iter()
            .all(|&f| r.user_settings(f) || self.matches(r.installed(f)))
    }

    fn settings_conflicts(&self, r: &Recipe) -> Vec<String> {
        r.files
            .iter()
            .filter(|&&f| r.user_settings(f) && !self.matches(f))
            .map(|f| f.0.to_owned())
            .collect()
    }

    fn conflict(&self, library: &Path, r: &Recipe, loader: bool) -> io::Result<Vec<String>> {
        let mut conflicts = vec![];
        if !loader && r.files.iter().any(|f| code(f.0)) {
            conflicts.push(LOADER.to_owned());
        }
        if let Some(other) = r.alternate().filter(|v| self.identifies(v)) {
            // A standalone recognized installation can be switched with
            // enable. A live activation instead requires switch_frame_lab.
            if install::in_use(library, other)? {
                let core = r
                    .files
                    .iter()
                    .find(|&&f| r.other_core(f).is_some())
                    .ok_or_else(invalid)?;
                conflicts.push(core.0.to_owned());
            }
            return Ok(conflicts);
        }
        for &f in &r.files {
            let clash = if let Some(original) = catalog::original(f.0) {
                !self.matches(original)
            } else if self.exists(f.0) {
                // Incomplete binary pairs must not be completed implicitly.
                !self.matches(f) || (r.kind == Kind::FrameLab && code(f.0))
            } else {
                r.dependency(f) && files::check(&library::payload(library, r, f), f).is_err()
            };
            if clash {
                conflicts.push(f.0.to_owned());
            }
        }
        Ok(conflicts)
    }
}

fn loose(path: String, kind: Kind, status: Status, len: u64, sha: String) -> Package {
    let name = path.rsplit('/').next().unwrap_or(&path).to_owned();
    Package {
        id: String::new(),
        name,
        kind,
        status,
        files: vec![path],
        conflicts: vec![],
        size: len,
        sha256: sha,
        online: Default::default(),
        compatibility_note: String::new(),
        naming: Default::default(),
        attribution: Default::default(),
        requires: vec![],
        runtimes: vec![],
        import_key: String::new(),
        loader: None,
    }
}

fn unknown_plugins(
    game: &Path,
    dir: &Path,
    recurse: bool,
    seen: &BTreeSet<&str>,
    out: &mut Vec<Package>,
) -> io::Result<()> {
    if !files::directory(dir, false)? {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if recurse && entry.file_type()?.is_dir() {
            unknown_plugins(game, &path, false, seen, out)?;
        } else if path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("asi"))
        {
            let rel = path
                .strip_prefix(game)
                .map_err(|_| invalid())?
                .to_string_lossy()
                .replace('\\', "/");
            if seen.iter().any(|value| value.eq_ignore_ascii_case(&rel)) {
                continue;
            }
            let info = files::regular(&path)?.ok_or_else(invalid)?;
            let sha = if info.len() <= 64 << 20 {
                files::measure(&mut files::read(&path)?, 64 << 20, &mut io::sink())?.1
            } else {
                String::new()
            };
            out.push(loose(
                rel,
                Kind::Unknown,
                Status::Unsupported,
                info.len(),
                sha,
            ));
        }
    }
    Ok(())
}

/// Read-only. No files are created on a first scan, including in the library.
pub fn scan(game: &Path, library: &Path) -> io::Result<Snapshot> {
    files::separate(game, library)?;
    let inv = Inventory::build(game)?;
    let mut out = Snapshot::default();
    let mut seen = BTreeSet::new();
    let reserved = match crate::custom::active_paths(library) {
        Ok(paths) => paths,
        Err(_) => {
            out.pending = true;
            Vec::new()
        }
    };
    let loader = match install::loader(game) {
        Ok(Some(file)) => {
            let mut item = loose(
                LOADER.to_owned(),
                Kind::Loader,
                Status::Installed,
                file.1,
                file.2.to_owned(),
            );
            item.name = if file == catalog::BUNDLED {
                "Ultimate ASI Loader 10.1.2".into()
            } else {
                "dinput8.dll".into()
            };
            out.installed.push(item);
            true
        }
        Ok(None) => false,
        Err(e) if e.kind() == ErrorKind::InvalidData => {
            let meta = files::regular(&game.join(LOADER))?.ok_or_else(invalid)?;
            let hash = if meta.len() <= 64 << 20 {
                files::measure(
                    &mut files::read(&game.join(LOADER))?,
                    64 << 20,
                    &mut io::sink(),
                )?
                .1
            } else {
                String::new()
            };
            out.installed.push(loose(
                LOADER.to_owned(),
                Kind::Loader,
                Status::Changed,
                meta.len(),
                hash,
            ));
            false
        }
        Err(e) => return Err(e),
    };
    for r in catalog::all() {
        let active = install::in_use(library, r)?;
        let installed = inv.identifies(r);
        let occupied = r
            .files
            .iter()
            .find(|f| reserved.iter().any(|p| p.eq_ignore_ascii_case(f.0)));
        let has_copy = files::directory(&library::folder(library, r), false)?;
        if active || has_copy {
            let mut package = if active {
                library::verify(library, r)
            } else {
                library::inspect_copy(library, r)
            }
            .unwrap_or_else(|_| {
                if !active
                    && let Some(old) = r.legacy_replay()
                    && library::verify(library, &old).is_ok()
                {
                    old.package(Status::Outdated)
                } else {
                    r.package(Status::Changed)
                }
            });
            if active {
                let unavailable = package.status == Status::Changed;
                package.conflicts = r
                    .files
                    .iter()
                    .filter(|&&f| !inv.matches(r.installed(f)))
                    .map(|f| f.0.to_owned())
                    .collect();
                let full = installed
                    && occupied.is_none()
                    && (loader || !r.files.iter().any(|f| code(f.0)))
                    && package.status != Status::Changed
                    && install::complete(game, library, r);
                out.pending |= !full;
                package.status = if full {
                    Status::Active
                } else {
                    Status::Changed
                };
                if unavailable {
                    crate::reconcile::missing_copy(&mut package);
                }
            } else if let Some(file) = occupied {
                package.conflicts.push(file.0.to_owned());
            } else if installed {
                package.conflicts.push(r.files[0].0.to_owned());
            } else {
                package.conflicts = inv.conflict(library, r, loader)?;
            }
            out.library.push(package);
        }
        if installed || active {
            for file in &r.files {
                seen.insert(file.0);
            }
            if !active && occupied.is_none() {
                let mut package = r.package(Status::Installed);
                package.conflicts = inv.settings_conflicts(r);
                package.loader = r
                    .loader
                    .filter(|f| files::check(&game.join(LOADER), *f).is_ok())
                    .map(|f| f.2.to_owned());
                out.installed.push(package);
            }
        }
    }
    // A name or an unrelated dinput8.dll is never sufficient evidence of a mod.
    for &path in inv.files.keys() {
        if seen.contains(path) || (!code(path) && catalog::original(path).is_none()) {
            continue;
        }
        let Some((len, sha)) = &inv.files[path] else {
            continue;
        };
        if catalog::original(path).is_some_and(|o| inv.matches(o)) {
            continue;
        }
        out.installed.push(loose(
            path.to_owned(),
            Kind::Unknown,
            Status::Changed,
            *len,
            sha.clone(),
        ));
        seen.insert(path);
    }
    let retail = game.join(RETAIL);
    unknown_plugins(game, &retail, false, &seen, &mut out.installed)?;
    for folder in ["plugins", "scripts", "update"] {
        unknown_plugins(game, &retail.join(folder), true, &seen, &mut out.installed)?;
    }
    Ok(out)
}
