use super::*;
use tempfile::tempdir;
use zip::{ZipWriter, write::SimpleFileOptions};

fn archive(path: &Path, entries: &[(&str, &[u8])]) -> io::Result<()> {
    let mut zip = ZipWriter::new(File::create(path)?);
    for (name, bytes) in entries {
        zip.start_file(*name, SimpleFileOptions::default())?;
        zip.write_all(bytes)?;
    }
    zip.finish()?;
    Ok(())
}

fn open(path: &Path) -> io::Result<Source> {
    Source::open(&[path.to_owned()])
}

#[test]
fn zip_folder_and_manifest_share_names_order_and_bytes() -> io::Result<()> {
    let dir = tempdir()?;
    let root = dir.path().join("Demo.v2");
    let manifest = root.join("mkxmod.json");
    fs::create_dir_all(root.join("Main"))?;
    fs::create_dir(root.join("Empty"))?;
    fs::write(&manifest, b"{}")?;
    fs::write(root.join("Main/Color.xxx"), b"abc")?;
    let path = dir.path().join("Demo.v2.ZIP");
    archive(
        &path,
        &[("mkxmod.json", b"{}"), ("Main\\Color.xxx", b"abc")],
    )?;
    let mut zip = open(&path)?;
    let mut folder = open(&root)?;
    let direct = open(&manifest)?;
    assert_eq!(direct.title, "Demo.v2");
    assert_eq!(zip.title, direct.title);
    assert_eq!(folder.title, direct.title);
    assert_eq!(zip.entries(), direct.entries());
    assert_eq!(zip.entries(), folder.entries());
    assert_eq!(zip.entries().len(), 2);
    assert_eq!(zip.entries()[0].name, "Main/Color.xxx");
    assert_eq!(zip.entries()[0].size, 3);
    assert_eq!(
        zip.entries()[0].sha,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    for source in [&mut zip, &mut folder] {
        assert_eq!(source.bytes(1, 2)?, b"{}");
        assert!(source.bytes(0, 2).is_err());
        let mut too_short = [0; 2];
        assert!(source.copy(0, &mut too_short.as_mut_slice()).is_err());
        let mut out = vec![];
        source.copy(0, &mut out)?;
        assert_eq!(out, b"abc");
        assert_eq!(source.bytes(0, 3)?, out);
        assert!(source.copy(usize::MAX, &mut out).is_err());
        assert!(source.bytes(2, 100).is_err());
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn archive_data_replaced_in_place_is_rejected_after_review() -> io::Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("Demo.zip");
    archive(&path, &[("part.xxx", b"before")])?;
    let mut source = open(&path)?;
    assert_eq!(source.bytes(0, 6)?, b"before");
    // Windows denies this write while the source handle is open.
    archive(&path, &[("part.xxx", b"edited")])?;
    assert!(source.bytes(0, 6).is_err());
    Ok(())
}

#[test]
fn recheck_catches_same_size_replacement_growth_and_disappearance() -> io::Result<()> {
    let dir = tempdir()?;
    let file = dir.path().join("Item.xxx");
    fs::write(&file, b"old")?;
    let mut source = open(&file)?;
    assert_eq!(source.title, "Item");
    assert_eq!(source.bytes(0, 3)?, b"old");
    for replacement in ["new", "shorter", "x"] {
        fs::write(&file, replacement)?;
        assert!(source.bytes(0, 100).is_err());
        assert!(source.copy(0, &mut io::sink()).is_err());
    }
    fs::remove_file(&file)?;
    assert!(source.copy(0, &mut io::sink()).is_err());
    Ok(())
}

#[test]
fn only_single_asi_adds_companions_from_its_own_directory() -> io::Result<()> {
    let dir = tempdir()?;
    let root = dir.path().join("Example");
    fs::create_dir(&root)?;
    for name in [
        "Visitor.ASI",
        "Visitor.INI",
        "Visitor_core.dll",
        "other.dll",
        "readme.txt",
        "Visitor.mko",
        "Color.xxx",
        "mkxmod.json",
    ] {
        fs::write(root.join(name), name)?;
    }
    let asi = root.join("Visitor.ASI");
    let src = open(&asi)?;
    assert_eq!(src.title, "Visitor");
    assert_eq!(
        src.entries()
            .iter()
            .map(|e| e.name.as_str())
            .collect::<Vec<_>>(),
        ["Visitor.ASI", "Visitor.INI", "Visitor_core.dll"]
    );
    for name in ["Visitor.mko", "Color.xxx"] {
        let src = open(&root.join(name))?;
        assert_eq!(src.entries().len(), 1);
        assert_eq!(src.entries()[0].name, name);
    }
    let src = Source::open(&[asi.clone(), root.join("Visitor.INI")])?;
    assert_eq!(src.entries().len(), 2);
    assert_eq!(src.title, "Example");
    let foreign = dir.path().join("Visitor.INI");
    fs::write(&foreign, b"not selected with plugin")?;
    assert!(Source::open(&[asi, foreign]).is_err());
    Ok(())
}

#[test]
fn selections_keep_both_resource_variants_without_leaking_parent_paths() -> io::Result<()> {
    let dir = tempdir()?;
    let mut paths = Vec::new();
    for name in ["private-A", "private-B"] {
        let folder = dir.path().join(name);
        fs::create_dir(&folder)?;
        let path = folder.join("Color.xxx");
        fs::write(&path, name)?;
        paths.push(path);
    }
    let mut src = Source::open(&paths)?;
    assert_eq!(src.entries().len(), 2);
    assert!(
        src.entries()
            .iter()
            .all(|e| !e.name.contains("private") && e.name.ends_with("/Color.xxx"))
    );
    assert_ne!(src.entries()[0].name, src.entries()[1].name);
    assert_ne!(src.bytes(0, 16)?, src.bytes(1, 16)?);
    paths.reverse();
    assert_eq!(src.entries(), Source::open(&paths)?.entries());
    assert!(Source::open(&[paths[0].clone(), paths[0].clone()]).is_err());
    Ok(())
}

#[test]
fn unsafe_aliases_and_ambiguous_names_fail_before_copy() -> io::Result<()> {
    let dir = tempdir()?;
    let zip = dir.path().join("example.zip");
    for name in [
        "../dir/a",
        "a\\..\\x",
        "aux.ini",
        "readme.txt:stream",
        "C:/other",
        "a//file",
        "foo. ",
        "nul",
        "/absolute",
    ] {
        archive(&zip, &[(name, b"file")])?;
        assert!(open(&zip).is_err(), "{name}");
    }
    for (a, b) in [
        ("A/item", "a/Item"),
        ("path", "path/file"),
        ("pkg/file", "PKG"),
    ] {
        archive(&zip, &[(a, b"first"), (b, b"second")])?;
        assert!(open(&zip).is_err(), "{a}, {b}");
    }
    fs::write(&zip, b"not a zip")?;
    assert!(open(&zip).is_err());
    assert!(Source::open(&[]).is_err());
    assert!(open(Path::new("relative.txt")).is_err());
    assert!(Source::open(&[dir.path().to_owned(), zip]).is_err());
    Ok(())
}

#[test]
fn size_count_and_depth_budgets_are_preflighted() -> io::Result<()> {
    let mut index = Index::new(MAX_FILE + 1);
    for (path, size) in [
        ("X.xxx", MAX_FILE + 1),
        ("X.ASI", (64 << 20) + 1),
        ("X.dll", (64 << 20) + 1),
        ("X.ini", (1 << 20) + 1),
    ] {
        assert!(index.add(path.into(), size, Some(())).is_err());
    }
    index.add("large.xxx".into(), MAX_FILE, Some(()))?;
    assert!(index.add("other".into(), 2, Some(())).is_err());
    assert!(
        index
            .add("a/".repeat(MAX_DEPTH) + "x", 0, Some(()))
            .is_err()
    );
    for i in 1..MAX_ENTRIES {
        index.add(i.to_string(), 0, None)?;
    }
    assert!(index.add("overflow".into(), 0, None).is_err());
    Ok(())
}

#[cfg(unix)]
#[test]
fn links_are_never_followed_even_after_review() -> io::Result<()> {
    use std::os::unix::fs::symlink;
    let dir = tempdir()?;
    let folder = dir.path().join("folder");
    fs::create_dir(&folder)?;
    let path = folder.join("part.xxx");
    let other = dir.path().join("other.xxx");
    fs::write(&path, b"identical")?;
    fs::write(&other, b"identical")?;
    let mut source = open(&folder)?;
    fs::remove_file(&path)?;
    symlink(&other, &path)?;
    assert!(source.bytes(0, 16).is_err());
    assert!(open(&folder).is_err());
    fs::remove_file(&path)?;
    fs::hard_link(&other, &path)?;
    assert!(source.bytes(0, 16).is_err());
    assert!(open(&path).is_err());
    Ok(())
}
