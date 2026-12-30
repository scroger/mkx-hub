//! Read a local ZIP as a collection of untrusted inputs. Catalog entries supply
//! every destination; never extract a caller-provided name or run an installer.
use crate::{
    Package, Status,
    catalog::{self, File as Expected, Recipe},
    files::{self, invalid},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{self, ErrorKind, Read, Seek, SeekFrom},
    path::Path,
};
use zip::ZipArchive;

const MAX_FILE: u64 = 256 << 20;
const MAX_ARCHIVE: u64 = 384 << 20;
const MAX_CONTENT: u64 = 512 << 20;
const MAX_FILES: usize = 2048;
const MAX_DIRECTORY: u32 = 4 << 20;

pub(super) fn normalized(raw: &str) -> io::Result<String> {
    if raw.len() > 512 || !raw.is_ascii() {
        return Err(invalid());
    }
    let path = raw.replace('\\', "/").to_ascii_lowercase();
    let path = path.strip_suffix('/').unwrap_or(&path);
    for part in path.split('/') {
        let stem = part.split('.').next().unwrap_or("").trim_end();
        if part.is_empty()
            || part.ends_with(['.', ' '])
            || part.len() > 255
            || part
                .bytes()
                .any(|b| b < 32 || b == 127 || b"<>:\"|?*".contains(&b))
            || matches!(stem, "con" | "prn" | "aux" | "nul" | "conin$" | "conout$")
            || (matches!(
                stem.as_bytes(),
                [b'c', b'o', b'm', b'0'..=b'9'] | [b'l', b'p', b't', b'0'..=b'9']
            ))
        {
            return Err(invalid());
        }
    }
    Ok(path.to_owned())
}

pub(super) fn directory_count(file: &mut File) -> io::Result<usize> {
    let length = file.metadata()?.len();
    if !(22..=MAX_ARCHIVE).contains(&length) {
        return Err(invalid());
    }
    file.seek(SeekFrom::End(-22))?;
    let mut end = [0u8; 22];
    file.read_exact(&mut end)?;
    let count = u16::from_le_bytes([end[10], end[11]]) as usize;
    let bytes = u32::from_le_bytes(end[12..16].try_into().unwrap());
    let offset = u32::from_le_bytes(end[16..20].try_into().unwrap());
    if end[..8] != *b"PK\x05\x06\0\0\0\0"
        || end[8..10] != end[10..12]
        || end[20..] != [0; 2]
        || !(1..=MAX_FILES).contains(&count)
        || bytes > MAX_DIRECTORY
        || u64::from(offset) + u64::from(bytes) + 22 != length
    {
        return Err(invalid());
    }
    file.rewind()?;
    Ok(count)
}

pub(super) struct Source {
    zip: ZipArchive<File>,
    /// Entries match both the catalogued name and its hash. The archive path
    /// itself never becomes a path on disk.
    entries: BTreeMap<String, usize>,
    pub recipes: Vec<&'static Recipe>,
}

impl Source {
    pub(super) fn open(path: &Path) -> io::Result<Self> {
        let mut f = files::read(path)?;
        let count = directory_count(&mut f)?;
        let mut zip = ZipArchive::new(f).map_err(|_| invalid())?;
        if zip.len() != count || zip.offset() != 0 || zip.has_overlapping_files()? {
            return Err(invalid());
        }
        let mut names = BTreeSet::new();
        let mut entries = BTreeMap::new();
        let mut total = 0;
        for i in 0..count {
            let mut item = zip.by_index(i)?;
            let raw = item.name()?;
            let path = normalized(&raw)?;
            if item.name_raw() != raw.as_bytes()
                || item.encrypted()
                || item.is_symlink()
                || !names.insert(path.clone())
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
            if size > MAX_FILE || size > MAX_CONTENT - total {
                return Err(invalid());
            }
            total += size;
            let name = path.rsplit('/').next().unwrap_or_default();
            if name.ends_with(".bat")
                || name == "xdelta3.exe"
                || name.ends_with(".md")
                || name.ends_with(".txt") && !path.contains("shaderfixes/")
            {
                // Only fixed data from the catalog is consumed, including for
                // archives bundling a third-party installer or an xdelta tool.
                continue;
            }
            let (len, hash) = files::measure(&mut item, size, &mut io::sink())?;
            if len != size {
                return Err(invalid());
            }
            let known = catalog::all().iter().any(|r| {
                r.files.iter().chain(r.loader.iter()).any(|spec| {
                    spec.1 == size
                        && spec.2 == hash
                        && r.raw(*spec)
                            .rsplit('/')
                            .next()
                            .is_some_and(|s| s.eq_ignore_ascii_case(name))
                })
            });
            if !known {
                return Err(ErrorKind::Unsupported.into());
            }
            if entries.insert(hash, i).is_some() {
                return Err(invalid());
            }
        }
        // A known core without its configuration runs only in demo mode.
        // Never reinterpret that incomplete package as a custom ASI.
        for r in catalog::all()
            .iter()
            .filter(|r| r.kind == crate::Kind::FrameLab)
        {
            if entries.contains_key(r.files[1].2) && !entries.contains_key(catalog::FRAME_INI.2) {
                return Err(io::Error::new(ErrorKind::InvalidData, "frame-ini-missing"));
            }
        }
        let mut used = BTreeSet::new();
        let mut recipes = Vec::new();
        for r in catalog::all() {
            let needed = |f: &&Expected| !r.dependency(**f);
            if !r
                .files
                .iter()
                .filter(needed)
                .all(|f| entries.contains_key(f.2))
            {
                continue;
            }
            // A second edition's loader is never attributed to this package.
            if let Some(loader) = r.loader
                && entries.contains_key(loader.2)
            {
                used.insert(loader.2);
            }
            for spec in r.files.iter().filter(needed) {
                used.insert(spec.2);
            }
            recipes.push(r);
        }
        if recipes.is_empty() || entries.keys().any(|sha| !used.contains(sha.as_str())) {
            return Err(ErrorKind::Unsupported.into());
        }
        Ok(Self {
            zip,
            entries,
            recipes,
        })
    }

    pub(super) fn contains(&self, spec: Expected) -> bool {
        self.entries.contains_key(spec.2)
    }

    pub(super) fn extract(&mut self, spec: Expected, target: &Path) -> io::Result<()> {
        let i = self.entries.get(spec.2).ok_or_else(invalid)?;
        let item = self.zip.by_index(*i)?;
        files::copy_new(item, target, spec)
    }

    pub(super) fn packages(&self) -> Vec<Package> {
        self.recipes
            .iter()
            .map(|r| {
                let mut package = r.package(Status::Ready);
                if r.loader.is_none_or(|f| !self.contains(f)) {
                    package.loader = None
                }
                package
            })
            .collect()
    }
}

pub fn inspect_zip(archive: &Path) -> io::Result<Vec<Package>> {
    Ok(Source::open(archive)?.packages())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_aliases_are_never_destinations() {
        for raw in [
            "../path",
            "a/../b",
            "c:temp",
            "\\embedded",
            "a.b.",
            "con.txt",
            "Lpt1.b",
            "AUX",
            "..",
            "a//b",
            "NUL .txt",
            "a:b",
            "a?",
            "/",
            "trailing ",
            "A/./b",
            "foo\\..\\foo",
        ] {
            assert!(normalized(raw).is_err(), "{raw}");
        }
        assert_eq!(normalized("Dir\\Part.xxx").unwrap(), "dir/part.xxx");
    }
}
