//! Removal is limited to one verified library package. A directory name
//! alone never authorizes recursive deletion of whatever happens to be there.
use crate::{
    files::{self, invalid},
    source,
};
use std::collections::BTreeSet;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

/// Caller holds the library lock and has verified the manifest and payloads.
/// Derive allowed directories only from the expected relative file names.
pub(crate) fn package(dir: &Path, expected: &[PathBuf]) -> io::Result<()> {
    catalog_copy(dir, expected, &[], || Ok(()))
}

/// Never delete payloads one at a time from the live library. Move the
/// complete directory on the same volume, then verify every leaf again.
/// The staging directory has no catalog ID and contains no recovery receipt.
pub(crate) fn catalog_copy(
    dir: &Path,
    expected: &[PathBuf],
    missing: &[PathBuf],
    before_delete: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    if expected.is_empty() || dir.file_name().is_none() {
        return Err(invalid());
    }
    let mut names = BTreeSet::new();
    let mut leaves = BTreeSet::new();
    let mut folders = BTreeSet::new();
    for path in expected.iter().chain(missing) {
        let raw = path.to_str().ok_or_else(invalid)?;
        if raw.ends_with(['/', '\\'])
            || !names.insert(source::normalized(raw)?)
            || !leaves.insert(path.as_path())
        {
            return Err(invalid());
        }
        folders.extend(path.ancestors().skip(1));
    }
    if !leaves.is_disjoint(&folders) {
        return Err(invalid());
    }

    // Missing catalog payloads may explain empty directories, but must
    // never authorize deleting a file that has appeared since inspection.
    for absent in missing {
        leaves.remove(absent.as_path());
    }
    let inspect = |base: &Path| -> io::Result<_> {
        let mut present = Vec::new();
        for &folder in &folders {
            let current = base.join(folder);
            if !files::directory(&current, false)? {
                if missing.is_empty() || folder.as_os_str().is_empty() {
                    return Err(ErrorKind::NotFound.into());
                }
                continue;
            }
            for entry in fs::read_dir(current)? {
                let child = folder.join(entry?.file_name());
                if !leaves.contains(child.as_path()) && !folders.contains(child.as_path()) {
                    return Err(io::Error::new(
                        ErrorKind::InvalidData,
                        "package-extra-files",
                    ));
                }
            }
            present.push(folder);
        }
        let mut contents = Vec::with_capacity(expected.len());
        for relative in expected {
            let mut file = files::read(&base.join(relative))?;
            let meta = file.metadata()?;
            if meta.permissions().readonly() {
                return Err(ErrorKind::PermissionDenied.into());
            }
            // Moving a file may change its write time. Compare the bytes.
            contents.push(files::measure(&mut file, meta.len(), &mut io::sink())?);
        }
        Ok((present, contents))
    };
    let plan = inspect(dir)?;
    let parent = dir.parent().ok_or_else(invalid)?;
    // A package ID iterator must never mistake an interrupted deletion
    // for a damaged mod or fail on an unrelated staging directory.
    let parent = if parent.ends_with("library") {
        parent.parent().ok_or_else(invalid)?
    } else {
        parent
    };
    // No recursive cleanup, including on error. Unexpected files must survive.
    let stage = tempfile::Builder::new()
        .prefix(".delete-")
        .tempdir_in(parent)?
        .keep();
    let parked = stage.join("package");
    if let Err(e) = fs::rename(dir, &parked) {
        let _ = fs::remove_dir(&stage);
        return Err(e);
    }
    let commit = inspect(&parked).and_then(|current| {
        if current != plan {
            return Err(invalid());
        }
        before_delete()
    });
    if let Err(e) = commit {
        if fs::symlink_metadata(dir).is_err_and(|e| e.kind() == ErrorKind::NotFound) {
            fs::rename(&parked, dir)?;
            let _ = fs::remove_dir(&stage);
        }
        return Err(e);
    }
    for path in expected {
        let leaf = parked.join(path);
        files::read(&leaf)?;
        fs::remove_file(leaf)?;
    }
    for folder in plan.0.into_iter().rev() {
        let path = parked.join(folder);
        files::directory(&path, false)?;
        fs::remove_dir(path)?;
    }
    fs::remove_dir(stage)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn error_before_commit_returns_the_whole_package() -> io::Result<()> {
        let t = tempdir()?;
        let dir = t.path().join("package");
        fs::create_dir(&dir)?;
        fs::write(dir.join("data"), b"one")?;
        fs::write(dir.join("manifest"), b"two")?;
        let expected = ["data".into(), "manifest".into()];
        let error = catalog_copy(&dir, &expected, &[], || {
            assert!(!dir.exists());
            Err(ErrorKind::WouldBlock.into())
        })
        .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::WouldBlock);
        assert_eq!(fs::read(dir.join("data"))?, b"one");
        assert_eq!(fs::read(dir.join("manifest"))?, b"two");
        assert_eq!(fs::read_dir(t.path())?.count(), 1);
        let missing = ["data".into()];
        assert!(catalog_copy(&dir, &expected[1..], &missing, || Ok(())).is_err());
        assert!(dir.join("data").is_file());
        fs::remove_file(dir.join("data"))?;
        catalog_copy(&dir, &expected[1..], &missing, || Ok(()))?;
        assert_eq!(fs::read_dir(t.path())?.count(), 0);
        Ok(())
    }

    #[test]
    fn refuses_extras_and_removes_only_the_declared_tree() -> io::Result<()> {
        let t = tempdir()?;
        let root = t.path();
        let dir = root.join("library/package");
        let payload = PathBuf::from("files/Asset/Example.xxx.xdelta");
        let expected = [payload.clone(), "manifest.json".into()];
        let extra = dir.join("files/Asset/note.txt");
        let retired = root.join("removed/previous");
        fs::create_dir_all(dir.join("files/Asset"))?;
        fs::create_dir_all(&retired)?;
        fs::write(retired.join("note"), b"keep")?;
        fs::write(dir.join(&payload), b"payload")?;
        fs::write(dir.join("manifest.json"), b"manifest")?;
        fs::write(&extra, b"personal")?;
        assert_eq!(
            package(&dir, &expected).unwrap_err().to_string(),
            "package-extra-files"
        );
        assert_eq!(fs::read(&extra)?, b"personal");
        fs::remove_file(extra)?;
        fs::create_dir(dir.join("files/empty"))?;
        assert_eq!(
            package(&dir, &expected).unwrap_err().to_string(),
            "package-extra-files"
        );
        assert_eq!(fs::read(dir.join(payload))?, b"payload");
        assert_eq!(fs::read(dir.join("manifest.json"))?, b"manifest");
        fs::remove_dir(dir.join("files/empty"))?;
        package(&dir, &expected)?;
        assert!(!dir.exists());
        assert_eq!(fs::read_dir(root.join("library"))?.count(), 0);
        assert_eq!(fs::read(retired.join("note"))?, b"keep");
        assert_eq!(fs::read_dir(root.join("removed"))?.count(), 1);
        Ok(())
    }

    #[test]
    fn checks_all_names_and_handles_before_removing_the_first_leaf() -> io::Result<()> {
        let t = tempdir()?;
        let dir = t.path().join("package");
        fs::create_dir(&dir)?;
        let outside = t.path().join("outside");
        fs::write(&outside, b"personal")?;
        fs::write(dir.join("0"), b"keep")?;
        assert!(package(&dir, &[]).is_err());
        for invalid in [
            outside.clone(),
            "../outside".into(),
            "sub/../0".into(),
            "0:alternate".into(),
            "0".into(),
            "missing".into(),
        ] {
            assert!(package(&dir, &["0".into(), invalid]).is_err());
        }
        fs::hard_link(&outside, dir.join("manifest"))?;
        assert!(package(&dir, &["0".into(), "manifest".into()]).is_err());
        assert_eq!(fs::read(dir.join("0"))?, b"keep");
        assert_eq!(fs::read(dir.join("manifest"))?, b"personal");
        assert_eq!(fs::read(outside)?, b"personal");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn rejects_linked_root_directory_and_file() -> io::Result<()> {
        use std::os::unix::fs::symlink;
        let t = tempdir()?;
        let dir = t.path().join("package");
        let outside = t.path().join("outside");
        fs::create_dir(&outside)?;
        fs::write(outside.join("0"), b"personal")?;
        symlink(&outside, &dir)?;
        assert!(package(&dir, &["0".into()]).is_err());
        fs::remove_file(&dir)?;
        fs::create_dir(&dir)?;
        symlink(&outside, dir.join("files"))?;
        assert!(package(&dir, &["files/0".into()]).is_err());
        fs::remove_file(dir.join("files"))?;
        symlink(outside.join("0"), dir.join("0"))?;
        assert!(package(&dir, &["0".into()]).is_err());
        assert!(dir.join("0").is_symlink());
        assert_eq!(fs::read(outside.join("0"))?, b"personal");
        Ok(())
    }
}
