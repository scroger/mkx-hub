//! Inputs are always reviewed before publication. Stream loose resource packs
//! directly. Only small folders that can contain recipes or plugins need a ZIP.
use super::*;
use crate::source::{directory_count, normalized};
use std::collections::BTreeMap;
use std::fs::File;
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};
const TOTAL: u64 = 512 << 20;
const PLUGIN: u64 = 64 << 20;
const LOOSE_TOTAL: u64 = 2 << 30;

#[cfg(test)]
#[path = "custom_input_tests.rs"]
mod tests;

fn unsupported() -> io::Error {
    ErrorKind::Unsupported.into()
}

struct Local {
    name: String,
    path: PathBuf,
    size: u64,
}

#[derive(Default)]
struct Selection {
    names: BTreeSet<String>,
    files: Vec<Local>,
    total: u64,
}

impl Selection {
    fn add(&mut self, root: &Path, path: &Path) -> io::Result<()> {
        let rel = path.strip_prefix(root).map_err(|_| invalid())?;
        let name = rel
            .to_str()
            .ok_or_else(invalid)?
            .replace(std::path::MAIN_SEPARATOR, "/");
        if self.names.len() >= 2048
            || rel.components().count() > 12
            || name.contains('\\')
            || !self.names.insert(normalized(&name)?)
        {
            return Err(invalid());
        }
        if path.symlink_metadata()?.is_dir() {
            return self.folder(root, path);
        }
        let size = files::regular(path)?.ok_or_else(invalid)?.len();
        if size > MAX_FILE || size > LOOSE_TOTAL - self.total {
            return Err(invalid());
        }
        self.total += size;
        self.files.push(Local {
            name,
            path: path.to_owned(),
            size,
        });
        Ok(())
    }

    fn folder(&mut self, root: &Path, dir: &Path) -> io::Result<()> {
        if !files::directory(dir, false)? {
            return Err(invalid());
        }
        for item in fs::read_dir(dir)? {
            self.add(root, &item?.path())?;
        }
        Ok(())
    }

    fn process(self, import: Import) -> io::Result<Vec<Package>> {
        if self
            .files
            .iter()
            .any(|f| f.name.to_ascii_lowercase().ends_with(".rar"))
        {
            return Err(asset::reject("rar-volumes"));
        }
        // Preserve the catalog route for known individual skins, including
        // alternative variants. Large raw packs cannot be catalog recipes.
        let assets = self.files.iter().all(|f| {
            let leaf = f
                .name
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase();
            leaf.ends_with(".xxx") || metadata(&leaf)
        });
        let possible_catalog = self
            .files
            .iter()
            .filter(|file| {
                file.path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("xxx"))
            })
            .all(|file| {
                let leaf = file.name.rsplit('/').next().unwrap_or_default();
                catalog::all()
                    .iter()
                    .filter(|r| r.kind == Kind::Skin)
                    .any(|r| {
                        r.files[0].1 == file.size
                            && r.files[0]
                                .0
                                .rsplit('/')
                                .next()
                                .is_some_and(|name| name.eq_ignore_ascii_case(leaf))
                    })
            });
        if assets && !possible_catalog {
            return Source::loose(self.files)?.finish(import);
        }
        if self.total > 380 << 20 {
            return Err(invalid());
        }
        let mut tmp = tempfile::NamedTempFile::new()?;
        let mut zip = ZipWriter::new(tmp.as_file_mut());
        for file in self.files {
            zip.start_file(
                file.name,
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
            )?;
            if io::copy(&mut files::read(&file.path)?.take(file.size + 1), &mut zip)? != file.size {
                return Err(invalid());
            }
        }
        zip.finish()?;
        archive(&tmp.into_temp_path(), import)
    }
}

type Import<'a> = Option<(&'a Path, &'a [Package])>;

fn archive(path: &Path, import: Import) -> io::Result<Vec<Package>> {
    match import {
        Some((library, expected)) if !expected.iter().any(|p| is_custom(&p.id)) => {
            return crate::import_reviewed(path, library, expected);
        }
        None => match crate::inspect_zip(path) {
            Err(e) if e.kind() == ErrorKind::Unsupported => (),
            other => return other,
        },
        _ => (),
    }
    Source::open(path)?.finish(import)
}

fn select(source: &Path, import: Import) -> io::Result<Vec<Package>> {
    if !source.is_absolute() {
        return Err(ErrorKind::InvalidInput.into());
    }
    let mut selected = Selection::default();
    if source.symlink_metadata()?.is_dir() {
        if let Some((library, _)) = import {
            files::separate(source, library)?;
        }
        selected.folder(source, source)?;
    } else {
        let ext = source
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        if ext.eq_ignore_ascii_case("ini") || ext.eq_ignore_ascii_case("dll") {
            return Err(asset::reject("no-plugin"));
        }
        if ext.eq_ignore_ascii_case("rar") {
            return Err(asset::reject("rar-volumes"));
        }
        if !ext.eq_ignore_ascii_case("xxx") && !ext.eq_ignore_ascii_case("asi") {
            return archive(source, import);
        }
        let parent = source.parent().ok_or_else(invalid)?;
        selected.add(parent, source)?;
        if ext.eq_ignore_ascii_case("asi") {
            let stem = source
                .file_stem()
                .and_then(|s| s.to_str())
                .ok_or_else(invalid)?;
            if !allowed_stem(stem) {
                return Err(unsupported());
            }
            for name in companions(stem) {
                let path = parent.join(name);
                if files::regular(&path)?.is_some() {
                    selected.add(parent, &path)?;
                }
            }
        }
    }
    selected.process(import)
}

fn select_files(paths: &[PathBuf], import: Import) -> io::Result<Vec<Package>> {
    if !(1..=MAX_PACKAGES).contains(&paths.len()) {
        return Err(invalid());
    }
    let mut selected = Selection::default();
    let mut plugin_dir = None;
    for path in paths {
        if !path.is_absolute() || !path.symlink_metadata()?.is_file() {
            return Err(unsupported());
        }
        let parent = path.parent().ok_or_else(invalid)?;
        let ext = path
            .extension()
            .and_then(|ext| ext.to_str())
            .ok_or_else(unsupported)?;
        match ext.to_ascii_lowercase().as_str() {
            "xxx" => (),
            "asi" if paths.len() == 1 => return select(path, import),
            "asi" | "dll" | "ini" => {
                if plugin_dir.replace(parent).is_some_and(|p| p != parent) {
                    return Err(invalid());
                }
            }
            _ => return Err(unsupported()),
        }
        selected.add(parent, path)?;
    }
    selected.process(import)
}

pub(super) fn inspect(source: &Path) -> io::Result<Vec<Package>> {
    select(source, None)
}

pub(super) fn import_reviewed(
    source: &Path,
    library: &Path,
    expected: &[Package],
) -> io::Result<Vec<Package>> {
    if expected.is_empty() {
        return Err(invalid());
    }
    select(source, Some((library, expected)))
}

pub(super) fn inspect_files(paths: &[PathBuf]) -> io::Result<Vec<Package>> {
    select_files(paths, None)
}

pub(super) fn import_files(
    paths: &[PathBuf],
    library: &Path,
    expected: &[Package],
) -> io::Result<Vec<Package>> {
    if expected.is_empty() {
        return Err(invalid());
    }
    select_files(paths, Some((library, expected)))
}

fn metadata(leaf: &str) -> bool {
    matches!(
        leaf.rsplit_once('.').map(|(_, ext)| ext),
        Some("txt" | "md" | "jpg" | "jpeg" | "png")
    ) || matches!(
        leaf,
        "validation_part1.json" | "validation_part2.json" | "validation_part3.json"
    )
}

fn companions(stem: &str) -> [String; 2] {
    [format!("{stem}_core.dll"), format!("{stem}.ini")]
}

fn allowed_stem(stem: &str) -> bool {
    if stem.eq_ignore_ascii_case("MKXHook") || stem.eq_ignore_ascii_case("MKXFrameLab") {
        return true;
    }
    if !(1..=64).contains(&stem.len())
        || stem.starts_with(' ')
        || stem.ends_with(' ')
        || !stem
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b" _-".contains(&c))
    {
        return false;
    }
    let key = stem.to_ascii_lowercase().replace([' ', '-', '_'], "");
    !key.is_empty()
        && ![
            "mkxhub",
            "mkxlauncher",
            "mkxframelab",
            "mkxhook",
            "mk10",
            "steamapi",
            "steamclient",
            "dinput",
            "xinput",
            "d3d",
            "ddraw",
            "dsound",
            "dxgi",
            "winmm",
            "wininet",
            "winhttp",
            "x3daudio",
            "version",
            "bink",
            "opengl",
            "vorbis",
            "xaudio",
            "xapofx",
            "dwmapi",
            "msacm",
            "msvcr",
            "vcruntime",
            "bass",
            "wsock",
            "ws2",
            "z3dmigoto",
            "hid",
            "crypt32",
            "usp10",
            "dbghelp",
            "dwrite",
            "xlive",
            "iphlpapi",
        ]
        .iter()
        .any(|reserved| key.starts_with(reserved))
}

fn skin_name(name: &str) -> bool {
    name.len() > 5
        && name.len() <= 80
        && name.to_ascii_lowercase().starts_with("char_")
        && name.as_bytes()[5].is_ascii_alphanumeric()
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

fn target_for_asset(stem: &str) -> io::Result<String> {
    let target = format!("Asset/{stem}.xxx");
    if skin_name(stem) {
        return Ok(crate::stock::lookup(&target).map_or(target, |(name, _, _)| name.to_owned()));
    }
    if (stem.eq_ignore_ascii_case("UI_I_PERMANENTUI_SCRIPTASSETS")
        || stem.to_ascii_lowercase().starts_with("snd_mus_"))
        && let Some((canonical, _, _)) = crate::stock::lookup(&target)
        && canonical.eq_ignore_ascii_case(&target)
    {
        return Ok(canonical.to_owned());
    }
    Err(unsupported())
}

impl Bundle {
    /// Reapply the same shape restrictions to library descriptions and
    /// recovery receipts. No manifest can introduce a free-form destination.
    pub(super) fn validate(&self) -> io::Result<()> {
        if self.version != 1
            || !(1..=3).contains(&self.parts.len())
            || self.loader.as_deref().is_some_and(|s| !hash(s))
        {
            return Err(invalid());
        }
        let primary = &self.parts[0].target;
        let mut seen = BTreeSet::new();
        for p in &self.parts {
            let key = normalized(&p.target)?;
            if p.size == 0
                || p.size > MAX_FILE
                || !hash(&p.sha)
                || !seen.insert(key)
                || (p.target.ends_with(".ini") && p.size > MAX_INI)
            {
                return Err(invalid());
            }
        }
        if self.skin() {
            let stem = primary
                .strip_prefix("Asset/")
                .and_then(|n| n.strip_suffix(".xxx"))
                .ok_or_else(invalid)?;
            // Legacy receipts commit to the original case of the file name.
            if self.parts.len() != 1
                || self.loader.is_some()
                || !target_for_asset(stem)?.eq_ignore_ascii_case(primary)
            {
                return Err(invalid());
            }
        } else {
            let stem = primary
                .strip_prefix("Binaries/Retail/")
                .and_then(|n| n.strip_suffix(".asi"))
                .ok_or_else(invalid)?;
            if !allowed_stem(stem) {
                return Err(unsupported());
            }
            let ini = format!("{}/{stem}.ini", catalog::RETAIL);
            let core = format!("{}/{stem}_core.dll", catalog::RETAIL);
            let hook = stem.eq_ignore_ascii_case("MKXHook");
            let lab = stem.eq_ignore_ascii_case("MKXFrameLab");
            // These two reserved names are allowed only as complete, isolated
            // user packages. Never reinterpret a known binary with a missing
            // or swapped companion as a new edition.
            if (hook
                && self.parts.len() != 1
                && (self.parts.len() != 2 || self.parts[1].target != ini))
                || (lab
                    && (self.parts.len() != 3
                        || self.parts[1].target != core
                        || self.parts[2].target != ini
                        || self.parts[0].sha == self.parts[1].sha))
            {
                return Err(unsupported());
            }
            for (i, p) in self.parts.iter().enumerate() {
                if (i > 0 && p.target != ini && p.target != core)
                    || p.size > PLUGIN
                    || p.sha == catalog::BUNDLED.2
                    || catalog::all()
                        .iter()
                        .filter_map(|r| r.loader)
                        .any(|l| p.sha == l.2)
                    || catalog::all().iter().flat_map(|r| &r.files).any(|f| {
                        (!hook && !lab && f.0.eq_ignore_ascii_case(&p.target))
                            || (f.0.ends_with(".asi") || f.0.ends_with(".dll")) && f.2 == p.sha
                    })
                {
                    return Err(unsupported());
                }
            }
        }
        Ok(())
    }
}

pub(super) fn executable(b: &[u8]) -> bool {
    if b.len() < 64 || !b.starts_with(b"MZ") {
        return false;
    }
    let at = u32::from_le_bytes(b[60..64].try_into().unwrap()) as usize;
    let Some(pe) = b.get(at..).filter(|pe| pe.len() >= 26 && at >= 64) else {
        return false;
    };
    pe.starts_with(b"PE\0\0\x64\x86") && pe[23] & 0x20 != 0 && pe[24..26] == [0xb, 2]
}

pub(super) fn part(mut input: impl Read, size: u64, target: String) -> io::Result<Part> {
    if size == 0
        || size > MAX_FILE
        || target.ends_with(".ini") && size > MAX_INI
        || !target.starts_with("Asset/") && size > PLUGIN
    {
        return Err(invalid());
    }
    let mut head = vec![];
    input.by_ref().take(65536).read_to_end(&mut head)?;
    if target.ends_with(".xxx") {
        asset::review(&head, &target, size)?;
    } else if !target.ends_with(".ini") && !executable(&head) {
        return Err(unsupported());
    }
    let (n, sha) = files::measure(&mut head.as_slice().chain(input), size, &mut io::sink())?;
    if n != size {
        return Err(invalid());
    }
    if target.ends_with(".xxx") {
        asset::verify_variant(&head, &target, &sha)?;
    }
    Ok(Part { target, size, sha })
}

fn local_part(path: &Path, target: String) -> io::Result<Part> {
    let file = files::read(path)?;
    let size = file.metadata()?.len();
    part(file, size, target)
}

/// Read only exact game slots. In particular a file name obtained during a
/// scan must never be treated as an archive path or an arbitrary relative path.
pub(super) fn bundle_from_game(game: &Path, target: &str) -> io::Result<Bundle> {
    normalized(target)?;
    let mut parts = Vec::new();
    if let Some(stem) = target
        .strip_prefix("Asset/")
        .and_then(|s| s.strip_suffix(".xxx"))
    {
        let canonical = target_for_asset(stem)?;
        if !canonical.eq_ignore_ascii_case(target) {
            return Err(invalid());
        }
        let path = game.join(target);
        parts.push(local_part(&path, canonical)?);
        asset::layout(&path)?;
    } else {
        let stem = target
            .strip_prefix("Binaries/Retail/")
            .and_then(|s| s.strip_suffix(".asi"))
            .filter(|s| allowed_stem(s))
            .ok_or_else(unsupported)?;
        parts.push(local_part(&game.join(target), target.to_owned())?);
        for name in companions(stem) {
            let relative = format!("{}/{name}", catalog::RETAIL);
            let path = game.join(&relative);
            if files::regular(&path)?.is_some() {
                parts.push(local_part(&path, relative)?);
            }
        }
    }
    let bundle = Bundle {
        version: 1,
        parts,
        loader: None,
    };
    bundle.validate()?;
    Ok(bundle)
}

enum Content {
    Zip(ZipArchive<File>),
    Files(Vec<PathBuf>),
}

struct Source {
    content: Content,
    groups: Vec<(Bundle, Vec<usize>)>,
}

impl Source {
    fn loose(files: Vec<Local>) -> io::Result<Self> {
        let mut paths = Vec::new();
        let mut groups = Vec::new();
        let mut targets = BTreeSet::new();
        for local in files {
            let name = local.name.rsplit('/').next().ok_or_else(invalid)?;
            if metadata(&name.to_ascii_lowercase()) {
                continue;
            }
            let (stem, ext) = name.rsplit_once('.').ok_or_else(unsupported)?;
            if !ext.eq_ignore_ascii_case("xxx") || groups.len() >= MAX_PACKAGES {
                return Err(unsupported());
            }
            // Numbered download copies refer to the unnumbered stock slot.
            // Never strip suffixes from names without a known original.
            let (stem, variant) = stem
                .strip_suffix(')')
                .and_then(|v| v.rsplit_once('('))
                .filter(|(_, n)| {
                    !n.is_empty() && n.len() <= 4 && n.bytes().all(|c| c.is_ascii_digit())
                })
                .map(|(base, n)| (base.trim_end(), n))
                .unwrap_or((stem, ""));
            let target = target_for_asset(stem)?;
            if !variant.is_empty() && crate::stock::lookup(&target).is_none() {
                return Err(unsupported());
            }
            if !targets.insert((target.to_ascii_lowercase(), variant.to_owned())) {
                return Err(asset::variants());
            }
            let spec = part(files::read(&local.path)?, local.size, target)?;
            // Keep numbered copies in the review. The batch counts matching
            // payloads as skipped, and publication writes each package once.
            groups.push((
                Bundle {
                    version: 1,
                    parts: vec![spec],
                    loader: None,
                },
                vec![paths.len()],
            ));
            paths.push(local.path);
        }
        Self::new(Content::Files(paths), groups)
    }

    fn open(path: &Path) -> io::Result<Self> {
        let mut f = files::read(path)?;
        let count = directory_count(&mut f)?;
        let mut zip = ZipArchive::new(f).map_err(|_| invalid())?;
        if zip.len() != count || zip.offset() != 0 || zip.has_overlapping_files()? {
            return Err(invalid());
        }
        let mut names = BTreeSet::new();
        let mut paths = BTreeSet::new();
        let mut total = 0;
        let mut groups = Vec::new();
        let mut code: BTreeMap<String, Vec<(Part, usize)>> = BTreeMap::new();
        let mut loader = None;
        for i in 0..count {
            let mut item = zip.by_index(i)?;
            let raw = item.name()?.to_string();
            let lower = normalized(&raw)?;
            if item.name_raw() != raw.as_bytes()
                || item.encrypted()
                || item.is_symlink()
                || !names.insert(lower.clone())
                || !matches!(
                    item.unix_mode().unwrap_or(0) & 0o170000,
                    0 | 0o040000 | 0o100000
                )
            {
                return Err(invalid());
            }
            if item.is_dir() {
                if item.size() != 0 {
                    return Err(invalid());
                }
                continue;
            }
            let size = item.size();
            if size > MAX_FILE || size > TOTAL - total {
                return Err(invalid());
            }
            total += size;
            let name = raw.rsplit(['/', '\\']).next().ok_or_else(invalid)?;
            let (dir, leaf) = lower.rsplit_once('/').unwrap_or(("", &lower));
            let (base, ext) = leaf.rsplit_once('.').ok_or_else(unsupported)?;
            if metadata(leaf) {
                continue;
            }
            // A bundled loader or loader configuration is not an installable
            // component. Its hash may be shown in a warning, never extracted.
            if matches!(
                base,
                "dinput8"
                    | "xinput1_1"
                    | "xinput1_2"
                    | "xinput1_3"
                    | "xinput1_4"
                    | "xinput9_1_0"
                    | "xinput"
            ) && matches!(ext, "dll" | "ini")
            {
                if leaf == "dinput8.dll" {
                    let (n, sha) = files::measure(&mut item, size, &mut io::sink())?;
                    if n != size || loader.replace(sha).is_some() {
                        return Err(invalid());
                    }
                }
                continue;
            }
            let stem = &name[..base.len()];
            let (owner, target) = match ext {
                "xxx" => (None, target_for_asset(stem)?),
                "asi" | "ini" if allowed_stem(stem) => {
                    (Some(base), format!("{}/{stem}.{ext}", catalog::RETAIL))
                }
                "dll" if base.ends_with("_core") && allowed_stem(&stem[..stem.len() - 5]) => (
                    Some(&base[..base.len() - 5]),
                    format!("{}/{}_core.dll", catalog::RETAIL, &stem[..stem.len() - 5]),
                ),
                "mko" | "module" | "tweak" | "tfc" => return Err(asset::reject("asset-scripts")),
                "dll" | "hlsl" => return Err(asset::reject("custom-dll")),
                _ => return Err(unsupported()),
            };
            if !paths.insert(target.to_ascii_lowercase()) {
                return Err(asset::variants());
            }
            let spec = part(&mut item, size, target)?;
            if let Some(owner) = owner {
                code.entry(format!("{dir}/{owner}"))
                    .or_default()
                    .push((spec, i));
            } else {
                groups.push((
                    Bundle {
                        version: 1,
                        parts: vec![spec],
                        loader: None,
                    },
                    vec![i],
                ));
            }
        }
        for (_, mut files) in code {
            files.sort_by_key(|(p, _)| !p.target.ends_with(".asi"));
            let (mut parts, mut entries): (Vec<_>, Vec<_>) = files.into_iter().unzip();
            let stem = parts[0]
                .target
                .strip_suffix(".asi")
                .ok_or_else(unsupported)?
                .to_owned();
            for p in parts.iter_mut().skip(1) {
                p.target = format!(
                    "{stem}{}",
                    if p.target.ends_with(".ini") {
                        ".ini"
                    } else {
                        "_core.dll"
                    }
                );
            }
            if parts.len() == 3 && parts[1].target.ends_with(".ini") {
                parts.swap(1, 2);
                entries.swap(1, 2);
            }
            groups.push((
                Bundle {
                    version: 1,
                    parts,
                    loader: loader.clone(),
                },
                entries,
            ));
        }
        Self::new(Content::Zip(zip), groups)
    }

    fn new(content: Content, mut groups: Vec<(Bundle, Vec<usize>)>) -> io::Result<Self> {
        if groups.len() > 1
            && groups.iter().any(|(b, _)| {
                b.parts[0]
                    .target
                    .eq_ignore_ascii_case("Binaries/Retail/MKXHook.asi")
                    && b.parts.len() == 1
            })
        {
            // A standalone, unrecognized hook must be selected on its own.
            return Err(unsupported());
        }
        if !(1..=MAX_PACKAGES).contains(&groups.len()) {
            return Err(unsupported());
        }
        groups.sort_by(|a, b| {
            let a = &a.0.parts[0];
            let b = &b.0.parts[0];
            a.target.cmp(&b.target).then_with(|| a.sha.cmp(&b.sha))
        });
        Ok(Self { content, groups })
    }

    fn finish(mut self, import: Import) -> io::Result<Vec<Package>> {
        let packages: Vec<_> = self
            .groups
            .iter()
            .map(|(b, _)| b.describe())
            .collect::<io::Result<_>>()?;
        let Some((library, expected)) = import else {
            return Ok(packages);
        };
        if packages != expected {
            return Err(invalid());
        }
        let _guard = files::lock(library)?;
        let mut all = ids(library, "library")?;
        let mut seen = crate::package::existing_keys(library, packages.iter())?;
        all.extend(
            packages
                .iter()
                .filter(|p| !seen.contains(&p.import_key))
                .map(|p| p.id.clone()),
        );
        if all.len() > MAX_PACKAGES {
            return Err(invalid());
        }
        let mut staged = vec![];
        files::directory(&root(library, "library"), true)?;
        for ((bundle, entries), review) in self.groups.iter().zip(&packages) {
            if !seen.insert(review.import_key.clone()) {
                continue;
            }
            let path = directory(library, "library", &review.id)?;
            if files::directory(&path, false)? {
                Bundle::read(&path, &review.id)?.verify(&path)?;
                continue;
            }
            let dir = staging(library)?;
            bundle.stage_copy(dir.path(), |i, part, dest| {
                let key = entries[i];
                match &mut self.content {
                    Content::Zip(zip) => part.copy(zip.by_index(key)?, dest, &|| true),
                    Content::Files(files) => part.copy(files::read(&files[key])?, dest, &|| true),
                }
            })?;
            staged.push((dir, path));
        }
        for (dir, path) in staged {
            if files::directory(&path, false)? {
                return Err(ErrorKind::AlreadyExists.into());
            }
            fs::rename(dir.path(), path)?;
        }
        Ok(packages)
    }
}
