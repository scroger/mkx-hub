//! A bounded, read-only view of the files submitted for package review.
//! Entry names describe the source. They never authorize a destination.
use crate::{
    files::{self, invalid},
    source::{directory_count, normalized},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{self, ErrorKind, Read, Write},
    path::{Path, PathBuf},
};
use zip::ZipArchive;

#[cfg(test)]
#[path = "source_tests.rs"]
mod tests;

const MAX_ENTRIES: usize = 2048;
const MAX_SELECTION: usize = 256;
const MAX_DEPTH: usize = 12;
const MAX_FILE: u64 = 512 << 20;
const ZIP_TOTAL: u64 = 512 << 20;
const LOCAL_TOTAL: u64 = 2 << 30;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Entry {
    pub(super) name: String,
    pub(super) size: u64,
    pub(super) sha: String,
}

enum Content {
    Zip(ZipArchive<File>, Vec<usize>),
    Files(Vec<PathBuf>),
}

pub(super) struct Source {
    pub(super) title: String,
    entries: Vec<Entry>,
    content: Content,
}

// Keep source references independent from display names. An archive entry
// retains its original index even after omitting directories and sorting.
struct Index<T> {
    remaining: u64,
    members: BTreeMap<String, Option<(Entry, T)>>,
}

impl<T> Index<T> {
    fn new(remaining: u64) -> Self {
        Self {
            remaining,
            members: BTreeMap::new(),
        }
    }

    fn add(&mut self, name: String, size: u64, location: Option<T>) -> io::Result<()> {
        let key = normalized(&name)?;
        let limit = match key.rsplit_once('.').map(|(_, ext)| ext) {
            Some("ini") => 1 << 20,
            Some("asi" | "dll") => 64 << 20,
            _ => MAX_FILE,
        };
        if self.members.len() >= MAX_ENTRIES
            || key.split('/').count() > MAX_DEPTH
            || size > limit
            || size > self.remaining
            || location.is_none() && size != 0
        {
            return Err(invalid());
        }
        self.remaining -= size;
        let entry = Entry {
            name,
            size,
            sha: String::new(),
        };
        if self
            .members
            .insert(key, location.map(|at| (entry, at)))
            .is_some()
        {
            return Err(invalid());
        }
        Ok(())
    }

    fn finish(self, title: String, content: impl FnOnce(Vec<T>) -> Content) -> io::Result<Source> {
        // Check implicit parent directories too, irrespective of entry order.
        for name in self.members.keys() {
            for (end, _) in name.match_indices('/') {
                if matches!(self.members.get(&name[..end]), Some(Some(_))) {
                    return Err(invalid());
                }
            }
        }
        let (entries, locations): (Vec<_>, Vec<_>) = self.members.into_values().flatten().unzip();
        if entries.is_empty() {
            return Err(ErrorKind::Unsupported.into());
        }
        let mut source = Source {
            title,
            entries,
            content: content(locations),
        };
        // Charge every entry to the budget before reading any payload.
        for i in 0..source.entries.len() {
            source.entries[i].sha = source.stream(i, &mut io::sink())?;
        }
        Ok(source)
    }
}

fn leaf(path: &Path) -> io::Result<&str> {
    path.file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(invalid)
}

fn title(path: &Path, folder: bool) -> io::Result<String> {
    let name = if folder {
        path.file_name()
    } else {
        path.file_stem()
    };
    name.and_then(|s| s.to_str())
        .filter(|s| !s.trim().is_empty() && !s.chars().any(char::is_control))
        .map(str::to_owned)
        .ok_or_else(invalid)
}

fn extension(path: &Path, ext: &str) -> bool {
    path.extension()
        .is_some_and(|s| s.eq_ignore_ascii_case(ext))
}

impl Index<PathBuf> {
    fn file(&mut self, path: &Path, name: String) -> io::Result<()> {
        let size = files::regular(path)?.ok_or(ErrorKind::NotFound)?.len();
        self.add(name, size, Some(path.to_owned()))
    }

    fn walk(&mut self, root: &Path, dir: &Path) -> io::Result<()> {
        if !files::directory(dir, false)? {
            return Err(ErrorKind::NotFound.into());
        }
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            let name = path
                .strip_prefix(root)
                .map_err(|_| invalid())?
                .to_str()
                .ok_or_else(invalid)?
                .replace(std::path::MAIN_SEPARATOR, "/");
            if name.contains('\\') {
                return Err(invalid());
            }
            if path.symlink_metadata()?.is_dir() {
                self.add(name, 0, None)?;
                self.walk(root, &path)?;
            } else {
                self.file(&path, name)?;
            }
        }
        Ok(())
    }

    fn companions(&mut self, path: &Path) -> io::Result<()> {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or_else(invalid)?;
        let parent = path.parent().ok_or_else(invalid)?;
        let wanted = [format!("{stem}_core.dll"), format!("{stem}.ini")];
        if !files::directory(parent, false)? {
            return Err(ErrorKind::NotFound.into());
        }
        for item in fs::read_dir(parent)? {
            let item = item?;
            if let Some(name) = item.file_name().to_str()
                && wanted.iter().any(|s| s.eq_ignore_ascii_case(name))
            {
                self.file(&item.path(), name.to_owned())?;
            }
        }
        Ok(())
    }
}

impl Source {
    pub(super) fn open(paths: &[PathBuf]) -> io::Result<Self> {
        if !(1..=MAX_SELECTION).contains(&paths.len()) || paths.iter().any(|p| !p.is_absolute()) {
            return Err(ErrorKind::InvalidInput.into());
        }
        if let [path] = paths {
            if path.symlink_metadata()?.is_dir() {
                return Self::folder(path);
            }
            if extension(path, "zip") {
                return Self::archive(path);
            }
            if leaf(path)?.eq_ignore_ascii_case("mkxmod.json") {
                files::regular(path)?.ok_or(ErrorKind::NotFound)?;
                return Self::folder(path.parent().ok_or_else(invalid)?);
            }
        }
        Self::selected(paths)
    }

    fn archive(path: &Path) -> io::Result<Self> {
        let mut file = files::read(path)?;
        let count = directory_count(&mut file)?;
        let mut zip = ZipArchive::new(file).map_err(|_| invalid())?;
        if zip.len() != count || zip.offset() != 0 || zip.has_overlapping_files()? {
            return Err(invalid());
        }
        let mut index = Index::new(ZIP_TOTAL);
        for i in 0..count {
            let item = zip.by_index(i)?;
            let name = item.name()?;
            let dir = item.is_dir();
            let kind = item.unix_mode().unwrap_or(0) & 0o170000;
            if item.name_raw() != name.as_bytes()
                || item.encrypted()
                || item.is_symlink()
                || !matches!((kind, dir), (0, _) | (0o040000, true) | (0o100000, false))
                || !dir && name.ends_with(['/', '\\'])
            {
                return Err(invalid());
            }
            index.add(name.replace('\\', "/"), item.size(), (!dir).then_some(i))?;
        }
        index.finish(title(path, false)?, |ids| Content::Zip(zip, ids))
    }

    fn folder(path: &Path) -> io::Result<Self> {
        let mut index = Index::new(LOCAL_TOTAL);
        index.walk(path, path)?;
        index.finish(title(path, true)?, Content::Files)
    }

    fn selected(paths: &[PathBuf]) -> io::Result<Self> {
        let mut index = Index::new(LOCAL_TOTAL);
        let mut plugin_dir = None;
        let mut names = BTreeSet::new();
        let mut variants = BTreeSet::new();
        for path in paths {
            let name = leaf(path)?;
            if name.contains('\\') || extension(path, "zip") {
                return Err(invalid());
            }
            let key = normalized(name)?;
            if extension(path, "xxx") && !names.insert(key.clone()) {
                variants.insert(key);
            }
            if ["asi", "ini", "dll"].iter().any(|ext| extension(path, ext)) {
                let dir = path.parent().ok_or_else(invalid)?;
                if plugin_dir.replace(dir).is_some_and(|p| p != dir) {
                    return Err(invalid());
                }
            }
        }
        let mut sorted: Vec<_> = paths.iter().collect();
        sorted.sort_unstable();
        let first = sorted[0];
        let parent = first.parent().ok_or_else(invalid)?;
        let one_folder = sorted.len() > 1
            && parent.file_name().is_some()
            && sorted.iter().all(|p| p.parent() == Some(parent));
        let mut distinct = BTreeSet::new();
        for (i, path) in sorted.into_iter().enumerate() {
            let name = leaf(path)?;
            let name = if variants.contains(&name.to_ascii_lowercase()) {
                // Preserve both selected alternatives without exposing host paths.
                let dir = path.parent().ok_or_else(invalid)?;
                if !distinct.insert((dir, name.to_ascii_lowercase())) {
                    return Err(invalid());
                }
                format!("selection-{i}/{name}")
            } else {
                name.to_owned()
            };
            index.file(path, name)?;
        }
        if paths.len() == 1 && extension(first, "asi") {
            index.companions(first)?;
        }
        let label = if one_folder {
            title(parent, true)?
        } else {
            title(first, false)?
        };
        index.finish(label, Content::Files)
    }

    pub(super) fn entries(&self) -> &[Entry] {
        &self.entries
    }

    fn entry(&self, index: usize) -> io::Result<&Entry> {
        self.entries
            .get(index)
            .ok_or_else(|| ErrorKind::InvalidInput.into())
    }

    // The catalog and single-resource readers also measure each stream
    // against their own declared size and hash before publishing a copy.
    pub(super) fn reader(&mut self, index: usize) -> io::Result<Box<dyn Read + '_>> {
        let size = self.entry(index)?.size;
        match &mut self.content {
            Content::Zip(zip, ids) => Ok(Box::new(zip.by_index(ids[index])?)),
            Content::Files(paths) => {
                let file = files::read(&paths[index])?;
                if file.metadata()?.len() != size {
                    return Err(invalid());
                }
                Ok(Box::new(file))
            }
        }
    }

    fn stream(&mut self, index: usize, mut out: &mut dyn Write) -> io::Result<String> {
        let size = self.entry(index)?.size;
        let (n, sha) = files::measure(&mut self.reader(index)?, size, &mut out)?;
        if n != size {
            return Err(invalid());
        }
        Ok(sha)
    }

    /// Stream to private staging only. On any error, including a changed
    /// digest after the last write, the caller must discard the output.
    pub(super) fn copy(&mut self, index: usize, out: &mut dyn Write) -> io::Result<()> {
        let sha = self.stream(index, out)?;
        if sha != self.entries[index].sha {
            return Err(invalid());
        }
        Ok(())
    }

    pub(super) fn bytes(&mut self, index: usize, limit: u64) -> io::Result<Vec<u8>> {
        let size = self.entry(index)?.size;
        if size > limit {
            return Err(invalid());
        }
        let mut bytes = Vec::with_capacity(size as usize);
        self.copy(index, &mut bytes)?;
        Ok(bytes)
    }
}
