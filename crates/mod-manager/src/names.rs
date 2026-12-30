//! User labels belong to the library, not the package, its manifest or the game.
use crate::{Package, SavedInstall, Snapshot, files, install};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{self, ErrorKind, Read, Write};
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Naming {
    #[default]
    Fixed,
    Automatic,
    Local(String),
}

const LIMIT: usize = 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Names {
    version: u8,
    names: BTreeMap<String, String>,
}

fn read(path: &Path) -> io::Result<Vec<u8>> {
    let mut raw = Vec::new();
    files::read(path)?
        .take((LIMIT + 1) as u64)
        .read_to_end(&mut raw)?;
    if raw.is_empty() || raw.len() > LIMIT {
        return Err(files::invalid());
    }
    Ok(raw)
}

pub fn valid(name: &str) -> bool {
    name.chars().count() <= 80 && crate::package::label(name, 320)
}

fn load(path: &Path) -> io::Result<(Names, Vec<u8>)> {
    if files::regular(path)?.is_none() {
        return Ok((
            Names {
                version: 1,
                names: BTreeMap::new(),
            },
            Vec::new(),
        ));
    }
    let raw = read(path)?;
    let names: Names = serde_json::from_slice(&raw).map_err(|_| files::invalid())?;
    if names.version != 1 || names.names.values().any(|name| !valid(name)) {
        return Err(files::invalid());
    }
    Ok((names, raw))
}

/// Use the verified package ID to keep two variants sharing a target distinct.
/// Names never select a path or grant access to a package.
pub fn apply(lib: &Path, snapshot: &mut Snapshot, saved: &mut [SavedInstall]) -> io::Result<()> {
    let (book, _) = load(&lib.join("names.json"))?;
    for p in snapshot
        .library
        .iter_mut()
        .chain(&mut snapshot.installed)
        .chain(saved.iter_mut().map(|s| &mut s.package))
    {
        if p.naming != Naming::Fixed {
            p.naming = book
                .names
                .get(&p.id)
                .map_or(Naming::Automatic, |s| Naming::Local(s.clone()));
        }
    }
    Ok(())
}

pub fn rename(lib: &Path, package: &Package, name: &str) -> io::Result<()> {
    if package.id.is_empty() || package.naming == Naming::Fixed {
        return Err(ErrorKind::InvalidInput.into());
    }
    let _guard = files::lock(lib)?;
    // A recognized manual installation can have a customized INI and no
    // pristine library copy. Only its catalog identity is needed for a label.
    let manual = package.status == crate::Status::Installed
        && crate::catalog::find(&package.id).is_ok_and(|recipe| recipe.kind == package.kind);
    if !manual {
        crate::copy_folder(lib, &package.id)?;
    }
    let name = name.trim();
    if !name.is_empty() && !valid(name) {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "invalid-local-name",
        ));
    }
    update(
        lib,
        &package.id,
        if name == package.name { "" } else { name },
    )
}

pub fn forget(lib: &Path, id: &str) -> io::Result<()> {
    let _guard = files::lock(lib)?;
    update(lib, id, "")
}

fn update(lib: &Path, id: &str, name: &str) -> io::Result<()> {
    let path = lib.join("names.json");
    let (mut book, original) = load(&path)?;
    if name.is_empty() {
        if book.names.remove(id).is_none() {
            return Ok(());
        }
    } else {
        book.names.insert(id.to_owned(), name.to_owned());
    }
    let raw = serde_json::to_vec(&book).map_err(io::Error::other)?;
    if raw.len() > LIMIT {
        return Err(files::invalid());
    }
    if original.is_empty() {
        return files::bytes_new(&path, &raw);
    }
    let mut next = tempfile::NamedTempFile::new_in(lib)?;
    next.write_all(&raw)?;
    next.as_file().sync_all()?;
    install::park_verified(
        &path,
        &|| true,
        |candidate| {
            if read(candidate)? != original {
                return Err(files::invalid());
            }
            Ok(())
        },
        Some(next),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Status, catalog};
    use std::fs;

    #[test]
    fn labels_follow_identity_across_tables_without_mutating_sources() -> io::Result<()> {
        let t = tempfile::tempdir()?;
        let root = t.path();
        let a = catalog::find("mkxhook")?.package(Status::Ready);
        let b = catalog::find("mkxhook-60")?.package(Status::Ready);
        assert_eq!(a.files[0], b.files[0]);
        for p in [&a, &b] {
            let path = root.join("library").join(&p.id);
            fs::create_dir_all(&path)?;
            fs::write(path.join("mkxmod.json"), b"original")?;
        }
        rename(root, &a, "  Мой мод  ")?;
        rename(root, &b, "Кадры 60")?;
        let mut data = Snapshot {
            library: vec![b.clone(), a.clone()],
            installed: vec![a.clone()],
            ..Default::default()
        };
        data.installed[0].status = Status::Installed;
        let mut old = vec![SavedInstall {
            package: b.clone(),
            restore_only: false,
        }];
        apply(root, &mut data, &mut old)?;
        assert_eq!(data.installed[0].naming, Naming::Local("Мой мод".into()));
        assert_eq!(data.library[0].naming, Naming::Local("Кадры 60".into()));
        assert_eq!(old[0].package.naming, data.library[0].naming);
        assert_eq!(data.library[1].name, a.name);
        assert_eq!(
            fs::read(root.join("library/mkxhook/mkxmod.json"))?,
            b"original"
        );
        rename(root, &a, "")?;
        forget(root, &b.id)?;
        apply(root, &mut data, &mut old)?;
        assert_eq!(data.library, [b, a]);
        Ok(())
    }

    #[test]
    fn recognized_manual_install_does_not_need_a_pristine_copy_for_a_label() -> io::Result<()> {
        let t = tempfile::tempdir()?;
        let root = t.path();
        let mut p = catalog::find("mkxhook")?.package(Status::Installed);
        p.conflicts.push("Binaries/Retail/MKXHook.ini".into());
        rename(root, &p, "Мои настройки")?;
        let mut data = Snapshot {
            installed: vec![p.clone()],
            ..Default::default()
        };
        apply(root, &mut data, &mut [])?;
        assert_eq!(
            data.installed[0].naming,
            Naming::Local("Мои настройки".into())
        );
        assert_eq!(data.installed[0].conflicts, p.conflicts);
        assert!(!root.join("library").exists());
        p.status = Status::Ready;
        assert!(rename(root, &p, "Пропавшая копия").is_err());
        p.status = Status::Installed;
        p.id = "unrecognized".into();
        assert!(rename(root, &p, "Другой мод").is_err());
        Ok(())
    }

    #[test]
    fn invalid_names_and_unrecognized_name_files_are_not_published() -> io::Result<()> {
        let t = tempfile::tempdir()?;
        let root = t.path();
        fs::create_dir_all(root.join("library/mkxhook"))?;
        let mut p = catalog::find("mkxhook")?.package(Status::Ready);
        assert!(valid(&"Ж".repeat(80)));
        for value in ["a\nb", "A\u{202e}B", &"a".repeat(81)] {
            assert!(rename(root, &p, value).is_err());
        }
        p.naming = Naming::Fixed;
        assert!(rename(root, &p, "new").is_err());
        let path = root.join("names.json");
        assert!(!path.exists());
        fs::write(&path, b"personal data")?;
        p.naming = Naming::Automatic;
        assert!(rename(root, &p, "name").is_err());
        assert_eq!(fs::read(path)?, b"personal data");
        Ok(())
    }
}
