//! Optional declarative packages and structural import. Only data operations
//! on a fixed set of MKX slots are supported. Names never grant permissions.
use super::*;
use crate::OnlineStatus;
#[path = "package/batch.rs"]
mod batch;
use crate::{patch, source::normalized, stock};
pub(crate) use batch::existing_keys;
pub use batch::{Batch, review};
use std::collections::BTreeMap;

#[path = "package/session.rs"]
mod deployment;
#[path = "package/plan.rs"]
mod plan;
#[path = "package/portable.rs"]
pub(crate) mod portable;
#[path = "package/selection.rs"]
mod selection;
#[path = "package/source.rs"]
mod source;
pub(crate) use deployment::{restore, tracked};
pub use selection::activation_order;
#[cfg(test)]
#[path = "package/runtime_tests.rs"]
mod runtime_tests;
#[cfg(test)]
#[path = "package/tests.rs"]
mod tests;

pub use deployment::{
    active_paths, detach, disable, enable, has_session, restore_all, verify_active,
};
use source::Source;
pub fn merge(game: &Path, library: &Path, data: &mut Snapshot) -> io::Result<()> {
    files::separate(game, library)?;
    deployment::merge(game, library, data)
}

const MAX_PARTS: usize = 1024;
const MAX_DESCRIPTOR: u64 = 2 << 20;
const FORMAT: &str = "mkxmod.json";

fn unsupported() -> io::Error {
    ErrorKind::Unsupported.into()
}

pub fn is_package(id: &str) -> bool {
    id.strip_prefix("pack-").is_some_and(hash)
}

/// Capabilities with fixed, locally verified providers. A file name alone
/// is never a request to load code, add a DLL or download a dependency.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
pub enum Runtime {
    #[serde(rename = "asi_loader")]
    AsiLoader,
    #[serde(rename = "3dmigoto")]
    ThreeDMigoto,
}

pub(crate) fn inferred_runtimes<'a>(targets: impl Iterator<Item = &'a str>) -> Vec<Runtime> {
    let mut loader = false;
    let mut shader = false;
    for target in targets {
        loader |= target.ends_with(".asi");
        shader |= target.starts_with("Binaries/Retail/ShaderFixes/");
    }
    if shader {
        vec![Runtime::AsiLoader, Runtime::ThreeDMigoto]
    } else if loader {
        vec![Runtime::AsiLoader]
    } else {
        vec![]
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Action {
    Add,
    Replace,
    Patch,
}

#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
struct Member {
    source: String,
    data: Part,
    action: Action,
    #[serde(default)]
    result: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
struct Document {
    #[serde(default, skip_serializing_if = "Attribution::empty")]
    attribution: Attribution,
    // Omit the default to preserve IDs and receipts of pre-status packages.
    #[serde(default, skip_serializing_if = "OnlineStatus::untested")]
    online: OnlineStatus,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    compatibility_note: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    runtimes: Vec<Runtime>,
    version: String,
    name: String,
    slug: String,
    requires: Vec<String>,
    conflicts: Vec<String>,
    files: Vec<Member>,
}

/// Optional display data from the package author. No link is followed
/// during import, discovery, installation, launch or recovery.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attribution {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub homepage: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub download: String,
}

impl Attribution {
    fn empty(&self) -> bool {
        self.author.is_empty()
            && self.description.is_empty()
            && self.homepage.is_empty()
            && self.download.is_empty()
    }

    fn validate(&self) -> io::Result<()> {
        if !self.author.is_empty() && !label(&self.author, 192) {
            return Err(io::Error::new(ErrorKind::InvalidData, "bad-mod-author"));
        }
        if !self.description.is_empty()
            && (self.description.len() > 4096
                || self.description.trim().is_empty()
                || self
                    .description
                    .lines()
                    .any(|line| line.chars().any(invalid_text_char)))
        {
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                "bad-mod-description",
            ));
        }
        for address in [&self.homepage, &self.download] {
            if !address.is_empty() && web_link(address).is_none() {
                return Err(io::Error::new(ErrorKind::InvalidData, "bad-mod-link"));
            }
        }
        Ok(())
    }
}

/// Parse once for display and again before handing a canonical URL to
/// Windows. A link can only refer to an HTTPS website, never a local file.
pub fn web_link(raw: &str) -> Option<url::Url> {
    if !label(raw, 2048) || raw.contains(['\\', '"']) || raw.chars().any(char::is_whitespace) {
        return None;
    }
    let (_, after_scheme) = raw.split_once("://")?;
    let authority = after_scheme.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains(['@', '%']) {
        return None;
    }
    let url = url::Url::parse(raw).ok()?;
    let domain = url.domain()?.trim_end_matches('.');
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || !domain.contains('.')
        || domain.split('.').any(str::is_empty)
    {
        return None;
    }
    Some(url)
}

// These stable IDs can be provided by a verified installation without
// a manifest. A user-supplied label must not stand in for the actual ASI.
fn known_plugin(id: &str) -> Option<&'static catalog::Recipe> {
    catalog::find(id)
        .ok()
        .filter(|r| matches!(r.kind, Kind::Hook | Kind::Hook60 | Kind::FrameLab))
}

/// Use the catalog label for requirements that refer to a known plugin.
pub fn plugin_name(id: &str) -> Option<&'static str> {
    known_plugin(id).map(|p| p.name)
}

pub(crate) use deployment::require_unused;

fn slug(value: &str) -> bool {
    (1..=64).contains(&value.len())
        && value.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'_')
        })
        && value.as_bytes()[0].is_ascii_alphanumeric()
}

fn invalid_text_char(c: char) -> bool {
    c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

pub(crate) fn label(value: &str, limit: usize) -> bool {
    !value.trim().is_empty() && value.len() <= limit && !value.chars().any(invalid_text_char)
}

fn tag(target: &str) -> &str {
    target.rsplit('/').next().unwrap_or_default()
}
fn layer(library: &Path, category: &str) -> PathBuf {
    library.join("packages").join(category)
}
pub(crate) fn folder(library: &Path, category: &str, id: &str) -> io::Result<PathBuf> {
    if !is_package(id) {
        return Err(invalid());
    }
    Ok(layer(library, category).join(id))
}

fn list(library: &Path, category: &str) -> io::Result<BTreeSet<String>> {
    let root = layer(library, category);
    let mut ids = BTreeSet::new();
    if files::directory(&root, false)? {
        for entry in fs::read_dir(root)? {
            let entry = entry?;
            let id = entry.file_name().into_string().map_err(|_| invalid())?;
            if !is_package(&id)
                || !files::directory(&entry.path(), false)?
                || ids.len() >= MAX_PACKAGES
            {
                return Err(invalid());
            }
            ids.insert(id);
        }
    }
    Ok(ids)
}

// Sealing a small digest keeps large shader inventories within DPAPI's
// record limit. The bounded document is always authenticated before use.
fn write_doc(path: &Path, document: &impl Serialize) -> io::Result<()> {
    let bytes = serde_json::to_vec(document).map_err(io::Error::other)?;
    if bytes.len() as u64 > MAX_DESCRIPTOR {
        return Err(invalid());
    }
    let proof = install::seal(&Sha256::digest(&bytes))?;
    let mut file = (proof.len() as u32).to_le_bytes().to_vec();
    file.extend(proof);
    file.extend(bytes);
    files::bytes_new(path, &file)
}

fn read_doc<T: serde::de::DeserializeOwned>(path: &Path) -> io::Result<T> {
    let mut raw = Vec::new();
    files::read(path)?
        .take(MAX_DESCRIPTOR + 16389)
        .read_to_end(&mut raw)?;
    let len = u32::from_le_bytes(raw.get(..4).ok_or_else(invalid)?.try_into().unwrap()) as usize;
    if len == 0 || len > 16384 {
        return Err(invalid());
    }
    let (proof, bytes) = raw[4..].split_at_checked(len).ok_or_else(invalid)?;
    if bytes.len() as u64 > MAX_DESCRIPTOR
        || install::unseal(proof)?[..] != Sha256::digest(bytes)[..]
    {
        return Err(invalid());
    }
    serde_json::from_slice(bytes).map_err(|_| invalid())
}

impl Document {
    fn required_runtimes(&self) -> Vec<Runtime> {
        let mut result = inferred_runtimes(self.files.iter().map(|m| m.data.target.as_str()));
        result.extend(&self.runtimes);
        result.sort_unstable();
        result.dedup();
        result
    }

    fn import_key(&self) -> io::Result<String> {
        // Outer ZIP and folder names, source wrappers and file ordering
        // change on repack. The destination, operation and all inputs matter.
        let mut canonical = self.clone();
        canonical.name.clear();
        // Mirrors and attribution do not create a new installable mod.
        canonical.attribution = Attribution::default();
        if canonical.slug.starts_with("local-") && canonical.version.is_empty() {
            canonical.slug.clear();
        }
        canonical.runtimes = self.required_runtimes();
        canonical.requires.sort();
        canonical.conflicts.sort();
        for m in &mut canonical.files {
            m.source.clear();
            m.data.target.make_ascii_lowercase();
        }
        canonical
            .files
            .sort_by(|a, b| a.data.target.cmp(&b.data.target));
        canonical.id()
    }

    fn id(&self) -> io::Result<String> {
        Ok(format!(
            "pack-{}",
            files::digest(&Sha256::digest(
                serde_json::to_vec(self).map_err(io::Error::other)?
            ))
        ))
    }

    fn from_dir(dir: &Path, id: &str) -> io::Result<Self> {
        let doc: Self = read_doc(&dir.join("package"))?;
        doc.validate()?;
        if doc.id()? != id {
            return Err(invalid());
        }
        Ok(doc)
    }

    fn describe(&self) -> io::Result<Package> {
        self.validate()?;
        let kind = if self
            .files
            .iter()
            .any(|m| m.data.target.starts_with("Binaries/Retail/ShaderFixes/"))
        {
            Kind::Shader
        } else if self.files.iter().any(|m| m.action == Action::Patch) {
            Kind::Patch
        } else if self.files.iter().any(|m| m.data.target.ends_with(".asi")) {
            Kind::Unknown
        } else {
            Kind::Skin
        };
        let files = self
            .files
            .iter()
            .map(|m| m.data.target.clone())
            .collect::<Vec<_>>();
        let name = if self.version.is_empty() {
            self.name.clone()
        } else {
            format!("{} {}", self.name, self.version)
        };
        Ok(Package {
            id: self.id()?,
            naming: if self.version.is_empty()
                && self.slug.starts_with("local-")
                && self.attribution.empty()
                && self.slug == plan::automatic_slug(&self.files)
            {
                crate::names::Naming::Automatic
            } else {
                crate::names::Naming::Fixed
            },
            kind,
            name,
            files,
            status: Status::Ready,
            conflicts: vec![],
            size: self.files.iter().map(|p| p.data.size).sum(),
            sha256: self.files[0].data.sha.clone(),
            online: self.online,
            compatibility_note: self.compatibility_note.clone(),
            attribution: self.attribution.clone(),
            requires: self.requires.clone(),
            runtimes: self.required_runtimes(),
            import_key: self.import_key()?,
            loader: None,
        })
    }

    fn verify(&self, path: &Path) -> io::Result<()> {
        let layout = Layout::read(path)?;
        for (n, item) in self.files.iter().enumerate() {
            item.data
                .check(&path.join(layout.relative(n, &item.payload_name())))?;
        }
        Ok(())
    }
}

fn stage(
    source: &mut Source,
    docs: &[Document],
    library: &Path,
    expected: &[Package],
) -> io::Result<Vec<Package>> {
    let reviewed = docs
        .iter()
        .map(Document::describe)
        .collect::<io::Result<Vec<_>>>()?;
    if reviewed != expected || expected.is_empty() {
        return Err(invalid());
    }
    let _guard = files::lock(library)?;
    let mut all = list(library, "library")?;
    let mut seen = existing_keys(library, reviewed.iter())?;
    all.extend(
        reviewed
            .iter()
            .filter(|p| !seen.contains(&p.import_key))
            .map(|p| p.id.clone()),
    );
    if all.len() > MAX_PACKAGES {
        return Err(invalid());
    }
    files::directory(&layer(library, "library"), true)?;
    let mut staged = vec![];
    let entries = source
        .entries()
        .iter()
        .enumerate()
        .map(|(i, f)| (f.name.clone(), i))
        .collect::<BTreeMap<_, _>>();
    for (doc, p) in docs.iter().zip(&reviewed) {
        if !seen.insert(p.import_key.clone()) {
            continue;
        }
        let path = folder(library, "library", &p.id)?;
        if files::directory(&path, false)? {
            Document::from_dir(&path, &p.id)?.verify(&path)?;
            continue;
        }
        let temp = staging(library)?;
        for m in &doc.files {
            let index = *entries.get(&m.source).ok_or_else(invalid)?;
            let payload = staging_file(temp.path(), &m.payload_name())?;
            let mut out = fs::File::create_new(&payload)?;
            source.copy(index, &mut out)?;
            out.sync_all()?;
            drop(out);
            if m.data.target.ends_with(".asi") || m.data.target.ends_with(".dll") {
                let mut bytes = Vec::new();
                files::read(&payload)?
                    .take((64 << 20) + 1)
                    .read_to_end(&mut bytes)?;
                if !super::input::executable(&bytes) {
                    return Err(unsupported());
                }
                if tag(&m.source).eq_ignore_ascii_case("d3d11.dll") {
                    // Only the shader runtime layout can use the ASI slot. This
                    // classification is not a trust decision or code signature.
                    if ![b"3DMigoto".as_slice(), b"ShaderFixes", b"d3dx.ini"]
                        .iter()
                        .all(|word| {
                            bytes
                                .windows(word.len())
                                .any(|s| s.eq_ignore_ascii_case(word))
                        })
                    {
                        return Err(unsupported());
                    }
                }
            }
        }
        doc.verify(temp.path())?;
        write_doc(&temp.path().join("package"), doc)?;
        portable::write(temp.path(), &doc.portable()?)?;
        staged.push((temp, path));
    }
    for (tmp, dest) in staged {
        if files::directory(&dest, false)? {
            return Err(ErrorKind::AlreadyExists.into());
        }
        fs::rename(tmp.path(), dest)?;
    }
    Ok(reviewed)
}

/// Inspect both declarative packages and ordinary file selections. Fallback
/// to the original single-resource reader only for its supported shapes.
pub fn inspect(paths: &[PathBuf]) -> io::Result<Vec<Package>> {
    if plan::simple(paths) {
        return simple_inspect(paths);
    }
    let mut source = Source::open(paths)?;
    let Some(docs) = plan::build(&mut source)? else {
        return simple_inspect(paths);
    };
    if let Some(result) = portable::reimport(&mut source, &docs, None)? {
        return Ok(result);
    }
    docs.iter().map(Document::describe).collect()
}

fn simple_inspect(paths: &[PathBuf]) -> io::Result<Vec<Package>> {
    match paths {
        [path] => super::inspect(path),
        _ => super::inspect_files(paths),
    }
}

pub fn import_reviewed(
    paths: &[PathBuf],
    library: &Path,
    expected: &[Package],
) -> io::Result<Vec<Package>> {
    if expected.is_empty() {
        return Err(invalid());
    }
    for path in paths {
        if path.symlink_metadata()?.is_dir() {
            files::separate(path, library)?;
        } else if path
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case(FORMAT))
        {
            files::separate(path.parent().ok_or_else(invalid)?, library)?;
        }
    }
    if !plan::simple(paths) {
        let mut source = Source::open(paths)?;
        if let Some(docs) = plan::build(&mut source)? {
            if let Some(result) = portable::reimport(&mut source, &docs, Some((library, expected)))?
            {
                return Ok(result);
            }
            return stage(&mut source, &docs, library, expected);
        }
    }
    if expected.iter().any(|p| is_package(&p.id)) {
        return Err(invalid());
    }
    match paths {
        [path] => super::import_reviewed(path, library, expected),
        _ => super::import_files(paths, library, expected),
    }
}

pub fn remove(library: &Path, id: &str) -> io::Result<()> {
    let _guard = files::lock(library)?;
    let dir = folder(library, "library", id)?;
    if files::directory(&folder(library, "sessions", id)?, false)? {
        return Err(ErrorKind::WouldBlock.into());
    }
    let doc = Document::from_dir(&dir, id)?;
    doc.verify(&dir)?;
    let layout = Layout::read(&dir)?;
    let mut expected: Vec<_> = doc
        .files
        .iter()
        .enumerate()
        .map(|(i, m)| layout.relative(i, &m.payload_name()))
        .collect();
    if matches!(layout, Layout::Files) {
        portable::check(&dir, &doc.portable()?, &mut expected)?;
    }
    expected.push(PathBuf::from("package"));
    crate::purge::package(&dir, &expected)
}

/// Require explicit review for code, scripts, global settings or a new slot.
pub fn needs_review(p: &Package) -> bool {
    p.files
        .iter()
        .any(|t| !t.starts_with("Asset/") || stock::lookup(t).is_none())
}
