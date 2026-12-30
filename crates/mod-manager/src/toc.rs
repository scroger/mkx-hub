//! Read-only diagnostics for the supported Steam installation. Never treat
//! local tables as authority for installing, deleting or restoring anything.
use crate::{catalog::File, files, source};
use std::collections::BTreeSet;
use std::io::{self, Read};
use std::path::Path;

// Both files matched the Steam depot 307784 manifest before SHA-256 was taken.
const TABLE: File = File(
    "X64TOC.txt",
    229616,
    "1459519917e6419778ecf92cdcd6ebe07975949e08155fef300f3cefe12e23e9",
);
const CLEAR: File = File(
    "X64TOCClear.txt",
    229600,
    "5e0e931abfe76ab32de06ebbc0a69976ae8ebe2de61a341aa505f950573eea92",
);
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    Original,
    Different,
    Missing,
    Unreadable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Finding {
    Missing,
    DifferentSize,
    Unreadable,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sizes {
    pub listed: usize,
    pub missing: usize,
    pub different: usize,
    /// Size changes accounted for by verified active mod files. Count all
    /// matches while visiting the files, independent of the sample limit.
    pub managed: usize,
    pub unreadable: usize,
    /// A bounded sample for display, never used for file operations.
    pub examples: Vec<(Finding, String)>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Report {
    pub sources: crate::reference::Report,
    pub table: State,
    pub clear: State,
    pub sizes: Option<Sizes>,
}

fn inspect(root: &Path, expected: File) -> io::Result<(State, Vec<u8>)> {
    let path = root.join(expected.0);
    let Some(meta) = files::regular(&path)? else {
        return Ok((State::Missing, vec![]));
    };
    let spec = expected;
    if meta.len() != spec.1 {
        return Ok((State::Different, vec![]));
    }
    let file = files::read(&path)?;
    let mut bytes = Vec::with_capacity(spec.1 as usize);
    let (size, digest) = files::measure(&mut file.take(spec.1 + 1), spec.1, &mut bytes)?;
    if size != spec.1 || digest != spec.2 {
        return Ok((State::Different, vec![]));
    }
    Ok((State::Original, bytes))
}

fn add_size(root: &Path, path: String, size: u64, active: &BTreeSet<String>, result: &mut Sizes) {
    result.listed += 1;
    let issue = match files::regular(&root.join(&path)) {
        Ok(Some(meta)) if meta.len() == size => return,
        Ok(Some(_)) => {
            result.different += 1;
            if !active.is_empty() && active.contains(&path.to_ascii_lowercase()) {
                result.managed += 1;
            }
            Finding::DifferentSize
        }
        Ok(None) => {
            result.missing += 1;
            Finding::Missing
        }
        Err(_) => {
            result.unreadable += 1;
            Finding::Unreadable
        }
    };
    if result.examples.len() < 8 {
        result.examples.push((issue, path))
    }
}

fn sizes(root: &Path, bytes: &[u8], active: &BTreeSet<String>) -> Option<Sizes> {
    let mut result = Sizes::default();
    let mut seen = BTreeSet::new();
    for line in std::str::from_utf8(bytes).ok()?.lines() {
        let mut fields = line.split_ascii_whitespace();
        let size = fields.next()?.parse::<u64>().ok()?;
        let path = fields.nth(4)?.strip_prefix("..\\")?.replace('\\', "/");
        if fields.next().is_none()
            || fields.next().is_some()
            || !seen.insert(source::normalized(&path).ok()?)
        {
            return None;
        }
        add_size(root, path, size, active, &mut result);
    }
    Some(result)
}

/// Only the exact stock plain-text table is parsed. Its length information
/// describes the stock layout even when another table is installed.
pub fn check(game: &Path) -> Report {
    check_with_mods(game, &crate::Snapshot::default())
}

/// The inventory must be from the current scan. A disabled library copy
/// or unknown external file never accounts for a difference in the game.
pub fn check_with_mods(game: &Path, snapshot: &crate::Snapshot) -> Report {
    let active = snapshot
        .library
        .iter()
        .filter(|p| p.status == crate::Status::Active)
        .flat_map(|p| &p.files)
        .filter(|file| crate::stock::lookup(file).is_some())
        .map(|file| file.to_ascii_lowercase())
        .collect::<BTreeSet<_>>();
    let table = inspect(game, TABLE).map_or(State::Unreadable, |v| v.0);
    let (mut clear, bytes) = inspect(game, CLEAR).unwrap_or((State::Unreadable, vec![]));
    let paths = crate::reference::sizes(game);
    let sizes = if !paths.is_empty() {
        let mut info = Sizes::default();
        for (path, size) in paths {
            add_size(game, path, size, &active, &mut info);
        }
        Some(info)
    } else if clear == State::Original {
        let summary = sizes(game, &bytes, &active);
        if summary.is_none() {
            clear = State::Unreadable
        }
        summary
    } else {
        None
    };
    Report {
        sources: crate::reference::report(game),
        table,
        clear,
        sizes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn foreign_tables_are_never_used_for_file_access() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let dir = root.path();
        assert_eq!(check(dir).clear, State::Missing);
        fs::write(dir.join(CLEAR.0), vec![b'a'; CLEAR.1 as usize])?;
        fs::write(dir.join(TABLE.0), vec![0; TABLE.1 as usize])?;
        let report = check(dir);
        assert_eq!(report.table, State::Different);
        assert_eq!(report.clear, State::Different);
        assert!(report.sizes.is_none());
        assert!(sizes(dir, b"0 0 0 0 0 ..\\..\\outside 0\n", &BTreeSet::new()).is_none());
        assert!(
            sizes(
                dir,
                b"0 0 0 0 0 ..\\a 0\n0 0 0 0 0 ..\\A 0\n",
                &BTreeSet::new()
            )
            .is_none()
        );
        Ok(())
    }

    #[test]
    fn checked_replacements_beyond_the_sample_still_count() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let mut active = BTreeSet::new();
        let mut text = String::new();
        for index in 0..12 {
            let name = format!("Skin{index}");
            fs::write(root.join(&name), b"modded")?;
            text.push_str(&format!("3 0 0 0 0 ..\\{name} 0\n"));
            active.insert(name.to_ascii_lowercase());
        }
        let s = sizes(root, text.as_bytes(), &active).unwrap();
        assert_eq!((s.different, s.managed, s.examples.len()), (12, 12, 8));
        active.remove("skin11");
        let s = sizes(root, text.as_bytes(), &active).unwrap();
        assert_eq!((s.different, s.managed, s.examples.len()), (12, 11, 8));
        fs::remove_file(root.join("Skin10"))?;
        let s = sizes(root, text.as_bytes(), &active).unwrap();
        assert_eq!((s.different, s.managed, s.missing), (11, 10, 1));
        Ok(())
    }

    #[test]
    fn diagnostics_only_report_sizes_and_limit_the_number_of_examples() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        fs::write(temp.path().join("a"), b"abc")?;
        fs::write(temp.path().join("b"), b"new")?;
        let mut text = "3 0 0 0 0 ..\\a 0\r\n4 0 0 0 0 ..\\b 0\r\n".to_owned();
        for i in 0..15 {
            text.push_str(&format!("5 0 0 0 0 ..\\c{i} 0\r\n"))
        }
        let s = sizes(temp.path(), text.as_bytes(), &BTreeSet::new()).unwrap();
        assert_eq!(
            (s.listed, s.different, s.missing, s.examples.len()),
            (17, 1, 15, 8)
        );
        assert_eq!(s.examples[0], (Finding::DifferentSize, "b".into()));
        assert_eq!(s.examples[1], (Finding::Missing, "c0".into()));
        assert_eq!(fs::read(temp.path().join("b"))?, b"new");
        Ok(())
    }

    #[test]
    #[ignore = "read-only check of a supported local Steam installation"]
    fn check_installed_tables() -> io::Result<()> {
        let root = std::env::var_os("MKX_TOC_ROOT").unwrap();
        let report = check(Path::new(&root));
        assert_eq!(report.table, State::Original);
        assert_eq!(report.clear, State::Original);
        let s = report.sizes.unwrap();
        assert_eq!(s.listed, 3767);
        assert_eq!(s.different + s.missing + s.unreadable, 0);
        let temp = tempfile::tempdir()?;
        fs::copy(Path::new(&root).join(CLEAR.0), temp.path().join(CLEAR.0))?;
        let mut data = fs::read(temp.path().join(CLEAR.0))?;
        data[4] ^= 1;
        fs::write(temp.path().join(CLEAR.0), data)?;
        assert_eq!(check(temp.path()).clear, State::Different);
        assert!(check(temp.path()).sizes.is_none());
        Ok(())
    }
}
