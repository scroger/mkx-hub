//! One review for picker and shell drops. Each archive or folder is its
//! own source. Loose files stay together so sidecars cannot cross packages.
use super::*;

#[derive(Clone, Debug, Eq, PartialEq)]
struct Input {
    paths: Vec<PathBuf>,
    packages: Vec<Package>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Batch {
    inputs: Vec<Input>,
    additions: Vec<Package>,
    skipped: usize,
}

impl Batch {
    pub fn additions(&self) -> &[Package] {
        &self.additions
    }
    pub fn skipped(&self) -> usize {
        self.skipped
    }

    /// Check all decisions once more before the first write. Each importer
    /// reopens its own input and verifies the exact bytes as it copies.
    pub fn commit(&self, library: &Path) -> io::Result<()> {
        if self.additions.is_empty() {
            return Ok(());
        }
        if *self != prepare(self.inputs.clone(), library)? {
            return Err(io::Error::new(ErrorKind::InvalidData, "different-import"));
        }
        // A single importer already performs the full check before writing.
        if let [input] = self.inputs.as_slice() {
            return import_reviewed(&input.paths, library, &input.packages).map(drop);
        }
        let mut pending = self
            .additions
            .iter()
            .map(|p| p.import_key.as_str())
            .collect::<BTreeSet<_>>();
        let mut jobs = Vec::new();
        for input in &self.inputs {
            if inspect(&input.paths)? != input.packages {
                return Err(io::Error::new(ErrorKind::InvalidData, "different-import"));
            }
            let mut add = false;
            for p in &input.packages {
                add |= pending.remove(p.import_key.as_str());
            }
            if add {
                jobs.push(input);
            }
        }
        for input in jobs {
            import_reviewed(&input.paths, library, &input.packages)?;
        }
        Ok(())
    }
}

pub fn review(paths: &[PathBuf], library: &Path) -> io::Result<Batch> {
    if !(1..=MAX_PACKAGES).contains(&paths.len()) {
        return Err(invalid());
    }
    let mut groups = Vec::new();
    let mut loose = Vec::new();
    let mut seen = BTreeSet::new();
    for path in paths {
        if !path.is_absolute() {
            return Err(invalid());
        }
        if !seen.insert(path) {
            continue;
        }
        let dir = path.symlink_metadata()?.is_dir();
        let manifest = path
            .file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case(FORMAT));
        if dir
            || manifest
            || path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("zip"))
        {
            if dir || manifest {
                let folder = if dir {
                    path.as_path()
                } else {
                    path.parent().ok_or_else(invalid)?
                };
                files::separate(folder, library)?;
            }
            groups.push(vec![path.clone()]);
        } else {
            loose.push(path.clone());
        }
    }
    if !loose.is_empty() {
        groups.push(loose);
    }
    let mut inputs = Vec::new();
    let mut count = 0;
    for paths in groups {
        let packages = inspect(&paths)?;
        count += packages.len();
        if count > MAX_PACKAGES {
            return Err(invalid());
        }
        inputs.push(Input { paths, packages });
    }
    prepare(inputs, library)
}

fn prepare(inputs: Vec<Input>, library: &Path) -> io::Result<Batch> {
    let offered = inputs.iter().flat_map(|i| i.packages.iter());
    let mut seen = existing_keys(library, offered.clone())?;
    let mut additions = Vec::new();
    let mut skipped = 0;
    for p in offered {
        if seen.insert(p.import_key.clone()) {
            additions.push(p.clone());
        } else {
            skipped += 1;
        }
    }
    Ok(Batch {
        inputs,
        additions,
        skipped,
    })
}

/// Match all parts, never just the main ASI. Only a verified library copy
/// counts. An unrelated unreadable package cannot veto a new import.
pub(crate) fn existing_keys<'a>(
    lib: &Path,
    offered: impl Iterator<Item = &'a Package>,
) -> io::Result<BTreeSet<String>> {
    let mut keys = BTreeSet::new();
    let mut docs = BTreeSet::new();
    let mut personal = BTreeSet::new();
    for p in offered {
        if is_package(&p.id) {
            docs.insert(p.import_key.as_str());
        } else if crate::custom::is_custom(&p.id) {
            personal.insert(p.import_key.as_str());
        } else {
            let r = catalog::find(&p.id)?;
            if crate::library::verify(lib, r).is_ok() {
                keys.insert(p.id.clone());
            }
        }
    }
    if !docs.is_empty() {
        for id in list(lib, "library")? {
            let path = folder(lib, "library", &id)?;
            let Ok(doc) = Document::from_dir(&path, &id) else {
                continue;
            };
            let key = doc.import_key()?;
            if docs.contains(key.as_str()) && doc.verify(&path).is_ok() {
                keys.insert(key);
            }
        }
    }
    if !personal.is_empty() {
        for id in crate::custom::ids(lib, "library")? {
            let path = crate::custom::directory(lib, "library", &id)?;
            let Ok(bundle) = Bundle::read(&path, &id) else {
                continue;
            };
            let key = bundle.import_key()?;
            if personal.contains(key.as_str()) && bundle.verify(&path).is_ok() {
                keys.insert(key);
            }
        }
    }
    Ok(keys)
}
