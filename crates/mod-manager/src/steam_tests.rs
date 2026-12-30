use super::*;
use std::fs;

fn var(out: &mut Vec<u8>, mut n: u64) {
    while n > 127 {
        out.push((n as u8) | 128);
        n >>= 7;
    }
    out.push(n as u8);
}

fn blob(out: &mut Vec<u8>, key: u8, value: &[u8]) {
    out.push(key * 8 + 2);
    var(out, value.len() as u64);
    out.extend(value);
}

fn record(name: &str, sha: u8) -> Vec<u8> {
    let mut record = vec![16, 3, 24, 0];
    blob(&mut record, 5, &[sha; 20]);
    blob(&mut record, 1, name.as_bytes());
    record
}

fn cache(id: u32, stamp: u64, encrypted: bool, file: &[u8]) -> Vec<u8> {
    let mut payload = vec![];
    blob(&mut payload, 1, file);
    let mut raw = 0x71f6_17d0u32.to_le_bytes().to_vec();
    raw.extend((payload.len() as u32).to_le_bytes());
    raw.extend(payload);
    let mut metadata = vec![];
    for (field, n) in [
        (4, u64::from(encrypted)),
        (3, stamp),
        (2, u64::MAX),
        (1, u64::from(id)),
        (5, 3),
        (9, u64::from(crc32(&raw[4..]))),
    ] {
        metadata.push(field * 8);
        var(&mut metadata, n);
    }
    raw.extend(0x1f48_12beu32.to_le_bytes());
    raw.extend((metadata.len() as u32).to_le_bytes());
    raw.extend(metadata);
    raw.extend(0x1b81_b817u32.to_le_bytes());
    raw.extend(0u32.to_le_bytes());
    raw.extend(0x32c4_15abu32.to_le_bytes());
    raw
}

const ACF: &str = r#"
    // a separate Steam library
    "AppState" {
      "LauncherPath" "X:\\Ignored\\steam.exe"
      "installdir" "MK10"
      "BuildID" "42"
      "InstalledDepots" {
        "32" { "manifest" "18446744073709551615" "size" "3" }
        "12" { "manifest" "18446744073709551615" }
        "22" { "manifest" "18446744073709551615" }
      }
      "SharedDepots" { "83" "44" }
      "APPID" "307780"
    }"#;

fn installation(root: &Path) -> io::Result<std::path::PathBuf> {
    let apps = root.join("steamapps");
    let game = apps.join("common/MK10");
    fs::create_dir_all(&game)?;
    fs::write(apps.join("appmanifest_307780.acf"), ACF)?;
    Ok(game)
}

fn manifest_path(root: &Path, id: u32) -> std::path::PathBuf {
    root.join("depotcache")
        .join(format!("{id}_{}.manifest", u64::MAX))
}

#[test]
fn libraries_share_only_matching_cache_files_and_never_resort_to_the_game() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let steam = temp.path().join("Client");
    let library = temp.path().join("Other library");
    let game = installation(&library)?;
    fs::create_dir_all(steam.join("depotcache"))?;
    fs::create_dir_all(library.join("depotcache"))?;
    let none = load(&game, None)?;
    assert_eq!((none.depots, none.cached, none.iter().count()), (3, 0, 0));
    let path = "Asset/Example.xxx";
    let recent = cache(12, 4, false, &record(path, 1));
    fs::write(manifest_path(&steam, 12), &recent)?;
    fs::write(manifest_path(&steam, 22), &recent)?; // wrong depot
    fs::write(
        manifest_path(&library, 32),
        cache(32, 3, false, &record(r"asset\EXAMPLE.xxx", 2)),
    )?;
    let index = load(&game, Some(&steam))?;
    assert_eq!(
        (
            index.build,
            index.cached,
            index.depots,
            index.iter().count()
        ),
        (42, 2, 3, 1)
    );
    let entry = index.lookup(r"ASSET\Example.XXX").unwrap();
    assert_eq!((&*entry.path, entry.size, entry.sha1), (path, 3, [1; 20]));
    assert!(index.lookup("../Asset/Example.xxx").is_none());
    assert_eq!(load(&game, None)?.lookup(path).unwrap().sha1, [2; 20]);
    fs::write(
        manifest_path(&steam, 22),
        cache(22, 4, false, &record(path, 3)),
    )?;
    let conflict = load(&game, Some(&steam))?;
    assert_eq!(conflict.cached, 3);
    assert!(conflict.lookup(path).is_none());
    assert_eq!(conflict.iter().count(), 0);
    fs::write(manifest_path(&steam, 12), b"broken")?;
    assert_eq!(
        load(&game, Some(&steam))?.lookup(path).unwrap().sha1,
        [3; 20]
    );
    // Missing final overlay must not turn old files into a supported baseline.
    let acf = library.join("steamapps/appmanifest_307780.acf");
    fs::write(&acf, ACF.replace("\"42\"", "\"5780873\""))?;
    let index = load(&game, Some(&steam))?;
    assert_eq!(index.cached, 2);
    assert_eq!(index.iter().count(), 0);
    assert_eq!(fs::read_dir(game)?.count(), 0);
    Ok(())
}

#[test]
fn slot_conflicts_do_not_depend_on_order() {
    let entry = Entry {
        path: "Asset/Item.xxx".into(),
        size: 3,
        sha1: [7; 20],
    };
    let mut index = Index::fixture(entry.clone());
    index.insert(
        1,
        Entry {
            sha1: [8; 20],
            ..entry.clone()
        },
    );
    index.insert(1, entry.clone());
    assert!(index.lookup(&entry.path).is_none());
    index.insert(2, entry.clone());
    assert_eq!(index.lookup(&entry.path), Some(&entry));
}

#[test]
fn bad_app_ids_depots_and_paths_are_rejected() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let game = installation(root)?;
    let acf = root.join("steamapps/appmanifest_307780.acf");
    for text in [
        ACF.replace("307780", "307781"),
        ACF.replace("MK10", "MK11"),
        ACF.replace("MK10", "../MK10"),
        ACF.replace("18446744073709551615", "18446744073709551616"),
        ACF.replace("\"32\"", "\"12\""),
        ACF.replace("\"32\"", "\"../x\""),
        ACF.replace("\"APPID\"", "\"appid\" \"307780\" \"APPID\""),
        ACF.replace("\"InstalledDepots\"", "\"Other\""),
        ACF.trim_end_matches('}').to_owned(),
        format!("{ACF} {{}}"),
        "x".repeat(MAX_ACF as usize + 1),
    ] {
        fs::write(&acf, text)?;
        assert!(load(&game, None).is_err());
    }
    let arbitrary = root.join("library/common/MK10");
    fs::create_dir_all(&arbitrary)?;
    fs::write(root.join("library/appmanifest_307780.acf"), ACF)?;
    assert!(load(&arbitrary, None).is_err());
    Ok(())
}

#[test]
fn cache_requires_plaintext_complete_frames_and_matching_metadata() {
    assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    let depot = Depot {
        id: 42,
        manifest: u64::MAX,
        size: Some(3),
    };
    let record = record("Asset/A.xxx", 1);
    let valid = cache(42, 123, false, &record);
    assert_eq!(manifest(&valid, depot).unwrap().1.len(), 1);
    for end in 0..valid.len() {
        assert!(manifest(&valid[..end], depot).is_err());
    }
    assert!(
        manifest(
            &valid,
            Depot {
                manifest: 1,
                ..depot
            }
        )
        .is_err()
    );
    assert!(
        manifest(
            &valid,
            Depot {
                size: Some(4),
                ..depot
            }
        )
        .is_err()
    );
    assert!(manifest(&cache(42, 123, true, &record), depot).is_err());
    let mut corrupt = valid.clone();
    corrupt[16] ^= 1;
    assert!(manifest(&corrupt, depot).is_err());
    corrupt = valid;
    corrupt[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(manifest(&corrupt, depot).is_err());
    assert!(varint(&mut &[0xff; 10][..]).is_err());
    assert!(varint(&mut &[0x80; 9][..]).is_err());
}

#[test]
fn file_mappings_reject_links_aliases_and_ambiguous_names() {
    for path in [
        "../Config/file",
        r"C:\a",
        r"\\host\file",
        "/tmp/f",
        "Asset//A",
        "Asset/con.txt",
        "Asset/A.",
        "Asset/A:extra",
        "Asset/A/",
    ] {
        assert!(mapping(&record(path, 1)).is_err(), "{path}");
    }
    let file = record("Asset/A", 1);
    let mut link = file.clone();
    blob(&mut link, 7, b"elsewhere");
    assert!(mapping(&link).is_err());
    let mut duplicate = file;
    blob(&mut duplicate, 1, b"Asset/B");
    assert!(mapping(&duplicate).is_err());
    assert!(mapping(&record("Asset/A", 0)).is_err());
    let mut directory = vec![24, 64];
    blob(&mut directory, 1, b"Asset");
    assert_eq!(mapping(&directory).unwrap(), None);
}

#[test]
#[cfg(unix)]
fn linked_inputs_are_not_followed() -> io::Result<()> {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let game = installation(root)?;
    let data = root.join("data");
    fs::create_dir(&data)?;
    let valid = data.join("real.manifest");
    fs::write(&valid, cache(12, 1, false, &record("Asset/A", 1)))?;
    let cache_dir = root.join("depotcache");
    fs::create_dir(&cache_dir)?;
    symlink(&valid, manifest_path(root, 12))?;
    assert_eq!(load(&game, None)?.cached, 0);
    let linked = root.join("linked");
    symlink(root, &linked)?;
    assert!(load(&linked.join("steamapps/common/MK10"), None).is_err());
    let acf = root.join("steamapps/appmanifest_307780.acf");
    fs::hard_link(&acf, root.join("other.acf"))?;
    assert!(load(&game, None).is_err());
    Ok(())
}

#[test]
#[ignore = "read only local Steam metadata for build 5780873"]
fn installed_depots() -> io::Result<()> {
    let root = std::env::var_os("MKX_TOC_ROOT").unwrap();
    let steam = std::env::var_os("MKX_STEAM_ROOT");
    let index = load(Path::new(&root), steam.as_deref().map(Path::new))?;
    let entries = index.iter().count();
    let known = crate::stock::originals()
        .iter()
        .filter(|(path, size, _)| index.lookup(path).is_some_and(|entry| entry.size == *size))
        .count();
    assert_eq!((index.build, index.cached, index.depots), (BUILD, 21, 21));
    assert_eq!(entries, 3855);
    assert_eq!(known, crate::stock::originals().len());
    Ok(())
}
