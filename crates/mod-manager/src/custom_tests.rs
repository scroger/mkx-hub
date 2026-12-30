use super::*;
use std::io::Write;
use tempfile::tempdir;
use zip::{ZipWriter, write::SimpleFileOptions};
const COSTUME: &str = "Asset/CHAR_Fixture_B.xxx";

pub(super) fn write(path: &Path, data: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
}

pub(super) fn archive(path: &Path, entries: &[(&str, &[u8])]) {
    let mut zip = ZipWriter::new(fs::File::create(path).unwrap());
    for (name, data) in entries {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap();
}

// Deliberately inert bytes. No PE sections, imports, entry point or executable
// instructions. The manager recognizes the declared architecture only.
pub(super) fn plugin(extra: u8) -> Vec<u8> {
    let mut b = vec![0; 128];
    b[0..2].copy_from_slice(b"MZ");
    b[60] = 64;
    b[64..70].copy_from_slice(b"PE\0\0\x64\x86");
    b[87] = 0x20;
    b[88..90].copy_from_slice(&[0x0b, 2]);
    b[127] = extra;
    b
}

pub(super) fn skin(fill: u8) -> Vec<u8> {
    let mut b = vec![0; 272];
    for (at, value) in [
        (0, 0x9e2a83c1u32),
        (4, 677 | (157 << 16)),
        (8, 280),
        (16, 80),
        (20, 102),
        (40, 5),
        (53, 1),
        (57, 192),
        (65, 1),
        (69, 216),
        (77, 1),
        (81, 204),
        (157, 2),
        (161, 1),
        (165, 192),
        (173, 128),
        (177, 192),
        (185, 80),
        (192, 0x9e2a83c1),
        (200, 131072),
        (208, 32),
        (216, 128),
        (224, 32),
        (232, 128),
    ] {
        b[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    b[12..16].copy_from_slice(b"MK10");
    b[44..49].copy_from_slice(b"None\0");
    b[240..].fill(fill);
    b
}

fn import_one(folder: &Path, store: &Path) -> Package {
    let reviewed = inspect(folder).unwrap();
    assert_eq!(reviewed.len(), 1);
    assert_eq!(import_reviewed(folder, store, &reviewed).unwrap(), reviewed);
    reviewed.into_iter().next().unwrap()
}

#[test]
fn zip_and_folder_review_include_sidecars_and_never_publish_the_loader() {
    let dir = tempdir().unwrap();
    let game = dir.path().join("game");
    let store = dir.path().join("library");
    let source = dir.path().join("folder");
    let zip = dir.path().join("mod.zip");
    fs::create_dir_all(game.join(catalog::RETAIL)).unwrap();
    let code = plugin(1);
    let core = plugin(2);
    let entries: [(&str, &[u8]); 6] = [
        ("mod/Binaries/Retail/Visitor.ini", b"[demo]\r\n"),
        ("mod/Binaries/Retail/Visitor.asi", &code),
        ("mod/Binaries/Retail/Visitor_core.dll", &core),
        ("mod/Binaries/Retail/dinput8.dll", b"ignored"),
        ("mod/Binaries/Retail/xinput1_3.dll", b"ignored"),
        ("readme.txt", b"text"),
    ];
    for (name, data) in entries {
        write(&source.join(name), data);
    }
    archive(&zip, &entries);
    let review = inspect(&source).unwrap();
    assert_eq!(inspect(&zip).unwrap(), review);
    assert!(!store.exists());
    assert_eq!(review[0].kind, Kind::Unknown);
    assert_eq!(
        review[0].files,
        [
            "Binaries/Retail/Visitor.asi",
            "Binaries/Retail/Visitor_core.dll",
            "Binaries/Retail/Visitor.ini"
        ]
    );
    assert!(review[0].loader.is_some());
    write(&source.join("mod/Binaries/Retail/Visitor.ini"), b"changed");
    assert!(import_reviewed(&source, &store, &review).is_err());
    assert!(!store.exists());
    assert_eq!(import_reviewed(&zip, &store, &review).unwrap(), review);
    let p = &review[0];
    assert!(is_custom(&p.id));
    let copy = directory(&store, "library", &p.id).unwrap();
    assert!(copy.join("mkxmod.json").is_file() && copy.join("manifest").is_file());
    assert_eq!(fs::read_dir(&copy).unwrap().count(), 3);
    assert_eq!(
        fs::read_dir(copy.join("files").join(catalog::RETAIL))
            .unwrap()
            .count(),
        3
    );
    let snapshot = scan(&game, &store).unwrap();
    assert_eq!(snapshot.library[0].conflicts, [catalog::LOADER]);
    assert!(enable(&game, &store, &p.id, || true).is_err());
    assert_eq!(fs::read_dir(game.join(catalog::RETAIL)).unwrap().count(), 0);
    assert!(!has_session(&store).unwrap());
    assert!(active_code(&game, &store).unwrap().is_empty());
}

#[test]
fn aliases_sidecar_escape_standalone_libraries_and_external_installers_fail_closed() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("input.zip");
    let code = plugin(1);
    for name in [
        "../escape.asi",
        "a/../../escape.asi",
        "C:\\mods\\run.asi",
        "aux.asi",
        "a\\..\\run.asi",
        "x.asi:other",
        "con.asi",
        "../x.dll",
        "dinput8.asi",
        "XInput1_4.asi",
        "dxgi.asi",
        "MKX-Hub.asi",
        "MKXFrameLab.asi",
        "MKXHook.asi",
        "winmm.asi",
        "steam_api64.asi",
        "X.exe",
        "spoof.dll",
        "foo_core.dll",
        "nested/Visitor_core.dll",
        "Visitor.dll",
        "other.ini",
        "script.bat",
        "script.ps1",
        "a.cmd",
        "payload.lnk",
        "Visitor.asi.",
        "a~1.asi",
        "other/visitor.ASI",
        "Asset/BGND_Pit.xxx",
        "Asset/CHAR_..xxx",
        "Asset/CHAR_X.xxx.exe",
    ] {
        archive(&path, &[("Visitor.asi", &code), (name, &code)]);
        assert!(inspect(&path).is_err(), "{name}");
    }
    archive(&path, &[("Viewer.asi", b"not an x64 plugin")]);
    assert!(inspect(&path).is_err());
    archive(&path, &[("Viewer.ini", b"unpaired configuration")]);
    assert!(inspect(&path).is_err());
}

#[test]
fn sealed_descriptions_and_library_content_cannot_redirect_operations() {
    let dir = tempdir().unwrap();
    let game = dir.path().join("game");
    let store = dir.path().join("store");
    let source = dir.path().join("folder");
    write(&source.join(COSTUME), &skin(2));
    write(&game.join(COSTUME), &skin(1));
    let p = import_one(&source, &store);
    let staged = directory(&store, "library", &p.id).unwrap();
    let mut b = Bundle::read(&staged, &p.id).unwrap();
    b.parts[0].target = "Asset/../../other.xxx".into();
    assert!(b.describe().is_err());
    let saved = fs::read(staged.join("manifest")).unwrap();
    write(&staged.join("manifest"), &serde_json::to_vec(&b).unwrap());
    assert_eq!(
        scan(&game, &store).unwrap().library[0].status,
        Status::Changed
    );
    assert!(enable(&game, &store, &p.id, || true).is_err());
    assert!(remove(&store, &p.id).is_err());
    write(&staged.join("manifest"), &saved);
    write(&staged.join("files").join(COSTUME), &skin(3));
    assert!(enable(&game, &store, &p.id, || true).is_err());
    assert_eq!(fs::read(game.join(COSTUME)).unwrap(), skin(1));
    assert!(!has_session(&store).unwrap());
}

#[test]
fn local_names_distinguish_skins_with_the_same_target_after_rescan() {
    use crate::names::{self, Naming};
    let dir = tempdir().unwrap();
    let game = dir.path().join("game");
    let store = dir.path().join("store");
    let source = dir.path().join("folder");
    write(&game.join(COSTUME), &skin(1));
    write(&source.join(COSTUME), &skin(2));
    let first = import_one(&source, &store);
    write(&source.join(COSTUME), &skin(3));
    let second = import_one(&source, &store);
    assert_eq!(first.files, second.files);
    names::rename(&store, &first, "  Бирюзовый  ").unwrap();
    names::rename(&store, &second, "Чёрный").unwrap();
    enable(&game, &store, &second.id, || true).unwrap();
    let mut snapshot = scan(&game, &store).unwrap();
    names::apply(&store, &mut snapshot, &mut []).unwrap();
    let find = |item: &Package| snapshot.library.iter().find(|p| p.id == item.id).unwrap();
    assert_eq!(find(&first).naming, Naming::Local("Бирюзовый".into()));
    assert_eq!(find(&second).naming, Naming::Local("Чёрный".into()));
    assert_eq!(find(&second).status, Status::Active);
    assert_eq!(inspect(&source).unwrap(), std::slice::from_ref(&second));
    names::rename(&store, &second, "  ").unwrap();
    names::apply(&store, &mut snapshot, &mut []).unwrap();
    assert!(
        snapshot
            .library
            .iter()
            .any(|p| p.id == second.id && p.naming == Naming::Automatic)
    );
    assert_eq!(fs::read(game.join(COSTUME)).unwrap(), skin(3));
}

#[test]
fn skin_activation_is_exclusive_and_restores_from_independent_receipt() {
    let dir = tempdir().unwrap();
    let game = dir.path().join("game");
    let store = dir.path().join("store");
    let source = dir.path().join("folder");
    let original = skin(1);
    write(&game.join(COSTUME), &original);
    write(&source.join(COSTUME), &skin(2));
    let first = import_one(&source, &store);
    write(&source.join(COSTUME), &skin(3));
    let second = import_one(&source, &store);
    assert_ne!(first.id, second.id);
    assert_eq!(first.kind, Kind::Skin);
    assert!(enable(&game, &store, &first.id, || false).is_err());
    enable(&game, &store, &first.id, || true).unwrap();
    assert_eq!(fs::read(game.join(COSTUME)).unwrap(), skin(2));
    assert!(active_code(&game, &store).unwrap().is_empty());
    assert_eq!(active_paths(&store).unwrap(), [COSTUME]);
    let snapshot = scan(&game, &store).unwrap();
    assert!(!snapshot.pending);
    assert_eq!(
        snapshot
            .library
            .iter()
            .find(|p| p.id == first.id)
            .unwrap()
            .status,
        Status::Active
    );
    assert_eq!(
        snapshot
            .library
            .iter()
            .find(|p| p.id == second.id)
            .unwrap()
            .conflicts,
        [COSTUME]
    );
    assert!(enable(&game, &store, &second.id, || true).is_err());
    assert!(remove(&store, &first.id).is_err());
    let other = dir.path().join("other");
    write(&other.join(COSTUME), &skin(2));
    assert!(restore_all(&other, &store, || true).is_err());
    assert_eq!(fs::read(other.join(COSTUME)).unwrap(), skin(2));
    let library = directory(&store, "library", &first.id).unwrap();
    fs::remove_file(library.join("manifest")).unwrap();
    assert!(scan(&game, &store).unwrap().pending);
    restore_all(&game, &store, || true).unwrap();
    assert_eq!(fs::read(game.join(COSTUME)).unwrap(), original);
    assert!(!has_session(&store).unwrap());
    enable(&game, &store, &second.id, || true).unwrap();
    disable(&game, &store, &second.id, || true).unwrap();
    assert_eq!(fs::read(game.join(COSTUME)).unwrap(), original);
    let package = directory(&store, "library", &second.id).unwrap();
    let extra = package.join("extra");
    write(&extra, b"unrelated user data");
    assert_eq!(
        remove(&store, &second.id).unwrap_err().to_string(),
        "package-extra-files"
    );
    assert_eq!(fs::read(&extra).unwrap(), b"unrelated user data");
    Bundle::read(&package, &second.id)
        .unwrap()
        .verify(&package)
        .unwrap();
    fs::remove_file(extra).unwrap();
    remove(&store, &second.id).unwrap();
    assert!(!package.exists());
    assert!(!store.join("removed").exists());
    assert!(library.exists());
    assert_eq!(fs::read(source.join(COSTUME)).unwrap(), skin(3));
    assert_eq!(fs::read(game.join(COSTUME)).unwrap(), original);
    let backup = store
        .join("backups/originals")
        .join(files::digest(&Sha256::digest(&original)));
    assert_eq!(fs::read(backup).unwrap(), original);
}

#[test]
fn interrupted_skin_operations_are_recoverable_on_either_side_of_publication() {
    for cancel_at in 1..=12 {
        let dir = tempdir().unwrap();
        let game = dir.path().join("game");
        let store = dir.path().join("store");
        let source = dir.path().join("folder");
        write(&game.join(COSTUME), &skin(1));
        write(&source.join(COSTUME), &skin(2));
        let p = import_one(&source, &store);
        let calls = std::cell::Cell::new(0);
        let idle = || {
            calls.set(calls.get() + 1);
            calls.get() < cancel_at
        };
        let _ = enable(&game, &store, &p.id, idle);
        if has_session(&store).unwrap() {
            calls.set(0);
            let _ = disable(&game, &store, &p.id, idle);
        }
        restore_all(&game, &store, || true).unwrap();
        restore_all(&game, &store, || true).unwrap();
        assert_eq!(
            fs::read(game.join(COSTUME)).unwrap(),
            skin(1),
            "{cancel_at}"
        );
        assert!(!has_session(&store).unwrap());
    }
}

#[test]
fn replacement_and_restore_never_overwrite_an_unexpected_or_modified_file() {
    let dir = tempdir().unwrap();
    let game = dir.path().join("game");
    let store = dir.path().join("store");
    let source = dir.path().join("folder");
    write(&source.join(COSTUME), &skin(2));
    fs::create_dir(&game).unwrap();
    let p = import_one(&source, &store);
    assert!(enable(&game, &store, &p.id, || true).is_err());
    assert!(!game.join("Asset").exists());
    write(&game.join(COSTUME), &skin(1));
    enable(&game, &store, &p.id, || true).unwrap();
    let session = directory(&store, "sessions", &p.id).unwrap();
    let receipt = fs::read(session.join("receipt")).unwrap();
    write(&session.join("receipt"), b"wrong");
    assert!(scan(&game, &store).unwrap().pending);
    assert!(restore_all(&game, &store, || true).is_err());
    assert_eq!(fs::read(game.join(COSTUME)).unwrap(), skin(2));
    write(&session.join("receipt"), &receipt);
    let backup = store
        .join("backups")
        .join("originals")
        .join(files::digest(&Sha256::digest(skin(1))));
    write(&backup, &skin(4));
    assert!(restore_all(&game, &store, || true).is_err());
    assert_eq!(fs::read(game.join(COSTUME)).unwrap(), skin(2));
    write(&backup, &skin(1));
    write(&game.join(COSTUME), b"foreign");
    assert!(restore_all(&game, &store, || true).is_err());
    assert_eq!(fs::read(game.join(COSTUME)).unwrap(), b"foreign");
    write(&game.join(COSTUME), &skin(2));
    restore_all(&game, &store, || true).unwrap();
    assert_eq!(fs::read(game.join(COSTUME)).unwrap(), skin(1));
}

#[test]
fn confirmed_recovery_after_reopening_a_moved_library_does_not_depend_on_the_index() {
    let dir = tempdir().unwrap();
    let game = dir.path().join("game");
    let library = dir.path().join("previous");
    let reopened = dir.path().join("current");
    let source = dir.path().join("folder");
    write(&source.join(COSTUME), &skin(2));
    write(&game.join(COSTUME), &skin(1));
    let p = import_one(&source, &library);
    enable(&game, &library, &p.id, || true).unwrap();
    fs::rename(&library, &reopened).unwrap();
    assert!(has_session(&reopened).unwrap());
    assert_eq!(
        scan(&game, &reopened).unwrap().library[0].status,
        Status::Active
    );
    let index = reopened.join("mods.db");
    write(&index, b"unreadable index");
    let journal = directory(&reopened, "sessions", &p.id).unwrap();
    write(&journal.join("receipt"), b"interrupted");
    fs::remove_file(
        directory(&reopened, "library", &p.id)
            .unwrap()
            .join("manifest"),
    )
    .unwrap();
    let mut snapshot = crate::scan(&game, &reopened).unwrap();
    merge(&game, &reopened, &mut snapshot).unwrap();
    assert!(snapshot.pending);
    assert!(active_code(&game, &reopened).is_err());
    assert!(restore_all(&game, &reopened, || true).is_err());
    assert!(recover(&game, &reopened, || false).is_err());
    let other = dir.path().join("different-install");
    write(&other.join(COSTUME), &skin(2));
    assert!(recover(&other, &reopened, || true).is_err());
    assert_eq!(fs::read(other.join(COSTUME)).unwrap(), skin(2));
    let proof = journal.join("rollback-proof");
    let sealed = fs::read(&proof).unwrap();
    write(&proof, b"broken against lookup");
    assert!(recover(&game, &reopened, || true).is_err());
    assert_eq!(fs::read(game.join(COSTUME)).unwrap(), skin(2));
    write(&proof, &sealed);
    // Even a failed custom inventory scan must not prevent recovery.
    write(
        &root(&reopened, "library").join("foreign-index"),
        b"preserve",
    );
    assert!(scan(&game, &reopened).is_err());
    recover(&game, &reopened, || true).unwrap();
    assert_eq!(fs::read(&index).unwrap(), b"unreadable index");
    assert_eq!(
        fs::read(root(&reopened, "library").join("foreign-index")).unwrap(),
        b"preserve"
    );
    assert_eq!(fs::read(game.join(COSTUME)).unwrap(), skin(1));
    assert!(!has_session(&reopened).unwrap());
}

#[test]
fn custom_alternatives_require_distinct_imports_and_share_one_verified_original() {
    let dir = tempdir().unwrap();
    let game = dir.path().join("game");
    let store = dir.path().join("store");
    let source = dir.path().join("variants");
    write(&game.join(COSTUME), &skin(1));
    for (name, number) in [("a", 2), ("b", 3)] {
        write(&source.join(name).join(COSTUME), &skin(number));
    }
    assert_eq!(
        asset_error(&inspect(&source).unwrap_err()),
        Some("custom-variants")
    );
    for name in ["a", "b"] {
        let item = import_one(&source.join(name), &store);
        enable(&game, &store, &item.id, || true).unwrap();
        disable(&game, &store, &item.id, || true).unwrap();
        assert_eq!(fs::read(game.join(COSTUME)).unwrap(), skin(1));
    }
    assert_eq!(
        fs::read_dir(store.join("backups/originals"))
            .unwrap()
            .count(),
        1
    );
}

#[test]
fn character_packages_validate_all_chunk_and_block_bounds() {
    let dir = tempdir().unwrap();
    let stock = dir.path().join("original");
    let variant = dir.path().join("candidate");
    write(&stock, &skin(1));
    let mut resized = skin(2);
    resized.extend_from_slice(&[0; 16]);
    write(&variant, &resized);
    check_asset(&stock, &variant).unwrap();
    for index in [
        0, 5, 12, 16, 20, 40, 44, 57, 157, 161, 165, 173, 177, 185, 192, 200, 208, 216, 224, 232,
    ] {
        let mut bad = skin(2);
        bad[index] ^= 0x40;
        write(&variant, &bad);
        let e = check_asset(&stock, &variant).unwrap_err();
        assert_eq!(asset_error(&e), Some("asset-header"), "{index}");
    }
    let mut mismatched = skin(2);
    mismatched[24] = 1;
    write(&variant, &mismatched);
    assert_eq!(
        asset_error(&check_asset(&stock, &variant).unwrap_err()),
        Some("asset-layout")
    );
}

#[cfg(unix)]
#[test]
fn linked_files_and_game_parents_are_never_followed() {
    use std::os::unix::fs::symlink;
    let dir = tempdir().unwrap();
    let source = dir.path().join("input");
    let store = dir.path().join("library");
    write(&source.join(COSTUME), &skin(3));
    let outside = dir.path().join("outside");
    write(&outside.join("CHAR_Fixture_B.xxx"), &skin(2));
    symlink(&outside, source.join("linked")).unwrap();
    assert!(inspect(&source).is_err());
    fs::remove_file(source.join("linked")).unwrap();
    let p = import_one(&source, &store);
    fs::hard_link(source.join(COSTUME), source.join("copy.xxx")).unwrap();
    assert!(inspect(&source).is_err());
    let game = dir.path().join("game");
    fs::create_dir(&game).unwrap();
    symlink(&outside, game.join("Asset")).unwrap();
    assert!(enable(&game, &store, &p.id, || true).is_err());
    assert_eq!(
        fs::read(outside.join("CHAR_Fixture_B.xxx")).unwrap(),
        skin(2)
    );
}

#[test]
#[ignore = "uses an exact loader fixture only as data in a temporary directory"]
fn synthetic_asi_roundtrip_with_verified_loader() {
    let bin = PathBuf::from(std::env::var_os("MKX_TEST_LOADER_BIN").unwrap());
    files::check(&bin, catalog::BUNDLED).unwrap();
    let dir = tempdir().unwrap();
    let game = dir.path().join("game");
    let source = dir.path().join("folder");
    let store = dir.path().join("store");
    let retail = game.join(catalog::RETAIL);
    write(&game.join(catalog::LOADER), &fs::read(&bin).unwrap());
    write(&source.join("Example.asi"), &plugin(1));
    write(&source.join("Example_core.dll"), &plugin(2));
    write(&source.join("Example.ini"), b"defaults");
    write(&source.join("dinput8.dll"), b"untrusted");
    let p = import_one(&source, &store);
    write(&retail.join("Example.ini"), b"user");
    assert!(enable(&game, &store, &p.id, || true).is_err());
    assert_eq!(fs::read(retail.join("Example.ini")).unwrap(), b"user");
    fs::remove_file(retail.join("Example.ini")).unwrap();
    enable(&game, &store, &p.id, || true).unwrap();
    assert_eq!(active_code(&game, &store).unwrap().len(), 2);
    files::check(&game.join(catalog::LOADER), catalog::BUNDLED).unwrap();
    let mut snapshot = crate::scan(&game, &store).unwrap();
    merge(&game, &store, &mut snapshot).unwrap();
    assert_eq!(snapshot.library.len(), 1);
    assert_eq!(snapshot.installed.len(), 1);
    assert_eq!(snapshot.installed[0].kind, Kind::Loader);
    write(&retail.join("Example.ini"), b"customized");
    write(&retail.join("Example.asi"), b"foreign");
    assert!(active_code(&game, &store).is_err());
    assert!(restore_all(&game, &store, || true).is_err());
    assert_eq!(fs::read(retail.join("Example.asi")).unwrap(), b"foreign");
    write(&retail.join("Example.asi"), &plugin(1));
    restore_all(&game, &store, || true).unwrap();
    assert_eq!(fs::read_dir(&retail).unwrap().count(), 1);
    let past = fs::read_dir(store.join("backups"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
        .join(&p.id);
    let saved = fs::read_dir(&past)
        .unwrap()
        .flatten()
        .find(|item| item.file_name().to_string_lossy().starts_with("settings-"))
        .unwrap();
    assert_eq!(fs::read(saved.path()).unwrap(), b"customized");
    files::check(&game.join(catalog::LOADER), catalog::BUNDLED).unwrap();
}

#[test]
fn ids_are_not_paths() {
    assert!(!is_custom("custom-../foo"));
    assert!(!is_custom("custom-"));
    assert!(is_custom(&format!("custom-{}", "a".repeat(64))));
}

#[test]
#[ignore = "read-only catalog fixtures unpacked as data into a disposable folder"]
fn folder_import_keeps_catalog_editions_dependencies_and_costume_variants() -> io::Result<()> {
    let source = PathBuf::from(std::env::var_os("MKX_MOD_SAMPLES").unwrap());
    let original = PathBuf::from(std::env::var_os("MKX_STOCK_ROOT").unwrap());
    let mut matched = BTreeSet::new();
    let mut costumes = 0;
    for dir in [source.clone(), source.join("skins")] {
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            if !path
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("zip"))
            {
                continue;
            }
            let mut catalogued = crate::source::Source::open(&path)?;
            let packages = catalogued.packages();
            let temp = tempdir()?;
            let folder = temp.path().join("unpacked");
            for &recipe in &catalogued.recipes.clone() {
                matched.insert(recipe.id);
                for &f in recipe.files.iter().chain(recipe.loader.iter()) {
                    if recipe.dependency(f) || !catalogued.contains(f) {
                        continue;
                    }
                    // Only catalog paths, never names from the fixture.
                    let dest = folder.join(recipe.id).join(recipe.raw(f));
                    catalogued.extract(f, &dest)?;
                    if recipe.kind == Kind::Skin {
                        check_asset(&original.join(f.0), &dest)?;
                        costumes += 1;
                    }
                }
            }
            assert_eq!(inspect(&folder)?, packages);
            assert_eq!(
                import_reviewed(&folder, &temp.path().join("store"), &packages)?,
                packages
            );
            assert!(packages.iter().all(|p| !is_custom(&p.id)));
        }
    }
    assert!(matched.contains("frame-lab-1"));
    assert!(matched.contains("raiden-gold"));
    assert_eq!(costumes, 4);
    Ok(())
}

fn inspect_installation(game: &Path, library: &Path, mode: Discovery) -> io::Result<Snapshot> {
    let mut snapshot = crate::scan(game, library)?;
    merge(game, library, &mut snapshot)?;
    refresh(
        game,
        library,
        &mut snapshot,
        &crate::saved_installs(game, library)?,
        mode,
    )?;
    Ok(snapshot)
}

#[test]
fn discovered_plugins_are_preserved_and_detached_only_on_request() -> io::Result<()> {
    let t = tempdir()?;
    let game = t.path().join("game");
    let store = t.path().join("mods");
    let asi = game.join("Binaries/Retail/MKXHook.asi");
    let ini = game.join("Binaries/Retail/MKXHook.ini");
    write(&asi, &plugin(7));
    write(&ini, b"[General]");
    let s = inspect_installation(&game, &store, Discovery::Initial)?;
    assert_eq!(s.installed.len(), 1);
    let p = &s.installed[0];
    assert!(is_custom(&p.id));
    assert_eq!(p.files.len(), 2);
    assert_eq!(p.status, Status::Installed);
    assert_eq!(fs::read(&asi)?, plugin(7));
    assert!(!has_session(&store)?);
    let keep = directory(&store, "library", &p.id)?;
    assert_eq!(fs::read(keep.join("files").join(&p.files[0]))?, plugin(7));
    write(&ini, b"changed");
    assert!(disable_external(&game, &store, &p.id, || true).is_err());
    assert!(asi.exists() && ini.exists());
    write(&ini, b"[General]");
    assert!(disable_external(&game, &store, &p.id, || false).is_err());
    disable_external(&game, &store, &p.id, || true)?;
    assert!(!asi.exists() && !ini.exists());
    assert_eq!(
        fs::read(keep.join("files").join(&p.files[1]))?,
        b"[General]"
    );
    assert!(!has_session(&store)?);
    write(&asi, &plugin(8));
    let s = inspect_installation(&game, &store, Discovery::Rescan)?;
    let next = &s.installed[0];
    assert_ne!(p.id, next.id);
    assert_eq!(next.files.len(), 1);
    assert_eq!(s.owners(&s.library[0]), vec![next]);
    disable_external(&game, &store, &next.id, || true)?;
    assert_eq!(ids(&store, "library")?.len(), 2);
    assert!(keep.join("files").join(&p.files[0]).is_file());
    Ok(())
}

#[test]
fn scan_does_not_promote_a_modified_game_file_to_original() -> io::Result<()> {
    let t = tempdir()?;
    let game = t.path().join("game");
    let store = t.path().join("mods");
    let target = "Asset/CHAR_Sonya_A.xxx";
    let path = game.join(target);
    write(&path, &skin(7));
    let s = inspect_installation(&game, &store, Discovery::Initial)?;
    let p = &s.installed[0];
    assert!(p.needs_original());
    assert!(crate::originals::save(&game, &store, target, &path).is_err());
    assert!(disable_external(&game, &store, &p.id, || true).is_err());
    assert_eq!(fs::read(&path)?, skin(7));
    assert_eq!(
        fs::read(
            directory(&store, "library", &p.id)?
                .join("files")
                .join(target)
        )?,
        skin(7)
    );
    assert!(!has_session(&store)?);
    assert!(
        !store.join("backups/originals").exists()
            || fs::read_dir(store.join("backups/originals"))?
                .next()
                .is_none()
    );
    Ok(())
}

#[test]
#[ignore = "real fixture bytes, no execution, isolated install"]
fn manual_files_recover_from_a_verified_copy_and_named_conflicts() -> io::Result<()> {
    let temp = tempdir()?;
    let game = temp.path().join("game");
    let store = temp.path().join("mods");
    let stock = PathBuf::from(std::env::var_os("MKX_STOCK_ROOT").unwrap());
    let mods = PathBuf::from(std::env::var_os("MKX_EXTRA_MODS").unwrap());
    let source = mods.join("skins/by_midnight/CHAR_Sonya_A.xxx");
    let other = mods.join("skins/by_midnight/CHAR_Sonya_A(1).xxx");
    let slot = "Asset/CHAR_Sonya_A.xxx";
    let path = game.join(slot);
    fs::create_dir_all(path.parent().unwrap())?;
    fs::copy(&source, &path)?;
    let s = inspect_installation(&game, &store, Discovery::Initial)?;
    let p = &s.installed[0];
    assert!(p.needs_original());
    assert!(crate::originals::save(&game, &store, slot, &other).is_err());
    assert!(disable_external(&game, &store, &p.id, || true).is_err());
    assert_eq!(
        asset_error(&inspect(&stock.join(slot)).unwrap_err()),
        Some("asset-original")
    );
    let wanted = inspect(&other)?;
    import_reviewed(&other, &store, &wanted)?;
    let fallback = game.join("_mods/Example/vanilla/Asset/CHAR_Sonya_A.xxx");
    fs::create_dir_all(fallback.parent().unwrap())?;
    fs::copy(stock.join(slot), &fallback)?;
    let s = inspect_installation(&game, &store, Discovery::Initial)?;
    assert!(!s.installed[0].needs_original());
    let second = s.library.iter().find(|q| q.id == wanted[0].id).unwrap();
    assert_eq!(s.owners(second)[0].id, p.id);
    assert!(enable(&game, &store, &second.id, || true).is_err());
    fs::remove_file(fallback)?;
    disable_external(&game, &store, &p.id, || true)?;
    files::check(&path, catalog::original(slot).unwrap())?;
    enable(&game, &store, &second.id, || true)?;
    assert!(disable_external(&game, &store, &p.id, || true).is_err());
    restore_all(&game, &store, || true)?;
    files::check(&path, catalog::original(slot).unwrap())?;
    fs::copy(&source, &path)?;
    fs::copy(stock.join(slot), &path)?;
    let s = inspect_installation(&game, &store, Discovery::Rescan)?;
    assert!(s.installed.is_empty());
    assert_eq!(s.library.len(), 2);
    for id in [&p.id, &second.id] {
        assert!(
            directory(&store, "library", id)?
                .join("files")
                .join(slot)
                .is_file()
        )
    }

    let hook = mods.join("mkxhook.zip");
    let fast = mods.join("mkxhook_60only.zip");
    let retail = game.join(catalog::RETAIL);
    fs::create_dir_all(&retail)?;
    fs::copy(stock.join(catalog::LOADER), game.join(catalog::LOADER))?;
    let saved = temp.path().join("sample");
    crate::import_zip(&hook, &saved)?;
    let recipe = catalog::find("mkxhook")?;
    for &file in &recipe.files {
        fs::copy(
            crate::library::payload(&saved, recipe, file),
            game.join(file.0),
        )?;
    }
    crate::import_zip(&fast, &store)?;
    let s = inspect_installation(&game, &store, Discovery::Initial)?;
    assert!(crate::library::verify(&store, recipe).is_ok());
    let sixty = s.library.iter().find(|q| q.id == "mkxhook-60").unwrap();
    assert_eq!(s.owners(sixty)[0].name, "MKXHook");
    crate::adopt(&game, &store, "mkxhook", || true)?;
    crate::enable(&game, &store, "mkxhook-60", || true)?;
    let s = inspect_installation(&game, &store, Discovery::Current)?;
    let base = s.library.iter().find(|q| q.id == "mkxhook").unwrap();
    assert_eq!(s.owners(base)[0].name, "MKXHook 60 FPS");
    crate::disable(&game, &store, "mkxhook-60", || true)?;
    write(&retail.join("MKXHook.asi"), &plugin(33));
    let s = inspect_installation(&game, &store, Discovery::Initial)?;
    let external = s.installed.iter().find(|p| is_custom(&p.id)).unwrap();
    assert!(crate::enable(&game, &store, "mkxhook", || true).is_err());
    disable_external(&game, &store, &external.id, || true)?;
    enable(&game, &store, &external.id, || true)?;
    assert_eq!(fs::read(retail.join("MKXHook.asi"))?, plugin(33));
    disable(&game, &store, &external.id, || true)?;
    Ok(())
}

#[test]
fn restart_keeps_skin_and_observes_stock_restored_outside_the_hub() -> io::Result<()> {
    use crate::reconcile::inventory;
    let t = tempdir()?;
    let game = t.path().join("game");
    let store = t.path().join("store");
    let source = t.path().join("folder");
    let path = game.join(COSTUME);
    write(&path, &skin(1));
    write(&source.join(COSTUME), &skin(2));
    let pack = import_one(&source, &store);
    enable(&game, &store, &pack.id, || true)?;
    write(&store.join("selection"), b"old preview");
    let (active, issues) = inventory(&game, &store, || true)?;
    assert!(!active.pending && issues.is_empty());
    assert_eq!(active.library[0].status, Status::Active);
    assert_eq!(fs::read(&path)?, skin(2));

    write(&path, &skin(1));
    assert!(inventory(&game, &store, || false)?.0.pending);
    assert!(has_session(&store)?);
    for _ in 0..2 {
        let (clean, issues) = inventory(&game, &store, || true)?;
        assert!(!clean.pending && issues.is_empty());
        assert_eq!(clean.library[0].status, Status::Ready);
        assert!(!has_session(&store)?);
        assert_eq!(fs::read(&path)?, skin(1));
    }
    enable(&game, &store, &pack.id, || true)?;
    disable(&game, &store, &pack.id, || true)?;
    assert_eq!(fs::read(&path)?, skin(1));
    Ok(())
}

#[test]
fn missing_skin_prompts_before_copy_and_changed_replacement_is_preserved() -> io::Result<()> {
    use crate::reconcile::{inventory, repair};
    let t = tempdir()?;
    let game = t.path().join("game");
    let store = t.path().join("store");
    let source = t.path().join("folder");
    let path = game.join(COSTUME);
    write(&path, &skin(1));
    write(&source.join(COSTUME), &skin(2));
    let pack = import_one(&source, &store);
    enable(&game, &store, &pack.id, || true)?;
    fs::remove_file(&path)?;
    let (view, missing) = inventory(&game, &store, || true)?;
    assert!(view.pending);
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].missing().collect::<Vec<_>>(), [COSTUME]);
    assert!(repair(&game, &store, &missing, || false).is_err());
    assert!(!path.exists());
    write(&path, &skin(3));
    assert!(repair(&game, &store, &missing, || true).is_err());
    let (_, changed) = inventory(&game, &store, || true)?;
    assert_eq!(changed[0].changed().collect::<Vec<_>>(), [COSTUME]);
    write(&path, &skin(4));
    assert!(repair(&game, &store, &changed, || true).is_err());
    assert_eq!(fs::read(&path)?, skin(4));
    let (_, latest) = inventory(&game, &store, || true)?;
    repair(&game, &store, &latest, || true)?;
    assert!(!has_session(&store)?);
    assert_eq!(fs::read(&path)?, skin(4));
    assert!(!inventory(&game, &store, || true)?.0.pending);
    write(&path, &skin(1));
    enable(&game, &store, &pack.id, || true)?;
    fs::remove_file(&path)?;
    let (_, missing) = inventory(&game, &store, || true)?;
    repair(&game, &store, &missing, || true)?;
    assert_eq!(fs::read(path)?, skin(1));
    Ok(())
}

#[test]
fn interrupted_installation_is_never_forgotten_on_rescan() -> io::Result<()> {
    use crate::reconcile::{inventory, repair};
    let t = tempdir()?;
    let game = t.path().join("game");
    let store = t.path().join("store");
    let source = t.path().join("folder");
    let path = game.join(COSTUME);
    write(&path, &skin(1));
    write(&source.join(COSTUME), &skin(2));
    let pack = import_one(&source, &store);
    enable(&game, &store, &pack.id, || true)?;
    let dir = directory(&store, "sessions", &pack.id)?;
    write(&dir.join("restoring"), b"1");
    write(&path, &skin(1));
    let (pending, problems) = inventory(&game, &store, || true)?;
    assert!(pending.pending && has_session(&store)?);
    assert_eq!(problems.len(), 1);
    let other = t.path().join("other");
    write(&other.join(COSTUME), &skin(2));
    assert!(repair(&other, &store, &problems, || true).is_err());
    assert_eq!(fs::read(other.join(COSTUME))?, skin(2));
    repair(&game, &store, &problems, || true)?;
    assert!(!has_session(&store)?);
    Ok(())
}

#[test]
#[ignore = "verified loader and mod fixtures copied only into a temporary directory"]
fn manual_edits_discovery_and_targeted_repair_leave_other_mods_untouched() -> io::Result<()> {
    use crate::reconcile::{inventory, repair};
    let bin = PathBuf::from(std::env::var_os("MKX_TEST_LOADER_BIN").unwrap());
    let mods = PathBuf::from(std::env::var_os("MKX_MOD_SAMPLES").unwrap());
    let t = tempdir()?;
    let game = t.path().join("game");
    let store = t.path().join("store");
    let source = t.path().join("folder");
    let retail = game.join(catalog::RETAIL);
    let main = retail.join("Example.asi");
    let side = retail.join("Example_core.dll");
    write(&game.join(catalog::LOADER), &fs::read(bin)?);
    write(&source.join("Example.asi"), &plugin(1));
    write(&source.join("Example_core.dll"), &plugin(2));
    let pack = import_one(&source, &store);
    enable(&game, &store, &pack.id, || true)?;
    crate::import_zip(&mods.join("mkxhook.zip"), &store)?;
    crate::enable(&game, &store, "mkxhook", || true)?;
    let hook = retail.join("MKXHook.asi");
    let settings = retail.join("MKXHook.ini");
    let check = fs::read(&hook)?;
    fs::remove_file(&main)?;
    let (partial, problems) = inventory(&game, &store, || true)?;
    assert!(partial.pending);
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].id(), pack.id);
    assert_eq!(fs::read(&side)?, plugin(2));
    repair(&game, &store, &problems, || true)?;
    assert!(!side.exists() && !main.exists());
    assert_eq!(fs::read(&hook)?, check);
    enable(&game, &store, &pack.id, || true)?;
    fs::remove_file(&hook)?;
    fs::remove_file(&settings)?;
    let added = retail.join("Manual.asi");
    write(&added, &plugin(5));
    let (mut current, problems) = inventory(&game, &store, || true)?;
    assert!(problems.is_empty() && !current.pending && !crate::has_session(&store)?);
    refresh(&game, &store, &mut current, &[], Discovery::Initial)?;
    assert!(
        current
            .installed
            .iter()
            .any(|m| is_custom(&m.id) && m.files[0].ends_with("Manual.asi"))
    );
    assert_eq!(
        current
            .library
            .iter()
            .find(|m| m.id == "mkxhook")
            .unwrap()
            .status,
        Status::Ready
    );
    assert!(!hook.exists());
    assert_eq!(fs::read(&main)?, plugin(1));
    fs::remove_file(&main)?;
    fs::remove_file(&side)?;
    assert!(!inventory(&game, &store, || true)?.0.pending);
    assert!(!has_session(&store)?);
    assert_eq!(fs::read(&added)?, plugin(5));
    Ok(())
}
