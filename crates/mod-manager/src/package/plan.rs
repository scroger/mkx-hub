//! Resolve only supported data shapes. No manifest may request a program,
//! registry edit, shell command, free-form destination or arbitrary DLL.
use super::*;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format: u32,
    id: String,
    name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    author: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    description: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    homepage: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    download: String,
    version: String,
    #[serde(default)]
    online: OnlineStatus,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    compatibility_note: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    requires_runtime: Vec<Runtime>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    requires: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    conflicts: Vec<String>,
    files: Vec<Mapping>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Mapping {
    source: String,
    target: String,
    action: Action,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    original_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    result_sha256: Option<String>,
}

impl Document {
    pub(super) fn portable(&self) -> io::Result<Vec<u8>> {
        let files = self
            .files
            .iter()
            .map(|m| Mapping {
                source: format!("files/{}", m.payload_name()),
                target: m.data.target.clone(),
                action: m.action,
                sha256: Some(m.data.sha.clone()),
                original_sha256: stock::lookup(&m.data.target).map(|(_, _, sha)| sha.to_owned()),
                result_sha256: m.result.clone(),
            })
            .collect();
        let manifest = Manifest {
            format: 1,
            id: self.slug.clone(),
            name: self.name.clone(),
            author: self.attribution.author.clone(),
            description: self.attribution.description.clone(),
            homepage: self.attribution.homepage.clone(),
            download: self.attribution.download.clone(),
            version: self.version.clone(),
            online: self.online,
            compatibility_note: self.compatibility_note.clone(),
            requires_runtime: if self.runtimes.is_empty() {
                self.required_runtimes()
            } else {
                self.runtimes.clone()
            },
            requires: self.requires.clone(),
            conflicts: self.conflicts.clone(),
            files,
        };
        let mut bytes = serde_json::to_vec_pretty(&manifest).map_err(io::Error::other)?;
        bytes.push(b'\n');
        Ok(bytes)
    }
}

fn invalid_manifest() -> io::Error {
    io::Error::new(ErrorKind::InvalidData, "bad-package-manifest")
}
fn conflict() -> io::Error {
    io::Error::new(ErrorKind::InvalidData, "duplicate-target")
}

pub(super) fn simple(paths: &[PathBuf]) -> bool {
    !paths.is_empty()
        && paths.iter().all(|p| {
            p.symlink_metadata().is_ok_and(|m| m.is_file())
                && p.extension().is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("xxx")
                        || ext.eq_ignore_ascii_case("asi")
                        || ext.eq_ignore_ascii_case("rar")
                })
        })
}

fn is_word(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 96
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b' '))
}
fn allowed_asset(name: &str) -> bool {
    let Some((stem, ext)) = name.rsplit_once('.') else {
        return false;
    };
    is_word(stem)
        && ((ext == "xxx"
            && ["char_", "bgnd_", "ui_", "snd_", "dism_"]
                .iter()
                .any(|prefix| stem.starts_with(prefix)))
            || (ext == "tfc" && stem.starts_with("char_")))
}
fn shader_file(path: &str) -> bool {
    path.strip_prefix("binaries/retail/shaderfixes/")
        .is_some_and(|name| {
            !name.contains('/')
                && name
                    .rsplit_once('.')
                    .is_some_and(|(_, ext)| matches!(ext, "txt" | "bin" | "hlsl" | "ini"))
        })
}

fn has_path(doc: &Document, target: &str) -> bool {
    doc.files
        .iter()
        .any(|m| m.data.target.eq_ignore_ascii_case(target))
}
fn allow(doc: &Document, member: &Member) -> io::Result<()> {
    let p = &member.data;
    let key = normalized(&p.target)?;
    let source = normalized(&member.source)?;
    let ext = key.rsplit_once('.').ok_or_else(unsupported)?.1;
    let input = source.rsplit_once('.').ok_or_else(unsupported)?.1;
    let shader = doc
        .files
        .iter()
        .any(|m| m.data.target.starts_with("Binaries/Retail/ShaderFixes/"));
    let converted =
        shader && key == "binaries/retail/z_3dmigoto.asi" && tag(&source) == "d3d11.dll";
    let delta = member.action == Action::Patch;
    if p.size == 0
        || p.size > MAX_FILE
        || !hash(&p.sha)
        || p.target.contains('\\')
        || (delta && (input != "xdelta" || ext != "xxx" || p.size > 32 << 20))
        || (!delta && (input != ext && !converted || member.result.is_some()))
        || member.result.as_ref().is_some_and(|v| !hash(v))
    {
        return Err(invalid_manifest());
    }
    let stock = stock::lookup(&p.target);
    if member.action == Action::Add && stock.is_some()
        || member.action != Action::Add && stock.is_none()
    {
        return Err(invalid_manifest());
    }
    if key.starts_with("binaries/retail/")
        && (!p.target.starts_with("Binaries/Retail/")
            || (key.starts_with("binaries/retail/shaderfixes/")
                && !p.target.starts_with("Binaries/Retail/ShaderFixes/"))
            || !p.target.ends_with(&format!(".{ext}")))
    {
        return Err(invalid_manifest());
    }
    let allowed = if let Some(name) = key.strip_prefix("asset/") {
        allowed_asset(name)
            && (stock.is_some()
                || doc.new_slot() && (name.starts_with("char_") || name.starts_with("dism_")))
    } else if let Some(name) = key.strip_prefix("mkscript/") {
        let stem = name.rsplit_once('.').ok_or_else(unsupported)?.0;
        is_word(stem)
            && matches!(ext, "mko" | "module" | "tweak")
            && ((stock.is_some() && (stem.starts_with("trait_") || stem.starts_with("char_")))
                || (doc.new_slot() && stem.starts_with("char_")))
    } else if key == "config/coalesced.ini"
        || key.starts_with("localization/coalesced.")
        || key == "x64toc.txt"
    {
        stock.is_some() && doc.new_slot() && tag(&source) == tag(&key)
    } else if let Some(file) = key.strip_prefix("binaries/retail/") {
        member.action == Action::Add
            && (shader_file(&key)
                || (file == "d3dx.ini" && shader)
                || (file.ends_with(".asi")
                    && (tag(&source) == file || converted)
                    && is_word(file.trim_end_matches(".asi"))
                    && p.size <= 64 << 20
                    && !matches!(
                        file,
                        "mkx-hub.asi" | "mkxlauncher.asi" | "dinput8.asi" | "mk10.asi"
                    ))
                || (file.ends_with(".ini")
                    && p.size <= MAX_INI
                    && has_path(
                        doc,
                        &format!("Binaries/Retail/{}.asi", file.trim_end_matches(".ini")),
                    ))
                || (file.ends_with("_core.dll")
                    && tag(&source) == file
                    && p.size <= 64 << 20
                    && has_path(
                        doc,
                        &format!("Binaries/Retail/{}.asi", file.trim_end_matches("_core.dll")),
                    )))
    } else {
        false
    };
    if !allowed {
        return Err(unsupported());
    }
    Ok(())
}

impl Document {
    fn new_slot(&self) -> bool {
        self.files.iter().any(|m| {
            let lower = m.data.target.to_ascii_lowercase();
            let Some(name) = lower
                .strip_prefix("asset/char_")
                .and_then(|n| n.strip_suffix(".xxx"))
            else {
                return false;
            };
            m.action == Action::Add
                && is_word(name)
                && has_path(self, &format!("Asset/char_{name}.tfc"))
                && has_path(self, &format!("MKScript/char_{name}.mko"))
                && has_path(self, &format!("Asset/char_{name}_scriptassets.xxx"))
        })
    }

    pub(super) fn validate(&self) -> io::Result<()> {
        self.attribution.validate()?;
        if self.runtimes.len() > 2
            || self.runtimes.windows(2).any(|p| p[0] == p[1])
            || self.runtimes.contains(&Runtime::ThreeDMigoto)
                && !self
                    .files
                    .iter()
                    .any(|m| m.data.target.starts_with("Binaries/Retail/ShaderFixes/"))
            || (!self.compatibility_note.is_empty() && !label(&self.compatibility_note, 1024))
            || !label(&self.name, 192)
            || (!self.version.is_empty() && !label(&self.version, 48))
            || !slug(&self.slug)
            || !(1..=MAX_PARTS).contains(&self.files.len())
            || self.requires.len() + self.conflicts.len() > 64
            || self
                .requires
                .iter()
                .chain(&self.conflicts)
                .any(|s| !slug(s) || s == &self.slug)
        {
            return Err(invalid_manifest());
        }
        let mut targets = BTreeSet::new();
        let mut total = 0;
        for m in &self.files {
            allow(self, m)?;
            if !targets.insert(normalized(&m.data.target)?) {
                return Err(conflict());
            }
            total += m.data.size;
        }
        if total > 2 << 30 {
            return Err(invalid());
        }
        if self
            .files
            .iter()
            .any(|m| shader_file(&m.data.target.to_ascii_lowercase()))
            && !has_path(self, "Binaries/Retail/d3dx.ini")
        {
            return Err(unsupported());
        }
        Ok(())
    }
}

fn member(
    source: &source::Entry,
    target: String,
    action: Action,
    result: Option<String>,
) -> Member {
    let target = stock::lookup(&target).map_or(target, |(canonical, _, _)| canonical.to_owned());
    Member {
        source: source.name.clone(),
        data: Part {
            target,
            sha: source.sha.clone(),
            size: source.size,
        },
        action,
        result,
    }
}

fn manifest(source: &mut Source, index: usize) -> io::Result<Document> {
    let bytes = source.bytes(index, MAX_DESCRIPTOR)?;
    let raw: Manifest =
        serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
            .map_err(|_| invalid_manifest())?;
    if raw.format != 1 || raw.files.len() > MAX_PARTS {
        return Err(invalid_manifest());
    }
    let prefix = source.entries()[index]
        .name
        .rsplit_once('/')
        .map_or(String::new(), |(dir, _)| format!("{dir}/"));
    let mut files = vec![];
    for m in raw.files {
        let path = normalized(&format!("{prefix}{}", m.source))?;
        let src = source
            .entries()
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(&path))
            .ok_or_else(invalid_manifest)?;
        if m.sha256.is_some_and(|v| v != src.sha)
            || m.original_sha256
                .is_some_and(|v| stock::lookup(&m.target).is_none_or(|(_, _, sha)| sha != v))
        {
            return Err(invalid_manifest());
        }
        files.push(member(src, m.target, m.action, m.result_sha256));
    }
    let doc = Document {
        online: raw.online,
        compatibility_note: raw.compatibility_note,
        attribution: Attribution {
            author: raw.author,
            description: raw.description,
            homepage: raw.homepage,
            download: raw.download,
        },
        runtimes: raw.requires_runtime,
        name: raw.name,
        slug: raw.id,
        version: raw.version,
        requires: raw.requires,
        conflicts: raw.conflicts,
        files,
    };
    // Single-resource copies may refer to a legacy CHAR_ name absent
    // from stock. Only their original, separately validated handler can
    // import them. They cannot authorize a new declarative slot.
    if let Err(e) = doc.validate()
        && portable::personal(&doc).is_none()
    {
        return Err(e);
    }
    // Formatting and full hashes can make large shader sets exceed the
    // authoring limit. Only accept that size for an exact hub export.
    if bytes.len() > 256 << 10 && bytes != doc.portable()? {
        return Err(invalid_manifest());
    }
    Ok(doc)
}

fn infer(entry: &source::Entry, shader: bool) -> io::Result<Option<Member>> {
    let name = &entry.name;
    let leaf = tag(name);
    let path = normalized(name)?;
    let lower = tag(&path);
    let ext = lower.rsplit_once('.').map_or("", |(_, ext)| ext);
    let target = if shader && path.split('/').any(|dir| dir == "shaderfixes") {
        format!("Binaries/Retail/ShaderFixes/{leaf}")
    } else if shader && lower == "d3d11.dll" {
        // A Direct3D shader pack uses the supported ASI entry point. Do
        // not shadow system graphics libraries or replace the hub loader.
        "Binaries/Retail/z_3dmigoto.asi".into()
    } else if shader && lower == "d3dcompiler_47.dll" {
        return Ok(None);
    } else if lower == "x64toc.txt" {
        "X64TOC.txt".into()
    } else if lower == "coalesced.ini" {
        "Config/Coalesced.ini".into()
    } else if lower.starts_with("coalesced.") {
        format!("Localization/{leaf}")
    } else if ext == "xdelta" && lower.ends_with(".xxx.xdelta") {
        format!("Asset/{}", &leaf[..leaf.len() - 7])
    } else if matches!(ext, "xxx" | "tfc") {
        format!("Asset/{leaf}")
    } else if matches!(ext, "mko" | "tweak" | "module") {
        format!("MKScript/{leaf}")
    } else if lower == "dinput8.dll"
        || lower == "dinput8.ini"
        || matches!(
            ext,
            "md" | "txt" | "jpg" | "png" | "jpeg" | "json" | "bat" | "cmd" | "exe"
        )
    {
        return Ok(None);
    } else if matches!(ext, "asi" | "ini" | "dll") {
        format!("Binaries/Retail/{leaf}")
    } else {
        return Err(unsupported());
    };
    let op = if ext == "xdelta" {
        Action::Patch
    } else if stock::lookup(&target).is_some() {
        Action::Replace
    } else {
        Action::Add
    };
    Ok(Some(member(entry, target, op, None)))
}

pub(super) fn automatic_slug(files: &[Member]) -> String {
    let mut h = Sha256::new();
    for file in files {
        h.update(file.data.sha.as_bytes());
        h.update(file.data.target.as_bytes());
    }
    format!("local-{}", &files::digest(&h.finalize())[..24])
}

fn automatic(source: &Source, files: Vec<Member>, title: &str) -> io::Result<Document> {
    let slug = automatic_slug(&files);
    let mut name = source.title.chars().take(78).collect::<String>();
    if !title.is_empty() {
        name.push_str(" · ");
        name.push_str(title);
    }
    let doc = Document {
        online: OnlineStatus::Untested,
        compatibility_note: String::new(),
        attribution: Default::default(),
        runtimes: vec![],
        slug,
        name,
        version: String::new(),
        requires: vec![],
        conflicts: vec![],
        files,
    };
    doc.validate()?;
    Ok(doc)
}

pub(super) fn build(source: &mut Source) -> io::Result<Option<Vec<Document>>> {
    let manifests: Vec<_> = source
        .entries()
        .iter()
        .enumerate()
        .filter(|(_, e)| tag(&e.name).eq_ignore_ascii_case(FORMAT))
        .map(|(i, _)| i)
        .collect();
    if let [index] = manifests.as_slice() {
        return Ok(Some(vec![manifest(source, *index)?]));
    }
    if !manifests.is_empty() {
        return Err(invalid_manifest());
    }
    let mut shader = false;
    let mut compound = false;
    for f in source.entries() {
        let name = normalized(&f.name)?;
        shader |= name.split('/').any(|dir| dir == "shaderfixes");
        compound |= matches!(
            name.rsplit('.').next(),
            Some("mko" | "module" | "tweak" | "tfc" | "xdelta")
        ) || tag(&name) == "x64toc.txt";
    }
    if !shader && !compound {
        return Ok(None);
    }
    let mut outputs = BTreeMap::<String, Member>::new();
    for src in source.entries() {
        let Some(m) = infer(src, shader)? else {
            continue;
        };
        let key = normalized(&m.data.target)?;
        if let Some(prev) = outputs.get(&key) {
            if prev.data != m.data {
                return Err(conflict());
            }
            continue;
        }
        outputs.insert(key, m);
    }
    let (render, other): (Vec<_>, Vec<_>) = outputs
        .into_values()
        .partition(|m| shader && m.data.target.starts_with("Binaries/"));
    let mut docs = vec![];
    let split = !render.is_empty() && !other.is_empty();
    if !render.is_empty() {
        docs.push(automatic(source, render, if split { "FX" } else { "" })?);
    }
    if !other.is_empty() {
        docs.push(automatic(source, other, if split { "Asset" } else { "" })?);
    }
    if docs.is_empty() {
        return Err(unsupported());
    }
    Ok(Some(docs))
}
