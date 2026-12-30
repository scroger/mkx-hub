//! A portable v1 description accompanies the private library record. Only
//! an explicit import reads it as input. Activation uses the sealed record
//! or the built-in recipe, including for the choice of payload paths.
use super::*;
use catalog::Recipe;

#[cfg(test)]
#[path = "portable_tests.rs"]
mod tests;

impl Member {
    pub(super) fn payload_name(&self) -> String {
        if self.action == Action::Patch {
            format!("{}.xdelta", self.data.target)
        } else if self.data.target.eq_ignore_ascii_case(catalog::MIGOTO)
            && tag(&self.source).eq_ignore_ascii_case("d3d11.dll")
        {
            // A converted shader runtime must pass the same recognition
            // check on reimport as it did in the original folder.
            format!("{}/d3d11.dll", catalog::RETAIL)
        } else {
            self.data.target.clone()
        }
    }
}

pub(crate) fn write(dir: &Path, bytes: &[u8]) -> io::Result<()> {
    files::bytes_new(&dir.join(FORMAT), bytes)
}

pub(crate) fn check(dir: &Path, bytes: &[u8], expected: &mut Vec<PathBuf>) -> io::Result<()> {
    let mut actual = Vec::new();
    files::read(&dir.join(FORMAT))?
        .take(bytes.len() as u64 + 1)
        .read_to_end(&mut actual)?;
    if actual != bytes {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "package-extra-files",
        ));
    }
    expected.push(FORMAT.into());
    Ok(())
}

fn generated(p: Package, files: Vec<Member>) -> Document {
    Document {
        online: OnlineStatus::Untested,
        runtimes: p.runtimes,
        compatibility_note: String::new(),
        attribution: Default::default(),
        version: String::new(),
        name: p.name,
        // A custom import key includes the hashes of all sidecars and
        // excludes any bundled loader, which is not stored in this folder.
        slug: p.import_key.chars().take(64).collect(),
        requires: vec![],
        conflicts: vec![],
        files,
    }
}

impl Recipe {
    fn document(&self) -> Document {
        let files = self
            .files
            .iter()
            .copied()
            .filter(|&f| !self.dependency(f))
            .map(|f| {
                let action = match self.kind {
                    Kind::Patch => Action::Patch,
                    Kind::Skin => Action::Replace,
                    _ => Action::Add,
                };
                Member {
                    source: format!("files/{}", self.raw(f)),
                    data: Part {
                        target: f.0.into(),
                        size: f.1,
                        sha: f.2.into(),
                    },
                    action,
                    result: (action == Action::Patch).then(|| self.installed(f).2.into()),
                }
            })
            .collect();
        generated(self.package(Status::Ready), files)
    }

    pub(crate) fn portable(&self) -> io::Result<Vec<u8>> {
        self.document().portable()
    }
}

impl Bundle {
    fn document(&self) -> io::Result<Document> {
        let package = self.describe()?;
        let files = self
            .parts
            .iter()
            .map(|p| Member {
                source: format!("files/{}", p.target),
                data: p.clone(),
                action: if self.skin() {
                    Action::Replace
                } else {
                    Action::Add
                },
                result: None,
            })
            .collect();
        Ok(generated(package, files))
    }

    pub(in crate::custom) fn portable(&self) -> io::Result<Vec<u8>> {
        self.document()?.portable()
    }
}

// Keep the catalog's exact recipe or the custom validator when a copy
// returns in a new ZIP or folder. Never identify one by id or name alone.
// The parser measured every member, including those without a declared hash.
fn matches(doc: &Document, mut generated: Document) -> bool {
    for (m, expected) in doc.files.iter().zip(&mut generated.files) {
        if !Path::new(&m.source).ends_with(&expected.source) {
            return false;
        }
        expected.source.clone_from(&m.source);
    }
    doc == &generated
}

pub(super) fn personal(doc: &Document) -> Option<Bundle> {
    if !doc.slug.starts_with("custom-") || !(1..=3).contains(&doc.files.len()) {
        return None;
    }
    let b = Bundle {
        version: 1,
        parts: doc.files.iter().map(|m| m.data.clone()).collect(),
        loader: None,
    };
    matches(doc, b.document().ok()?).then_some(b)
}

pub(super) fn reimport(
    source: &mut Source,
    docs: &[Document],
    import: Option<(&Path, &[Package])>,
) -> io::Result<Option<Vec<Package>>> {
    let [doc] = docs else { return Ok(None) };
    let index = |target: &str| {
        let m = doc
            .files
            .iter()
            .find(|m| m.data.target == target)
            .ok_or_else(invalid)?;
        source
            .entries()
            .iter()
            .position(|f| f.name == m.source)
            .ok_or_else(invalid)
    };
    if let Ok(recipe) = catalog::find(&doc.slug)
        && matches(doc, recipe.document())
    {
        let mut item = recipe.package(Status::Ready);
        item.loader = None;
        if let Some((library, expected)) = import {
            if expected != std::slice::from_ref(&item) {
                return Err(invalid());
            }
            let entries = doc
                .files
                .iter()
                .map(|m| Ok((m.data.target.as_str(), index(&m.data.target)?)))
                .collect::<io::Result<BTreeMap<_, _>>>()?;
            let _guard = files::lock(library)?;
            crate::library::store(library, &[(recipe, None)], |f, dest| {
                let i = *entries.get(f.0).ok_or_else(invalid)?;
                files::copy_new(source.reader(i)?, dest, f)
            })?;
            crate::library::verify(library, recipe)?;
        }
        return Ok(Some(vec![item]));
    }
    let Some(b) = personal(doc) else {
        return Ok(None);
    };
    let indices = b
        .parts
        .iter()
        .map(|p| index(&p.target))
        .collect::<io::Result<Vec<_>>>()?;
    for (p, &i) in b.parts.iter().zip(&indices) {
        if input::part(source.reader(i)?, p.size, p.target.clone())? != *p {
            return Err(invalid());
        }
    }
    let item = b.describe()?;
    if let Some((library, expected)) = import {
        if expected != std::slice::from_ref(&item) {
            return Err(invalid());
        }
        // A previous import may have reported a separate loader, so its
        // private ID can differ even when all stored content is identical.
        if !existing_keys(library, expected.iter())?.contains(&item.import_key) {
            discovery::remember(library, &b, |i, p, dest| {
                p.copy(source.reader(indices[i])?, dest, &|| true)
            })?;
        }
    }
    Ok(Some(vec![item]))
}
